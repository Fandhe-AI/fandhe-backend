//! 接続ループの凍結コピー（参照実装）。差分テスト・差分 fuzz 専用で、本番ビルドには入らない。
//!
//! - 凍結元: `server.rs` の `handle_connection_with_permit` 一式（#1256 直前・直後で同一内容）
//! - 共有する部分: パーサ・`RecvBuffer`・`SendBuffer`・`crate::date`・`crate::plugin` のシーム
//! - 保守契約: 共有部分のシグネチャ追随に限り機械的に直す。挙動は変えない
//! - 撤去: 本コピー導入後に lockstep リリースが 2 回出てから別イシューで判断する
//!
//! 詳細は `docs/design/fuzzing.md` の「接続レベルの差分 fuzz」節を参照。

#![allow(dead_code)]

use super::*;

/// 凍結した旧経路で 1 接続を処理する（`handle_connection` と同じ契約）。
pub(crate) async fn handle_connection_legacy<S>(server: &Server, stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let no_shutdown = Arc::new(AtomicBool::new(false));
    handle_connection_legacy_with_permit(
        server,
        stream,
        None,
        &no_shutdown,
        None,
        crate::plugin::UpgradeCancel::disabled(),
    )
    .await;
}

pub(crate) async fn handle_connection_legacy_with_permit<S>(
    server: &Server,
    mut stream: S,
    mut permit: Option<OwnedSemaphorePermit>,
    shutdown_flag: &Arc<AtomicBool>,
    peer_addr: Option<std::net::SocketAddr>,
    cancel: crate::plugin::UpgradeCancel,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let gate_ctx = GateContext::new(peer_addr);
    let mut buf = RecvBuffer::new();
    // 接続単位で再利用する送信バッファ。keep-alive 接続の通常応答経路・gate 拒否経路
    // （下記 2 箇所）で、応答ごとの `Vec` 新規確保を接続の生存期間で 1 回に減らす
    // （`crate::send_buffer::SendBuffer` の doc を参照）。エラー応答・503・501 等の直後に
    // `return` する一発経路は効果が薄いため対象外で、`Response::serialize` を直接使う。
    let mut send_buf = SendBuffer::new();
    // 接続の総生存期間・keep-alive 中の総リクエスト数を計測する（`.claude/rules/security.md`
    // のリソース枯渇観点。DEFAULT_READ_TIMEOUT の doc・Server::max_connection_lifetime /
    // max_requests_per_connection の doc を参照）。
    let connection_started_at = Instant::now();
    let mut requests_served: usize = 0;
    // 0 を指定しても最低 1 リクエストは処理してから閉じる
    // （Server::max_requests_per_connection の doc を参照）。
    let max_requests = server.max_requests_per_connection.max(1);

    // read タイムアウト用の `Sleep` を接続単位で 1 本だけ確保し、各反復で `reset()` して
    // deadline を更新する（per-request の構築・drop で tokio 共有タイマーホイールへの
    // 登録/解除が走ると、高 RPS・多接続下でロック競合源になるため）。初期 deadline は
    // ループ先頭で必ず reset するため仮値でよい。`Sleep` は `!Unpin` のため
    // `tokio::pin!` でスタック上に固定し、`Box::pin` の追加アロケーションを避ける。
    let sleep = tokio::time::sleep_until(tokio::time::Instant::now());
    tokio::pin!(sleep);

    loop {
        // 次のリクエストを読みに行く前に総生存期間の上限を確認する。これにより
        // read_timeout より短い間隔で送信し続けるクライアントであっても、
        // 接続が上限を超えて permit を占有し続けることはない。
        let elapsed_since_start = connection_started_at.elapsed();
        if elapsed_since_start >= server.max_connection_lifetime {
            return;
        }

        // read_request のタイムアウトは server.read_timeout（既定
        // DEFAULT_READ_TIMEOUT、Server::read_timeout でチューニング可能）と
        // 「残り生存期間」の短い方に丸める（read_timeout をそのまま使うと、
        // 直前の生存期間チェックを通過した直後に読み取りが
        // 最大 read_timeout だけブロックし、permit を握ったまま接続が
        // max_connection_lifetime を超過しうる）。これにより 1 回の read
        // 待ちで接続が生存期間上限を超えて居座ることはなく、超過前に必ず
        // タイムアウトして接続が閉じる（下の `Err(_elapsed) => return` 分岐）。
        let remaining_lifetime = server
            .max_connection_lifetime
            .saturating_sub(elapsed_since_start);
        let read_timeout = server.read_timeout.min(remaining_lifetime);

        // 接続単位で確保済みの `sleep` を今回の read_timeout へ reset する
        // （`Sleep` の新規構築ではなく既存タイマーエントリの deadline
        // 更新。`checked_add` で `Instant` の桁あふれを防ぎ、万一の
        // 極端値は「実質発火しない遠未来」へ倒す fail-safe。通常経路では
        // remaining_lifetime が max_connection_lifetime 以下に丸められる
        // ため到達しない）。reset は毎反復ここで必ず行う
        // （`continue` 相当の分岐がなく全反復がこの行を通過するため
        // reset 漏れ = タイムアウト無効化のリスクはない）。
        let now = tokio::time::Instant::now();
        let deadline = now
            .checked_add(read_timeout)
            .unwrap_or_else(|| now.checked_add(FAR_FUTURE_FALLBACK).unwrap_or(now));
        sleep.as_mut().reset(deadline);

        // `tokio::time::timeout` は内部 future（read）を先にポーリングする
        // 契約を持つ。`std::future::poll_fn` で read を必ず先にポーリング
        // させることでこれを明示的に再現し、`read_timeout_zero_fails_closed`
        // （ZERO 指定時のフェイルクローズ）の前提を保存する（read が
        // Pending のときのみ deadline 側をポーリングし、Pending ならまだ
        // 発火していないので全体も Pending）。`tokio::select!`
        // （`macros` feature 要）は使わず、std のみでコアの tokio feature
        // 構成（`Cargo.toml` の 5 feature 限定コメント）を増やさない。
        let read_result = {
            // `read_fut` は `stream`/`buf` を借用するため、この内側ブロックで
            // 完了後すぐ drop させる（借用がループ本体の後続処理
            // （応答の書き込み等、`stream` の再借用）まで残ると借用エラーに
            // なるため）。
            let mut read_fut = std::pin::pin!(read_request_with_limit(
                &mut stream,
                &mut buf,
                server.max_body_bytes
            ));
            std::future::poll_fn(|cx| {
                if let Poll::Ready(result) = read_fut.as_mut().poll(cx) {
                    return Poll::Ready(Ok(result));
                }
                if sleep.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(()));
                }
                Poll::Pending
            })
            .await
        };

        let mut request = match read_result {
            // タイムアウト（スロークライアント・keep-alive アイドル超過）:
            // 応答を送らず接続を閉じる。
            Err(()) => return,
            Ok(Err(err)) => {
                if let Some(response) = error_response(&err) {
                    // エラー応答は常に接続クローズ（フェイルセーフ）。
                    let _ = stream
                        .write_all(&serialize_close_with_date(&response))
                        .await;
                }
                return;
            }
            // buf が空の状態での EOF は正常なコネクション終了。
            Ok(Ok(None)) => return,
            Ok(Ok(Some(request))) => request,
        };

        requests_served += 1;

        let started_at = Instant::now();
        for middleware in &server.middlewares {
            middleware.on_request(&request.head);
        }

        // クライアントが keep-alive を要求していても、`Server::keep_alive(false)`
        // で無効化されている場合・総リクエスト数上限に達した場合・総生存期間
        // 上限に達した場合は `Connection: close` で応答し、この接続では次の
        // リクエストを待たない（Server::keep_alive / max_requests_per_connection /
        // max_connection_lifetime の doc を参照）。
        // graceful shutdown: シャットダウンシグナル受信後は
        // 処理中のリクエストを完走させつつ、応答へ `Connection: close` を
        // 付けてこの接続を閉じる（`handle_connection_with_permit` の doc・
        // `BoundServer::run_until` の doc「accept 停止」を参照）。
        let keep_alive = server.keep_alive_enabled
            && should_keep_alive(&request.head)
            && requests_served < max_requests
            && connection_started_at.elapsed() < server.max_connection_lifetime
            && !shutdown_flag.load(Ordering::Relaxed);

        // RequestGate はルーティング・アップグレードより先に評価する
        // （フェイルクローズ、モジュール冒頭の doc を参照）。
        // ゲートが入れる値の器はリクエストごとに新規作成する（接続単位に
        // 持つと keep-alive の後続リクエストへ値が漏れる。イシュー #924、
        // `docs/design/gate-request-extensions.md`）。空の間はヒープ確保なし。
        debug_assert!(request.head.extensions().is_empty());
        let mut gate_extensions = RequestExtensions::new();
        if let Some(rejection) = first_rejection(
            &server.gates,
            &request.head,
            &gate_ctx,
            &mut gate_extensions,
        ) {
            let GateOutcome::Reject { response } = rejection else {
                unreachable!("first_rejection only returns Reject outcomes")
            };
            // ゲート実装が組み立てた検証済み `Response` をそのまま送出する
            // （イシュー #424）。`Content-Length` / `Connection` は
            // `serialize_into(keep_alive, ..)` がフレーミング管理の一元責務
            // として上書き決定するため、ゲート側の値を尊重する必要はない
            // （`Response::with_header` が両ヘッダ名を予約名として拒否済み）。
            // この経路はループ内で `continue` するため `send_buf`
            // （接続単位再利用、イシュー #584）の再利用対象。
            if stream
                .write_all(send_buf.serialize_response(
                    &response,
                    keep_alive,
                    crate::date::for_status(response.status).as_ref(),
                ))
                .await
                .is_err()
            {
                return;
            }
            // 応答送信完了後に縮小（次リクエストの read 待ちの間、大容量を
            // 抱えない。`RecvBuffer::shrink_if_oversized` と同一ポリシー）。
            send_buf.shrink_if_oversized();
            for middleware in &server.middlewares {
                middleware.on_response_with_status(
                    &request.head,
                    response.status,
                    started_at.elapsed(),
                );
            }
            if !keep_alive {
                return;
            }
            continue;
        }
        // 全ゲートが Allow した場合のみ、ゲートが入れた値をこのリクエストの
        // head へ移す。以降（Upgrade 判定・Interceptor・Handler・map_response・
        // on_response_with_status）は同じ head を参照するため値が見える。
        // Reject 経路では上で器ごと drop され、後段へは届かない。
        if !gate_extensions.is_empty() {
            *request.head.extensions_mut() = gate_extensions;
        }

        if server
            .upgrade_handlers
            .iter()
            .any(|handler| handler.matches(&request.head))
        {
            // graceful shutdown 後に Upgrade を許すと、その permit は
            // `crate::plugin::try_handle_upgrade` 内で JoinSet 外の
            // detached セッションタスクへ move され、grace force-close
            // （`BoundServer::run_until` の doc「上限超過時は強制クローズ」）
            // を過ぎても動き続けうる。shutdown 後の新規 Upgrade は 503 で
            // 明示的に拒否し、`Connection: close` で確実に閉じる。
            if shutdown_flag.load(Ordering::Relaxed) {
                let _ = stream
                    .write_all(&serialize_close_with_date(&Response::empty(503)))
                    .await;
                return;
            }

            // 長時間接続へ委譲する前に、パイプライン済みの可能性がある残余
            // バイト列（次リクエストの先頭・WebSocket の先行フレーム等）を
            // 退避してからコア側の読み取りバッファを明示的に解放する
            // （Conditional Go 条件 (1)）。`RecvBuffer` は縮小 API を
            // `pub(crate)` にしか公開しない（TASK-1.3-3 / #68）ため、`drop`
            // で旧バッファ（確保済み容量ごと）を丸ごと解放する。以降このループ
            // 反復では `buf` を読まない（両分岐とも `return` する）ため、
            // 代入ではなく明示的な `drop` で意図を示す。`leftover` は
            // `fandhe_backend_plugin_websocket::handle_upgrade` が
            // `WebSocketStream::from_partially_read` へそのまま渡す
            // （TASK-4.1 / #22、先行到着フレームを取りこぼさないため）。
            let leftover = buf.unread().to_vec();
            drop(buf);
            // 以降このループ反復では `send_buf` も読まない（両分岐とも
            // `return` する）ため、`buf` と同様に明示的な `drop` で意図を
            // 示す（イシュー #584）。
            drop(send_buf);
            match crate::plugin::try_handle_upgrade(
                stream,
                &request.head,
                leftover,
                server,
                &mut permit,
                cancel,
                peer_addr,
            )
            .await
            {
                Some(mut stream) => {
                    // websocket feature 無効時、または `UpgradeHandler` が
                    // マッチしたのに対応する Upgrade 型プラグインが未登録の
                    // 場合、委譲先がない状態を黙って落とさず 501 で明示的に
                    // 拒否する（本モジュール冒頭の doc・
                    // `crate::plugin::try_handle_upgrade` の doc を参照）。
                    // on_response は「委譲時は呼ばない」契約のため呼ばない
                    // （この 501 応答は委譲失敗のフォールバックであり実処理の
                    // 完了ではないため）。結果として on_request は呼ばれるが
                    // 対になる on_response が呼ばれない非対称が生じる点は
                    // 意図的な仕様であり、Middleware 実装側は「on_request が
                    // 必ず on_response を伴う」と仮定しないこと。
                    let _ = stream
                        .write_all(&serialize_close_with_date(&Response::empty(501)))
                        .await;
                    return;
                }
                None => return,
            }
        }

        // ユーザー向けインターセプト拡張点（`Interceptor::intercept`、イシュー
        // #420）は `plugin::try_intercept` より先に評価する。利用者が
        // 登録済みプラグイン（plugin-static 等）の応答を先取りできるように
        // するためで、登録順に評価し最初の `Some` が勝つ（`crate::interceptor`
        // モジュール doc の評価順序を参照）。
        let intercepted = server
            .interceptors
            .iter()
            .find_map(|interceptor| interceptor.intercept(&request.head, &request.body));

        // パスインターセプト型プラグイン（TASK-2.1 / #18）は既定 Handler より
        // 先に評価する。`try_intercept` が `Some` を返した場合はプラグインが
        // 処理を完結させたことを意味し、既定 Handler は呼ばない
        // （モジュール冒頭の処理フロー doc・`crate::plugin::try_intercept` の
        // doc を参照）。ユーザー `Interceptor::intercept` が既に確定させた
        // 場合はここをスキップする。
        let intercepted = match intercepted {
            Some(response) => Some(response),
            None => crate::plugin::try_intercept(server, &request.head, &request.body).await,
        };

        // レスポンス側 chunked ストリーミング送信（イシュー #319）: `try_intercept` が
        // 委譲しなかった場合のみ、既定 `Handler` の opt-in 拡張点
        // `Handler::handle_streaming` を確認する。`Some` を返した場合はこの
        // ループ反復の残り（レスポンス書き込み・`on_response` 呼び出し・
        // keep-alive 判定）を `write_streaming_response` に委ね、下の通常
        // 一括応答経路（`handler.handle`・`finalize_response`・
        // `response.serialize`）は使わない。`Interceptor::map_response`
        // （イシュー #420）は `write_streaming_response` 内でヘッド確定時に
        // 適用する（イシュー #434、`crate::interceptor` モジュール doc の
        // 「ストリーミング応答への適用」節を参照）。続けて
        // `crate::plugin::finalize_streaming_head`（イシュー #451、
        // `finalize_response` の第 4 のシーム）で CORS ヘッダ付与のみを
        // 適用する。`finalize_response` 本体（CORS → 圧縮の逐次適用）は
        // `Response` 型を前提とする通常応答経路専用のまま据え置き、圧縮は
        // ストリーミング応答へ引き続き未適用とする（body 全体のバッファ
        // リングが必要になり #319 の設計と矛盾するため意図的に対象外、
        // `crate::plugin::finalize_streaming_head` の doc・
        // `docs/design/plugin-boundary.md` 5.9.7 節を参照）。
        if intercepted.is_none()
            && let Some(handler) = &server.handler
            && let Some(streaming) = handler.handle_streaming(&request.head, &request.body)
        {
            let keep_alive_after = write_streaming_response(
                &mut stream,
                streaming,
                &request.head,
                keep_alive,
                server,
                connection_started_at,
                shutdown_flag,
            )
            .await;
            // `on_response` は「応答が完走した場合にのみ呼ぶ」契約（通常応答経路の write_all
            // 失敗時と同じ）。`write_streaming_response` の `None`（タイムアウト・書き込みエラー・
            // producer 打ち切り）は応答未完走であり、タイムアウト・打ち切りを成功応答として
            // 観測させない（`crate::streaming` モジュール doc の「応答完全性」節と同じ fail-closed 方針）。
            match keep_alive_after {
                Some(StreamingCompletion {
                    keep_alive: keep_alive_after,
                    status,
                }) => {
                    for middleware in &server.middlewares {
                        middleware.on_response_with_status(
                            &request.head,
                            status,
                            started_at.elapsed(),
                        );
                    }
                    if keep_alive_after {
                        continue;
                    }
                    return;
                }
                None => return,
            }
        }

        let response = match intercepted {
            Some(response) => response,
            None => match &server.handler {
                Some(handler) => handler.handle(&request.head, &request.body).await,
                None => Response::empty(404),
            },
        };

        // ユーザー向けレスポンス改変拡張点（`Interceptor::map_response`、
        // イシュー #420）は `finalize_response`（CORS → 圧縮）より前に適用する。
        // CORS ヘッダ付与・gzip 圧縮は改変後の最終 body に対して行われるべき
        // ため（`crate::interceptor` モジュール doc を参照）。登録順に逐次
        // 適用し、`RequestGate` 拒否応答・パースエラー応答（本関数内の別の
        // 送出経路）は意図的に通さない（fail-closed、`finalize_response` と
        // 同一の設計判断）。
        let response = server
            .interceptors
            .iter()
            .fold(response, |acc, interceptor| {
                interceptor.map_response(&request.head, acc)
            });

        // レスポンス後処理型シーム（イシュー #305、CORS プラグイン）。
        // `try_intercept` 応答・既定 `Handler` 応答のどちらが確定した場合でも
        // 同一の後処理を適用する（`crate::plugin::finalize_response` の doc を
        // 参照）。`RequestGate` 拒否応答・パースエラー応答（本関数内の別の
        // 送出経路）は意図的に通さない。
        let response = crate::plugin::finalize_response(server, &request.head, response).await;

        // 上の `keep_alive` は `on_request` 直後の経過時間で決まるため、`handle` が長引いて
        // `max_connection_lifetime` を超えても `true` のままになり得る。「生存期間超過時は
        // `Connection: close` を返す」契約（`Server::max_connection_lifetime` の doc）を守るため、
        // 送信直前に生存期間を再チェックする（`should_keep_alive` と `requests_served` の判定は
        // `handle` で変化しないため再評価不要）。
        //
        // `shutdown_flag` も同じ理由で再チェックする: `try_intercept` / `Handler::handle` の
        // 処理中に shutdown が入ると keep-alive を広告し続けるため、送信直前に再読み込みして
        // `Connection: close` へ倒す。
        let keep_alive = keep_alive
            && connection_started_at.elapsed() < server.max_connection_lifetime
            && !shutdown_flag.load(Ordering::Relaxed);

        // 通常応答経路（イシュー #584）: 接続単位で保持する `send_buf` を
        // 再利用し、keep-alive 応答ごとの `Vec` 新規確保・`to_string()`
        // alloc（`Response::serialize_into` が手書き整数直列化で回避）を
        // なくす。
        if stream
            .write_all(send_buf.serialize_response(
                &response,
                keep_alive,
                crate::date::for_status(response.status).as_ref(),
            ))
            .await
            .is_err()
        {
            return;
        }
        // 応答送信完了後に縮小（次リクエストの read 待ちの間、大容量を
        // 抱えない。`RecvBuffer::shrink_if_oversized` と同一ポリシー）。
        send_buf.shrink_if_oversized();
        for middleware in &server.middlewares {
            middleware.on_response_with_status(
                &request.head,
                response.status,
                started_at.elapsed(),
            );
        }

        if !keep_alive {
            return;
        }
    }
}

/// [`write_streaming_response`] が正常終端時に運ぶ完了情報（内部専用型）。
///
/// `keep_alive` は呼び出し元がこの接続で次のリクエストを読みに行ってよいかを、
/// `status` はクライアントへ実際に送出した最終ステータスを表す。
struct StreamingCompletion {
    keep_alive: bool,
    status: u16,
}

/// [`Handler::handle_streaming`] が `Some` を返した場合のレスポンス書き込み専用経路。producer が
/// [`crate::streaming::BodyWriter`] 経由で送るチャンクを逐次ソケットへ書き出す。
///
/// - `map_response`: ヘッド確定時に `server.interceptors` を登録順に適用する。反映されるのは `status`・
///   `Content-Type`・追加ヘッダのみで body は破棄する（`crate::interceptor` モジュール doc の「ストリーミング応答への適用」節）
/// - HTTP/1.1: `crate::plugin::prepare_streaming_compression` で圧縮を確定させたのち、
///   `Transfer-Encoding: chunked` で書き出す（[`encode_chunk`] / [`encode_terminator`]）
/// - HTTP/1.0: フレーミングなしの生データを EOF（接続クローズ）で終端する。keep-alive は常に無効
/// - タイムアウト: チャンク待ち（[`StreamingResponse::recv`]）・`write_all` とも
///   [`DEFAULT_WRITE_TIMEOUT`] と残り生存期間の短い方を適用し、超過・書き込みエラーは即クローズする
///
/// # 戻り値
///
/// - `Some(StreamingCompletion { keep_alive, status })`: 正常終端
///   （[`crate::streaming::BodyWriter::finish`]）。`keep_alive` は呼び出し元の判定・生存期間・
///   shutdown 状態がすべて継続を許す場合のみ `true`。`status` は実際に送出した最終ステータス
///   （[`Middleware::on_response_with_status`] へそのまま渡す）
/// - `None`: タイムアウト・書き込みエラー・producer が `finish` を呼ばず drop（打ち切り）。
///   追加の応答を送らず接続を即クローズする（応答完全性の fail-closed、`crate::streaming` の
///   モジュール doc を参照）
async fn write_streaming_response<S>(
    stream: &mut S,
    mut streaming: StreamingResponse,
    head: &RequestHead,
    keep_alive: bool,
    server: &Server,
    connection_started_at: Instant,
    shutdown_flag: &Arc<AtomicBool>,
) -> Option<StreamingCompletion>
where
    S: AsyncWrite + Unpin,
{
    // 各書き込み・受信待ちに適用する残り生存期間を都度算出するヘルパー。
    // read_timeout の丸めと同じ考え方で、生存期間超過後は即座に 0 として扱う
    // （`saturating_sub` によりタイムアウトが即発火し、余計な待ちを生まない）。
    let remaining_lifetime = |started: Instant| -> Duration {
        server
            .max_connection_lifetime
            .saturating_sub(started.elapsed())
    };

    // ユーザー向け `Interceptor::map_response` をヘッド確定時に 1 回だけ登録順に適用する
    // （通常応答経路の `interceptors.iter().fold` と同じ）。続けて
    // `crate::plugin::finalize_streaming_head`（CORS ヘッダ付与のみ、圧縮は対象外）を適用する。
    //
    // 適用範囲はステータス・ヘッダのみ。body は producer が `BodyWriter` 経由で逐次供給し、
    // chunked framing は本関数が直接組み立てるため、返された `Response` の body は反映不能かつ
    // 反映してはならない（反映するとバックプレッシャ・応答完全性契約と両立せず、body 全体の
    // バッファリングが要る）。`serialize_chunked_head` / `serialize_streaming_head_http10` は
    // `debug_assert!(self.body.is_empty())` を持つため、直列化前に必ずクリアする
    // （`crate::interceptor` モジュール doc・`docs/design/interceptor-extension-point.md`）。
    let mut head_response = Response::empty(streaming.status);
    if let Some(content_type) = streaming.content_type {
        head_response = head_response.with_content_type(content_type);
    }
    head_response = server
        .interceptors
        .iter()
        .fold(head_response, |acc, interceptor| {
            interceptor.map_response(head, acc)
        });

    // レスポンス後処理型シーム（`crate::plugin::finalize_streaming_head`、
    // イシュー #451）を `map_response` の直後・body クリアの前に適用する。
    // 通常応答経路の順序（`map_response` → `finalize_response`）と一致させ、
    // CORS ヘッダ付与は利用者インターセプタによる改変後の最終ヘッドに対して
    // 行う。CORS はステータス・body に触れないヘッダのみの後処理のため、
    // 直後の `is_bodyless_status` 判定・`debug_assert!(body.is_empty())`
    // 契約には影響しない（`finalize_streaming_head` の doc を参照）。
    // チャンク単位のストリーミング圧縮（`crate::plugin::
    // prepare_streaming_compression`、イシュー #461）は HTTP/1.1 chunked
    // 経路専用のため、ここではまだ適用せず HTTP バージョン分岐後に呼ぶ
    // （下の該当コメントを参照）。
    head_response = crate::plugin::finalize_streaming_head(server, head, head_response);
    head_response.body = Vec::new();

    // クライアントへ実際に送出する最終ステータス（イシュー #721、
    // `Middleware::on_response_with_status` へ渡す値）。`map_response` /
    // `finalize_streaming_head` 適用後のここで確定し、以降の
    // `prepare_streaming_compression`（HTTP/1.1 chunked 経路専用、ヘッダの
    // みを変更し status には触れない）を経ても不変であるため、HTTP/1.0・
    // HTTP/1.1 どちらの終端点でもこの値をそのまま使う。
    let final_status = head_response.status;

    if head.version == HttpVersion::Http10 {
        // HTTP/1.0: chunked framing を使わず、ヘッドは常に Connection: close。
        let head_bytes = head_response.serialize_streaming_head_http10_with_date(
            crate::date::for_status(final_status).as_ref(),
        );
        let write_timeout = DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
        if tokio::time::timeout(write_timeout, stream.write_all(&head_bytes))
            .await
            .ok()?
            .is_err()
        {
            return None;
        }

        // RFC 9112 §6.3: 1xx・204・304 は body を持ち得ないため、ハンドラが
        // これらのステータスを `handle_streaming` から返しても body 送出
        // ループへ入らずヘッド送出のみで応答を完了させる
        // （`Response::is_bodyless_status` の doc を参照）。
        // HTTP/1.0 は本来 body を EOF 終端するため、ここで body を送出
        // しないことがそのまま「応答完了」を意味する（追加のフレーミング
        // ヘッダを持たないため誤終端の余地がない）。keep-alive は HTTP/1.0
        // では常に無効。応答は完走しているため `on_response` を呼ぶ
        // `Some` を返す（`None` は打ち切り・エラー専用の契約、上の doc の
        // 「戻り値」節を参照）。判定は `map_response` 適用後のステータス
        // （`head_response.status`）で行う（イシュー #434）。インターセプタが
        // 例えば 200 → 204 へ書き換えた場合、ここでボディ送出をスキップする
        // ことと「ヘッダ側で Transfer-Encoding を出力しない」ことが対で成立し、
        // ヘッダとボディ有無の不整合によるレスポンス分割類の脅威を防ぐ。
        if Response::is_bodyless_status(head_response.status) {
            return Some(StreamingCompletion {
                keep_alive: false,
                status: final_status,
            });
        }

        loop {
            let recv_timeout = DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
            let outcome = tokio::time::timeout(recv_timeout, streaming.recv())
                .await
                .ok()?;
            match outcome {
                RecvOutcome::Chunk(data) => {
                    if data.is_empty() {
                        continue;
                    }
                    let write_timeout =
                        DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
                    if tokio::time::timeout(write_timeout, stream.write_all(&data))
                        .await
                        .ok()?
                        .is_err()
                    {
                        return None;
                    }
                }
                // HTTP/1.0 は EOF（接続クローズ）で body を終端するため、
                // ソケット上の挙動は正常終端・打ち切りとも「これ以上書かず
                // 接続を閉じる」で同一になる。ただし戻り値は HTTP/1.1 経路と
                // 同じく分離する: 打ち切り（producer が `finish` を呼ばずに
                // drop）を `Some(false)` にすると呼び出し元が完了応答として
                // `Middleware::on_response` を呼んでしまい、「on_response は
                // 完走した応答にのみ対応する」契約（`crate::streaming` の
                // 応答完全性の節）に反する。
                RecvOutcome::End => {
                    return Some(StreamingCompletion {
                        keep_alive: false,
                        status: final_status,
                    });
                }
                RecvOutcome::Aborted => return None,
            }
        }
    }

    // HTTP/1.1: Transfer-Encoding: chunked。
    //
    // `keep_alive` 引数は `handle_connection_with_permit` が `on_request`
    // 直後（`try_intercept`・`Handler::handle_streaming` 呼び出し前）に算出
    // したスナップショットであり、その後の非同期処理中に生存期間超過・
    // shutdown が入っても反映されない。通常応答経路の
    // 「送信直前に生存期間・shutdown_flag を再チェックする」
    // （上の非 streaming 経路のコメントを参照）と同じ理由で、chunked
    // ヘッド（`Connection` ヘッダ）を確定する直前にここで再評価する。
    let keep_alive = keep_alive
        && connection_started_at.elapsed() < server.max_connection_lifetime
        && !shutdown_flag.load(Ordering::Relaxed);

    // `crate::plugin::prepare_streaming_compression` を `finalize_streaming_head`
    // （CORS）の直後・`serialize_chunked_head` の前に適用する。HTTP/1.1 chunked 経路専用
    // （`begin_streaming_compression` の「呼び出し契約」節を参照）で、HTTP/1.0 分岐（上の early return）へは
    // 接続しない。`Content-Encoding: gzip` 確定時はここでヘッドへ付与し、
    // 以降の body 送出ループが `body_encoder` 経由でチャンクを圧縮変換する。
    let (head_response, mut body_encoder) =
        crate::plugin::prepare_streaming_compression(server, head, head_response);

    let head_bytes = head_response.serialize_chunked_head_with_date(
        keep_alive,
        crate::date::for_status(final_status).as_ref(),
    );
    let write_timeout = DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
    if tokio::time::timeout(write_timeout, stream.write_all(&head_bytes))
        .await
        .ok()?
        .is_err()
    {
        return None;
    }

    // RFC 9112 §6.3: 1xx・204・304 は body を持ち得ないため
    // `Transfer-Encoding: chunked` を出力しない（`serialize_chunked_head`
    // 側の抑制）のと対で、body 送出ループ・終端チャンク（`0\r\n\r\n`）の
    // 送出自体もスキップする。ヘッダのみ
    // 抑制して終端チャンクを送ると、strict なクライアントは空行直後で
    // 応答終了と解釈するため、続けて書いた終端チャンクのバイト列が次の
    // 応答の先頭と誤読されるレスポンス分割（キープアライブ接続上の
    // スマグリング）を招く。応答自体は完走しているため、通常の `End` と
    // 同じく `on_response` を発火させる `Some` を返す。
    if Response::is_bodyless_status(head_response.status) {
        return Some(StreamingCompletion {
            keep_alive: keep_alive
                && connection_started_at.elapsed() < server.max_connection_lifetime
                && !shutdown_flag.load(Ordering::Relaxed),
            status: final_status,
        });
    }

    loop {
        let recv_timeout = DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
        let outcome = tokio::time::timeout(recv_timeout, streaming.recv())
            .await
            .ok()?;
        match outcome {
            RecvOutcome::Chunk(data) => {
                // `body_encoder`（イシュー #461）を chunked framing の前に
                // 適用する。identity（圧縮未確定）時は入力をそのまま返し、
                // 圧縮確定時は `StreamingGzipEncoder::encode_chunk` の sync
                // flush 済み出力を返す（`crate::plugin::StreamingBodyEncoder`
                // の doc を参照）。`None` はエンコーダ失敗を意味し、
                // `Content-Encoding: gzip` を広告した後にストリームを
                // identity へ切り替えると破壊になるため、書き込みエラーと
                // 同様に接続を打ち切る（fail-closed、`crates/plugin-
                // compression/src/lib.rs` の該当節を参照）。
                let data = body_encoder.transform(data)?;
                let mut framed = Vec::with_capacity(data.len() + 16);
                encode_chunk(&data, &mut framed);
                if framed.is_empty() {
                    // encode_chunk は空データを無出力にする契約（誤終端防止、
                    // `fandhe_backend_http::chunked::encode_chunk` の doc）。
                    // 書き込むものがなければソケットへは触れない。
                    continue;
                }
                let write_timeout =
                    DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
                if tokio::time::timeout(write_timeout, stream.write_all(&framed))
                    .await
                    .ok()?
                    .is_err()
                {
                    return None;
                }
            }
            RecvOutcome::End => {
                // `body_encoder` の残余データ（圧縮確定時は gzip trailer を
                // 含む）を最後のチャンクとして終端チャンクの直前に送出する。
                // identity 時は常に空（`StreamingBodyEncoder::finish` の doc
                // を参照）で、この場合は残余チャンクを一切書かず既存の
                // 「終端チャンクのみ」の挙動を保つ。`None` はエンコーダ失敗
                // （fail-closed、上の `Chunk` 分岐と同じ契約）。
                let residual = body_encoder.finish()?;
                let mut terminator = Vec::new();
                if !residual.is_empty() {
                    encode_chunk(&residual, &mut terminator);
                }
                encode_terminator(&mut terminator);
                let write_timeout =
                    DEFAULT_WRITE_TIMEOUT.min(remaining_lifetime(connection_started_at));
                if tokio::time::timeout(write_timeout, stream.write_all(&terminator))
                    .await
                    .ok()?
                    .is_err()
                {
                    return None;
                }
                // 完了後に max_connection_lifetime を再チェックし、超過時は
                // ヘッダが keep-alive でも接続を閉じる。
                // `shutdown_flag` も同じ理由で再チェックする: 上の `keep_alive` 再評価は
                // ヘッド送出「直前」時点のものであり、ストリーム本体の送信中（producer からの
                // chunk 待ち・各 `write_all`）に新規 shutdown が入ってもここまで反映されない。
                // ヘッダは送出済みのため `Connection: close` を
                // 今から追加送信することはできないが（keep-alive を広告した
                // 後にサーバ都合で閉じる非対称は構造上避けられない、上の
                // `keep_alive` 再評価コメントを参照）、少なくとも「この接続で
                // 次のリクエストを読みに行くかどうか」の判定には最新の
                // shutdown_flag を反映し、shutdown 後も新規リクエストを
                // 受け付け続けることは避ける（`max_connection_lifetime` の
                // 扱いと同一パターン）。
                return Some(StreamingCompletion {
                    keep_alive: keep_alive
                        && connection_started_at.elapsed() < server.max_connection_lifetime
                        && !shutdown_flag.load(Ordering::Relaxed),
                    status: final_status,
                });
            }
            // producer が finish を呼ばずに drop された（打ち切り）。応答
            // 完全性を保つため終端チャンクを送らず接続を閉じる
            // （`crate::streaming` モジュール doc の「応答完全性」節）。
            RecvOutcome::Aborted => return None,
        }
    }
}

/// 登録順に `gates` を評価し、最初の [`GateOutcome::Reject`] を返す。
/// 全件 `Allow` の場合は `None`。`ctx` は実 peer address を運ぶ
/// [`GateContext`]（イシュー #486）。
fn first_rejection(
    gates: &[Box<dyn RequestGate>],
    head: &RequestHead,
    ctx: &GateContext,
    extensions: &mut RequestExtensions,
) -> Option<GateOutcome> {
    gates
        .iter()
        .find_map(|gate| match gate.check(head, ctx, extensions) {
            GateOutcome::Allow => None,
            reject @ GateOutcome::Reject { .. } => Some(reject),
        })
}

/// `Connection: close` 付きの一発応答（エラー・503・501）を `Date` 付きで直列化する。
///
/// 5xx にも `Date` を付ける方針（`Response` の doc を参照）。1xx は渡されない想定だが、
/// `for_status` が `None` を返す場合は付けない。
fn serialize_close_with_date(response: &Response) -> Vec<u8> {
    let mut out = Vec::new();
    response.serialize_into_with_date(
        false,
        crate::date::for_status(response.status).as_ref(),
        &mut out,
    );
    out
}

/// [`RequestError`] を応答すべき HTTP ステータスへマッピングする。
///
/// `None` はエラー応答を送らず接続を閉じるべきケース（途中 EOF・I/O エラー）
/// を意味する。マッピング根拠は本モジュール冒頭の doc・実装計画のセキュリティ
/// 考慮（入力検証の全面依拠、フェイルセーフなクローズ）を参照。
///
/// chunked 関連（イシュー #181）: `Transfer-Encoding: chunked` 単独指定は
/// `fandhe_backend_http::body::body_length` が受理し `RequestError` にならないため、ここ
/// では現れない（200 系として通常どおり処理される）。`gzip` 等 chunked 以外の
/// coding・複数 TE ヘッダは従来どおり `TransferEncodingUnsupported` として
/// 501。`Content-Length` との共存は専用エラー `ContentLengthWithChunked` として
/// 400（RFC 9112 §6.3 のスマグリング対策の意味を明確化）。chunked デコード中の
/// DoS 上限超過・構文エラーは `RequestError::Chunked` 経由でここに到達し、
/// 総量超過は 413、それ以外（構文・チャンク総数・行長・trailer）は 400。
fn error_response(err: &RequestError) -> Option<Response> {
    match err {
        RequestError::Parse(ParseError::HeaderSectionTooLarge | ParseError::TooManyHeaders) => {
            Some(Response::empty(431))
        }
        RequestError::Parse(ParseError::InvalidRequestLine | ParseError::InvalidHeader) => {
            Some(Response::empty(400))
        }
        RequestError::Parse(ParseError::UnsupportedVersion) => Some(Response::empty(505)),
        RequestError::Body(BodyError::BodyTooLarge) => Some(Response::empty(413)),
        RequestError::Body(BodyError::TransferEncodingUnsupported) => Some(Response::empty(501)),
        RequestError::Body(
            BodyError::DuplicateContentLength
            | BodyError::InvalidContentLength
            | BodyError::ContentLengthWithChunked,
        ) => Some(Response::empty(400)),
        RequestError::Chunked(ChunkedError::BodyTooLarge) => Some(Response::empty(413)),
        RequestError::Chunked(
            ChunkedError::InvalidChunkSize
            | ChunkedError::ChunkLineTooLong
            | ChunkedError::TooManyChunks
            | ChunkedError::TrailerUnsupported
            | ChunkedError::InvalidLineTerminator,
        ) => Some(Response::empty(400)),
        RequestError::UnexpectedEof | RequestError::Io(_) => None,
    }
}

//! `fandhe-backend-plugin-websocket`: WebSocket プラグイン（RFC 6455 ハンドシェイク検証・101 応答・フレーミング）。
//!
//! 拡張点対応: UpgradeHandler（try_handle_upgrade）
//!
//! コアの `UpgradeHandler` 拡張点は「委譲判定のみ」を担い、アップグレード処理はプラグイン側に閉じる契約
//! （`docs/spec/archive/04-requirements.pre-behavior.md` REQ-4）。
//! コアは `websocket` feature 有効時だけ本クレートへ依存するため、
//! 本クレートはコアに依存しない（循環回避。`docs/design/plugin-boundary.md` 6.1 節）。アダプタ（`UpgradeHandler` を実装する型）はコア側の
//! `crates/core/src/server.rs` にあり、配線は `crates/core/src/plugin.rs` の `try_handle_upgrade` が担う。本クレートは [`matches()`] /
//! [`handle_upgrade_with_peer_addr`] の純関数と [`WebSocketConfig`] のみを公開する。
//!
//! # 処理フロー
//!
//! 1. [`matches()`] が `GET` + 設定パス + `Upgrade: websocket` を粗く判定し、一致した接続を [`handle_upgrade_with_peer_addr`] へ委譲する
//! 2. RFC 6455 検証（`handshake::validate`）の失敗は 400/426。通過後、[`WebSocketConfig::with_handshake_check`] の
//!    受理判定フック（[`WsHandshakeCheck`]）があれば 101 の前に一度だけ評価し、拒否なら upgrade しない。
//!    通過後、[`WebSocketConfig::with_subprotocols`] の登録順で最初に一致したサブプロトコルを 101 に入れる
//! 3. 101 送出後に `on_open` を一度だけ呼び `session::run_session` へ委ねる。受信アイドルが `idle_timeout`
//!    （既定 60 秒）続くと正常な Close で切断し（DoS 対策）、`on_open` 済みなら `on_close` が必ず 1 回呼ばれる
//! 4. コアのキャンセル `Future`（`handle_upgrade_with_peer_addr` 第 5 引数）の発火も close code 1001 の正常な Close で切断する
//!
//! 依存は `fandhe-backend-http`・`tokio`（`io-util`/`time`/`sync`）・`tokio-tungstenite`（`handshake` feature のみ。TLS 系は無効）・
//! `futures-util` に限定する。コアは `websocket` feature 無効時にこのクレートを依存グラフから外す。
//! 依存方向は workspace 全体で server → routes → http::* であり、本クレートは http のみに依存してコア・routes へ逆依存しない。

mod config;
mod error;
pub mod handler;
mod handshake;
pub mod pattern;
mod session;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

pub use config::{
    MAX_OUTBOUND_CAPACITY, MAX_READ_BUFFER_SIZE, MAX_SUBPROTOCOL_BYTES, MAX_SUBPROTOCOLS,
    MIN_READ_BUFFER_SIZE, OutboundCapacityError, PingIntervalError, ReadBufferSizeError,
    SendTimeoutError, SubprotocolError, WebSocketConfig,
};
pub use error::WsError;
pub use handler::BoxFuture;
pub use handshake::{WsHandshakeCheck, WsHandshakeContext};

use fandhe_backend_http::request::RequestHead;

/// リクエストが `config` の指すアップグレード対象に該当するかを判定する。
///
/// コア側 `UpgradeHandler` アダプタから呼ばれる（`handshake` モジュール内の
/// 判定処理への薄いラッパー）。
#[must_use]
pub fn matches(head: &RequestHead, config: &WebSocketConfig) -> bool {
    handshake::matches(head, config)
}

/// アップグレード確定後の接続を引き受け、検証・101/400/426 応答送出・フレーミング・セッション終了までを行う。
///
/// - 前提: `leftover` は 101 送出前に先行到着した残余バイト列（パイプライン済みフレームを取りこぼさないよう
///   `WebSocketStream::from_partially_read` へ渡す）。`cancel` はコアの世代キャンセルシグナルで解決する
///   `Future` で、不要なら `std::future::pending::<()>()` を渡す。
/// - 接続元: `peer_addr` は検証せずに運び、[`handler::WsOpenContext::peer_addr`] などから観測できる。コアは accept した
///   ソケットの値を渡す。`tokio::io::duplex` 等の非ソケット経路や値を持たない呼び出し元は `None` を渡す
///   （フェイルクローズ契約、`docs/design/ws-connection-context-and-close.md` 15 節）。
/// - 戻り値: `Ok(())` は正常終了と、受理判定フック（[`WebSocketConfig::with_handshake_check`]）による拒否
///   （応答送出済み。`docs/design/ws-connection-context-and-close.md` 16 節）。ただし 200 未満か 999 超での拒否は
///   フックの誤りなので、空の 500 を送った後に [`WsError::NonFinalRejection`] を返す。送信の失敗・
///   キャンセルによる打ち切りが重なっても、こちらを優先する。
/// - エラー: 上のほか、`Err` はハンドシェイク検証違反（400/426 送出済み）かフレーミング中の I/O・プロトコルエラー。
///   ハンドシェイクの応答を 30 秒で書き終えられないときは [`WsError::Io`]（`TimedOut`）。
///   サイズ上限（`max_message_size` / `max_frame_size`）超過は close code 1009 を送出して `WsError::Protocol(Capacity)` を返す。呼び出し元は
///   panic に変換せず接続クローズとして扱う（`.claude/rules/coding-rust.md`）。
/// - キャンセル: 101 送出前に発火済みなら 101 を送らず `Ok(())` で終了し、応答の書き込み中も打ち切る。
///   確立後は close code 1001 の正常な Close を `close_grace` 上限で試み、ハンドラ実行中・送出中も
///   即座に打ち切る（`session` モジュール doc、ハンドラの中断安全性は [`handler::WsMessageHandler::on_message`]）。
/// - フック: [`handler::WsMessageHandler::on_open`] は 101 送出に成功した接続でだけ一度呼ぶ（検証失敗・101 前の
///   キャンセル・フック拒否では呼ばない。未確立のセッションへ [`handler::WsSender`] を渡さない）。呼ばれた接続には
///   終了経路を問わず [`handler::WsMessageHandler::on_close`] が [`handler::CloseReason`] 付きで 1 回呼ばれる。
///
/// # プロキシ配下の注意
///
/// リバースプロキシ・ロードバランサ配下では `peer_addr` はプロキシ自身のアドレスになる
/// （TLS 終端をプロキシに任せる v1 スコープ方針、`docs/design/v1-scope-tls-multipart.md`）。
/// `X-Forwarded-For` 等の申告値と違い偽装できない値だが、直接クライアントの IP を表さない点に注意する。
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr, matches};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
///     Upgrade: websocket\r\n\
///     Connection: Upgrade\r\n\
///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
///     Sec-WebSocket-Version: 13\r\n\
///     \r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// let config = WebSocketConfig::default();
/// assert!(matches(&head, &config));
///
/// // 実ソケットの代わりに duplex を使い、クライアント側が Close を即送信する
/// // ことでハンドシェイク成立後にセッションが正常終了する経路を確認する。
/// let (server_side, mut client_side) = tokio::io::duplex(4096);
/// use tokio::io::AsyncWriteExt;
/// tokio::spawn(async move {
///     // Close フレーム（マスク付き、payload なし）を送ってセッションを閉じる。
///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
/// });
///
/// // キャンセル不要なら `std::future::pending`、接続元アドレスがなければ `None` を渡す。
/// let result = handle_upgrade_with_peer_addr(
///     server_side,
///     &head,
///     Vec::new(),
///     &config,
///     std::future::pending::<()>(),
///     None,
/// )
/// .await;
/// assert!(result.is_ok());
/// # }
/// ```
///
/// 接続元アドレスを渡し、`on_open` から観測する例:
///
/// ```
/// use std::net::SocketAddr;
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_plugin_websocket::{BoxFuture, WebSocketConfig, handle_upgrade_with_peer_addr};
/// use fandhe_backend_plugin_websocket::handler::{
///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
/// };
/// use std::sync::{Arc, Mutex};
///
/// struct RecordPeerAddr(Arc<Mutex<Option<SocketAddr>>>);
///
/// impl WsMessageHandler for RecordPeerAddr {
///     fn name(&self) -> &'static str {
///         "record-peer-addr"
///     }
///
///     fn on_open(&self, ctx: WsOpenContext) {
///         *self.0.lock().unwrap() = ctx.peer_addr();
///     }
///
///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
///     Upgrade: websocket\r\n\
///     Connection: Upgrade\r\n\
///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
///     Sec-WebSocket-Version: 13\r\n\
///     \r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// let observed = Arc::new(Mutex::new(None));
/// let config = WebSocketConfig::default().with_handler(RecordPeerAddr(observed.clone()));
/// let peer_addr: SocketAddr = "127.0.0.1:54321".parse().unwrap();
///
/// let (server_side, mut client_side) = tokio::io::duplex(4096);
/// use tokio::io::AsyncWriteExt;
/// tokio::spawn(async move {
///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
/// });
///
/// let result = handle_upgrade_with_peer_addr(
///     server_side,
///     &head,
///     Vec::new(),
///     &config,
///     std::future::pending::<()>(),
///     Some(peer_addr),
/// )
/// .await;
/// assert!(result.is_ok());
/// assert_eq!(*observed.lock().unwrap(), Some(peer_addr));
/// # }
/// ```
pub async fn handle_upgrade_with_peer_addr<S, C>(
    mut stream: S,
    head: &RequestHead,
    leftover: Vec<u8>,
    config: &WebSocketConfig,
    cancel: C,
    peer_addr: Option<std::net::SocketAddr>,
) -> Result<(), WsError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    C: Future<Output = ()>,
{
    let mut cancel = std::pin::pin!(cancel);

    // ハンドシェイク開始前に一度だけ非ブロッキングでキャンセル済みかを
    // 確認する。`crates/core/src/plugin.rs` の中間実装（#491）が採用していた
    // 「キャンセルを最優先でポーリングする」順序を踏襲し、101 応答を送出した
    // 直後にハードクローズする TOCTOU を避ける（発火済みなら 101 を一切
    // 送出しない）。
    let already_cancelled =
        std::future::poll_fn(|cx| Poll::Ready(cancel.as_mut().poll(cx).is_ready())).await;
    if already_cancelled {
        return Ok(());
    }

    let validated = match handshake::validate(head) {
        Ok(validated) => validated,
        Err(WsError::UnsupportedVersion) => {
            write_racing_cancel(&mut stream, cancel.as_mut(), &handshake::serialize_426()).await?;
            return Err(WsError::UnsupportedVersion);
        }
        Err(err @ WsError::InvalidHandshake(_)) => {
            write_racing_cancel(&mut stream, cancel.as_mut(), &handshake::serialize_400()).await?;
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    // イシュー #716: `config.pattern` 由来のパスパラメータを 101 応答の前に
    // 一度だけ計算する（`WsHandshakeContext` へ借用のまま渡すため。
    // パターン未登録・不一致（後者は理論上到達しないはずの防御的
    // フォールバック）ではいずれも空 `PathParams` になる）。101 応答送出後の
    // `WsOpenContext` 用コピーは、下記でこの値を再利用する（二重計算しない）。
    let matched_params = handshake::match_config_path(head, config).unwrap_or_default();

    // イシュー #716: ハンドシェイクの受理判定フック。RFC 6455 検証
    // （上記 `handshake::validate`）を通過した要求のみを対象とし、101 応答の
    // 送出前に一度だけ同期で評価する。`RequestGate` はパスパラメータを
    // 持たないため、これを代替する `plugin-websocket` 内蔵の拒否経路として
    // 設計した（`docs/design/ws-connection-context-and-close.md` 16 節）。
    if let Some(check) = &config.handshake_check {
        let ctx = handshake::WsHandshakeContext::new(head, &matched_params, peer_addr);
        if let Err(rejection) = check.check(&ctx) {
            // 200 未満・999 超は 500、2xx は 400 へ正規化する（upgrade が成功したと
            // クライアントに誤認させる応答・「拒否」の意味に反する応答を
            // 送出しない、`handshake::normalize_rejection` の doc 参照）。
            // `keep_alive: false` 固定で `Connection: close` を必ず付け、
            // 拒否後の同一接続にバイトが紛れ込む余地をなくす
            // （`.claude/rules/security.md` インジェクション対策）。
            // 3xx/4xx/5xx のため `Date` を付ける（RFC 9110 6.6.1）。
            let mut bytes = Vec::new();
            let (response, replaced) = handshake::normalize_rejection(rejection);
            response.serialize_into_with_date(false, Some(&handshake::now_date()), &mut bytes);
            let written = write_racing_cancel(&mut stream, cancel.as_mut(), &bytes).await;
            // 送信の失敗より、フックの誤りの報告を優先する。
            if let Some(status) = replaced {
                return Err(WsError::NonFinalRejection(status));
            }
            written?;
            // `conn_id` の発行・`WsSender` の生成・`on_open`/`on_close` の
            // 呼び出しは行わない（フェイルクローズ: 確立していないセッション
            // へ渡さない。ハンドシェイク検証失敗・101 送出前キャンセルと
            // 同じ対称性、`handle_upgrade_with_peer_addr` の doc を参照）。
            return Ok(());
        }
    }

    // サブプロトコルは受理判定フック通過後に 1 回だけ選ぶ（RFC 6455 4.2.2、イシュー #1431）。
    let subprotocol: Option<Arc<str>> = config
        .subprotocols
        .as_deref()
        .and_then(|list| handshake::select_subprotocol(head, list))
        .cloned();

    // 101 応答の書き込み自体も cancel と race させる。停滞した slow client
    // （書き込みバッファが埋まり `write_all` が進まない）に対しても有界時間
    // で解放できるようにするため（上記関数 doc「キャンセル」項を参照）。
    let cancelled_before_101 = write_racing_cancel(
        &mut stream,
        cancel.as_mut(),
        &handshake::serialize_101(&validated.accept_key, subprotocol.as_deref()),
    )
    .await?;
    if cancelled_before_101 {
        return Ok(());
    }

    // イシュー #671: `WsSender` をハンドラへ渡す公開経路。101 応答送出が
    // 成功した（＝セッションが確立した）接続についてのみチャネルを作り
    // `on_open` を呼ぶ（ハンドシェイク失敗・101 送出前キャンセル・受理判定
    // フックによる拒否では呼ばれない。フェイルクローズ: 確立していない
    // セッションへ `WsSender` を渡さない）。
    //
    // イシュー #676: `config.pattern` 由来のパスパラメータを
    // `WsOpenContext` へ渡す。`matched_params`（`PathParams<'_>`）は
    // `head`（本関数のスタックフレーム内でのみ生存）への借用のため、
    // `on_open` へ渡す前に所有 `Vec<(String, String)>` へコピーする
    // （`handler::WsOpenContext` の doc 参照）。
    let params: Vec<(String, String)> = matched_params
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    // 送信キュー容量はイシュー #709 で利用者調整可能になった
    // （`WebSocketConfig::with_outbound_capacity`、既定は
    // `handler::DEFAULT_OUTBOUND_CAPACITY`）。`session::run_handler_with_outbound_drain`
    // の排出回数上限（`config.outbound_capacity`）もこの値と一致させる契約
    // （`crates/plugin-websocket/src/session.rs` の該当 doc を参照）。
    let (sender, outbound_rx) = handler::channel(config.outbound_capacity);

    // イシュー #704（親 #702）: この接続専用の一意 ID を 1 回だけ発行する。
    // ハンドシェイク失敗・101 送出前キャンセルではこの行に到達しないため
    // `conn_id` は発行されない（`on_open`/`on_close` のフェイルクローズ対称性、
    // `docs/design/ws-connection-context-and-close.md` 4 節を参照）。
    let conn_id = handler::WsConnId::next();
    // イシュー #717: 接続元アドレス・主要リクエストヘッダ（Host/Origin/
    // User-Agent）・query を許可リスト方式で 1 回だけ抽出し、`WsOpenContext`
    // と `WsConnContext` の双方へ同一の `Arc` として共有する（2 回コピー
    // しない契約、`handler::ConnRequestInfo` の型 doc 参照）。この行に
    // 到達するのは 101 応答送出が成功した接続のみ（ハンドシェイク失敗・
    // 101 送出前キャンセルでは構築されないフェイルクローズ契約は `on_open`
    // と対称）。
    let info = Arc::new(handler::ConnRequestInfo::from_head(
        head,
        peer_addr,
        subprotocol,
    ));
    // `on_message_with_ctx` へ渡す `WsConnContext` は `on_open` の呼び出し前に
    // 構築する（`WsSender` のクローンを保持するため、セッション終了まで
    // outbound チャネルの送信側が閉じなくなる副作用がある。設計 5 節を参照）。
    let conn_ctx =
        handler::WsConnContext::new(conn_id, sender.clone(), params.clone(), info.clone());
    config
        .handler
        .on_open(handler::WsOpenContext::new(conn_id, sender, params, info));
    session::run_session(
        stream,
        leftover,
        config,
        cancel,
        Some(outbound_rx),
        &conn_ctx,
    )
    .await
}

/// ハンドシェイクの応答 1 つを書き、flush し終えるまでの時間の上限。
/// コアの書き出しタイムアウトとは独立した値で、揃える必要はない。
const HANDSHAKE_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// `bytes` を `stream` へ書き込んで flush しつつ `cancel` と race する。キャンセルが
/// 先に発火した場合は書き込みを打ち切って `Ok(true)` を返し（呼び出し元は
/// 応答が完了しなかったものとして扱う）、書き込みが完了した場合は
/// `Ok(false)` を返す。書き込み自体の I/O エラーは [`WsError`] へ変換して
/// 伝播する（[`handle_upgrade_with_peer_addr`] のハンドシェイクの応答すべてで共有する）。
/// [`HANDSHAKE_WRITE_TIMEOUT`] に達したら `WsError::Io`（`TimedOut`）を返す。
async fn write_racing_cancel<S, C>(
    stream: &mut S,
    cancel: Pin<&mut C>,
    bytes: &[u8],
) -> Result<bool, WsError>
where
    S: AsyncWrite + Unpin,
    C: Future<Output = ()>,
{
    let write = tokio::time::timeout(HANDSHAKE_WRITE_TIMEOUT, async {
        stream.write_all(bytes).await?;
        stream.flush().await
    });
    match race_cancel(cancel, write).await {
        None => Ok(true),
        Some(Ok(Ok(()))) => Ok(false),
        Some(Ok(Err(err))) => Err(err.into()),
        Some(Err(_elapsed)) => Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into()),
    }
}

/// `cancel` と `fut` を race させる。`cancel` を最優先でポーリングし
/// （TOCTOU 回避、上記 doc を参照）、先に発火すれば `None` を返す。`fut` が
/// 先に完了すれば `Some(fut の出力)` を返す。`session` モジュールの受信
/// ループ・アイドルタイムアウト経路と本モジュールのハンドシェイク応答
/// 書き込みで共有する手動 race ヘルパー（`std::future::poll_fn` +
/// `std::pin::pin!` のみで構成、追加依存なし。`crates/core/src/plugin.rs`
/// の中間実装が使っていたパターンと同型）。
pub(crate) async fn race_cancel<C, F>(mut cancel: Pin<&mut C>, fut: F) -> Option<F::Output>
where
    C: Future<Output = ()>,
    F: Future,
{
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(|cx| {
        if cancel.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        if let Poll::Ready(output) = fut.as_mut().poll(cx) {
            return Poll::Ready(Some(output));
        }
        Poll::Pending
    })
    .await
}

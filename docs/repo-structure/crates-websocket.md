# Repository Structure: crates/ の plugin-websocket

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
│   ├── plugin-websocket                # WebSocket プラグイン（RFC 6455 ハンドシェイク検証・101 応答・
│   │                                    # tokio-tungstenite へのフレーミング委譲、TASK-4.1、#22。
│   │                                    # `crates/core` の `websocket` feature 経由で `UpgradeHandler`
│   │                                    # 拡張点配線、Upgrade 型プラグイン境界パターンの第 1 号。
│   │                                    # ユーザー定義メッセージハンドラ API（`WsMessageHandler`、
│   │                                    # `WebSocketConfig::with_handler`、既定は `EchoHandler` で
│   │                                    # 後方互換維持、Issue #179）を追加）。`handle_upgrade_with_peer_addr`
│   │                                    # がキャンセル `Future` 引数（第 5 引数、BREAKING
│   │                                    # CHANGE）を受け取り、コアの世代キャンセルシグナル
│   │                                    # （最終 graceful shutdown・rebind 世代 drain）発火時に
│   │                                    # 正常な Close ハンドシェイク（close code 1001 Going
│   │                                    # Away → 応答を最大 10 秒待つ有界ドレイン）で切断する
│   │                                    # （イシュー #492。`crates/core` 側の配線・設計は
│   │                                    # `docs/design/ws-cancellation-propagation.md` 参照）。
│   │                                    # イシュー #499 でキャンセルの適用範囲を受信待ちから
│   │                                    # ユーザーハンドラ実行中・`WsOutcome::Reply`/`Close`
│   │                                    # 送出中へ拡大し、`race_cancel` で当該 `Future` を
│   │                                    # 即座に打ち切って Close ハンドシェイクへ分岐する
│   │                                    # （シグネチャ変更なし。`on_message` が返す `Future`
│   │                                    # は任意の `await` 点で drop されうる契約へ変更、
│   │                                    # `docs/design/ws-cancellation-propagation.md` 10 節）。
│   │                                    # イシュー #670（親 #669「サーバー起点で任意タイミングに
│   │                                    # push できる WebSocket API」の第 1 段）で `run_session`
│   │                                    # の受信ループへサーバー起点メッセージ用の bounded mpsc を
│   │                                    # 合流させる内部配線を追加した。送信ハンドル `WsSender`
│   │                                    # （`handler` モジュール、clone 可能・`send` は満杯時に
│   │                                    # 待機するバックプレッシャ契約）を新設し、受信ループは
│   │                                    # cancel（最優先）→ (クライアント受信 or アイドル期限) →
│   │                                    # outbound（push）の優先順で 1 イベントずつ処理する
│   │                                    # （`race2` による手動 2-Future race、`tokio::select!` は
│   │                                    # 使わず `tokio` の `macros` feature を要求しない）。
│   │                                    # `idle_timeout` はクライアントから実際にフレームを受信
│   │                                    # した場合にのみ延長し、outbound push ではリセットしない
│   │                                    # （Issue #175 の DoS 対策を後退させない）。cancel 発火・
│   │                                    # アイドルタイムアウト発火時は Close ハンドシェイクへ
│   │                                    # 分岐する前に outbound の受信側を明示的に drop し、満杯
│   │                                    # チャネルでブロック中の `WsSender::send` を `close_grace`
│   │                                    # の満了を待たず即座に解放する。`tokio` feature に `sync`
│   │                                    # （bounded mpsc 用）を追加（`io-util`/`time`/`sync` の
│   │                                    # 3 つ、新規クレート増分なし）。イシュー #671（親 #669 の
│   │                                    # 第 2 段）で `WsMessageHandler::on_open`（既定 no-op）を
│   │                                    # 追加し、`handle_upgrade_with_peer_addr` が 101 応答送出成功後に
│   │                                    # `handler::channel` でチャネルを生成して `WsOpenContext`
│   │                                    # 経由で `WsSender` をハンドラへ渡す公開経路を確立した
│   │                                    # （ハンドシェイク失敗・101 送出前キャンセルでは呼ばれない
│   │                                    # フェイルクローズ契約。チャネル容量は既定
│   │                                    # `handler::DEFAULT_OUTBOUND_CAPACITY = 8`、
│   │                                    # 利用者調整 API はイシュー #709 で追加）。
│   │                                    # イシュー #675 で `WebSocketConfig::
│   │                                    # with_path_pattern` + `pattern::PathPattern` により
│   │                                    # `{name}` パスパラメータ付きパターン登録・マッチングに
│   │                                    # 対応し（CDP 互換サーバーの `/devtools/page/{id}` 等）、
│   │                                    # イシュー #676 で抽出したパラメータを `WsOpenContext::
│   │                                    # param` / `params`（非デコード契約、`Debug` 出力には
│   │                                    # 含めない）経由で `on_open` ハンドラへ渡す経路を確立した
│   │                                    # （`handshake::match_config_path` が完全一致/パターン照合
│   │                                    # と抽出結果を一箇所に集約し、`matches`（真偽値のみ返す
│   │                                    # 契約は不変）・`handle_upgrade_with_peer_addr` の双方から共有）。
│   │                                    # イシュー #703（親 #702）で、接続単位ハンドラ
│   │                                    # （`on_message_with_ctx`、既定実装は既存
│   │                                    # `on_message` へ委譲）・切断通知
│   │                                    # （`on_close(ctx, CloseReason)`、全終了経路を
│   │                                    # 網羅する対応表付き）・送信キュー消化中のデッドロック解消の API を
│   │                                    # 設計した（`docs/design/
│   │                                    # ws-connection-context-and-close.md`。設計のみで
│   │                                    # コード変更なし、実装は #704〜#707 が担う。バージョン
│   │                                    # 方針は非破壊追加のみのため 0.4.2）。イシュー #704 で
│   │                                    # `WsConnId` / `WsConnContext` と
│   │                                    # `on_message_with_ctx`（provided、非破壊）を追加し、
│   │                                    # `on_message` 処理中に接続 ID・`WsSender`・パス
│   │                                    # パラメータを参照可能にした。PR #725 レビュー
│   │                                    # 指摘対応として、#706（設計 6 節）が予定していた
│   │                                    # 送信キュー消化の内側ループ
│   │                                    # （`session::run_handler_with_outbound_drain`）も
│   │                                    # 前倒しで実装し、`on_message_with_ctx` 実行中の
│   │                                    # 自己送信（容量 8 超）がデッドロックしないように
│   │                                    # した。イシュー #726（親 #705、#703 の 3 分割の
│   │                                    # 1 つ）で終了理由型 `handler::CloseReason` /
│   │                                    # `FailureKind`（いずれも `#[non_exhaustive]`）を
│   │                                    # 追加し、`session::run_session` を内部実装
│   │                                    # `run_session_inner`（脱出点ごとに `CloseReason`
│   │                                    # を返す）と既存公開シグネチャを保つ薄いラッパーへ
│   │                                    # 分割した（`SessionFailure` が
│   │                                    # `tungstenite::Error` を受信/送信方向別に分類）。
│   │                                    # イシュー #729（#726 に依存）で切断通知フック
│   │                                    # `WsMessageHandler::on_close(&self, ctx:
│   │                                    # &WsConnContext, reason: CloseReason)`（既定
│   │                                    # no-op）を追加し、`session::run_session` ラッパーが
│   │                                    # `run_session_inner` の戻り値を分解して
│   │                                    # ちょうど 1 回呼ぶようにした。`on_open` が呼ばれた
│   │                                    # 接続についてのみ、全終了経路（クライアント Close・
│   │                                    # EOF・idle timeout・shutdown/rebind キャンセル・
│   │                                    # プロトコルエラー・ハンドラの Close/エラー・受信
│   │                                    # サイズ上限超過）を網羅して通知する（ハンドシェイク
│   │                                    # 検証失敗・101 送出前キャンセルでは `on_open` と
│   │                                    # 対称に呼ばれないフェイルクローズ契約。`crates/core`
│   │                                    # は無変更のまま実装、
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 9 節参照）。イシュー #710（親 #708）で
│   │                                    # `WsSender::close(code, reason)` を追加し、
│   │                                    # `on_open` から spawn したタスク等、
│   │                                    # `on_message` の外からも任意タイミングで
│   │                                    # サーバー起点の Close ハンドシェイクを開始できる
│   │                                    # ようにした。送信キューを流れる要素を内部表現
│   │                                    # `OutboundItem`（`Message`/`Close` の 2 variant）へ
│   │                                    # 統一し、`send`/`close` を単一の bounded mpsc へ
│   │                                    # reserve + 共有 `Mutex`（close 状態）経由で直列
│   │                                    # enqueue することで、「close 前にキュー済みの push は
│   │                                    # Close より前に送出される」という順序保証を
│   │                                    # 構造的に成立させた（TOCTOU なし。close の要求から
│   │                                    # `close_grace` 超過・世代キャンセル・idle timeout・
│   │                                    # 送出失敗で打ち切られた場合は残りと Close を送らない）。
│   │                                    # close code は RFC 6455 7.4 節・IANA 登録に基づく
│   │                                    # 自前の判定 `is_sendable_close_code`（`1014` を含む
│   │                                    # `1000..=1003`・`1007..=1009`・`1011..=1014`・
│   │                                    # `3000..=4999` のみ許可。`1010` はクライアント専用の
│   │                                    # ため拒否）で検証、reason は 123 バイト
│   │                                    # 上限で検証し、失敗時・2 回目以降の呼び出し・
│   │                                    # セッション終了後の呼び出しは `WsCloseError`
│   │                                    # （`#[non_exhaustive]`）を返す。終了理由に
│   │                                    # `CloseReason::SenderClose` を追加（非破壊）、
│   │                                    # `WsSender::is_closed()` は `close()` 確定時点も
│   │                                    # `true` を返す対象に拡張した。設計は
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 12 節参照）。イシュー #709（親 #708）で
│   │                                    # `WebSocketConfig::with_outbound_capacity`
│   │                                    # （0・上限 `MAX_OUTBOUND_CAPACITY` = 4096
│   │                                    # 超は `OutboundCapacityError` で構築時に
│   │                                    # 拒否、既定は変わらず 8）を追加し、
│   │                                    # `WsSender` の送信キュー容量を接続ごとに
│   │                                    # 指定可能にした。あわせて
│   │                                    # `WsSender::try_send` を追加し、`send`
│   │                                    # とは異なり待たずに「満杯
│   │                                    # （`WsTrySendError::Full`）」と「セッション
│   │                                    # 終了・close 確定済み
│   │                                    # （`WsTrySendError::Closed`）」を区別して
│   │                                    # 返すようにした（送れなかった `WsMessage`
│   │                                    # を保持し再試行・破棄を選べる。順序保証・
│   │                                    # push 消化契約は `send` と同一）。イシュー #713
│   │                                    # （親 #712）で `WebSocketConfig::with_ping_interval`
│   │                                    # を追加し、サーバー起点で `interval` ごとに Ping を
│   │                                    # 送出し `pong_timeout` 以内に Pong が届かない接続を
│   │                                    # `CloseReason::PongTimeout` で切断する死活監視を
│   │                                    # 追加した（既定は無効・後方互換。`idle_timeout` は
│   │                                    # サーバー起点の送出ではリセットしないため、
│   │                                    # push を受けているだけの受信専用クライアントの
│   │                                    # 死活監視には本設定が必要）。イシュー #728 で
│   │                                    # `handle_upgrade_with_peer_addr`（第 6 引数が
│   │                                    # `peer_addr: Option<SocketAddr>`）と
│   │                                    # `WsOpenContext::peer_addr()` を追加し、
│   │                                    # コアが accept したソケットの実 peer
│   │                                    # address（`GateContext::peer_addr` と同一由来、
│   │                                    # イシュー #486）を `on_open` から参照可能に
│   │                                    # した（`tokio::io::duplex` 等の非ソケット
│   │                                    # 経路では常に `None` のフェイル
│   │                                    # クローズ契約。接続元 IP は偽装できないが
│   │                                    # PII に近いため `WsOpenContext::Debug` には
│   │                                    # 含めない。`docs/design/
│   │                                    # ws-connection-context-and-close.md` 15 節参照）。
│   │                                    # イシュー #716 で `WebSocketConfig::
│   │                                    # with_handshake_check`（新規 trait
│   │                                    # `WsHandshakeCheck`・コンテキスト型
│   │                                    # `WsHandshakeContext`）を追加し、RFC 6455 検証
│   │                                    # （`handshake::validate`）を通過した upgrade 要求を
│   │                                    # `handle_upgrade_with_peer_addr` が 101 応答を
│   │                                    # 送出する直前に一度だけ同期で評価するハンドシェイクの
│   │                                    # 受理判定フックを追加した。フックからは `{name}` パス
│   │                                    # パラメータ（`with_path_pattern` 由来）・リクエスト
│   │                                    # ヘッダ・接続元アドレス（イシュー #728 の
│   │                                    # `handle_upgrade_with_peer_addr` 経由）を参照でき、
│   │                                    # 拒否時はフックが返す `Response` を送出して upgrade
│   │                                    # しない（`normalize_rejection` で 200〜999 以外は空の
│   │                                    # `500` へ、2xx・304・600〜999 は `400 Bad Request`
│   │                                    # へフェイルクローズに正規化、他の 3xx/4xx/5xx は
│   │                                    # そのまま送出）。`RequestGate`
│   │                                    # 拡張点はパスパラメータを持たないためそれを代替する
│   │                                    # `plugin-websocket` 内蔵の拒否経路として設計した
│   │                                    # （コア拡張点は増やさない）。未登録時（既定）は
│   │                                    # 挙動が変わらない後方互換追加。設計は
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 16 節参照。
│   │                                    # イシュー #717 で `WsOpenContext`/
│   │                                    # `WsConnContext` の双方へ `host()`/
│   │                                    # `origin()`/`user_agent()`/`query()`
│   │                                    # （`WsConnContext` は `peer_addr()` も）を
│   │                                    # 追加した。固定 5 項目のみを保持する許可
│   │                                    # リスト方式（任意ヘッダを取得する汎用
│   │                                    # アクセサは無い）で、ヘッダ値 1024 バイト・
│   │                                    # query 2048 バイトの上限超過は切り詰めず
│   │                                    # `None`（フェイルクローズ、部分一致
│   │                                    # バイパス防止）。両コンテキストは内部型
│   │                                    # `ConnRequestInfo` を `Arc` 共有し抽出は
│   │                                    # 1 接続 1 回のみ。新規値はいずれも
│   │                                    # `Debug` 出力に含めない（`docs/design/
│   │                                    # ws-connection-context-and-close.md` 17 節
│   │                                    # 参照）。
│   │                                    # イシュー #719 で、受信メッセージ/フレームが
│   │                                    # `max_message_size`/`max_frame_size` を超えた
│   │                                    # ときに Close フレームを送らず drop していた
│   │                                    # 不具合を修正した。close code 1009（Message Too
│   │                                    # Big）を送出後、生ストリームの半閉鎖 + 有界な
│   │                                    # 読み捨てを行い、frame 上限超過時に送信途中の
│   │                                    # 巨大 payload が残ったままの close で Close 1009
│   │                                    # が RST によって失われるのを防ぐ（`session::
│   │                                    # fail_connection`。戻り値は従来どおり
│   │                                    # `Err(WsError::Protocol(Capacity(_)))` のままの
│   │                                    # 非破壊修正、`docs/design/plugin-boundary.md`
│   │                                    # 5 節参照）。PR #744 の codex/review 指摘 2 件に
│   │                                    # 対応し、(1) 読み捨て全体の期限は
│   │                                    # `WsSender::close` の要求を既に観測済みなら
│   │                                    # その要求時点 + `close_grace`（[`CloseBound`]）を
│   │                                    # 引き継ぎ、検出時点から新たに `close_grace` を
│   │                                    # 与え直さないようにし、(2) 読み捨てループ自体は
│   │                                    # `LINGER_IDLE`（2 秒固定）単位の無通信タイムアウトで
│   │                                    # 打ち切るようにした（Apache httpd の lingering
│   │                                    # close と同型。Close 応答を返して TCP を
│   │                                    # 開けたままにする協調的なクライアントや、
│   │                                    # 応答しない相手が `close_grace` 一杯まで接続・
│   │                                    # タスク・メモリを占有できないようにする DoS 対策）。
│   │                                    # 極小フレームを送り続けて無通信を作らない相手
│   │                                    # （トリクラー）は `LINGER_IDLE` の無通信検知が
│   │                                    # 一度も働かないため、(2) だけでは `close_grace`
│   │                                    # （要求済みならその継承先の期限）一杯まで読み捨て
│   │                                    # ループが延長され続けうる。PR #744 の codex/review
│   │                                    # 再指摘に対応し、読み捨てループへ入る直前に
│   │                                    # `LINGER_TOTAL`（3 秒固定）を用いて
│   │                                    # `min(deadline, now + LINGER_TOTAL)` を 1 回だけ
│   │                                    # 計算した `linger_deadline` へ以後の全 read を
│   │                                    # 固定し、無通信タイムアウト（(2)）とは独立に
│   │                                    # トリクラーを含む全相手を総上限
│   │                                    # `min(close_grace 相当の残り期限, LINGER_TOTAL)`
│   │                                    # で終了させる契約へ更新した（`close_and_drain`
│   │                                    # の他の終了経路は本総上限の対象外で従来どおり）。
│   │                                    # イシュー #723 で
│   │                                    # `on_message` の戻り値型 `BoxFuture` を
│   │                                    # 独自の型エイリアスとして公開し
│   │                                    # （`futures_util::future::BoxFuture` と
│   │                                    # 同一の型、後方互換）、利用者が
│   │                                    # `futures-util` を直接依存に加えずに
│   │                                    # ハンドラを実装できるようにした
│   │                                    # （`docs/design/plugin-boundary.md`
│   │                                    # 5.5.1 節参照）。イシュー #934 で
│   │                                    # `WsOpenContext`/`WsConnContext` に `extensions()`
│   │                                    # （ゲートの検証結果の読み取り専用口）を追加（0.6.1 で公開済み）。実 TCP の
│   │                                    # 統合テストは `crates/core/tests/ws_gate_extensions.rs`
│   │                                    # （#935。plugin は core に依存しないため core 側に置く）、
│   │                                    # ガイドは `docs/guide/ws-gate-extensions.md`。
│   │                                    # 受信バッファの大きさは `WebSocketConfig::with_read_buffer_size`
│   │                                    # （1 KiB〜1 MiB、既定 128 KiB）で設定できる（#1381）。
│   │                                    # 継続中の送信の時間の上限は `WebSocketConfig::with_send_timeout`
│   │                                    # （既定 120 秒、`CloseReason::SendTimeout`。#1402、統合テストは
│   │                                    # `tests/send_timeout_e2e.rs`）。
│   │                                    # 相手の Close への応答と、エラー時の Close（1002・1007・1011）は
│   │                                    # #1403、統合テストは `tests/close_frames_e2e.rs`。
│   │                                    # サブプロトコルは `WebSocketConfig::with_subprotocols`（#1431、
│   │                                    # 統合テストは `tests/subprotocol_e2e.rs`）。
```

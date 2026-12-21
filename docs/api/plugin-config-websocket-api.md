# WebSocket プラグイン設定 API リファレンス

[プラグイン設定 API](./plugin-config-api.md)（索引）の分冊。節番号は索引と共通。
全プラグインの早見表・横断の契約・セキュリティ観点は索引にある。

## 2.1 plugin-websocket（`websocket`）

RFC 6455 ハンドシェイク検証・101 応答・tokio-tungstenite へのフレーミング委譲。

| 項目 | 内容 |
|------|------|
| Config 型 | `WebSocketConfig`（`Default` 実装あり） |
| builder メソッド | `with_path` / `with_path_pattern` / `with_max_message_size` / `with_max_frame_size` / `with_idle_timeout` / `without_idle_timeout` / `with_handler` / `with_close_grace` / `with_outbound_capacity` / `with_read_buffer_size` / `with_send_timeout` / `with_ping_interval` / `without_ping_interval` / `with_handshake_check` / `without_handshake_check` / `with_subprotocols` / `without_subprotocols` |
| 既定値 | `path = "/ws"`、`max_message_size = 1 MiB`、`max_frame_size = 256 KiB`、`idle_timeout = Some(60 秒)`、`close_grace = 10 秒`、`outbound_capacity = 8`、`read_buffer_size = 128 KiB`、`send_timeout = 120 秒`、`ping_interval = None`（Ping keepalive は無効） |
| パスパターン | `WebSocketConfig::with_path_pattern(pattern)`（0.4.1 以降）。`{name}` を含むパターンを構築時に検証して登録し、`Result<Self, PathPatternError>` を返す（panic しない）。`{` と `}` を含まない文字列は完全一致で、`with_path` と同じ動きになる。`with_path` と `with_path_pattern` は**最後に呼んだ方が有効**（`with_path` を呼ぶとパターンは捨てられる）。`{name}` の名前に使える文字は `[A-Za-z0-9_]`。次は構築時に `PathPatternError`（`MissingLeadingSlash` / `EmptyParamName` / `InvalidParamName` / `MixedSegment` / `DuplicateParamName` / `EmptySegment` / `TooManySegments` / `SegmentTooLong`）: 先頭が `/` でない、1 つのセグメントにリテラルと `{name}` が混在、名前の重複、空のセグメント、32 セグメント超、256 バイト超のセグメント。末尾のワイルドカード（`{*name}`）には対応しない。実際の要求で、値が空・`.`・`..`・`?` や `#` を含む・256 バイト超のセグメントは一致しない（404 側）。値はパーセントデコードしない。値は `WsHandshakeContext` / `WsOpenContext` / `WsConnContext` の `param(name)` / `params()` で読む。複数のパターンを使うには、設定ごとに `Server::websocket` を呼ぶ。**登録順に最初に一致した設定**が使われる |
| メッセージハンドラ | `with_handler(impl WsMessageHandler)` で差し替え。既定は `EchoHandler`（後方互換） |
| ハンドラの戻り値型 `BoxFuture` | `WsMessageHandler::on_message` / `on_message_with_ctx` の戻り値型 `BoxFuture<'a, T>`（実体は `Pin<Box<dyn Future<Output = T> + Send + 'a>>`）はクレートルートで再公開されており、`fandhe_backend_plugin_websocket::BoxFuture`（コア経由では `fandhe_backend_core::plugin_websocket::BoxFuture`）として参照できる。`futures_util::future::BoxFuture` と完全に同一の型（別の型ではない）なので、`futures-util` を直接の依存に加えなくてもハンドラを実装でき、既存の `futures_util::future::BoxFuture` で書いたハンドラも無変更で動作する（非破壊追加、v0.4.2） |
| 接続コンテキスト | `WsMessageHandler::on_message_with_ctx`（provided、既定は既存の `on_message` へ委譲）で `WsConnContext`（`conn_id()` / `sender()` / `param()` / `params()` / `peer_addr()` / `host()` / `origin()` / `user_agent()` / `query()` / `subprotocol()`）を参照可能。`WsOpenContext`（`on_open` 引数）にも同じ `peer_addr()`/`host()`/`origin()`/`user_agent()`/`query()`/`conn_id()`/`subprotocol()` があり、同一接続では常に同じ値になる（`docs/design/ws-connection-context-and-close.md` 参照） |
| 接続元アドレス | `WsOpenContext::peer_addr()` / `WsConnContext::peer_addr()`（両方に対応）で接続元の実 peer address（`Option<std::net::SocketAddr>`）を参照可能。コア経由（`Server::bind`/`BoundServer::run_until` 等の実ソケット経路）では `Some`、`tokio::io::duplex` 等の非ソケット経路など、`handle_upgrade_with_peer_addr` の第 6 引数に `None` を渡した呼び出しでは `None`（`GateContext::peer_addr` と同型のフェイルクローズ契約）。`Debug` 出力には含まれない（`docs/design/ws-connection-context-and-close.md` 参照） |
| 主要リクエストヘッダ・query | `WsOpenContext`/`WsConnContext` いずれも `host()` / `origin()` / `user_agent()` / `query()` で `Host`/`Origin`/`User-Agent` ヘッダ（大文字小文字無視・重複時は先頭値）と query 文字列（`RequestHead::query` と同一の非デコード契約）を参照可能。許可リスト方式で固定 5 項目（上記 `peer_addr` を含む）のみを保持し、任意ヘッダを取得する汎用アクセサは無い。ヘッダ値は 1024 バイト・query は 2048 バイトが上限で、**超過時は切り詰めず `None`**（フェイルクローズ、部分一致バイパス防止）。クライアントの申告値（`peer_addr` を除く）であり認可判定の唯一の根拠にしないこと。`Debug` 出力には含まれない（`docs/design/ws-connection-context-and-close.md` 参照） |
| 終了理由 | `handler::CloseReason` / `handler::FailureKind`（いずれも `#[non_exhaustive]`）でセッションの終了経路を種別化。`WsMessageHandler::on_close(&self, ctx: &WsConnContext, reason: CloseReason)`（既定 no-op）で `on_open` が呼ばれた接続についてのみ終了経路を問わずちょうど 1 回通知される（ハンドシェイク検証失敗・101 送出前キャンセルでは呼ばれない、`on_open` と対称のフェイルクローズ契約。`docs/design/ws-connection-context-and-close.md` 4 節参照）。`CloseReason::PongTimeout` は Ping keepalive の Pong 期限切れによる切断、`CloseReason::SendTimeout` は送信の時間の上限による切断を表す（下記参照） |
| 送信の時間の上限 | `WebSocketConfig::with_send_timeout(d)`（既定 120 秒、`send_timeout()` で参照）。返信の 1 件ごと・push・相手の Ping への Pong について、書き込みが最初に待ちに入ってから `d` 以内に 1 回の送信の全体が終わらなければ、Close フレームを送らずに接続を閉じ、`CloseReason::SendTimeout` で `on_close` を呼ぶ（戻り値は `Ok(())`）。少しずつ読む相手にも同じ上限がかかる。既定値の根拠は、1 MiB（既定の `max_message_size`）に送信バッファの空き待ちを加えた約 1.4 MB ÷ 128 kbit/s ≒ 87 秒に余裕を足した値。**1 MiB を超えるメッセージを遅い回線へ送るなら「最大のメッセージ ÷ 最も遅い回線の速度」を目安に延ばす。** `Duration::MAX` で事実上の無制限になる。`Duration::ZERO` は `SendTimeoutError` で構築時に拒否（`with_send_timeout` は `Result` を返す）。`with_ping_interval` を設定した接続では、代わりに `pong_timeout` が上限で、終了理由は `PongTimeout`。`WsSender::close` の前に積んだ push の送信は、この上限と、要求からの `close_grace` の早い方で打ち切る（この上限が先なら Close は送らず、終了理由は `SendTimeout`。`close_grace` が先なら `SenderClose`）。Close フレーム自体と、ハンドラが `WsOutcome::Close`・`Err` を返した後の排出の上限は `close_grace` だけ |
| サーバー起点 Ping keepalive | `WebSocketConfig::with_ping_interval(interval, pong_timeout)` で有効化（既定は無効、`interval`/`pong_timeout` に `Duration::ZERO` は `PingIntervalError` で構築時に拒否）。`interval` ごとにサーバーから `Message::Ping` を送出し、送出時点から `pong_timeout` 以内にクライアントの Pong が届かなければ `CloseReason::PongTimeout` で切断する（`idle_timeout` とは独立した死活監視で、サーバー起点 push を受けているだけの受信専用クライアントにも効く。Ping の送出自体は `idle_timeout` をリセットしない、Pong の受信は他の全フレーム種別と同じく `idle_timeout` もリセットする、既存挙動）。期限切れは受信待ちで読めるフレームがなくなった時点で判定し、それまでに届いているフレームは先に読んで処理する（Pong を返さない対向も、フレームが途切れず届いている間は切断しない）。1 回の送出（Ping・Pong・Reply・outbound push 等）が、書き込みが最初に待ちに入ってから `pong_timeout` の間に終わらない場合も同じ `PongTimeout` で終了する。`without_ping_interval()` で明示的に無効へ戻す |
| 送信ハンドル（切断待ち） | `WsSender::closed().await` で切断まで待つ（受信側 `Receiver` drop 時に完了。cancel-safe）、`WsSender::is_closed()` で同期判定（`send` の `Err` が正の判定基準、こちらは参考値）。`close()` 呼び出し後、または受信側 drop 後のいずれか早い方で `true` になる（clone 間で同じ時点を観測。`close()` 確定時点も対象） |
| サーバー起点の Close | `WsSender::close(code, reason)` で `on_message` の外（`on_open` 等から spawn したタスク）からも任意タイミングで Close ハンドシェイクを開始できる。呼び出し前に `send` が `Ok` を返した push は Close より前に送出される（順序保証）。`close()` を呼んだら、要求の観測から `close_grace` 以内に Close ハンドシェイクを終えるか接続を打ち切る（`close_grace` 超過・送信の時間の上限・世代キャンセル・idle timeout・送出失敗で打ち切られた場合は残りの push と Close を送らない）。`code` は RFC 6455 7.4 節・IANA 登録に基づき `1000..=1003`・`1007..=1009`・`1011..=1014`・`3000..=4999` のみ許可（`1010` はクライアント専用のため拒否）、`reason` は 123 バイト以内でなければ `WsCloseError`（`InvalidCode`/`ReasonTooLong`/`Closed`、`#[non_exhaustive]`）を返す。close 後の `send`/2 回目以降の `close` は `Err` になる。終了理由は `CloseReason::SenderClose`（`docs/design/ws-connection-context-and-close.md` 参照） |
| 送信キュー容量・非ブロッキング送信 | `WebSocketConfig::with_outbound_capacity(n)` で `WsSender` の送信キュー容量を指定（既定 8、上限 `MAX_OUTBOUND_CAPACITY` = 4096。0・上限超は `OutboundCapacityError`）。`WsSender::try_send(msg)` は `send` と異なり待たず、満杯（`WsTrySendError::Full(msg)`）とセッション終了・close 確定済み（`WsTrySendError::Closed(msg)`）を区別して即座に返す（送れなかった `WsMessage` を保持し再試行・破棄を選べる）。順序保証・push の消化契約は `send` と同一 |
| 受信バッファの大きさ | `WebSocketConfig::with_read_buffer_size(n)` で指定（バイト。既定 128 KiB、範囲は `MIN_READ_BUFFER_SIZE` = 1 KiB 〜 `MAX_READ_BUFFER_SIZE` = 1 MiB。範囲外は `ReadBufferSizeError`）。接続ごとに全量を確保するので、小さいメッセージが中心で接続数が多いなら 16 KiB にするとメモリが減る。大きいメッセージは遅くなる（[計測値](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/ws-read-buffer-size.md)）。受信できるメッセージの上限は変わらない |
| ハンドシェイクの受理判定フック | `WebSocketConfig::with_handshake_check(check)`（既定は無効・後方互換、`without_handshake_check()` で解除）。`check: WsHandshakeCheck`（`Fn(&WsHandshakeContext<'_>) -> Result<(), Response>` への blanket impl あり、クロージャ登録可）は RFC 6455 検証を通過した要求について 101 応答の送出前に一度だけ同期で評価される。`WsHandshakeContext` から `{name}` パスパラメータ（`param`/`params`）・リクエストヘッダ（`header`/`head`）・接続元アドレス（`peer_addr`）を参照できる。`Err(response)` を返すと（200 未満・999 超のステータスは空の `500` へ、2xx・304・`600`〜`999` は `400 Bad Request` へ正規化した上で）`response` を送出し upgrade しない（`conn_id`・`WsSender` の生成、`on_open`/`on_close` はいずれも呼ばれない）。`handle_upgrade_with_peer_addr` の戻り値は拒否時も `Ok(())`（200 未満・999 超での拒否だけはフックの誤りなので `Err(WsError::NonFinalRejection)` になり、コアが `Diagnostics` へ報告する、`docs/design/ws-connection-context-and-close.md` 16 節参照） |
| サブプロトコル | `WebSocketConfig::with_subprotocols(list)`（既定は未設定、`without_subprotocols()` で解除、`subprotocols()` で登録順を参照）。クライアントが `Sec-WebSocket-Protocol` で提示した値のうち、**登録順の先頭から見て最初に一致したもの 1 つ**を 101 応答に入れる（RFC 6455 4.2.2）。比較はバイト単位の完全一致（大小を区別）。ヘッダは複数行・カンマ区切りを走査し、要素の前後は SP と HTAB だけを除く。一致なし・提示なし・未設定ではヘッダを付けず、接続は確立する（`subprotocol()` は `None`。必須にするなら `on_open` で閉じる）。応答へ書くのは検証済みの設定側の値だけ。候補は RFC 9110 の token のみ・最大 `MAX_SUBPROTOCOLS`（32）件・1 要素 `MAX_SUBPROTOCOL_BYTES`（256）バイト・重複不可で、違反は `SubprotocolError`（`Empty`/`InvalidToken`/`TooLong`/`TooMany`/`Duplicate`）。クライアントが任意に提示できるため認可の根拠にしない |

- 型エイリアス: `fandhe_backend_plugin_websocket::BoxFuture<'a, T>` は `futures_util::future::BoxFuture` と同一の型。利用者は `futures-util` を直接依存に加えずに `on_message` 等の戻り値型を書ける
- 注意: 受信メッセージ/フレームが `max_message_size` / `max_frame_size` を超えた場合は、Close フレーム（close code 1009 Message Too Big）を送出してから閉じる。frame 上限超過では送信途中の巨大 payload により Close が RST で失われないよう、生ストリームの半閉鎖 + 有界な読み捨て（無通信 2 秒の打ち切りと、トリクラー対策の総上限 3 秒または `close_grace` 残り期限の短い方）を行う。戻り値は従来どおり `Err(WsError::Protocol(Capacity))`
- 注意: 相手の Close には、`close_grace` を上限に Close を返してから接続を閉じる（code は相手と同じ。送ってはならない code を受け取ったときは 1002）。エラーで終えるときも理由の分かる Close を送る: プロトコル違反は 1002 `protocol error`、不正な UTF-8 は 1007 `invalid utf-8`、ハンドラの `Err` は 1011 `internal error`。理由は固定の文字列で、エラーの内容は含めない。送った後は 1009 と同じ有界な読み捨てを行うため、相手が閉じなければ `on_close` は最大 3 秒ほど遅れる。相手が受信しない場合は Close の送信を待つため、`on_close` は `close_grace`（既定 10 秒）まで遅れる。I/O エラー・Close なしの切断・送信の失敗・送信の時間切れでは何も送らない。どの Close も、期限までに書き終わらなければ相手には届かない
- 注意: ハンドラが `WsOutcome::Close` を返すと送信キューを封鎖し、キュー済み push を Close より先に送出する（以後の `send` は `Err`。flush と Close は全体で `close_grace` が上限で、超過・世代キャンセル・送出失敗では残りと Close を送らない）。ハンドラが `Err` を返した場合も、封鎖してから排出し、Close（1011 Internal Error）を送って終了する。排出と Close は全体で `close_grace` が上限で、排出が期限までに終わらない・送信に失敗した場合は 1011 を送らない（`on_close` の理由は `Failed(Handler)` のまま）。世代キャンセルでは 1001 を送る。封鎖前に確定した `WsSender::close` があれば `on_close` の理由は `SenderClose` になる。`WsOutcome::Reply` 後の排出は容量回までに制限される
- 注意: ハンドシェイクの応答（101・400・426・受理判定フックによる拒否）の送信（flush を含む）は 30 秒（固定）が上限。達したら接続を閉じ、`Err(WsError::Io(_))`（`ErrorKind::TimedOut`）を返す
- 注意: サイズ上限はメモリ枯渇 DoS 対策。アイドルタイムアウトは既定で有効（fail-safe）であり、無効化は `without_idle_timeout` の明示操作でのみ可能
- 注意: `close_grace`（`with_close_grace`）はコアの世代キャンセル（最終 graceful
  shutdown・rebind 世代 drain）発火時の Close ハンドシェイク猶予。
  `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` の第 5 引数（キャンセル
  `Future`）が発火すると close code 1001 Going Away を送出し、`close_grace` を
  上限にクライアント応答を有界に待つ（v0.3.0 での BREAKING CHANGE）。接続元
  アドレスは第 6 引数 `peer_addr` に渡し、持たない呼び出し元は `None` を渡す。
  `WsMessageHandler::on_message` / `on_message_with_ctx` が返す `Future` は任意の
  `await` 点で drop されうる契約（
  [`docs/design/ws-cancellation-propagation.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/ws-cancellation-propagation.md)）
- 注意: `WsConnId` はサーバー側の単調カウンタ発行（`unsafe` 不使用・クライアント
  入力から独立）でプロセス内一意。値は推測可能なため認可トークン・セッション
  秘密として使ってはならない（識別子であって資格情報ではない）
- 注意: `on_message_with_ctx`（`on_message` にも適用）実行中も `WsSender::send`
  の送信キュー（設定された容量、既定 8）を cancel（最優先）→ (ハンドラ完了 | outbound
  到着) の順で消化するため、ハンドラ内（`ctx.sender()` 経由）から容量を
  超える回数 `send(...).await` してもデッドロックしない。排出ステップ開始
  時点で既に到着済みの push は、cancel・送出失敗・close 要求後の
  `close_grace` 超過で打ち切られない限り、そのハンドラが返す
  `WsOutcome::Reply`/`Close` より先に送出される（それ以外の push との相対
  順序は不定）。
  詳細契約は `crates/plugin-websocket/src/session.rs` モジュール doc
  「ハンドラ実行中の送信キュー消化」節・`docs/design/
  ws-connection-context-and-close.md` 6 節を参照
- 注意（デッドロック）: `WsSender::closed()` を `on_message` /
  `on_message_with_ctx` の実装内でインライン `await` してはならない。ハンドラ
  実行中はセッションループがクライアントの受信ストリームを読まないため、
  受信側 `Receiver` はハンドラが返るまで drop されず自己デッドロックになる
  （世代キャンセル発火時のみ解除される）。`on_open` 等から `tokio::spawn`
  した別タスクでのみ使うこと
- 注意（`idle_timeout` と Ping keepalive の併用。設計判断は
  `docs/design/ws-connection-context-and-close.md` 14 節参照）:
  `idle_timeout` はクライアントからのフレーム受信でのみリセットされ、
  `WsSender::send`/`try_send` による push・`with_ping_interval` によるサーバー
  起点 Ping 送出では延長されない。push だけを受けている受信専用クライアント
  も死活監視したい場合は `with_ping_interval` を併用し、**`interval +
  pong_timeout` を `idle_timeout` より小さく**設定することを推奨する（例:
  既定 60 秒に対し `with_ping_interval(30s, 10s)`）。Pong の受信は他の全
  フレーム種別と同じく `idle_timeout` もリセットするため、生存クライアント
  は Ping への Pong で切断されず、Pong を返さない対向は `idle_timeout` より
  先に `CloseReason::PongTimeout` で切断される（早い方のタイマーが勝つ契約）。
  逆に `interval` を `idle_timeout` 以上にすると、最初の Ping が送られる前に
  `idle_timeout` が発火してしまう誤設定になるため避ける。検証は
  `crates/plugin-websocket/tests/idle_keepalive_e2e.rs`

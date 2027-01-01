# fandhe-backend-core サーバ API リファレンス

## 1. 目的と位置づけ

本書は `fandhe-backend-core` クレートが公開するサーバ構築 API（`Server` ビルダー・
`BoundServer`・`Handler` trait・`streaming` モジュール）の全体像・契約・feature 前提を
俯瞰する読み物である。個々のシグネチャ・doc test を含む一次情報源は rustdoc
（`crates/core/src/server.rs`・`crates/core/src/streaming.rs` の doc comment）であり、
本書と記述が食い違う場合は rustdoc を正とする。

- 対象クレート: `crates/core`（crate 名 `fandhe-backend-core`）
- 主要型はクレート直下に re-export されている（`fandhe_backend_core::Server` /
  `BoundServer` / `Handler` / `StreamingResponse` / `BodyWriter` / `StreamClosed`）
- 3 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）の契約は
  [extension-api.md](./extension-api.md) を参照
- 導入手順は [../guide/getting-started.md](../guide/getting-started.md)、feature 構成別の
  組み合わせ例は [../guide/feature-samples.md](../guide/feature-samples.md) を参照

## 2. 公開 API 一覧

### 2.1 `Server` ビルダー（無条件公開）

各メソッドは `self` を消費して返すメソッドチェーン形式。`bind()` 以降は
`Arc<Server>` として不変共有される。

| メソッド | シグネチャ概略 | 説明 |
|---------|---------------|------|
| `Server::new` | `fn new() -> Server` | 拡張点・ハンドラを持たない空のサーバを作る |
| `max_connections` | `fn (usize) -> Server` | 同時接続数上限（既定 10,000）。`0` は `bind` 側で `1` に切り上げ |
| `listen_backlog` | `fn (u32) -> Server` | listen backlog（既定 1024、`net.core.somaxconn` で頭打ち）。接続を毎回張り直す負荷で同時接続数が超えると SYN が捨てられ、尾部遅延が約 1 秒になる。`bind`・`RebindHandle::rebind`・`PerCoreRebindHandle::rebind` のすべてに効く（イシュー #1260・#1277） |
| `max_connection_lifetime` | `fn (Duration) -> Server` | 1 接続の総生存期間上限（既定 300 秒）。応答の送信中に達した場合も閉じる（送信の猶予は 4 節） |
| `max_requests_per_connection` | `fn (usize) -> Server` | keep-alive 接続 1 本あたりのリクエスト数上限（既定 1,000）。`0` でも最低 1 件は処理 |
| `max_body_bytes` | `fn (usize) -> Server` | body 許容最大バイト数（既定 1 MiB）。超過は 413 |
| `max_chunk_count` | `fn (usize) -> Server` | chunked の本文のチャンク数の上限（既定 16,384、終端のチャンクは数えない）。`max_body_bytes` では変わらない。超過は 400 |
| `read_timeout` | `fn (Duration) -> Server` | 待機とヘッドの読み取りの期限（既定 30 秒）。`body_read_timeout` を設定しない間は本文を含む 1 要求の期限。本文の無進捗（1 バイトも届かない時間）の上限にもなる |
| `body_read_timeout` | `fn (Duration) -> Server` | 本文の読み取り期限（既定は未設定で、ヘッドと本文を通した `read_timeout` のまま）。設定すると、ヘッドを読み終えた時点から数え、バイトが届いても延びない。期限切れは 408 と `Connection: close` を返して閉じる（既定は枠を延ばさないため待たずに 1 回書き、読み捨てない。設定時は 408 の書き込みを固定 2 秒まで、読み捨てを `min(linger_timeout, read_timeout, 残り生存期間)` まで待つ）。`ZERO` は未着の本文を即座に打ち切る。詳細: `docs/design/body-read-timeout.md` |
| `read_timeout_resets_at_first_byte` | `fn (bool) -> Server` | 使い回しの接続で、次の要求の最初のバイトが届いた時点で読み取り期限を 1 回取り直すか（既定 `false`）。`true` では待機とヘッドの占有が最大で約 2 × `read_timeout`（本文は `body_read_timeout` を設定したときだけ別） |
| `linger_timeout` | `fn (Duration) -> Server` | 読み取りの誤り（400・408・413・431・501・505）に応答した後と、正常応答で閉じるときに未読の入力が残っている場合に、残りの入力を読み捨てる時間の上限（既定 2 秒）。`read_timeout` と残り生存期間を超えない。`ZERO` なら応答の直後に閉じる（0.7.1 以降） |
| `linger_max_bytes` | `fn (usize) -> Server` | 同じく読み捨てる最大バイト数（既定 16 MiB）。`0` なら応答の直後に閉じる（0.7.1 以降） |
| `streaming_write_resets_on_progress` | `fn (bool) -> Server` | ストリーミング応答の書き込みを、進む限り続けるか（既定 `false`）。`false` は書き込み 1 回と flush を開始から 30 秒で打ち切る。`true` は 30 秒の間に 1 バイトも書けないときと応答全体の期限で打ち切る（下の 4 節） |
| `keep_alive` | `fn (bool) -> Server` | keep-alive の有効/無効（既定有効）。無効時は常に `Connection: close` |
| `shutdown_grace_period` | `fn (Duration) -> Server` | graceful shutdown の in-flight 完了待ち上限（既定 30 秒） |
| `middleware` | `fn (impl Middleware + 'static) -> Server` | 観測専用フックを登録（登録順に呼び出し） |
| `gate` | `fn (impl RequestGate + 'static) -> Server` | 早期拒否ゲートを登録（登録順評価・最初の Reject 優先） |
| `async_check` | `fn (impl AsyncRequestCheck + 'static) -> Server` | I/O を `await` して要求を通すか決める検査を登録（複数登録可。全ゲートの許可後・Upgrade 判定の前に登録順で走り、最初の Reject で止まる。詳細は [extension-api.md](./extension-api.md) 3.1 節） |
| `upgrade_handler` | `fn (impl UpgradeHandler + 'static) -> Server` | Upgrade 委譲判定を登録（登録順に `matches` 評価） |
| `interceptor` | `fn (impl Interceptor + 'static) -> Server` | インターセプト・レスポンス改変拡張点を登録（複数登録可・登録順評価、詳細は [interceptor-api.md](./interceptor-api.md) 参照） |
| `diagnostics` | `fn (impl Diagnostics) -> Server` | ライブラリ内部の診断イベント（accept 失敗・grace 超過の強制クローズ・200〜999 以外の最終応答を 500 に変えたこと・`AsyncRequestCheck` の時間切れと panic 等）の出力先を差し替える（未登録時は stderr へ 1 行出力する `StderrDiagnostics`。`Fn(&DiagnosticEvent)` のクロージャも登録可。シンクはブロッキング I/O を行わない契約。最終 graceful shutdown・rebind 旧世代 drain の grace 超過強制クローズ 2 箇所では、強制クローズの完了後に通知する。クロージャ登録時は引数の型注釈が必須で、`\|_event: &DiagnosticEvent<'_>\| {}` と書く（`\|_\| {}` は型推論に失敗する）。出力を抑止したい場合は空クロージャ、`tracing::warn!` 等へ転送したい場合はクロージャ内で呼ぶ） |
| `handler` | `fn (impl Handler + 'static) -> Server` | 既定ハンドラを登録。未登録時は 404 |
| `bind` | `async fn (impl ToSocketAddrs) -> io::Result<BoundServer>` | TCP リスナーをバインドし `BoundServer` を返す |

### 2.2 feature ゲート付きプラグイン登録メソッド

すべて対象 feature 有効時のみ存在する（無効時はメソッド・依存・コードとも消える。
pay-for-what-you-use）。いずれも「設定登録型」であり、**feature を有効にしただけでは
動作せず、メソッドで明示登録した場合のみ有効化される**（fail-closed）。

| メソッド | feature | シグネチャ概略 | 説明 |
|---------|---------|---------------|------|
| `webrtc_proxy` | `webrtc-proxy` | `fn (ProxyConfig) -> Server` | `POST /rtc/offer` を上流 WebRTC サービスへ中継（別プロセス切り出し型） |
| `webrtc` | `webrtc` | `fn (WebRtcConfig) -> Server` | `POST /rtc/offer` を in-process の `PeerConnection` で処理。`webrtc-proxy` と同時登録時は `webrtc-proxy` 優先 |
| `websocket` | `websocket` | `fn (WebSocketConfig) -> Server` | 指定パス（既定 `/ws`）への WebSocket アップグレードを受理。複数回呼び出しで複数パス登録可 |
| `graphql` | `graphql` | `fn (GraphQlConfig) -> Server` | `POST /graphql` を登録スキーマで実行 |
| `openapi` | `openapi` | `fn () -> Server` | フレームワーク固定スキーマで `GET` / `HEAD` の `/openapi.json` / `/openapi.yaml` を配信（`HEAD` は本文なし） |
| `openapi_with` | `openapi` | `fn (OpenApiDoc) -> Server` | 利用者アプリ独自スキーマを配信。`openapi()` とは後勝ち |
| `cors` | `cors` | `fn (CorsConfig) -> Server` | 実リクエスト応答へ CORS ヘッダを付与（プリフライトは `Router::options_fallback` へ別途配線） |
| `compression` | `compression` | `fn (CompressionConfig) -> Server` | 条件充足レスポンスを gzip 圧縮（CORS 付与の後に適用） |
| `static_files` | `static` | `fn (StaticFilesConfig) -> Server` | マウントプレフィックス配下の `GET`・`HEAD` に静的ファイルを配信 |
| `tracing` | `tracing` | `fn (TracingConfig) -> Server` | サンプリング付きトレーシング Middleware を内部登録（記録先初期化は `init_tracing` が別途担う） |

各設定型（`CorsConfig` 等）の詳細は [plugin-config-api.md](./plugin-config-api.md) を参照。

### 2.3 `BoundServer`

| メソッド | シグネチャ概略 | 説明 |
|---------|---------------|------|
| `local_addr` | `fn (&self) -> io::Result<SocketAddr>` | バインド済みローカルアドレス。`0` ポート指定時の実ポート確認に使う |
| `run` | `async fn (self) -> io::Result<()>` | accept ループを回す。シャットダウン手段を持たない `run_until` への薄い委譲 |
| `run_until` | `async fn <F: Future<Output = ()>>(self, shutdown: F) -> io::Result<()>` | `shutdown` 完了まで accept し、その後 graceful shutdown シーケンスを実行 |

graceful shutdown の詳細な挙動・利用パターンは
[../guide/graceful-shutdown.md](../guide/graceful-shutdown.md) を参照。

`run` / `run_until` が返す Future を呼び出し側で外からキャンセル（drop）すると、切れるのは
WebSocket のセッション（1001 Going Away、`close_grace` が上限）だけで、HTTP の接続と
WebRTC のピアは残る（grace 上限による強制クローズも働かない）。確実に止めるときは
キャンセルではなく `run_until` の `shutdown` Future を完了させる
（[詳細](../guide/graceful-shutdown.md#run-との使い分けと後方互換)）。

### 2.4 `Handler` trait

コアが公開する既定ハンドラ拡張点。同期 3 拡張点（`extension` モジュール、
「拡張点は 4 種に集約」のうち `Interceptor` を除く 3 種）とは別枠の、ルーティング
結果を最終応答へ変換する差し込み口である。

| メソッド | シグネチャ概略 | 必須/opt-in | 説明 |
|---------|---------------|------------|------|
| `handle` | `fn (&self, &RequestHead, &[u8]) -> HandlerFuture` | 必須 | リクエストから応答を組み立てる future を返す。`HandlerFuture` は `Pin<Box<dyn Future<Output = Response> + Send>>`（`fandhe-backend-routes` 定義） |
| `handle_streaming` | `fn (&self, &RequestHead, &[u8]) -> Option<StreamingResponse>` | opt-in（既定実装は `None`） | `Some` を返すと chunked ストリーミング送信経路に切り替わる。既存実装は無変更で後方互換 |
| `respond` | `fn (&self, &RequestHead, &[u8], &dyn Diagnostics) -> HandlerResponse` | opt-in（既定実装は `handle_streaming` → `handle`） | コアが応答を作るときに呼ぶ唯一の入口。`HandlerResponse::Streaming` か `Buffered` を返す。`Router` はルートを 1 回だけ解決し、登録の誤り（`StreamingResponse` 以外の型）を `DiagnosticEvent::StreamingPayloadMismatch` で報告する |

`fandhe_backend_routes::Router` は `impl Handler for Router` により
そのまま `Server::handler` へ登録できる（`Router::dispatch` への薄いアダプタ。
ルーティング意味論は `crates/routes` 側の責務のまま）。`Router` 自体の API は
[router-api.md](./router-api.md) を参照。

`Router` の `handle_streaming` は、拡張 trait `RouterStreamingExt`（sealed）の
`route_streaming` / `route_param_streaming` で登録したストリーミングルートに一致した要求だけ
`Some(StreamingResponse)` を返す。それ以外は `None` で通常の `handle` に進む。
`Router` を包む独自の `Handler` は `handle_streaming` も内側へ委譲すること。登録の誤りを診断で
受け取るには `respond` も委譲する（委譲すると解決も 1 回になる。[ストリーミングガイド](../guide/streaming.md)）。

### 2.5 `streaming` モジュール

レスポンス側 chunked ストリーミング送信の opt-in API。使い方の詳細は
[../guide/streaming.md](../guide/streaming.md) を参照。

| 型・メソッド | シグネチャ概略 | 説明 |
|-------------|---------------|------|
| `StreamingResponse::new` | `fn (u16) -> (StreamingResponse, BodyWriter)` | 既定チャネル容量（8）でストリーミング応答を組み立てる |
| `StreamingResponse::channel` | `fn (u16, Option<&'static str>, usize) -> (StreamingResponse, BodyWriter)` | status / Content-Type / bounded mpsc 容量を明示指定。容量 `0` は `1` に切り上げ |
| `StreamingResponse::with_header` | `fn (self, impl Into<String>, impl Into<String>) -> Result<Self, HeaderError>` | 任意ヘッダを chunked ヘッドへ追加。検査と `HeaderError` は `Response::with_header` と同じ。`Transfer-Encoding` / `Content-Length` / `Connection` は `ReservedName`。同名は追記。`channel` の Content-Type が優先。`map_response` の前に適用 |
| `StreamingResponse::status` | 公開フィールド `pub status: u16` | 応答ステータスコード |
| `BodyWriter::send` | `async fn (&self, Vec<u8>) -> Result<(), StreamClosed>` | 1 チャンク送出。チャネル満杯時はバックプレッシャで待機。空データはワイヤ無出力 |
| `BodyWriter::finish` | `async fn (self) -> Result<(), StreamClosed>` | 正常終端。`self` 消費で「finish 後の send」を型で防ぐ |
| `StreamClosed` | `struct`（`Error` 実装） | 受信側（コアの書き出しループ）終了後の送信を示すエラー。待つ間の相手の切断でも閉じる（次の送信で届く） |

## 3. 契約・不変条件

1. **ビルダーは bind 後不変**: `Server::bind` 以降は `Arc<Server>` として複数
   コネクションタスクから共有参照される。拡張点実装に `Send + Sync` が要求される
   のはこのため。
2. **プラグインは明示登録が必須（fail-closed）**: feature 有効かつ未登録の場合、
   パスインターセプト型は要求に応えず次の処理（最後は `Handler`、未登録なら 404）へ進み、
   レスポンス後処理型は応答を変えない。
3. **リクエスト処理順序**: `Middleware::on_request` → `RequestGate::check` →
   `AsyncRequestCheck::check`（登録があるときだけ）→ `UpgradeHandler::matches` → `Interceptor::intercept` → パスインターセプト型プラグイン →
   `Handler::handle` → `Interceptor::map_response` → レスポンス後処理型プラグイン →
   書き込み → `Middleware::on_response`。
   詳細は [extension-api.md](./extension-api.md) を参照。
4. **`Handler::handle` は async・`handle_streaming` は同期という非対称設計**:
   `handle` はハンドラ本体で非同期 I/O（`sqlx` 等）を直接 `.await` できる。
   `handle_streaming` はチャンネルを組み立てて即座に返すだけでよいため同期のまま。
   ハンドラ内 panic は接続単位の spawn タスクに閉じ込められ、他接続へ波及しない。
5. **ストリーミングの応答完全性**: `BodyWriter::finish` を呼ばずに drop した場合、
   コアは終端チャンクを送出せず接続をクローズする。打ち切られた応答を完全な応答と
   してクライアント・キャッシュに誤認させない（RFC 9112 の length 整合性）。
6. **`run()` の後方互換**: `run()` は `run_until(std::future::pending())` への薄い
   委譲であり、挙動・シグネチャとも従来のまま。
7. **graceful shutdown は有界時間で必ず戻る**: `run_until` は shutdown 後、
   accept 停止 → in-flight 完了待ち（`shutdown_grace_period` 上限）→ 超過分の
   強制クローズの順で処理し、grace + ε 以内に必ず `Ok(())` で戻る。
   `run_until` 自体が外部キャンセル（`tokio::select!` 等）された場合、in-flight
   接続は abort されず独立タスクとして完走する。
8. **`openapi()` / `openapi_with()` は後勝ち**: 排他ではなく、最後に呼んだ方の
   登録が残る（ビルダーの直感に一致）。
9. **`Expect: 100-continue`**: 本文が未着で本文の長さの検査を通る HTTP/1.1 の要求にだけ、
   本文を読む前に `100 Continue` を 1 回返す（RFC 9110 10.1.1）。上限超過・フレーミング誤りの
   要求と HTTP/1.0 には返さない。100 の送信も本文の期限内で、gate は本文を読んだ後に評価する。

## 4. セキュリティ観点

- **`StreamingResponse::with_header` の値は呼び出し元が制限する**: ヘッダ数・値長に上限は無い。外部入力由来の値はサイズを制限し、`Set-Cookie` には `Cache-Control: no-store` を併用する。
- **リソース枯渇（DoS）対策は多層**: 同時接続数（semaphore 強制、超過分は listen
  backlog → OS 拒否）・接続生存期間・接続あたりリクエスト数・body サイズ・
  読み取りタイムアウト（待機・ヘッドの `read_timeout` と本文の `body_read_timeout`）の
  6 上限がすべて既定で有効。実効の期限は常に残り生存期間との短い方へ丸められ、
  大値設定でも読み取り待ちが `max_connection_lifetime` を超えて続くことはない。
  本文の期限切れは 408 を返し、待機・ヘッドの期限切れは無応答で閉じる。
- **応答の送信にも時間の上限がある**: 応答（ストリーミングを含む）は、接続の残り生存期間の中で送り終えなければ、
  追加の応答を送らずに接続を閉じる（`on_response` は呼ばない）。
  - まとめて送る応答は、処理が長引いて残りが少ないときも、送信の開始から `min(30 秒, max_connection_lifetime)` は残す。接続が
    `max_connection_lifetime` を超えるのは、この猶予・ハンドラの処理時間（上限なし）・`AsyncRequestCheck` の待ち
    （送信と同じ式の上限つき）の分だけで、超えた後に
    次の要求は処理しない。
  - 期限は応答ごとではなく、接続の開始から数える（既定 300 秒）。keep-alive で使い回した接続の終わり近くに始まった
    応答は、30 秒を超えると途中で切れうる。大きな応答を遅い回線へ返すなら、値を伸ばす。
- **閉じる前の読み捨てにも上限がある**（エラー応答の後と、`Connection: close`・`max_requests_per_connection`・shutdown などで閉じる正常応答のうち未読の入力が残る場合）: 未読の本文を残して閉じると TCP が RST を送り、
  前段の中継が 413 の代わりに 502・503 を返しうる。そのため応答の後に書き込み側だけを閉じ、
  `linger_timeout`（送り続けられても延びない）と `linger_max_bytes` のどちらかに達するまで
  固定長のバッファ（接続ごとに最大 16 KiB）へ読み捨てる。この間も `max_connections` の枠を 1 つ使うため、`linger_timeout` を
  長くするほど枠を占有されやすい。正常応答の後にも読み捨てる理由と既定値の根拠: `docs/design/graceful-shutdown.md` の 7.3 節。
- **`max_body_bytes` の増加はトレードオフ**: 最悪ケースのバッファリングメモリは
  `max_body_bytes × max_connections` に比例する。大値設定は DoS 耐性の後退に
  なりうることを踏まえて判断する。413 応答に内部の上限値は含めない。
- **ストリーミング応答の期限も 1 つ**: 応答の開始時に接続の残り生存期間そのもの（上の猶予は付けない）で決め、
  次チャンクの待ちと全ての書き込みで共有する。期限は書き込みのたびに書き始める前に確かめ、過ぎていれば書かずに閉じる（生存期間を過ぎてから始まった応答はヘッドも送らない）。チャンクを送っても延びない。加えて 1 回の待ちには「30 秒（固定）と期限までの残りの短い方」の上限があり、
  書き込み 1 回と flush は開始から 30 秒、次チャンクの待ちは 30 秒で接続を閉じる。イベントがまばらな producer は、
  30 秒未満の間隔で実データ（SSE はコメント行 `: ping\n\n`）を送る。空のチャンクはワイヤへ何も出さず、接続の維持にも切断の検知にも使えない（`docs/guide/streaming.md`）。
  - `streaming_write_resets_on_progress(true)` のときは、書き込み 1 回の 30 秒を外し、30 秒 1 バイトも書けないときと期限で
    閉じる。少しずつ受け取り続ける接続は期限まで `max_connections` の枠を使うため、`max_connection_lifetime` を伸ばすときは
    長く続く応答の数と枠の数を合わせて決める。
    有効にしてよい条件は [`docs/design/streaming-write-limits.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/streaming-write-limits.md) を参照。
- **OpenAPI 配信は既定非公開**: API 構造の開示となるため、`Server::openapi()` の
  明示登録を必須とする（fail-closed）。
- **shutdown 後の Upgrade は 503 拒否**: shutdown フラグ受信後に到着した
  Upgrade リクエストはプラグインへ委譲せず拒否する。
- **accept エラーで停止しない（可用性）**: 一過性 accept エラー（`ECONNABORTED`・
  fd 枯渇等）はログの上バックオフ付きで再試行し、リスナー全体を停止させない。
- **圧縮の情報漏洩リスク**: `compression` 登録時は BREACH 類似の攻撃を考慮する
  （`crates/plugin-compression` の rustdoc に明記）。

## 5. スコープ外・関連ドキュメント

- 3 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）の契約:
  [extension-api.md](./extension-api.md)
- `Interceptor`（4 種目の拡張点、インターセプト・レスポンス改変）の契約:
  [interceptor-api.md](./interceptor-api.md)
- HTTP プリミティブ（`RequestHead` / `Response` / パーサ群）: [http-api.md](./http-api.md)
- ルーティング（`Router`）: [router-api.md](./router-api.md)
- プラグイン設定型: [plugin-config-api.md](./plugin-config-api.md)
- 導入・チュートリアル: [../guide/getting-started.md](../guide/getting-started.md) /
  [../guide/tutorial.md](../guide/tutorial.md)
- ストリーミング送信の利用ガイド: [../guide/streaming.md](../guide/streaming.md)
- graceful shutdown の利用ガイド: [../guide/graceful-shutdown.md](../guide/graceful-shutdown.md)
- TLS 終端・multipart/form-data はフレームワーク本体のスコープ外
  （TLS はリバースプロキシ前提。方針は `docs/design/v1-scope-tls-multipart.md` を参照）
- 設計判断の記録（graceful shutdown・async ハンドラ・プラグイン境界）は
  `docs/design/graceful-shutdown.md`・`docs/design/async-handler.md`・
  `docs/design/plugin-boundary.md` を参照

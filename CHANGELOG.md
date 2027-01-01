# Changelog

公開対象 15 クレート（`fandhe-backend-http` / `fandhe-backend-routes` / `fandhe-backend-core` /
`fandhe-backend-plugin-*` 12 種。0.5.0 で `fandhe-backend-plugin-jwt` と `fandhe-backend-plugin-csrf` が加わり、0.4.2 以前は 13 クレート）は lockstep（同一バージョン一斉更新）で運用する
（詳細は [`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7 節）。
恒久非公開クレート（`axum-ref` / `ws-load-client` / `docs-site`）はこの一覧に含めない。

## [Unreleased]

次の版に入る変更をここに書く。

## [0.8.2] - 2027-01-01

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.16 節）。
crates.io にはまだ公開していません（同 7.16 節・8 節のチェックリスト参照）。
`fandhe-backend-core` に、`await` して要求を通すかを決める検査点を足しました。新設クレートと BREAKING CHANGE はなく、
0.8.1 から上げるときに直すところはありません。

### Added

- `fandhe-backend-core`: 要求を通すかを、DB などへの問い合わせを `await` してから決められる検査点 `AsyncRequestCheck` を
  足しました（#1544）。`Server::async_check` で登録します。全ての `RequestGate` が許可した後、WebSocket のアップグレードの
  判定より前に走るため、HTTP とアップグレードの両方に同じ検査が掛かります。ゲートが入れた値を読め、ハンドラへ渡す値を
  足せます。時間切れ・切断・graceful shutdown・プリフライト・panic の扱いは `docs/guide/extension-points.md` にあります。
  既存の拡張点の API と動作は変わりません。登録しなければ、要求ごとのメモリの確保も増えません。
- `fandhe-backend-core`: `AsyncRequestCheck` の検査がコアの上限までに終わらなかったことと、panic したことを、
  `Server::diagnostics` のシンクへ報告するようにしました（#1564）。`DiagnosticEvent::RequestCheckTimedOut` と
  `RequestCheckPanicked` が 1 回につき 1 件届き、どの検査で起きたかを `name` で読めます。要求の内容と panic のメッセージは
  含みません。時間切れの 503 と、panic のときに応答なしで接続を閉じる動作は変わりません。シンクを登録していなければ
  stderr に 1 行出ます。`panic = "abort"` のビルドでは、panic は報告されません。
- `fandhe-backend-http`: `location::SameOriginLocation` に `FromStr` を実装しました。`str::parse` で作れます。
  検証は `SameOriginLocation::new` と同じで、`TryFrom<&str>` もそのまま使えます（Rust 1.101 の clippy への対応）。

### Internal

- `fandhe-backend-plugin-jwt`: 鍵の定期更新の future を、ヒープではなくスタックに固定するようにしました
  （Rust 1.101 の clippy への対応、#1548）。動作は変わりません。

## [0.8.1] - 2026-12-22

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.15 節）。
`fandhe-backend-http` / `-routes` / `-core` のコードの整理が中心です。新設クレートと BREAKING CHANGE はなく、
0.8.0 から上げるときに直すところはありません（実験 feature `unstable-per-core` の型の差は下の Changed にあります）。

### Changed

- `fandhe-backend-core`: 接続ごとのタスクが使うメモリを減らしました（#1510・#1515）。接続を処理する future は、既定の feature で
  2,256 バイトから 1,696 バイトに、`websocket` を有効にすると 2,288 バイトから 1,728 バイトになります（release ビルド。x86_64 の Linux と Apple Silicon の macOS で同じ値）。
- `fandhe-backend-core`: HTTP/1.1 のストリーミング応答で、チャンクを組み立てるバッファを 1 つの応答の間使い回すようにしました（#1515）。
  チャンクごとの確保が減ります。代わりに、次のチャンクを待つ間も、その応答で送った最大のチャンクと同じくらいの大きさのバッファを
  持ち続けます。64 KiB を超えたバッファは、送り終えるたびに手放します。送る内容は変わりません。
- `fandhe-backend-core`: 実験 feature `unstable-per-core` の実装を、Linux 以外でもコンパイルするようにしました（#1514）。
  動くのは Linux だけで、Linux 以外の `Server::bind_per_core` は今までと同じ `Unsupported` のエラーを返します。
  この feature を有効にした Linux 以外の環境では、`PerCoreServer` が `UnwindSafe` / `RefUnwindSafe` を実装しなくなりました。
  Linux では 0.8.0 でも実装していません。この feature の API は semver の対象外です。

### Fixed

- `fandhe-backend-core`: 実験 feature `unstable-per-core` でワーカが 2 本以上のとき、準備の完了を報告する前のワーカが panic すると、
  `PerCoreServer::run` / `run_until` が戻らなくなることがありました。`Err` を返すようにしました（#1511）。

### Internal

- `fandhe-backend-http`: chunked の本文の残り容量を、0 で止まる引き算で求めるようにしました（#1508）。
  本文の上限の判定結果は変わりません。
- `fandhe-backend-http` / `-routes` / `-core`: 重複した処理をまとめ、長い関数を分けました
  （#1507・#1508・#1509・#1510・#1511・#1512・#1513・#1515・#1533）。公開 API と HTTP の応答は変わりません。

## [0.8.0] - 2026-12-22

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.14 節）。
破壊的変更を含むため、0.x 系の規則に従い minor を上げます。新設クレートはありません。

**0.7.3 から上げるときに直すところ**（詳しい手順は下の各項目にあります）

| 対象 | 直すこと |
|---|---|
| 生のソケットや試験の補助関数で送る HTTP/1.1 の要求 | **`Host` を付ける。ないと 400 になります。コンパイルは通ります**（#1413） |
| `POST /graphql` を呼ぶクライアント | `Content-Type: application/json` を付け、`variables` はオブジェクトで送る。ほかは 415・400 になります（#1430） |
| `WebSocketConfig::with_send_timeout` の呼び出し | 戻り値の `Result` を `?` や `.expect()` で受ける。0 は拒否されるので、短い正の値にする（#1454） |
| `ConsentError` / `OutboxError` を `match` するコード | `_ =>` の腕を足し、`Err` を同意なし・拒否として扱う（#1435） |
| ストリーミングルートを登録した `Router` を包む自作の `Handler` | `handle_streaming` も内側へ委譲する（`respond` も委譲すると解決が 1 回になります）。`dispatch` はストリーミングルートに 500 を返します（#1427） |
| `tokio::spawn(async move { bound.run().await })` の直後に `rebind` するコード | `tokio::spawn(bound.run())` に書き換える。開始前の `rebind` は `Err` になります（#1419） |
| `Server::openapi()` と併せて自作した `HEAD /openapi.json`・`/openapi.yaml` の処理 | フレームワークが先に応答するので、自作の処理には届きません（#1418） |
| 本文の期限切れを無応答の切断として扱う試験 | 408 と `Connection: close` を受け取る形にする（#1416） |
| `plugin-tracing` のログの `path` を照合する処理 | `\` を含む path の出力が `\u{5c}` に変わるので、期待値を合わせる（#1451） |
| `plugin-webrtc` のエコーでテキストを送り、バイナリで受け取る前提のクライアント | 文字列で返るので、受け取り方を合わせる（#1434） |

### Added

- `fandhe-backend-core`: `Router` にストリーミング応答のルートを登録する拡張 trait `RouterStreamingExt`（`route_streaming` / `try_route_streaming` / `route_param_streaming`）を追加しました（#1427）。
  `try_route_streaming` は `try_route` と同じ path の検査を行い、誤りを `RoutePathError` で返します。
  自作の `Handler` で `Router` を包まずに、静的パスと `{name}`・末尾 `{*name}` のパスへ登録できます。優先順位・405 の `Allow`・`HEAD` の `GET` への委譲・`merge` の重複検出は通常のルートと同じです。
- `fandhe-backend-routes`: ストリーミングルートの低水準 API `Router::route_streaming_erased` / `try_route_streaming_erased` / `route_param_streaming_erased` / `dispatch_streaming` / `dispatch_with_streaming` と、型 `StreamingPayload` / `StreamingRouteHandler` / `RouteDispatch`（`#[non_exhaustive]`）を追加しました（#1427）。
  `dispatch_with_streaming` はルートを 1 回だけ解決し、ストリーミングか通常の応答かを `RouteDispatch` で返します。
  routes は tokio に依存できないため戻り値を型消去しています。通常は core の `RouterStreamingExt` を使ってください。
- `fandhe-backend-core`: 診断イベント `DiagnosticEvent::StreamingPayloadMismatch` と、ストリーミングか通常の応答かを 1 回で決める `Handler::respond`・その結果の型 `HandlerResponse`（`#[non_exhaustive]`）を追加しました（#1427）。
  `respond` の既定は `handle_streaming` と `handle` を順に呼びます。コアは応答を作るときに `respond` だけを呼び、`Router` はルートを 1 回だけ解決します。
  低水準 API に `StreamingResponse` 以外を返すハンドラを登録した `Router` は、その要求ごとに空の 500 を返し、このイベントを 1 件報告します。`Router` を包む独自の `Handler` は、解決を 1 回にして報告を受け取るなら `respond` も内側へ委譲してください。
- `fandhe-backend-routes`: 静的ルートの登録で path の誤りを `Result` で受け取る `Router::try_route` / `try_route_async` と、そのエラー型 `RoutePathError` を追加しました（#1428）。
  先頭が `/` でない（asterisk-form の `*` を除く）・`{` `}` を含む（`route_param` を使うべきもの）・`?` `#` を含む（到達できない）path を拒否します。
- `fandhe-backend-http`: `Expect: 100-continue` を判定する `connection::expects_continue` と、中間応答の固定バイト列 `connection::CONTINUE_RESPONSE` を追加しました（#1417）。
- `fandhe-backend-core`: ストリーミング応答に任意のヘッダを付ける `StreamingResponse::with_header` を追加しました（#1426）。
  名前と値は `Response::with_header` と同じ規則で検査し、`HeaderError` で拒否します。
  `Transfer-Encoding`・`Content-Length`・`Connection` はフレームワークが決めるため付けられません。
- `fandhe-backend-plugin-jwt`: 検証キャッシュの容量を設定する `JwtAuthenticatorBuilder::cache_capacity`・
  `JwtAuthenticator::cache_capacity`・`MAX_CACHE_CAPACITY`・`CacheCapacityError` を追加しました（#1432）。
  既定は従来どおり 1,024 件で、指定できるのは 1 件以上 65,536 件以下です。
- `fandhe-backend-http`: ヘッドと本文を別々に読む `connection::read_request_head` / `read_request_body` を追加しました（#1416）。
- `fandhe-backend-core`: 本文の読み取り期限 `Server::body_read_timeout` と `ServerLimits::body_read_timeout` を追加しました（既定は未設定で、従来どおり `read_timeout` が本文を含む 1 要求の期限、#1416）。
- `fandhe-backend-http`: 次の要求の最初のバイトが届くまで待つ `connection::wait_for_request_start` を追加しました（#1415）。
- `fandhe-backend-plugin-websocket`: クライアントが `Sec-WebSocket-Protocol` で提示した値のうち、`WebSocketConfig::with_subprotocols` で登録した最初のもの（登録順）を 101 応答で返すようになりました（#1431）。
  選んだ値は `WsConnContext::subprotocol()` / `WsOpenContext::subprotocol()` で読めます。不正な値は `SubprotocolError` で拒否します（上限 `MAX_SUBPROTOCOLS` / `MAX_SUBPROTOCOL_BYTES`）。
  未設定のとき（既定）と一致しないときはヘッダを付けず、従来と同じ応答です。

### Changed

- `fandhe-backend-core`: `Router` を `Server::handler` へ直接登録したとき、`Handler::handle_streaming` が働くようになりました（#1427）。
  `RouterStreamingExt` で登録したストリーミングルートに一致する要求だけ `Some` を返し、他は `handle` に進みます。ストリーミングルートが無い `Router` の動作と性能は変わりません。
- `fandhe-backend-routes`: `Router::dispatch` がストリーミングルートに当たると 500 を返します（#1427）。
  `Router` を包む独自の `Handler` は `handle_streaming` も内側へ委譲してください（`respond` も委譲すると解決が 1 回になります）。
- `fandhe-backend-routes`: `Router::route` / `route_async` が、上記の誤った path を debug ビルドのみ標準エラー出力へ警告するようになりました（panic しません。登録は行います、#1428）。
  対応: path を直す、または `try_route` / `try_route_async` で `Result` を受け取ってください。リテラルの波括弧が必要なら `%7B` / `%7D` で登録できますが、`dispatch` は % デコードをしないため、% エンコードした要求にだけ一致し、生の `{` `}` を送るクライアントには一致しません。
  release ビルドは検査も警告もしません。
- `fandhe-backend-routes`: 一致しないパラメータ付きルートを照合しても、メモリを確保しなくなりました（#1428）。
  `{name}` の値の束縛は、ルートに一致すると決まってから行います。パラメータ名の `String` の複製もなくなりました（`PathParams` の公開 API は変わりません）。
  照合の意味（`.` `..` `?` `#` の拒否・% デコードなし）は変わりません。
- `fandhe-backend-core`: `Expect: 100-continue` を持つ HTTP/1.1 の要求に `HTTP/1.1 100 Continue` を返すようになりました（#1417）。
  本文が未着で、本文の長さの検査（`max_body_bytes` を含む）を通る要求にだけ、本文を読む前に 1 回返します。上限超過・フレーミング誤りの要求には 100 を返さず最終応答（413・400 等）を返します。HTTP/1.0 と本文が既に届いている要求には返しません。100 の送信も本文の期限に含まれ、枠の占有の最悪値は変わりません。
- `fandhe-backend-core`: ストリーミング応答で次のチャンクを待つ間も、相手の切断を見るようになりました（#1424）。
  読み取りエラーはすぐ、EOF はチャンクが 1 秒（`PEER_CLOSED_GRACE`）来なければ応答を打ち切ります（終端チャンクは送らず `on_response` も呼びません）。
  producer の次の `send` / `finish` が `StreamClosed` になり、`max_connections` の枠も早く空きます。
  影響: 送信側だけを閉じるクライアントで、producer が 1 秒以上止まる応答は打ち切られます。
  パイプライン化された次の要求が届いた後は、その応答の間は切断を見ません（理由は `docs/design/streaming-peer-close.md`）。
- `fandhe-backend-core`: 本文の期限切れで、無応答の切断ではなく 408 と `Connection: close` を返すようになりました（#1416）。
  既定では枠の占有を従来の約 30 秒から延ばさないため、408 は待たずに 1 回書き、読み捨てません。
  `Server::body_read_timeout` を設定したときだけ、408 の書き込み（固定 2 秒まで）と読み捨て（`linger_timeout` まで）を待ちます。
  待機・ヘッドの期限切れは従来どおり無応答です。`Server::body_read_timeout` を設定すると、本文だけヘッドと別の期限にできます。
- `fandhe-backend-core`: `ServerLimits::body_read_timeout` は `Option<Duration>`（既定 `None`）です（#1416）。
- **破壊的変更（BREAKING）** `fandhe-backend-plugin-graphql`: `POST /graphql` は `Content-Type` が
  `application/json`（`; charset=...` 等のパラメータ可・大文字小文字不問）のちょうど 1 件でない要求を
  415 で拒否するようになりました（欠落・重複を含む）。あわせて `variables` が配列・文字列・数値・真偽値の
  要求は 400 になります（オブジェクト・`null`・省略は従来どおり）。移行: クライアントに
  `Content-Type: application/json` を付け（curl は `-H 'Content-Type: application/json'`）、
  `variables` はオブジェクトで送ってください。別オリジンのブラウザから呼ぶ場合は CORS のプリフライトの配線が要ります（#1430）。
- **破壊的変更（BREAKING）** `fandhe-backend-plugin-websocket`: `WebSocketConfig::with_send_timeout` は `Result<Self, SendTimeoutError>` を返し、
  `Duration::ZERO` を `SendTimeoutError::Zero` で構築時に拒否するようになりました（#1454）。`with_ping_interval` の 0 の拒否と方針をそろえ、
  書き込みが待ちに入った瞬間に全接続が切れる誤設定を防ぎます。`SendTimeoutError`（`#[non_exhaustive]`）を追加しました。
  - 移行方法: 呼び出しに `?` または `.unwrap()` / `.expect()` を足してください。設定値が定数なら `.expect()` で足ります。
  - 移行方法: これまで 0 を渡していた箇所（すぐに書き終わらない送信を待たずに閉じる使い方）は、短い正の値（例: 1 ミリ秒）にしてください。
- `fandhe-backend-plugin-webrtc`: データチャネルのエコーが、受け取った種類のまま返すようになりました（#1434）。
  テキストで送るとテキストで返ります（`is_string` が `true`、ブラウザでは `event.data` が文字列）。これまではバイナリ（ブラウザでは `ArrayBuffer` / `Blob`）で返っていました。
  バイナリは従来どおりバイナリで返ります。テキストを名乗っても UTF-8 として不正なデータはバイナリで返ります。
- **破壊的変更（BREAKING）** `fandhe-backend-plugin-hub-wiring`: `ConsentError` / `OutboxError` を `#[non_exhaustive]` にし、
  保存先の操作の失敗を表す `Storage` を追加しました（#1435）。両型に `Display` と `std::error::Error` も実装しました。
  表示は固定文言で、接続情報などは含みません。インメモリ実装の動作と、判定できないときに共有しない規則は変わりません。
  - 移行: 両型を網羅的に `match` している箇所は `_ =>` の腕を足してください。
  - 移行: `ConsentError` に対する `match e {}` や、`Err` を省いた `let Ok(x) = store.is_granted(..);` は、`Err(_)` を同意なしとして扱う形に直してください。
    `.unwrap()` / `.expect()` は、実装によっては panic しうるため `Err` を拒否として扱ってください。
  - 移行: 保存先の失敗を独自のエラー型で扱っていた実装は、原因を機密を除いてログに記録してから `Err(ConsentError::Storage)` / `Err(OutboxError::Storage)` を返してください。
    `is_granted` は `Ok(true)` を返さず、`list_for_org(None)` は今までどおり `Ok(vec![])` を返します。
- **破壊的変更（BREAKING）**: `fandhe-backend-http`（`fandhe-backend-core` 経由の接続も同様）は、HTTP/1.1 で `Host` がない要求を
  400 で拒否するようになりました（#1413、RFC 9112 3.2）。エラーの型は `ParseError::InvalidHeader` のままで、新しい variant はありません。
  HTTP/1.0 は従来どおり `Host` がなくても受け付け、空の値の `Host:` も受け付けます。
  - 移行方法: 生のソケットで要求を送るクライアント・ヘルスチェック・試験の補助関数は、HTTP/1.1 の要求に `Host` を付けてください。
    `parse_request_head` を直接呼ぶ試験の入力も同じです。curl・ブラウザ・hyper・reqwest・wrk・oha などの一般的なクライアントは自動で付けるため、変更は要りません。
- `fandhe-backend-plugin-jwt`: 検証キャッシュが満杯のときの追い出しを全件の走査から索引による処理に変え、
  容量を超えるトークンが流れてもミスごとの負荷が増えないようにしました（#1432）。
  追い出しの順（期限切れを先に、次に挿入順）と、期限切れ・鍵集合の差し替えの判定は変わりません。
- `fandhe-backend-core`: `run` / `run_until`（`BoundServer`）を呼ぶ前の `RebindHandle::rebind` と
  `PerCoreRebindHandle::rebind` は、待ち続けずに bind もせず `Err` を返すようになりました（#1419）。
  開始は `run` / `run_until` を呼んだ時点（await 前）とみなします。
  `BoundServer::run` / `run_until` は `async fn` から `impl Future` を返す fn に変わりました（`.await` する呼び出し側は変更不要）。
  `tokio::spawn(async move { bound.run().await })` の直後に `rebind` する形は `Err` になりうるため、`tokio::spawn(bound.run())` に書き換えてください。
- `fandhe-backend-core`: `Server::openapi()` / `openapi_with` で登録したとき、`HEAD /openapi.json` と `HEAD /openapi.yaml` に
  `GET` と同じ status とヘッダ（`Content-Type`・`Content-Length` を含む）を本文なしで返すようになりました（#1418）。
  これまで `HEAD` は利用者の `Handler`・`Router` へ流れていました。今後は自作の `HEAD` ルートや GET ルートへの委譲より先に応答します。
  未登録時と、`openapi_with` で YAML 未登録のときの `/openapi.yaml` は従来どおりフォールスルーします。
- `fandhe-backend-core`: `Server::read_timeout_resets_at_first_byte` を追加しました（#1415、既定 `false`）。
  `true` にすると、使い回しの接続で次の要求の最初のバイトが届いた時点で読み取りの期限を 1 回取り直し、
  待機（keep-alive のアイドル）に使った時間がヘッドを読む時間を削らなくなります。取り直しは要求ごとに 1 回で、
  読み取り中にバイトが届いても期限は延びず、`max_connection_lifetime` の残りで丸めます。
  既定は従来どおり通算 1 つの期限です。`true` では、何も進めないクライアントが permit を握れる時間が最大で約 2 × `read_timeout` になります。

### Fixed

- `fandhe-backend-core`: Upgrade 要求に 503（shutdown の後）・501（委譲先が無い）を返して閉じるときも、未読の入力が残っていれば、ほかの閉じる応答と同じ上限で読み捨ててから閉じるようになりました（#1497）。`linger_timeout(Duration::ZERO)` で止められ、書き終えなかった応答の後は読み捨てません。読み捨ての間（最大 `linger_timeout`・`linger_max_bytes` まで）、その接続は `max_connections` の枠を 1 つ使います。
- `fandhe-backend-core`: 正常応答で接続を閉じるとき（`Connection: close`・HTTP/1.0・`keep_alive(false)`・`max_requests_per_connection`・shutdown）、未読の入力が残っていれば書き込み側を閉じ、`linger_timeout`・`linger_max_bytes` の上限まで読み捨ててから閉じるようになりました（#1421）。
  未読のまま閉じると RST で、大きな応答の末尾が相手に届かないことがあったためです。未読の入力がない接続は、待たずにすぐ閉じます。未読の有無は待たない探り読み（1 接続あたり最大 2 回）で調べるため、探り読みの後に届いた入力は拾えず、そのときは応答の末尾が届かないことがあります。探り読みが短命接続（`Connection: close`・HTTP/1.0）の性能に与える影響を手元のループバックで測ったところ、読み捨てを無効にした場合との req/s・p99 の差は、A/A のばらつきの範囲内でした（#1495、`benches/reports/issue1495-linger-probe-short-lived.md`）。ただし測定のばらつきが大きく、数 % の差までは分かっていません。接続の生存期間（`max_connection_lifetime`）を過ぎて閉じる接続は、残りが 0 のため読み捨てません。
  該当する接続は最大 `linger_timeout`（既定 2 秒）だけ `max_connections` の枠を使います。読み捨てを無効にするには `Server::linger_timeout(Duration::ZERO)` を指定します（エラー応答の後の読み捨ても行わなくなります）。
- `fandhe-backend-core`: 終了時（shutdown）に accept キューで待っていた接続を、応答なしの切断（RST）にせず、受け付けて応答（`Connection: close`）してから閉じるようになりました（#1420）。
  回収は最大 1,024 件で、`max_connections` の範囲内です。待ち時間の上限（`shutdown_grace_period`）は変わりません。
  要求を送らない接続が回収されると、shutdown はその接続が閉じるまで（最大 grace）待つことがあります。
  per-core のワーカ停止による fail-fast では回収しません。
- `fandhe-backend-core`: ストリーミングの無通信対策の案内を直しました（#1423）。空のチャンク（`BodyWriter::send(Vec::new())`）は
  ワイヤへ何も送らないため、接続の維持にも相手の切断の検知にも使えません。イベントがまばらな producer は、30 秒未満の間隔で
  実データを送ってください（SSE ではコメント行 `: ping\n\n`）。0.7.3 の変更履歴の案内はこれで置き換えます。動作は変わりません。
- `fandhe-backend-plugin-tracing`: ログに出す `path` の双方向の書式文字（U+202A〜U+202E・U+2066〜U+2069）と `\` も、
  `\u{202a}`・`\u{5c}` の形にエスケープするようにしました（#1451）。`\` を含む path はログの出力が変わるので、
  ログを照合している場合は確かめてください。日本語などの文字・`%` 表記の出力と `exclude_paths` の照合は変わりません。
- `fandhe-backend-core`: `max_connections` に `usize::MAX` など `Semaphore` の上限を超える値を渡すと `Server::bind` が panic していたのを直しました（#1419）。
  上限は `bind` で `u32::MAX`（32-bit では `Semaphore::MAX_PERMITS`）に切り詰めます。
- `fandhe-backend-core`: `max_connections` が `u32::MAX` を超えると graceful shutdown の grace が効かず戻らないことがあったのを直しました（#1419）。
- `fandhe-backend-plugin-openapi`: `embed.rs` の doc にあった `serde_json` 依存の説明を実際（通常依存）に合わせました。doc だけで動作の変化はありません（#1418）。
- `fandhe-backend-plugin-compression`・`fandhe-backend-plugin-websocket`・`fandhe-backend-plugin-webrtc-proxy`: `Accept-Encoding`（と圧縮対象の `Content-Type` の判定）・`Connection` のトークン・上流応答のヘッダ名と `Content-Length` の値の前後から取り除くのを、空白とタブだけにしました（#1452、RFC 9110 5.6.3）。webrtc-proxy は上流応答に token でないヘッダ名があると無視せず拒否します。
  U+00A0 などで囲んだ値は別の値として扱います。上流応答の `Content-Length` の値の前後に空白とタブ以外の文字（FF・単独の CR など）があると `ProxyError::UpstreamProtocol` になります。
  `Accept-Encoding: gzip;<U+00A0>q=0` のようにパラメータに SP/HTAB 以外の非 ASCII・制御文字があるトークンは解釈不能として無視し、`*` へのフォールバックも止めます（拒否を受理へ反転させません）。

## [0.7.3] - 2026-12-21

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.13 節）。
新設クレートはありません。変更があるのは `fandhe-backend-http`・`fandhe-backend-core`・`fandhe-backend-plugin-websocket`・
`fandhe-backend-plugin-compression`・`fandhe-backend-plugin-cors`・`fandhe-backend-plugin-static`・`fandhe-backend-plugin-tracing` です。
`cargo semver-checks`（0.7.2 と比較、patch）で公開 API の破壊的変更は検出されていません。動作の変化は下の Changed・Fixed を確かめてください。

### Added

- `fandhe-backend-http`: 要求の版に合わせて `Connection` を決める `Response::serialize_into_for_version` を追加しました（#1408）。
- `fandhe-backend-http`: 本文を送らない応答（1xx・204・205・304）を判定する `Response::omits_content` を追加しました（#1408）。
- `fandhe-backend-http`・`fandhe-backend-core`: chunked の本文のチャンク数の上限を設定する `Server::max_chunk_count`・
  `ChunkedDecoder::max_chunk_count`・`connection::read_request_with_limits` と、`ServerLimits::max_chunk_count` を追加しました（#1407）。
  既定は 16,384 で、`Server::max_body_bytes` を変えても変わりません。
- `fandhe-backend-http`: `with_header` で追加した同名ヘッダをすべて取り除き、値を返す `Response::take_headers(name)` を追加しました（#1409）。
- `fandhe-backend-plugin-websocket`: セッション中の 1 回の送信にかける時間の上限を設定する
  `WebSocketConfig::with_send_timeout(Duration)`（既定 120 秒）と `send_timeout()`、終了理由
  `CloseReason::SendTimeout` を追加しました（#1402）。

### Changed

- `fandhe-backend-core`: ストリーミング応答の期限を、応答の開始時に 1 つだけ決めるようにしました（#1404）。
  長さは接続の残り生存期間そのもので、まとめて送る応答のような猶予（`min(30 秒, max_connection_lifetime)`）は付けません。
  ヘッドの送信・次のチャンクの待ち・チャンクの送信・終端のすべてで共有し、チャンクを送っても延びません。
  - 生存期間を過ぎてから始まった応答は、ヘッドも送らずに接続を閉じます。`Middleware::on_response` は呼びません。
  - 期限は書き込みのたびに書き始める前に確かめます。期限を過ぎてから受け取ったチャンクと終端は、送らずに接続を閉じます
    （`Middleware::on_response` は呼びません）。
  - 1 回の待ちには、別に「30 秒と、期限までの残りの短い方」の上限があります。書き込み 1 回（ヘッド・チャンク 1 つ・終端）と
    flush は開始から 30 秒で、次のチャンクの待ちは 30 秒で接続を閉じます。イベントがまばらな producer は、30 秒未満の間隔で
    `BodyWriter::send(Vec::new())`（ワイヤへは何も出しません）を呼んでください。
- `fandhe-backend-core`: ストリーミング応答の書き込みを、進む限り続ける `Server::streaming_write_resets_on_progress(bool)`
  （既定 `false`）を追加しました（#1404）。`ServerLimits` に `streaming_write_resets_on_progress` を足しました（`non_exhaustive`）。
  - 有効にすると、書き込み 1 回ごとの 30 秒を外し、30 秒の間に 1 バイトも書けないときと、応答全体の期限で打ち切ります。
    少しずつ受け取る相手にも、大きなチャンクを送り切れます。
  - 有効にすると、少しずつ受け取り続ける接続は、応答全体の期限まで接続の枠（`max_connections`）を使います。
    `max_connection_lifetime` を伸ばすときは、長く続く応答の数と枠の数を合わせて決めてください。
- `fandhe-backend-core` / `fandhe-backend-plugin-websocket`: 応答を書いた後に flush するようにしました（#1405）。
  `handle_connection` などに、書き込みを溜めるストリーム（TLS やバッファつきのラッパーなど）を渡したときも、応答がその場で届きます。
  - 対象は、まとめて送る応答、ストリーミング応答（ヘッド・各チャンク・終端）、WebSocket のハンドシェイクの応答です。
  - flush も応答の送信と同じ期限の中で行います。期限までに終わらないときと flush が失敗したときは、接続を閉じます。
  - `TcpStream` の flush は何もしないため、`Server::bind` で待ち受ける場合の動作は変わりません。

### Fixed

- `fandhe-backend-http`: `Host` が 2 つ以上ある要求と、`Host` の値が `uri-host [":" port]` の形でない要求を 400 にしました（#1406、RFC 9112 3.2）。
  HTTP/1.0 でも同じです。空の値・空のポート・IPv6 リテラル・アンダースコアを含む名前は受け付けます。非 ASCII の名前と、
  IPv6 のゾーン ID は受け付けません。`Host` がない要求の扱いは変わりません。
- `fandhe-backend-http`: `Transfer-Encoding`・`Connection`・`Content-Type`（フォームの判定）の前後から取り除くのを、空白とタブだけにしました
  （#1406、RFC 9110 5.6.3）。
- `fandhe-backend-http`: チャンク本文のチャンク数の上限で、終端のチャンクを数えないようにしました（#1407）。
  `ChunkedError::TooManyChunks` の `Display` は `chunk count exceeds the limit` に変わります。
- `fandhe-backend-http`: チャンク拡張にタブ以外の制御文字（単独の CR・NUL など）がある要求を 400 にしました（#1407、RFC 9112 7.1.1）。
- `fandhe-backend-http`・`fandhe-backend-core`: HTTP/1.0 の要求で接続を維持するとき、応答に `Connection: keep-alive` を付けるようにしました
  （#1408、RFC 9112 9.3）。HTTP/1.1 の応答は変わりません。
- `fandhe-backend-http`・`fandhe-backend-core`・`fandhe-backend-plugin-compression`: 205 の応答は、本文を設定しても送らず `Content-Length: 0` に
  しました（#1408、RFC 9110 15.3.6）。ストリーミングも同じで、`BodyWriter` の送信は `StreamClosed` になります。圧縮もしません。
- `fandhe-backend-http`・`fandhe-backend-core`: 999 を超えるステータスの応答を空の 500 に変え、`DiagnosticEvent::NonFinalResponseStatus` で
  報告するようにしました（#1408）。200 未満と同じ扱いです。`Response::replace_non_final` も 999 を超える値を置き換えます。
- `fandhe-backend-plugin-websocket`: 受理判定フックが 999 を超えるステータスで拒否したとき、400 ではなく空の 500 を返し、
  `WsError::NonFinalRejection` を返すようにしました（#1408）。
- `fandhe-backend-plugin-compression`: 部分応答（`206`、または `Content-Range` 付き）を圧縮しないようにし、圧縮した応答の強い `ETag` を
  弱い `ETag`（`W/` 付き）に変えるようにしました（#1409、RFC 9110 14.4・8.8.3）。一括でもストリーミングでも同じです。
  既に弱い `ETag` と、圧縮しない応答の `ETag` は変わりません。部分応答にも、`Content-Type` が圧縮の対象なら `Vary: Accept-Encoding` を付けます。
  - **`If-Match` を使っている場合**: `If-Match` は強い比較なので、圧縮した応答で受け取った弱い `ETag` は一致しません（`412` になります）。
    更新の前提に使う `ETag` は、圧縮しない応答（`Accept-Encoding: identity`、または対象外の `Content-Type`）で渡してください。
  - `If-None-Match` を文字列の完全一致で比べているハンドラは、`W/` を除いて比べる（弱い比較）ように直してください。
- `fandhe-backend-plugin-cors`: 許可リスト方式（`allow_origin`）の応答に、`Origin` の有無や可否によらず `Vary: Origin` を付けるようにしました（#1410）。
  従来は許可した `Origin` への応答だけでした。`preflight_response` の `403`・`405` にも付きます。
  既存の `Vary` とは重複しません。`allow_any_origin` では付けません。
  - 例外: ゲートの拒否応答と、`options_fallback` を配線していないときのプリフライトの `405` には付きません。
- `fandhe-backend-plugin-cors`: ハンドラや `Interceptor` が `Access-Control-Allow-Origin` を付けていれば、同じヘッダの行を足さないようにしました（#1410）。
  - 許可リスト方式で、リストにあるオリジンへの応答: 既存の値が `*` かそのオリジンなら、そのオリジンの 1 行にまとめます。
    ほかの値なら、このヘッダを出しません。
  - 許可リスト方式で、`Origin` がない要求やリストにないオリジンへの応答: 従来どおり、既存の値をそのまま残します。
  - `allow_any_origin`: 既存の値をそのまま残します。
  - 設定が許可したオリジンへの応答で、既存の `Access-Control-Allow-Origin` を使うとき、`Access-Control-Allow-Credentials` は
    `allow_credentials` の設定に従います。
- `fandhe-backend-plugin-static`: `GET` の判定を、`Router` や `HEAD` と同じ大文字の完全一致にしました（#1411）。
  `get` や `Get` の要求には静的ファイルを返さず、既定の `Handler` に渡します。
- `fandhe-backend-plugin-tracing`: ログに出す `path` の C1 制御文字（U+0085 を含む）・U+2028・U+2029 を、`\u{85}` の形にエスケープする
  ようにしました（#1411）。日本語などの文字や `%` 表記の出力は変わりません。
- `fandhe-backend-plugin-websocket`: セッション中の返信・push・相手の Ping への Pong の送信に、既定で時間の上限を付けました（#1402）。
  書き込みが最初に待ちに入ってから 120 秒以内に 1 回の送信の全体が終わらなければ、Close フレームを送らずに接続を閉じ、`on_close` を `CloseReason::SendTimeout` で呼びます。
  - **大きなメッセージを遅い回線へ送ると、途中で切れることがあります。** 既定値は 1 MiB を 128 kbit/s で送れる長さです。
    それより大きいメッセージを送るなら `with_send_timeout` で延ばしてください。
  - `with_ping_interval` を設定した接続の上限は `pong_timeout`（`CloseReason::PongTimeout`）です。
  - Pong にも同じ上限を適用するため、Pong を送り終えてから次のフレームを読みます。
- `fandhe-backend-plugin-websocket`: 相手の Close に応答してから接続を閉じ、エラーで終えるときも理由の分かる Close を送るようにしました（#1403）。
  - 相手の Close には `close_grace` の中で Close を返します。
  - プロトコル違反は 1002、不正な UTF-8 は 1007、ハンドラの `Err` は 1011 を送ります。理由は固定の文字列で、エラーの内容は含みません。
    ハンドラの `Err` では先に送信キューを排出し、`close_grace` の中で排出が終わらない・送信に失敗した場合は 1011 を送りません。
  - エラーの Close を送った後は、相手が閉じるのを最大 3 秒ほど待ちます。その間は `on_close` の呼び出しが遅れます。
    相手が受信しない場合は Close の送信を待つため、`on_close` は `close_grace`（既定 10 秒）まで遅れます。
    `CloseReason` と `handle_upgrade_with_peer_addr` の戻り値は変わりません。
- `fandhe-backend-plugin-websocket`: `with_idle_timeout` と `with_close_grace` で `Duration::MAX` などの大きな値を
  使えるようにしました（#1403）。30 年を超える値は 30 年として扱います。

## [0.7.2] - 2026-12-20

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.12 節）。
不具合の修正だけを含みます。新設クレートはありません。変更があるのは `fandhe-backend-core` と `fandhe-backend-plugin-websocket` です。

### Fixed

- `fandhe-backend-core`: まとめて送る応答（通常の応答・ゲートの拒否・エラー応答・501・503）の送信に、時間の上限を付けました（#1396）。
  従来はストリーミング応答にだけ上限があり、`max_connection_lifetime` を過ぎても送信が終わるまで接続が残ることがありました。
  接続の残り生存期間の中で送り終えなければ、追加の応答を送らずに接続を閉じます。
  - 残りが少ないときも、送信の開始から `min(30 秒, max_connection_lifetime)` は残します。
  - **遅い回線への大きな応答は、途中で切れることがあります。** 期限は応答ごとではなく、接続の開始から数えます
    （既定 300 秒）。keep-alive で使い回した接続の終わり近くに始まった応答は、30 秒を超えると切れることがあります。
    必要なら `Server::max_connection_lifetime` で伸ばしてください。
- `fandhe-backend-plugin-websocket`: ハンドシェイクの応答（101・400・426・受理判定フックによる拒否）の送信に 30 秒の上限を付けました（#1396）。
  達したら接続を閉じ、`handle_upgrade_with_peer_addr` は `WsError::Io`（`ErrorKind::TimedOut`）を返します。

## [0.7.1] - 2026-12-20

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.11 節）。
不具合の修正と、後方互換の設定の追加だけを含みます。新設クレートはありません。変更があるのは `fandhe-backend-core` だけです。

### Added

- `fandhe-backend-core`: エラー応答の後に残りの入力を読み捨てる（下の Fixed を参照）ときの上限を設定する `Server::linger_timeout(Duration)`（既定 2 秒）と
  `Server::linger_max_bytes(usize)`（既定 16 MiB）を追加しました（#1392）。どちらかが 0 なら読み捨てません。時間の上限は、
  `read_timeout` と `max_connection_lifetime` の残りを超えません。`ServerLimits` に `linger_timeout` と `linger_max_bytes` を
  足しました（`non_exhaustive`）。

### Fixed

- `fandhe-backend-core`: 本文を読み切らずにエラー応答（400・413・431・501・505）を返すとき、応答が相手に届かないことがある問題を
  直しました（#1392）。従来は応答の直後に接続を閉じていたため、未読の本文が残ると TCP が RST を送り、前段の中継（Envoy・nginx）が
  413 の代わりに 503・502 を返すことがありました。応答の後に書き込み側だけを閉じ、残りの入力を上限つきで読み捨ててから閉じます
  （RFC 9112 9.6）。応答の内容は変わりません。
  - 相手が閉じなければ、エラー応答を書き終えた後も接続が既定で最大 2 秒残り、その間は `max_connections` の枠を 1 つ使います。
  - 従来の動作に戻すには `Server::linger_timeout(Duration::ZERO)` を指定してください。

## [0.7.0] - 2026-12-20

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.10 節）。
破壊的変更を含むため、0.x 系の規則に従い minor を上げます。新設クレートはありません。

**0.6.1 から上げるときに直すところ**（詳しい手順は各項目にあります）

| 対象 | 直すこと |
|---|---|
| method が `GET` の要求だけを検査する自作の `RequestGate` | **`HEAD` も同じに検査する。コンパイルは通るため、見落とすと `HEAD` で検査を避けられます**（#1362） |
| 1xx を最終応答として返す処理 | 200 以上を返す。1xx は 500 に変わります（#1363） |
| `#` を含む要求の受け付け | `%23` で送る。`#` は 400 になります（#1306） |
| `TracingLayer::record_response` の直接呼び出し | 第 2 引数に `status` を足す |
| `handle_upgrade`（websocket）の直接呼び出し | `handle_upgrade_with_peer_addr` に置き換える |
| `apply_compression` の直接呼び出し | `plan_compression` からの 3 段に置き換える |
| `WsError` を `_` の腕なしで `match` するコード | `NonFinalRejection` の腕を足す |
| `tokio` を 1.51 未満に固定しているプロジェクト | 1.51 以上にする |
| 応答のバイト列や `Allow` を完全一致で比べる試験 | `Date`・理由句・`Content-Length`・`HEAD` の変化に期待値を合わせる |

### Changed

- **破壊的変更（BREAKING）** `fandhe-backend-routes`: `GET` だけを登録したパスへの `HEAD` に、`GET` のハンドラで応答するようにしました（#1362、RFC 9110 9.3.2）。
  従来は 405 でした。ステータスとヘッダは `GET` と同じで、本文はコアが送信時に落とします。ハンドラに渡る method は `HEAD` のままです。
  明示登録した `HEAD` のルートは、静的・パラメータのどちらも `GET` より優先し、応答は変わりません。`GET` も `HEAD` も無いパスは 405 のままです。
  405 と `options_fallback` の `Allow` には、`GET` のあるパスで `HEAD` が加わります（CORS で `allow_methods` を指定しない場合の
  `Access-Control-Allow-Methods` も同じです）。旧動作に戻す設定はありません。利用側では次を直してください。
  - method が `GET` の要求だけを検査する自作の `RequestGate` は、`HEAD` も同じに検査してください。直さないと、`HEAD` では検査を
    受けずに `GET` のハンドラが動き、ステータスとヘッダが見えます。

    ```rust
    // 変更前
    if head.method() == "GET" { /* 検査 */ }
    // 変更後
    if matches!(head.method(), "GET" | "HEAD") { /* 検査 */ }
    ```

  - `FallbackPolicy::IncludeMethodNotAllowed` の fallback で `HEAD` を受けていた場合、`GET` のあるパスの `HEAD` は fallback に届きません。
    独自の応答が要るパスには `HEAD` のルートを明示登録してください。
  - `Allow` を完全一致で比べる試験は、期待値に `HEAD` を足してください（例: `GET, POST` → `GET, HEAD, POST`）。
- **破壊的変更** `fandhe-backend-plugin-tracing`・`fandhe-backend-core`（`tracing` feature）: アクセス記録に、送出したステータスコードを数値の `status` フィールドとして足しました。
  値は `Interceptor::map_response` を適用した後の最終値です。サンプリング・除外パス・1 応答 1 イベントの挙動と、ヘッダ・ボディ・クエリ文字列を記録しない契約は変わりません。
  - `TracingLayer::record_response` を直接呼ぶコードは、第 2 引数に `status: u16` を足してください。

    ```rust
    // 変更前
    layer.record_response(&head, elapsed);
    // 変更後
    layer.record_response(&head, status, elapsed);
    ```

  - `Server::tracing` だけを使うコードは変更不要です。ログを行の形で解析している場合は、フィールドが増える点に対応してください。

    ```text
    変更前: request completed method=GET path=/items elapsed_ms=1.25
    変更後: request completed method=GET path=/items status=200 elapsed_ms=1.25
    ```
- **破壊的変更** `fandhe-backend-http`（`fandhe-backend-core` 経由の接続も同様）: 要求行の request-target に `#` を含む要求を 400 で拒否するようにしました（#1306、RFC 9112 3.2）。従来は `/#a` をそのままハンドラへ渡していました。`%23` は対象外で従来どおりです。`#` を含む target に頼る場合は `%23` へ変えてください。
- `fandhe-backend-core`: listen backlog の既定を 128 から 1024 に上げました（イシュー #1283。人の判断による）。
  `Server::bind`・`RebindHandle::rebind`・`unstable-per-core` の `PerCoreRebindHandle::rebind` のすべてに効きます。
  接続を毎回張り直す負荷で同時接続数が 128 を超えると起きていた accept キューのあふれ（尾部遅延約 1 秒・接続エラー）を既定で避けます。
  受理待ちの接続が kernel のメモリを使う上限は増えます（実効値は `min(backlog, net.core.somaxconn)`）。
  従来の 128 が要る場合は `Server::listen_backlog(128)` を指定してください。
- `fandhe-backend-core`: `unstable-per-core` の `PerCoreRebindHandle::rebind` の listen backlog を、1024 固定から
  `Server::listen_backlog` に従う形に変えました（イシュー #1277）。経路による既定の食い違いをなくすためです。従来と同じ値にするには `Server::listen_backlog(1024)`（既定と同じ）を使います。
- `fandhe-backend-core`: tokio の下限を 1.51 へ引き上げました（イシュー #1125。`unstable-per-core` が使う
  `LocalRuntime` が 1.51 で安定化したため。version の下限は feature で分けられず、feature を使わない
  利用者にも及びます）。`tokio < 1.51` へ固定していると解決に失敗します。

- `fandhe-backend-core`: `BoundServer::run` / `run_until` の accept ループを tokio の worker タスクで
  回すようにしました（イシュー #1203）。multi_thread ランタイムでは `#[tokio::main]` の本体で直接
  await しても worker で回ります（current_thread ランタイムでは従来どおり呼び出しスレッドです）。
  シグネチャは不変・新規依存なしで、ほとんどの利用者はコード変更が不要です。ただし accept ループが
  呼び出し側とは別タスクになったため、呼び出し側の文脈は accept ループへ引き継がれません。
  - 移行上の注意: `bound.run()` を `task_local!` の `scope` や tracing の `Instrument` span の中で
    await している場合、accept ループとそこから呼ばれる診断シンク（`Server::diagnostics`）は
    その値・span を参照できません。未設定の `task_local` を `with` で参照するシンクは panic します
    （シンクの panic は握りつぶされ通知が失われます）。task_local・span に頼るシンクは、構築時に
    値を捕捉して保持する形へ移してください。
  - 外部キャンセル（`select!` 等で Future を drop）したとき listener が閉じるのは、ランタイムが
    abort を処理した時点になります（`docs/design/accept-loop-on-worker.md`）。
- `fandhe-backend-core`・`fandhe-backend-plugin-websocket`: 応答に `Date` ヘッダ（IMF-fixdate、
  RFC 9110 6.6.1）を付けるようになりました（イシュー #1064）。通常応答・chunked・HTTP/1.0
  ストリーミング・gate 拒否・コアの一発応答（400・413・501・503 等）と、WebSocket ハンドシェイクの
  400・426・フック拒否応答が対象です。1xx（101 を含む）には付けず、5xx には付けます。利用者が
  `Response::with_header("Date", ...)` で設定した場合はその値を優先し、重複させません。応答が約 37 バイト
  増えるため、バイト列を完全一致で比べているテストは `Date` 行を除く必要があります。新規依存・
  `unsafe` はなく、時刻は秒単位で thread-local にキャッシュします（ヒープ確保なし）。
  `Response::serialize` / `serialize_into` / `serialize_chunked_head` /
  `serialize_streaming_head_http10` は従来どおり `Date` を付けません。
- `fandhe-backend-plugin-cors`: `is_preflight` がメソッドの大文字小文字を区別するようになりました（RFC 9110 9.1）。
  `options` や `Options` はプリフライトと判定しません。`Router` は以前から完全一致で照合するため、これらの要求は
  従来も `options_fallback` に届かず、その応答（405 など）に `Server::cors` の CORS ヘッダが付くようになる点だけが変わります。
  ブラウザのプリフライトは常に大文字の `OPTIONS` なので影響しません。
- **破壊的変更（BREAKING）** `fandhe-backend-core`・`fandhe-backend-plugin-websocket`: 最終応答に 200 未満のステータス（1xx など）が返されたら、
  本文の空な 500 に変えて送るようにしました（#1363、RFC 9110 15.2）。従来はそのまま送っていたため、クライアントが最終応答を待ち続け、
  keep-alive では次の応答を取り違えていました。元の応答のヘッダと本文は引き継ぎません。
  - 対象は `Handler::handle` / `handle_streaming`・`Interceptor`（`intercept` / `map_response`）・プラグイン・`RequestGate` の拒否応答と、
    `WebSocketConfig::with_handshake_check` の拒否応答です。受理判定の拒否応答は、従来 200 未満を 400 に変えていましたが、500 になります
    （2xx・304・600 以上は 400 のままです）。WebSocket の正規の 101 は変わりません。
  - `on_response_with_status` には送った 500 が渡ります。ストリーミングの producer の `send` / `finish` は `StreamClosed` を返します。
  - 変えるたびに `DiagnosticEvent::NonFinalResponseStatus { status }`（元のステータスの数値だけ）を `Diagnostics` へ 1 件報告します。
    未登録なら stderr に 1 行出ます。
    `DiagnosticEvent` は `#[non_exhaustive]` で `match` に `_` の腕が元から必要なため、既存の `match` はそのままコンパイルできます。
  - `fandhe-backend-plugin-websocket` の `WsError` に `NonFinalRejection(u16)` を足しました。受理判定が 200 未満で拒否すると、
    `handle_upgrade_with_peer_addr` は 500 を送った後に、`Ok(())` ではなくこれを `Err` で返します（送信に失敗しても同じです）。
    普通の拒否は `Ok(())` のままです。`WsError` は `#[non_exhaustive]` ではないため、`_` の腕なしで `match` しているコードは
    この variant の腕を足してください。`Server::websocket` だけを使うコードは変更不要です。
  - 利用側では、1xx を返している箇所を 200 以上の最終応答に直してください。旧動作に戻す設定はありません。
  - `fandhe-backend-http` に、この判定と変換をまとめた `Response::replace_non_final` を足しました。`serialize` などの直列化は変わりません。

### Removed

以下の 2 件は破壊的変更です。
どちらも残る公開関数と同じ処理を呼ぶだけの古い入口で、コア（`Server::websocket` / `Server::compression`）経由の利用には影響しません。

- **破壊的変更** `fandhe-backend-plugin-websocket`: `handle_upgrade`（5 引数）を削除しました。`handle_upgrade_with_peer_addr` の
  第 6 引数に `None` を渡すと同じ挙動になります（`fandhe_backend_core::plugin_websocket` 経由も同じ）。
  接続元アドレスがある場合は `Some(addr)` を渡してください。

  ```rust
  // 変更前
  handle_upgrade(stream, &head, leftover, &config, cancel).await?;
  // 変更後
  handle_upgrade_with_peer_addr(stream, &head, leftover, &config, cancel, None).await?;
  ```

- **破壊的変更** `fandhe-backend-plugin-compression`: `apply_compression` を削除しました。`plan_compression` →
  `compress_body` → `attach_compressed` の 3 段で書いてください（`fandhe_backend_core::plugin_compression` 経由も同じ）。

  ```rust
  // 変更前
  let response = apply_compression(&head, &config, response);
  // 変更後
  let response = match plan_compression(&head, &config, response) {
      CompressionPlan::Skip(response) => response,
      CompressionPlan::Compress(response) => {
          let compressed = compress_body(&response.body);
          attach_compressed(response, compressed)
      }
  };
  ```

### Added

- `fandhe-backend-plugin-hub-wiring`: 未同意のフィールドを応答から除く `filter_fields` を追加（イシュー #1382）。フィールド名ごとに
  `ConsentStore::is_granted` へ問い合わせ、`Ok(true)` のものだけを残して入力と同じ型で返します（`Vec<(K, V)>`・`HashMap`・`BTreeMap`・
  `serde_json::Map` に使えます）。`org_id` が空なら全フィールドを除きます。見るのは最上位のフィールド名だけで、入れ子の中は調べません。
  既存の API は変わらず、新規依存もありません。
- `fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-hub-wiring`: CORS と認証ゲートを併用できるよう、プリフライトだけを
  認証の対象外にする `JwtGate::exempt_cors_preflight` / `TenantGate::exempt_cors_preflight` を追加。**既定は無効**で、呼ばなければ
  プリフライトは従来どおり 401 です。対象は厳密なプリフライトに限り、免除した要求は `Router::options_fallback` だけへ渡します
  （明示登録の `OPTIONS` ルート・`fallback`・アップグレード・`Interceptor::intercept` には届きません。`options_fallback` が未登録なら
  403）。有効にすると、認証していない相手もパスの有無と登録メソッドを知りえます。
- `fandhe-backend-core`: `Handler::handle_exempt_preflight` を追加（既定は `None`）。免除された要求は `Handler::handle` に届かず、
  このメソッドを実装しない独自の `Handler` では 403 になります。`Router` を包むハンドラは内側の `Router` へ委譲してください。
- `fandhe-backend-http`: `preflight` モジュール（`is_preflight`・`CorsPreflight`）を追加。`fandhe_backend_plugin_cors::is_preflight` は
  これの再公開になりました（呼び出し方は同じ。判定の変更は上の Changed を参照）。
- `fandhe-backend-plugin-graphql`: `GraphQlConfig::with_request_data` を追加。`JwtGate`・`TenantGate` などのゲートが
  `RequestExtensions` に入れた検証結果を、resolver の `ctx.data_opt::<T>()` で読めます。フックに渡るのは `RequestExtensions` だけで、
  `Authorization` などのヘッダは渡りません。`GraphQlConfig::new` の挙動は変わらず、新規依存もありません。
  動く例は `crates/core/examples/graphql_auth.rs`。
- `fandhe-backend-core`: `Server::listen_backlog(u32)` を追加（イシュー #1260）。listen backlog を設定でき、
  `Server::bind` と `RebindHandle::rebind` に効きます。`ServerLimits` に `listen_backlog` を足しました（`non_exhaustive`）。
  既定は 1024 です（上の Changed の #1283 を参照。判断は `docs/design/listen-backlog-default.md`）。接続を毎回張り直す負荷で同時接続数が
  backlog を超えると accept キューがあふれて SYN が捨てられ、尾部遅延が約 1 秒（SYN の再送待ち）になります。1024 を超える用途では
  同時接続数に見合う値へ引き上げてください（実効値は `net.core.somaxconn` で頭打ち）。
- `fandhe-backend-core`: 実験 feature `unstable-per-core` を追加（イシュー #1125〜#1129）。N ワーカ（専用スレッド
  上の `LocalRuntime`）でサーバを動かす入口 `Server::bind_per_core` と、`per_core` モジュール
  （`PerCoreConfig`・`PerCoreServer`・`PerCoreRebindHandle`・`PerCoreStats`・`PerCoreStatsHandle`・
  `WorkerStats`・`WorkerCount`・`WorkerCountSource` と定数）、feature 有効時だけの `DiagnosticEvent` の
  3 種（`PerCoreWorkersResolved`・`PerCoreWorkerStopped`・`PerCoreWorkerLoopLag`）を足します。
  既定は無効で、semver の対象外（API は予告なく変わります）。Linux 先行で、非 Linux では
  `bind_per_core` が `Unsupported` で失敗します。新規依存はなく、無効時の依存・`unsafe` の増分は
  `docs/dep-impact/records.md` に記録しています。容量計画と切り戻しは
  [`docs/guide/per-core-capacity.md`](docs/guide/per-core-capacity.md)。
- `fandhe-backend-core`: 既定の DoS 上限・タイムアウトを読み取る `Server::limits` / `ServerLimits` を追加
  （イシュー #1087）。既定値は `crates/core/tests/golden/limits.golden` で固定される。既存の挙動は変わらず新規依存もない
- `fandhe-backend-http`: `date::HttpDate`（`from_unix_secs` による IMF-fixdate の整形。純関数・
  スタック 29 バイト）と、`Date` を受け取る `Response::serialize_into_with_date` /
  `serialize_chunked_head_with_date` / `serialize_streaming_head_http10_with_date` を追加
  （イシュー #1064）。既存の直列化 API は `None` を渡す版への委譲で挙動は不変です。

- `fandhe-backend-plugin-jwt`: トークンの有効期間（`exp - iat`）の上限を opt-in で検査する
  `JwtPolicy::with_max_lifetime` / `max_lifetime`、`PolicyError::MaxLifetimeTooShort`、
  `VerifyError::LifetimeTooLong` を追加（イシュー #968）。既定は無効で既存の挙動は変わらず、
  新規依存もない。`iat` 欠落と `exp < iat` は拒否する
- `fandhe-backend-plugin-websocket`: 受信バッファの大きさを設定する `WebSocketConfig::with_read_buffer_size` / `read_buffer_size` と、
  `ReadBufferSizeError`・`MIN_READ_BUFFER_SIZE`（1 KiB）・`MAX_READ_BUFFER_SIZE`（1 MiB）を追加（#1381）。範囲外は構築時に拒否します。
  既定は 128 KiB のままで、挙動は変わりません。小さいメッセージが中心で接続数が多い用途では、16 KiB にすると 1 接続あたりのメモリが減ります。
  大きいメッセージは遅くなります。計測値は `benches/reports/ws-read-buffer-size.md`。

### Fixed

- `fandhe-backend-core`・`fandhe-backend-plugin-static`: 静的ファイルへの `HEAD` が 404 になっていた不具合を直しました。
  同じパスへの `GET` と同じステータスとヘッダ（`Content-Length`・圧縮時の `Content-Encoding` を含む）を本文なしで返します
  （RFC 9110 9.3.2）。静的ファイル以外の `HEAD` は、下の「`HEAD` への応答と 304」の項目を参照してください。
  - 移行上の注意: 静的配信の mount 配下では `HEAD` も `GET` と同じく静的配信が先に応答します。同じパスに
    ファイルがある `HEAD` のルートには届かなくなるため、mount の外へ移してください。ファイルのないパスのルートは
    `StaticFilesConfigBuilder::fallthrough_on_miss(true)` で従来どおり届きます（既定の `false` では 404）。
  - `fandhe-backend-plugin-static`: `HEAD` 用の入口 `try_handle_static_head` を追加。`try_handle_static` は従来どおり `GET` だけを扱います。

- `fandhe-backend-core`: `RebindHandle::rebind` の差し替え時、旧 listener の accept キューに載っているのに
  tokio の readiness が未反映だった接続を取りこぼし、リセットしていた不具合を直しました（イシュー #1307）。
  unix では drain が非ブロッキングの `accept(2)` を直接試して回収します。待たない・`max_connections` の
  permit・件数上限による有界性は変わらず、公開 API・依存・feature も変わりません。
- `fandhe-backend-http`: 201・202・206・409・422 など、よく使うステータスの理由句がステータス行で空になっていた
  （`HTTP/1.1 201 ` となる）のを直し、RFC 9110 と IANA の登録にある理由句（`HTTP/1.1 201 Created` 等）を出すように
  しました。既存の理由句（413 の `Payload Too Large` 等）と、表に無いコードで空になる動作は変わりません。
  空の理由句を含むステータス行を完全一致で比べているテストは、期待値の更新が必要です。
- `fandhe-backend-http`（`fandhe-backend-core` 経由の応答も同様）: 204 と 1xx の応答に `Content-Length: 0` を
  付けていた不具合を直しました（RFC 9110 8.6 は両者での送信を禁じています）。CORS プリフライトの 204 も対象です。
  あわせて、204・1xx の `Response` に空でない `body` を設定しても、ボディを送らないようにしました（次の応答との境界を守るため）。
  205 を含む他のステータスの出力と公開 API は変わりません（304 は次の項目を参照）。204 の応答全体を完全一致で比べているテストは、期待値の更新が必要です。
- `fandhe-backend-core`・`fandhe-backend-http`: `HEAD` への応答と 304 で本文を送っていた不具合を直しました（RFC 9110 9.3.2・15.4.5）。
  keep-alive 接続で、本文が次の応答の先頭と誤読され得ました。`Router`・独自の `Handler`・`Interceptor`・`RequestGate` の拒否・
  ストリーミングのどの経路でも、ヘッダ（`Content-Length` / `Transfer-Encoding` を含む）は `GET` と同じまま本文だけを送りません。
  `GET` などの 304 以外の応答と公開 API の形は変わりません。
  - ストリーミングの `HEAD`: ヘッダを送った時点で完了とし、producer の `send` / `finish` は `StreamClosed` を返します。`on_response` は
    その時点で 1 回呼ばれ、producer が途中で打ち切る場合も接続を閉じません。
  - `Response::serialize` 系を直接使う場合: 304 では空でない `body` を書かなくなります（`Content-Length` には `body` の長さが残ります）。`HEAD` は
    メソッドを受け取らないため従来どおり本文を書きます。
- `fandhe-backend-http`（`fandhe-backend-core` 経由の応答も同様）: 本文が空の 304 に `Content-Length: 0` を付けていた不具合を
  直しました。RFC 9110 8.6 は、200 のときの長さと一致しない `Content-Length` を 304 で送ることを禁じています。`body` に 200 で返す本文を
  渡せば、その長さの `Content-Length` だけを送ります。304 の応答全体を完全一致で比べているテストは、期待値の更新が必要です。
- `fandhe-backend-plugin-websocket`: 接続ごとのタスクが使うメモリを減らしました（#1375）。接続タスクの future が約 10.7 KB から約 3 KB になり、
  1 接続あたりの RSS の増分は Linux・10,000 接続で 147.1 KB から 139.6 KB に下がります。公開 API と、送信・Close・Ping の動作は変わりません。

## [0.6.1] - 2026-10-28

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.9 節）。
変更は `fandhe-backend-plugin-websocket` への追加のみで既存の API を壊さないため、
patch を上げます（追加のみで patch を上げた前例は 0.4.2）。
実 publish（`v0.6.1` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-10-28 に実施完了（release run 40615727812、15 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.9 節・8 節チェックリスト参照）。

### Added

- `fandhe-backend-plugin-websocket`: `WsOpenContext::extensions()` / `WsConnContext::extensions()` を
  追加しました（イシュー [#934](https://github.com/Fandhe-AI/fandhe-backend/issues/934)、
  実 TCP の統合テストと文書は [#935](https://github.com/Fandhe-AI/fandhe-backend/issues/935)）。
  `RequestGate` が入れた検証結果を `on_open`・`on_message_with_ctx`・`on_close` から読み取り専用で
  参照できます（ハンドシェイクのフックは従来どおり `WsHandshakeContext::head().extensions()`）。
  `Debug` は値を出しません。ゲートが拒否した upgrade は 101 にもハンドラにも届きません。
  **限界**: 値はセッションの間ずっと保持され、JWT の `exp` はハンドシェイク時点でしか検証しません。
  コアの `Server::max_connection_lifetime` は upgrade 後の委譲セッションには効きません。緩和策は
  ガイド `docs/guide/ws-gate-extensions.md` を参照してください。新規依存・`unsafe` はなく、追加のみで
  既存の型は壊れません。

## [0.6.0] - 2026-10-27

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.8 節）。
`fandhe-backend-core` の `RequestGate::check` の引数追加（下の Changed 先頭の **BREAKING** 項目）を
含むため minor を上げます。
実 publish（`v0.6.0` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-10-27 に実施完了（release run 40473625824、15 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.8 節・8 節チェックリスト参照）。

### Added

- `fandhe-backend-http`: リクエスト単位の型付き拡張領域 `extensions::RequestExtensions` と
  `RequestHead::extensions()` / `extensions_mut()` を追加しました（イシュー [#924](https://github.com/Fandhe-AI/fandhe-backend/issues/924)）。
  `RequestGate` が得た検証結果（検証済み Claims 等）を、そのゲートを通過した同じリクエストの
  ハンドラ・`Interceptor` だけが `head.extensions().get::<T>()` で読めます。値はリクエストと同じ
  寿命で、keep-alive の後続リクエスト・別接続・ゲート未登録・`Reject` 後には届きません。同じ型の
  二重登録は上書きされず `Err` を返します。`Debug` は件数だけを出し、`PartialEq` の比較には含めません。
  新規依存・`unsafe` はなく、使わない構成の追加コストはありません。設計は
  `docs/design/gate-request-extensions.md`。追加のみで型は壊れません（`RequestHead` の新フィールドは
  非公開）。

- `fandhe-backend-plugin-jwt`: opt-in の feature `dpop` を追加しました（RFC 9449 の DPoP で結合された
  アクセストークンの検証。イシュー [#901](https://github.com/Fandhe-AI/fandhe-backend/issues/901)〜
  [#906](https://github.com/Fandhe-AI/fandhe-backend/issues/906)・
  [#907](https://github.com/Fandhe-AI/fandhe-backend/issues/907)、親
  [#899](https://github.com/Fandhe-AI/fandhe-backend/issues/899)、ルート
  [#891](https://github.com/Fandhe-AI/fandhe-backend/issues/891)）。既定は無効で、新規依存はありません
  （暗号は既存の `ring`。無効時はコードもバイナリ増もゼロ）。`dpop` モジュール（`verify_proof`・
  `ProofContext`・`VerifiedProof`・`DpopError`・`DpopConfig`・`DpopMode`（`Required` /
  `AllowUnboundBearer`、既定値なし）・`DpopConfigError`・`IatWindow`・`PublicOrigin`・`ExpectedHtu`・
  `OriginError`・`ReplayStore`・`JwkThumbprint`・`jwk_thumbprint`）と、
  `JwtAuthenticatorBuilder::dpop`・`JwtAuthenticator::dpop_mode`・`JwtAuthenticator::unauthorized_response`・
  `Claims::cnf_jkt`・`VerifyError::Dpop`（`#[non_exhaustive]` への追加）が対象です。拒否は 401 と
  `WWW-Authenticate: DPoP`（`invalid_token` / `invalid_dpop_proof`、`algs`）で返し、DPoP で結合された
  トークンの `Bearer` 提示は拒否します。**`jti` の保持はゲートごと・プロセスごとで、複数インスタンス間では
  共有しません**（写した proof を窓の中で別インスタンスへ送る使い回しは防げないため、窓を短くして余地を
  限ります）。**feature が無効、または DPoP を設定していないゲートは、結合トークンも bearer として
  受理します**。DPoP を強制したい下流は必ず設定してください。設定例は `docs/guide/dpop.md`、設計は
  `docs/design/jwt-verify-plugin.md` 9 章。crates.io 公開版 0.5.0 には未収録です。追加のみで型は
  壊れません。

- `fandhe-backend-plugin-jwt`: ゲートの検証結果をハンドラへ渡す `GateVerified<E>`・`NotAdmitted`・
  `JwtGate::verified` を追加しました（feature によらない。イシュー
  [#904](https://github.com/Fandhe-AI/fandhe-backend/issues/904)）。同じ型のゲートを二重に登録した
  ときは、上書きせず 500 で拒否します。追加のみで型は壊れません。

- `fandhe-backend-plugin-hub-wiring`: opt-in の feature `dpop`（`fandhe-backend-plugin-jwt/dpop` の
  転送のみ、新規依存なし）を追加しました（イシュー
  [#905](https://github.com/Fandhe-AI/fandhe-backend/issues/905)）。あわせて feature によらない
  `TenantGateConfig::from_authenticator`・`TenantVerified`・`NotAdmitted`・`TenantGate::verified` を
  追加しました。有効にしただけでは挙動は変わらず、DPoP を設定した認証器を
  `TenantGateConfig::from_authenticator` に渡したときだけ DPoP の検証と `WWW-Authenticate: DPoP` が
  働きます。0.5.0 には未収録で、追加のみで型は壊れません。

- `fandhe-backend-plugin-jwt`: opt-in の feature `jwks-refresh` を追加しました（イシュー
  [#898](https://github.com/Fandhe-AI/fandhe-backend/issues/898)、親
  [#892](https://github.com/Fandhe-AI/fandhe-backend/issues/892)、ルート
  [#891](https://github.com/Fandhe-AI/fandhe-backend/issues/891)）。ゲートの外で `SharedKeySet` を
  最新に保つ取り直しタスク（`JwksRefresher::new` が返す `RefreshTask` をアプリが `tokio::spawn` し、
  `RefreshHandle` で停止と状態参照）、取得関数の trait `JwksFetcher`（`JwksResponse`・`FetchError`・
  `FetchFuture`）、設定型 `RefreshConfig`（周期は必須。最小間隔・時間切れ・`max_stale`）、観測口
  `RefreshObserver`・`RefreshEvent`・`RefreshStatus`、未知 `kid` を契機とする合図 `RefreshTrigger` と
  `JwtAuthenticatorBuilder::jwks_refresh_trigger` が対象です。HTTP クライアントと TLS は持たず、
  取得関数をアプリが渡します（実装例は `docs/guide/jwks-refresh.md`）。既定では無効で、有効時に
  加わるのは workspace に既にある `tokio`（`time`・`sync`）への optional 依存だけです。追加のみで
  型は壊れません。

- `fandhe-backend-plugin-webrtc`: `WebRtcConfig::with_max_data_channels_per_connection` と
  `max_data_channels_per_connection()` を追加しました（イシュー
  [#877](https://github.com/Fandhe-AI/fandhe-backend/issues/877)、親
  [#883](https://github.com/Fandhe-AI/fandhe-backend/issues/883)、関連
  [#871](https://github.com/Fandhe-AI/fandhe-backend/issues/871)）。1 接続あたりに同時に開けるデータ
  チャネル数の上限で、超過分は即 close します（接続は維持）。`0` は無制限です。既定値の変更は
  下の Changed を参照してください。API の追加のみで型は壊れません。

- `fandhe-backend-plugin-webrtc`: `WebRtcConfig::with_data_channel_send_buffer_limit` と
  `data_channel_send_buffer_limit()` を追加しました（イシュー
  [#874](https://github.com/Fandhe-AI/fandhe-backend/issues/874)、親
  [#871](https://github.com/Fandhe-AI/fandhe-backend/issues/871)）。データチャネル 1 本あたりの
  送信バッファ上限（バイト）を設定し、`PeerConnection` の生成時に webrtc へ配線します。
  N 本のチャネルを持つ接続は最大 N × 上限を保持しうります。`0` は無制限です。既定値の変更は
  下の Changed を参照してください。API の追加のみで型は壊れません。

- `fandhe-backend-plugin-webrtc`: `WebRtcConfig::with_udp_bind_addrs` / `udp_bind_addrs` を
  追加しました（ICE が使う UDP バインドアドレス。既定は `["0.0.0.0:0"]`）。追加のみで
  breaking change ではありません。

### Changed

- **BREAKING** `fandhe-backend-core`: `RequestGate::check` に第 3 引数
  `extensions: &mut RequestExtensions` を追加しました（イシュー [#924](https://github.com/Fandhe-AI/fandhe-backend/issues/924)）。ゲートが得た検証結果を
  同じリクエストのハンドラへ渡すための経路で、コアは全ゲートが `Allow` を返したときだけ、その
  リクエスト用の器を `RequestHead` へ移します。`GateOutcome` と `GateContext` は変わりません。
  必須メソッドの引数追加のため、非推奨期間を挟まずに壊れます（二重メソッドを残さない方針は
  `GateContext` を足した #486 と同じ）。
  - 移行（値を渡さない既存ゲート）: `impl RequestGate` の `check` に第 3 引数
    `_extensions: &mut RequestExtensions` を足すだけで、挙動は変わりません。
    `RequestExtensions` は `fandhe_backend_core::extension` と crate ルートから使えます。
  - 移行（`check` を直接呼ぶテスト）: `gate.check(&head, &ctx, &mut RequestExtensions::new())`
    のように空の器を渡します。
  - 値を渡したいゲート: `extensions.insert(value)` で入れ、`Err`（同じ型を先のゲートが入れ済み）
    のときは拒否を返します。ハンドラは `head.extensions().get::<T>()` で読みます。
  - 影響した workspace 内の実装: `fandhe-backend-plugin-csrf` の `CsrfGate`、
    `fandhe-backend-plugin-hub-wiring` の `TenantGate`、`fandhe-backend-plugin-jwt` の `JwtGate`
    （シグネチャの追随のみで挙動は変わりません）。

- `fandhe-backend-plugin-webrtc`: **1 接続あたりのデータチャネル数の既定が、従来の無制限から
  16 本になりました**（送信バッファ上限はチャネルごとに効くため、チャネル数が無制限だと 1 接続の
  メモリが青天井になる）。同時に開いている本数が上限を超えるチャネルは即 close され、接続と既存
  チャネルは維持されます。従来の無制限に戻すには `with_max_data_channels_per_connection(0)` を指定して
  ください（型は壊れない追加ですが、17 本以上を使う既存利用者は挙動が変わります）。
  イシュー [#877](https://github.com/Fandhe-AI/fandhe-backend/issues/877)、親
  [#883](https://github.com/Fandhe-AI/fandhe-backend/issues/883)。

- `fandhe-backend-plugin-webrtc`: **データチャネルの送信バッファ上限の既定が、従来の無制限から
  1 チャネルあたり 1 MiB になりました**（遅い相手によるメモリ枯渇の抑止）。上限到達時は
  `DataChannel::send` が空きを待つバックプレッシャで、エラーや切断は起きません。従来の無制限に
  戻すには `with_data_channel_send_buffer_limit(0)` を指定してください（型は壊れない追加ですが、
  既定の挙動が変わります。1 MiB を超える単一メッセージもバッファが空なら送信されます）。
  イシュー [#874](https://github.com/Fandhe-AI/fandhe-backend/issues/874)、
  [#876](https://github.com/Fandhe-AI/fandhe-backend/issues/876)、親
  [#871](https://github.com/Fandhe-AI/fandhe-backend/issues/871)。

- `fandhe-backend-plugin-webrtc`: 内部の `webrtc`（webrtc-rs）を 0.17 系から 0.21 系へ
  移行しました（イシュー [#870](https://github.com/Fandhe-AI/fandhe-backend/issues/870)）。
  `webrtc` の型は公開 API に出ておらず、`POST /rtc/offer` のワイヤ契約（JSON）も変わりません。
  API が全面的に異なるため、イベント処理は `PeerConnectionEventHandler` 実装 1 つ
  （`SignalingHandler`）に集約しました。0.21 は UDP バインドアドレスが必須のため、
  **`WebRtcConfig` の既定で `0.0.0.0:0` にバインドします。0.17 系の既定は IPv4 と IPv6 の両方の
  ICE 候補を集めていたので、既定では IPv4 のみに狭まります**（IPv6 の無い環境での挙動を全環境では
  確認していないため、既定値自体は IPv6 を含めない保守的な選択としています）。従来の挙動に戻すには
  `with_udp_bind_addrs(vec!["0.0.0.0:0".to_owned(), "[::]:0".to_owned()])` を明示してください
  （バインドできなかったアドレスは webrtc 側でスキップされ、1 つでもバインドできれば接続は生成できます）。
  アドレスは `SocketAddr`（`ip:port`）として解釈できる必要があり、**ホスト名は受け付けません**
  （ブロッキングの名前解決がドライバ上で走るため）。空のリスト、または解釈できない要素を含む設定は
  既定値へ戻らず、`POST /rtc/offer` が枠の予約前に `500`
  （`{"error":"peer_connection_init_failed"}`）で拒否します（フェイルクローズ）。
  0.21 は `close()` せずに drop するとドライバと UDP ソケットが残るため、接続の枠を除去する全経路
  （シグナリングの失敗・タイムアウト、呼び出し元 Future の drop、終端状態の検知、drain）で
  `close()` も行うようにしました。`PeerConnection` の生成（`build()`）はキャンセルされない所有タスクで
  完了まで走らせ、生成中にタイムアウトや呼び出し元のキャンセルが起きても、生成タスクが pc を `close()`
  して枠を解放します（生成中の枠は同時接続数の上限に数え続けるため、残留するドライバは上限を超えません）。
  `close_active_peers` / `drain_for_shutdown` は、待ち時間の上限を超えても `close()` を
  中断せず切り離したタスクで完了まで続けます。内部の `RTCPeerConnection` 表記の doc は
  `PeerConnection` に改めています。

### Security

- `fandhe-backend-plugin-webrtc`: `webrtc` 0.17 系が `dtls` 経由で引いていた `crypto-bigint 0.5.5` の
  脆弱性 RUSTSEC-2026-0387 を、`webrtc` 0.21 系への移行で解消しました（0.21 系は `crypto-bigint` を
  依存グラフに含みません。イシュー
  [#870](https://github.com/Fandhe-AI/fandhe-backend/issues/870)、方針は
  [`docs/design/webrtc-rs-version-strategy.md`](docs/design/webrtc-rs-version-strategy.md)）。

## [0.5.0] - 2026-10-16

公開対象 15 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.7 節）。
`fandhe-backend-plugin-jwt` と `fandhe-backend-plugin-csrf` はこの版で初公開します。
実 publish（`v0.5.0` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-10-16 に実施完了（release run 38904246045、15 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.7 節・8 節チェックリスト参照）。

### BREAKING CHANGES

- `fandhe-backend-http`: `SetCookie` に cookie 接頭辞（`__Host-` / `__Secure-`、
  RFC 6265bis）の構築時検証を追加しました（イシュー #810）。
  - `SetCookie::new` は `__Host-` / `__Secure-` で始まる名前（ASCII 大文字小文字無視）を
    `CookieError::ReservedPrefix` で拒否します。移行手順: 接頭辞付き名前は
    `SetCookie::host_prefixed`（`Secure` と `Path=/` を自動付与）/
    `SetCookie::secure_prefixed`（`Secure` を自動付与）で構築してください。
  - `__Host-` cookie の `SetCookie::path` は `/` 以外を `CookieError::HostPrefixPath` で拒否します。
  - `CookieError` を `#[non_exhaustive]` にし、`ReservedPrefix` / `PrefixMismatch` /
    `HostPrefixPath` を追加しました。移行手順: `CookieError` を網羅的に `match` している
    場合は `_ =>` アームを追加してください。

- `fandhe-backend-plugin-hub-wiring`: JWT 検証部を汎用 JWT 検証クレート
  `fandhe-backend-plugin-jwt` へ移しました（イシュー #820、REQ-16 受け入れ基準 5、
  設計は [`docs/design/jwt-verify-plugin.md`](docs/design/jwt-verify-plugin.md) 2.9 節）。
  検証ポリシー（発行者・受信者・許可アルゴリズム・トークン種別）を
  `TenantGateConfig` の構築に必須で渡す形になり、ポリシーなしの構成は型として作れません。
  旧公開パスの互換層は置きません。
  - 移行手順（ポリシーの渡し方）:
    ```rust
    use fandhe_backend_plugin_hub_wiring::jwt::{
        Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtPolicy, TokenType,
    };
    let policy = JwtPolicy::new(
        Issuer::new("https://issuer.example")?,
        Audiences::single("hub-api")?,
        AllowedAlgorithms::only(Algorithm::Rs256),
        TokenType::AccessToken,
    );
    // 旧: TenantGateConfig::from_jwks_json(&jwks_json)?
    let config = TenantGateConfig::from_jwks_json(&jwks_json, policy)?;
    // 旧: TenantGateConfig::new(shared_jwks)  ->  new(shared_key_set, policy)
    ```
  - 公開パスの対応: `jwks::{JwksKeySet, SharedJwks, JwksError}` は
    `jwt::{KeySet, SharedKeySet, JwksError}`、`TokenError` は `AuthError`
    （`Jwt(VerifyError)` と `MissingOrgId` の 2 変種）、`Claims` は `jwt::Claims`
    （`TenantClaims::claims()` で参照）へ移りました。`jwt::verify_token` は削除しました
    （`jwt::verify` はポリシーと現在時刻を取ります）。`Authenticator::new` は
    `(SharedKeySet, JwtPolicy)` を取る公開コンストラクタになり、`authenticate` は
    `TenantClaims`（`org_id()` / `claims()`）を返します。
  - トークンに必要なクレーム: ヘッダ `typ` は `at+jwt`（`application/at+jwt` も可、
    大文字小文字は区別しない）が必須です。payload は `iss`（ポリシーと完全一致）・
    `aud`（ポリシーのいずれかと一致、文字列でも配列でも可）・`exp` が必須で、`org_id` も
    引き続き必須です。`nbf` があれば検証し、`crit` ヘッダがあれば拒否します。`kid` は
    256 バイトまでです。ES256 はポリシーの許可リストに入れたときだけ受理します。
  - JWKS の扱い: 同じ `kid` の鍵を 3 件まで許すようにし（ローテーション用）、
    `DuplicateKeyId` は廃止しました。採用候補（RSA / EC P-256）の鍵に `kid` や `alg`
    がない場合、`kty` と `alg` が合わない場合、秘密鍵成分・`oct`・`alg: none` / HS 系が
    ある場合は文書ごと拒否します。**`alg` を持たない RSA JWK は旧実装では採用されて
    いましたが、新実装では文書ごと拒否されます。** 発行元の JWKS に `"alg": "RS256"` を
    付けてください。未対応の方式（EdDSA 等）は読み飛ばします。
  - 401 / 403 の判定・応答本文は変わりません（`org_id` の欠落・空は 403、それ以外の
    検証失敗は 401）。
  - リリース順の注意: `fandhe-backend-plugin-jwt` の暫定の `publish = false` は
    #822（公開準備）で解除済みです。`fandhe-backend-plugin-hub-wiring` が依存するため、
    0.5.0 で 2 クレートを同時に初公開しました。

### Changed

- `fandhe-backend-plugin-compression` / `fandhe-backend-plugin-cors`: `Vary: Accept-Encoding` /
  `Vary: Origin` の付与を `fandhe-backend-http` の `Response::with_vary` へ移しました
  （イシュー #830）。2 行目以降の `Vary` 行にあるトークンと `Vary: *` を考慮するため、
  行が重複せず、`Vary: *` の応答には足さなくなりました。公開 API は変わらず、破壊的変更では
  ありません。

### Added

- `fandhe-backend-http`: 同一オリジンに限るリダイレクト先の検証済み型
  `location::SameOriginLocation`（と sans-IO 検証関数 `validate_same_origin_location`、
  `#[non_exhaustive]` のエラー型 `SameOriginLocationError`）と、POST 後の 303 を組み立てる
  `Response::see_other` を追加しました（イシュー #828）。空・`/` 始まりでない値・`//`・`/\`・
  `\`・制御文字（HTAB 含む）を構築時に拒否し、percent デコード・正規化は行いません
  （`%2F` / `%5C` は不透明なバイトとして受理）。既存の `Response::redirect` の挙動は
  変わりません。fuzz target `same_origin_location` を追加しました。
- `fandhe-backend-http`: `Response::with_vary` と `Response::with_no_store` を追加しました
  （イシュー #829）。`with_vary` はすべての `Vary` 行と `Vary: *` を考慮し、大文字小文字を
  区別せず重複なくトークンを新しい行として足します。`with_no_store` は `Cache-Control:
  no-store` を何度呼んでも 1 つだけ付けます。`Set-Cookie` を含む応答へは自動では付けず、
  doc で `with_no_store` の併用を推奨します。
- `fandhe-backend-plugin-csrf`: CSRF 検査ゲートのクレートを新設しました（REQ-17、0.5.0 で
  初公開）。`CsrfGate`（`RequestGate` 実装）を `CsrfGate::builder()` /
  `CsrfGateBuilder`（`allow_origin`・`exempt_path`・`build`）で構築します。`GET`・`HEAD`・
  `OPTIONS` 以外の要求は、`Sec-Fetch-Site` が `same-origin` / `none` のときだけ許可し、
  このヘッダが無いときは `Origin` が許可リストとバイト完全一致のときだけ許可します。
  両ヘッダとも無い要求、`Origin: null`、重複ヘッダは拒否します。除外パスは完全一致のみです。
  拒否は本文なし・理由なしの `403` で、ヘッダ値を反映しません。構築時の不備は
  `CsrfConfigError` で返し、上限定数 `MAX_ALLOWED_ORIGINS` / `MAX_EXEMPT_PATHS` /
  `MAX_ENTRY_LEN` を公開します。外部依存はなく、Gate 型のため core の feature は持たず、
  `Server::gate` で登録します。Cookie 認証の画面では CSRF ゲートを認証ゲートより先に登録する
  ことを推奨します（設計は
  [`docs/design/plugin-boundary.md`](docs/design/plugin-boundary.md) 5.6.6 節）。
- `fandhe-backend-plugin-jwt`: 汎用 JWT 検証クレートを新設しました（REQ-16、0.5.0 で
  初公開）。RS256・ES256 の検証（`JwtPolicy` で `iss`・`aud`・`typ`・許可 `alg` を必須とし、
  `none`・HS 系は型として表現不能）、JWKS 鍵集合（`KeySet` / `SharedKeySet`）、
  `verify`、検証結果キャッシュ付き `JwtAuthenticator`、`RequestGate` 実装 `JwtGate`、
  未知 `kid` の通知口 `UnknownKeyNotifier` を提供します。Gate 型のため core の feature は
  なく、`Server::gate` で登録します（設計は
  [`docs/design/jwt-verify-plugin.md`](docs/design/jwt-verify-plugin.md)）。
- `fandhe-backend-http`: `SetCookie::host_prefixed` / `SetCookie::secure_prefixed` を追加しました。
- `fandhe-backend-http`: セッション Cookie 用に `SetCookie::session` / `session_with` / `session_removal` /
  `session_removal_with` と `SessionSameSite`（`Lax` / `Strict` のみ）、`CookieError::SessionSameSiteNone` を
  追加しました（イシュー #827）。`HttpOnly`・`Secure`・`SameSite=Lax`・`Path=/` を既定で付与し、削除用は
  同じ属性に `Max-Age=0` を加えます。`__Host-` 名とも組み合わせられます（必須ではありません）。
- `fandhe-backend-http`: `FormError` に `IntoResponse` と `From<FormError> for HttpError` を追加し、
  上限超過（`BodyTooLong`・`TooManyPairs`）を 413、UTF-8 不正・percent-decode 失敗
  （`InvalidUtf8Body`・`Decode`）を 400 の固定メッセージ応答に対応づけました。あわせて上限を
  引数で渡す `form::parse_form_with_limit` と `form::FormLimits` を追加しました（イシュー #831）。
  既定値（8 KiB・256 組）と `parse_form` の挙動は変わりません。
- `fandhe-backend-plugin-hub-wiring`: `jwt`（`fandhe-backend-plugin-jwt` 全体の再エクスポート）、
  `AuthError` / `TenantClaims` / `HubClaims`、`Authenticator::from_jwt` を追加しました。

### Removed

- `fandhe-backend-plugin-hub-wiring`: 独自の JWT / JWKS 検証実装（`jwt.rs`・`jwks.rs`・
  検証結果キャッシュ）を削除し、`fandhe-backend-plugin-jwt` への依存に置き換えました
  （上記 BREAKING CHANGES 参照）。

## [0.4.2] - 2026-09-28

公開対象 13 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.6 節）。
実 publish（`v0.4.2` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-09-28 に実施完了（release run 36455715959、13 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.6 節・8 節チェックリスト参照）。

BREAKING CHANGE はありません（後方互換な API 追加・非破壊修正のみ。バージョン方針は
`docs/design/ws-connection-context-and-close.md` 7 節）。

### Added

- `fandhe-backend-core`: ライブラリ内部の実行時診断（accept 失敗・
  TCP_NODELAY 設定失敗・graceful shutdown / rebind の grace 超過強制クローズの
  4 箇所）を、利用側で差し替え可能な診断シンクへ移行しました。新規 trait
  `Diagnostics`・イベント型 `DiagnosticEvent`（`#[non_exhaustive]`）・既定
  シンク `StderrDiagnostics` を追加し、`Server::diagnostics(sink)` で登録
  できます。未登録時（既定）は `StderrDiagnostics` が使われ、現行の
  `eprintln!` 出力と文言・接頭辞・出力先（stderr）が完全互換です。クロージャを
  そのまま登録できる blanket impl があるため、
  `Server::new().diagnostics(|_event: &DiagnosticEvent<'_>| {})` の 1 行で
  出力を抑止したり、`tracing::warn!` 等へ転送する独自シンクを書いたりできます
  （引数の型注釈は必須で、`|_| {}` のみでは HRTB が絡み型推論に失敗しコンパイル
  が通りません。新規外部依存の追加なし、`tracing` feature とは無関係。
  設計は
  [`docs/design/diagnostics-sink.md`](docs/design/diagnostics-sink.md)、
  イシュー [#720](https://github.com/Fandhe-AI/fandhe-backend/issues/720)）。
  挙動変更として、最終 graceful shutdown・rebind 旧世代 drain の grace 超過
  強制クローズ 2 箇所は、通知（診断シンクへの `report` 呼び出し）を強制
  クローズの完了**後**に行うよう順序を入れ替えています（利用側シンクの異常・
  遅延がフェイルクローズを妨げないため。既定シンクでは出力順序が反転しても
  外部から観測可能な違いはほぼありません）。
- `fandhe-backend-core`: `Middleware` に新規メソッド `on_response_with_status`
  を追加しました。レスポンス送出後の観測フックからクライアントへ**実際に
  送出したステータスコード**（`Interceptor::map_response` 等のレスポンス
  改変シーム適用後の最終値）を参照できます。既定実装は `on_response` へ
  委譲するため、`on_response` だけを実装した既存コードは変更なしにそのまま
  動作します（コアは新フックのみを呼び出す非破壊追加。既存の必須メソッド
  `on_response` にも既定実装（no-op）を付与しました）。ステータス付き
  アクセスログ（`GET /path 200 3ms` 等）が必要な実装は本メソッドを override
  してください（イシュー
  [#721](https://github.com/Fandhe-AI/fandhe-backend/issues/721)）。
- `fandhe-backend-routes`: 独立に組み立てた複数の `Router` を 1 つに合成する
  `Router::merge` を追加しました。重複するルート登録（静的ルートの
  `(method, path)` 完全一致、パラメータルートの method 一致 + セグメント形状
  等価、両方への `fallback`/`fallback_with`・`options_fallback` 登録）は
  黙って上書きせず `RouterMergeError` でフェイルクローズに検出します
  （意図しないハンドラの差し替え防止、OWASP A01）。合成後のパラメータルートの
  登録順は self が先・other が後（`Vec::extend`）。衝突しない部分的な重なりは
  既存の優先順位（静的 → パラメータ、パラメータは登録順）がそのまま適用され、
  `route`/`route_param` 単体の「同一 `Router` 内での再登録」の既存意味論
  （`route` は後勝ち、`route_param` は登録順の先勝ち）は変わりません
  （イシュー [#722](https://github.com/Fandhe-AI/fandhe-backend/issues/722)）。
- `fandhe-backend-plugin-websocket`: ハンドシェイクの受理判定フック
  `WebSocketConfig::with_handshake_check`（新規 trait `WsHandshakeCheck`・
  コンテキスト型 `WsHandshakeContext`）を追加しました。RFC 6455 検証を通過した
  upgrade 要求について 101 応答の送出前に一度だけ同期で評価し、`{name}` パス
  パラメータ（`with_path_pattern` 由来）・リクエストヘッダ・接続元アドレス
  （`handle_upgrade_with_peer_addr` 由来、イシュー
  [#728](https://github.com/Fandhe-AI/fandhe-backend/issues/728)）を参照できます。
  拒否する場合はフックが返す `Response` を送出し upgrade しません（1xx/2xx・
  304・`0..=99`/`600` 以上のステータスはフェイルクローズに `400 Bad Request`
  へ正規化します）。`RequestGate`
  拡張点はパスパラメータを持たないため、それを代替する
  `plugin-websocket` 内蔵の拒否経路として設計しました（コア拡張点は増やさない。
  `WsError` への variant 追加は破壊的変更になるため行わず、戻り値は拒否時も
  `Ok(())`）。未登録時（既定）は挙動が変わりません（後方互換追加。設計は
  `docs/design/ws-connection-context-and-close.md` 16 節、イシュー
  [#716](https://github.com/Fandhe-AI/fandhe-backend/issues/716)）。
- `fandhe-backend-plugin-websocket`: 接続コンテキスト（`WsOpenContext` /
  `WsConnContext`）から、接続元アドレス・主要リクエストヘッダ（`Host` /
  `Origin` / `User-Agent`）・query 文字列を参照できるようにしました。両型へ
  `host()` / `origin()` / `user_agent()` / `query()` アクセサを追加し、
  `WsConnContext` には新たに `peer_addr()` も追加しています（`WsOpenContext::
  peer_addr()` と同じ値を返す）。固定 5 項目（`peer_addr`/`host`/`origin`/
  `user_agent`/`query`）のみを保持する許可リスト方式で、任意のヘッダを
  取得する汎用アクセサは設けていません。ヘッダ値は 1024 バイト、query は
  2048 バイトを上限とし、**超過した値は切り詰めずに `None`** にします
  （フェイルクローズ。切り詰めると `Host`/`Origin` の許可リスト照合が
  部分一致でバイパスされうるため）。2 つのコンテキストは同一の内部値を
  `Arc` 共有するため、値の抽出は 1 接続あたり 1 回だけです。新しい値は
  いずれもクライアントの申告値（`peer_addr` を除く）または機密混入の懸念が
  あるため `Debug` 出力には含めません（`WsOpenContext`/`WsConnContext`
  いずれも既存の `finish_non_exhaustive()` を維持）。非破壊追加（既存の
  `on_open`/`on_message_with_ctx`/`on_close` 実装は無変更で動作します）。
  設計は `docs/design/ws-connection-context-and-close.md` 16 節、イシュー
  [#717](https://github.com/Fandhe-AI/fandhe-backend/issues/717)。
- `fandhe-backend-plugin-websocket`: `on_open` から接続元の実 peer address を
  参照できるようにしました。新関数 `handle_upgrade_with_peer_addr`
  （`handle_upgrade` の 5 引数に `peer_addr: Option<std::net::SocketAddr>` を
  追加した非破壊追加）と `WsOpenContext::peer_addr()` アクセサを追加し、
  コア（`fandhe-backend-core`）は accept したソケットの実 peer address
  （`RequestGate::check` へ渡す `GateContext::peer_addr` と同一由来、イシュー
  [#486](https://github.com/Fandhe-AI/fandhe-backend/issues/486)）を Upgrade
  委譲経路へもそのまま渡すようになりました。既存 `handle_upgrade`（5 引数）は
  `peer_addr: None` で本関数へ委譲する薄いラッパーとして残り、公開シグネチャは
  無変更です。`tokio::io::duplex` 等の非ソケット経路、または `peer_addr` を
  渡さない旧 API からの呼び出しでは常に `None`（`GateContext::peer_addr` と
  同型のフェイルクローズ契約）。接続元アドレスは偽装できない値ですが PII に
  近い情報のため、`WsOpenContext` の `Debug` 出力には含めません
  （設計は `docs/design/ws-connection-context-and-close.md` 15 節、イシュー
  [#728](https://github.com/Fandhe-AI/fandhe-backend/issues/728)）。
- `fandhe-backend-plugin-websocket`: サーバー起点の Ping と Pong 期限による死活監視
  `WebSocketConfig::with_ping_interval(interval, pong_timeout)`（既定は無効、
  `interval`/`pong_timeout` に `Duration::ZERO` を指定すると `PingIntervalError`
  で構築時に拒否）を追加しました。有効化すると `interval` ごとにサーバーから
  `Message::Ping` を送出し、送出時点から `pong_timeout` 以内にクライアントの
  Pong が届かない接続を `CloseReason::PongTimeout`（非破壊追加の新規 variant）
  で切断します。`idle_timeout` はクライアントからの受信でのみリセットされ
  サーバー起点の送出ではリセットしないため、サーバー起点 push を受けている
  だけの受信専用クライアント（例: CDP 互換サーバー相手の Playwright/Puppeteer）
  は `idle_timeout` だけでは死活監視できず、本設定が必要になります。
  期限切れの判定は受信待ちで読めるフレームがなくなった時点で行うため、
  期限を過ぎても届いているフレームは先に読んで処理し、その中の Pong も
  有効として扱います（Pong を返さない対向も、フレームが途切れず届いている
  間は切断しません）。1 回の送出（Ping・Reply・
  outbound push 等）がその開始時刻から `pong_timeout` を超えてブロックした
  場合も同じ `CloseReason::PongTimeout` で終了します。
  `without_ping_interval()` で明示的に無効へ戻せます。既存の設定・挙動は
  無変更のまま動作します（後方互換。設計は本ファイル・
  `docs/api/plugin-config-api.md`、イシュー
  [#713](https://github.com/Fandhe-AI/fandhe-backend/issues/713)、親
  [#712](https://github.com/Fandhe-AI/fandhe-backend/issues/712)）。
- `fandhe-backend-plugin-websocket`: `on_message` 処理中に接続 ID・接続コンテキスト
  を参照できるようにしました。プロセス内で一意な接続識別子 `WsConnId`、接続単位の
  コンテキスト `WsConnContext`（`conn_id()` / `sender()` / `param()` / `params()`）、
  `WsOpenContext::conn_id` を追加し、`WsMessageHandler` に provided メソッド
  `on_message_with_ctx`（既定実装は既存の `on_message` へ委譲）を追加しました。
  既存の `on_message` のみを実装したハンドラは無変更のままコンパイル・動作します
  （後方互換。設計は `docs/design/ws-connection-context-and-close.md`、イシュー
  [#704](https://github.com/Fandhe-AI/fandhe-backend/issues/704)、親
  [#702](https://github.com/Fandhe-AI/fandhe-backend/issues/702)）。
- `fandhe-backend-plugin-websocket`: セッション終了理由の型
  `handler::CloseReason`（`ClientClose` / `Eof` / `IdleTimeout` / `Cancelled` /
  `HandlerClose` / `MessageTooLarge` / `Failed(FailureKind)`）と
  `handler::FailureKind`（`Io` / `Protocol` / `Handler`）を追加し、
  セッション内部（`run_session_inner`）が全終了経路ごとに終了理由を算出する
  ようにしました。いずれも `#[non_exhaustive]` で、クライアント入力の
  payload は保持しません（設計は
  `docs/design/ws-connection-context-and-close.md` 4 節、イシュー
  [#726](https://github.com/Fandhe-AI/fandhe-backend/issues/726)、親
  [#705](https://github.com/Fandhe-AI/fandhe-backend/issues/705)）
- `fandhe-backend-plugin-websocket`: 切断通知フック `WsMessageHandler::
  on_close(&self, ctx: &WsConnContext, reason: CloseReason)`（既定 no-op）を
  追加しました。`on_open` が呼ばれた接続についてのみ、終了経路を問わず
  セッション終了時にちょうど 1 回呼ばれます（ハンドシェイク検証失敗・101
  送出前キャンセルでは `on_open` 同様呼ばれない、フェイルクローズの対称性）。
  既存の `on_message`/`on_open` のみを実装したハンドラは無変更のまま
  コンパイル・動作します（後方互換。設計は
  `docs/design/ws-connection-context-and-close.md` 4 節・9 節、イシュー
  [#729](https://github.com/Fandhe-AI/fandhe-backend/issues/729)、親
  [#705](https://github.com/Fandhe-AI/fandhe-backend/issues/705)）
- `fandhe-backend-plugin-websocket`: `WsSender::closed()`（切断まで待つ非同期
  メソッド）と `WsSender::is_closed()`（同期判定）を追加しました。`on_close`
  を使わない最小限の代替として、セッションの切断を待つ・判定する手段を
  提供します。clone した `WsSender` でも同じ時点で切断を観測します。
  ハンドラ本体（`on_message`/`on_message_with_ctx`）の中で `closed()` を
  インライン `await` すると自己デッドロックするため、`on_open` 等から
  `tokio::spawn` した別タスクでのみ使う契約です（イシュー
  [#727](https://github.com/Fandhe-AI/fandhe-backend/issues/727)、親
  [#705](https://github.com/Fandhe-AI/fandhe-backend/issues/705)）
- `fandhe-backend-plugin-websocket`: `WsSender::close(code, reason)` を
  追加しました。`on_message` の戻り値 `WsOutcome::Close` とは異なり、
  `on_open` から `spawn` したタスク等、ハンドラの外からも任意のタイミングで
  サーバー起点の Close ハンドシェイクを開始できます。close 呼び出し前に
  `send` が `Ok` を返した push メッセージは Close フレームより先に送出される
  順序保証を持ちます（内部の送信キューへ単一の bounded mpsc として直列に流す
  ことで FIFO 特性のみで保証。`close_grace` 超過・世代キャンセル・idle
  timeout・送出失敗で打ち切られた場合は、残りの push と Close フレームを
  送らずに終了します）。close 後の `send`/`WsSender::is_closed()` は他の
  終了経路と同様の挙動を返します。close code の RFC 6455 7.4 節・IANA 登録に
  基づく検証（`1000..=1003`・`1007..=1009`・`1011..=1014`・`3000..=4999` のみ
  許可。`1010` はクライアント専用のため拒否）・reason の
  123 バイト上限検証に
  失敗した場合、または既に close 済み・セッション終了済みの場合は
  `WsCloseError`（`InvalidCode` / `ReasonTooLong` / `Closed`、
  `#[non_exhaustive]`）を返します。終了理由 `CloseReason` に variant
  `SenderClose` を追加しました（非破壊。設計は
  `docs/design/ws-connection-context-and-close.md`、イシュー
  [#710](https://github.com/Fandhe-AI/fandhe-backend/issues/710)、親
  [#708](https://github.com/Fandhe-AI/fandhe-backend/issues/708)）
- `fandhe-backend-plugin-websocket`: `WebSocketConfig::with_outbound_capacity`
  で送信キュー（`WsSender`）の容量を接続ごとに指定できるようにしました
  （既定は変わらず 8）。0 は `OutboundCapacityError::Zero`、上限
  `MAX_OUTBOUND_CAPACITY`（4096）を超える値は `OutboundCapacityError::TooLarge`
  を返し、`tokio::sync::mpsc::channel` がライブラリ境界で panic する余地を
  構築時に排除します。あわせて `WsSender::try_send` を追加しました。
  `WsSender::send` とは異なり満杯でも `.await` で待たず、送信キューが
  「満杯（`WsTrySendError::Full`）」か「セッション終了・close 確定済み
  （`WsTrySendError::Closed`）」かを区別して即座に返します。いずれの
  variant も送れなかった `WsMessage` をそのまま保持し、呼び出し側が
  再試行・破棄を選べます（`into_inner()`/`is_full()`/`is_closed()`）。
  順序保証・push の消化契約は `WsSender::send` と同一です（イシュー
  [#709](https://github.com/Fandhe-AI/fandhe-backend/issues/709)、親
  [#708](https://github.com/Fandhe-AI/fandhe-backend/issues/708)）
- `fandhe-backend-plugin-websocket`: クレートルートに型エイリアス `BoxFuture`
  （`Pin<Box<dyn Future<Output = T> + Send + 'a>>`）を公開しました。
  `WsMessageHandler` の実装で `futures-util` へ直接依存せずに戻り値の型を
  書けます。`futures_util::future::BoxFuture` と同一の型のため、既存の
  書き方のハンドラも無変更のままコンパイル・動作します（イシュー
  [#723](https://github.com/Fandhe-AI/fandhe-backend/issues/723)、PR
  [#745](https://github.com/Fandhe-AI/fandhe-backend/pull/745)）

### Fixed

- `fandhe-backend-plugin-websocket`: 受信メッセージ/フレームが
  `WebSocketConfig::max_message_size` / `max_frame_size` を超えたとき、
  Close フレームを送らずに接続を drop していた不具合を修正しました。
  現在は RFC 6455 7.4.1 節の close code 1009（Message Too Big）・固定
  reason `"message too big"` を送出してから閉じます（利用側は理由のない
  異常切断ではなく 1009 を観測できます）。frame サイズ上限超過時は
  送信途中の巨大 payload がソケットに残りうるため、Close 送出後に生
  ストリームの半閉鎖（FIN）+ 有界な読み捨て（`close_grace` で有界化、
  固定長バッファで蓄積しない）を行い、カーネルの RST で Close 1009 が
  失われるのを避けます。上限超過メッセージがハンドラへ到達しない
  既存の DoS 対策・サーバー側の戻り値
  （`Err(WsError::Protocol(tungstenite::Error::Capacity(_)))`）は
  変わりません（イシュー
  [#719](https://github.com/Fandhe-AI/fandhe-backend/issues/719)）
- `fandhe-backend-plugin-websocket`: `WsMessageHandler::on_message`（および
  `on_message_with_ctx`）実行中に `WsSender::send` を送信キュー容量
  （`DEFAULT_OUTBOUND_CAPACITY = 8`）を超える回数呼ぶとデッドロックする不具合を
  修正しました。ハンドラ実行中も outbound を cancel（最優先）→ (ハンドラ完了 |
  outbound 到着) の順で消化する内側 race ループを追加し、ハンドラ完了直後・
  返信送出前に既に到着済みの push を排出するようにしました（送出順序の保証・
  不定契約は `crates/plugin-websocket/src/session.rs` モジュール doc
  「ハンドラ実行中の送信キュー消化」節を参照。イシュー
  [#706](https://github.com/Fandhe-AI/fandhe-backend/issues/706)）
- `fandhe-backend-plugin-websocket`: ハンドラが `WsOutcome::Close` を返したとき、
  それまでに `WsSender::send` で送信キューへ積まれていた push を送らずに
  Close していた不具合を修正しました。現在は Close 処理の開始時点で送信キューを
  封鎖し、キュー済みの push を Close フレームより先に送出します（以後の
  `WsSender::send` は `Err` を返します）。flush と Close の送出は全体で
  `WebSocketConfig::close_grace` を上限とし、超過・世代キャンセル・送出失敗で
  打ち切られた場合は残りの push と Close フレームを送らずに終了します
  （二次 DoS 対策。イシュー
  [#711](https://github.com/Fandhe-AI/fandhe-backend/issues/711)、PR
  [#735](https://github.com/Fandhe-AI/fandhe-backend/pull/735)）
- `fandhe-backend-plugin-websocket`: ハンドラが `Err` を返したとき、送信キューを
  封鎖し、`close_grace` を上限にキュー済みの push を送出してから終了するように
  しました（従来は排出せずに即時終了していました）。封鎖前に確定した
  `WsSender::close` があれば、その Close を送り、`on_close` の理由は
  `Failed(Handler)` ではなく `SenderClose` になります。封鎖と同時に、待機中・
  以後の `send`/`close` は `Err` を返します。cancel・idle timeout・クライアント
  Close・EOF・受信/送信エラーの経路でも、受信側を手放した後に `send`/`close` が
  `Ok` を返す（値が黙って捨てられる）ことはなくなりました（これらの経路は
  従来どおりキュー済みの push を送出しません）。`WsOutcome::Reply`
  を返した場合の排出は送信キュー容量回までに制限します。また、`WsSender::close`
  を呼ぶと、呼び出しを確定前に取り下げない限り、クライアントが受信を止めていても
  （送信キューが満杯で close がまだ確定できない場合も）、要求の観測（通常は
  呼び出しの直後）から `close_grace`
  以内に Close ハンドシェイクを終えるか接続を打ち切ります。その間に世代
  キャンセル・idle timeout が先に発火した場合は、その経路の契約（発火時点から
  `close_grace`）に従います（close を要求していない間の push の送出には従来どおり
  期限を設けません）。ハンドラの戻り値は、セッションが
  その送出直前に送信キューと同じロックで close の確定を判定する時点より前に
  `WsSender::close` が確定していれば、ハンドラの実行中か完了後の送信キュー排出中
  かを問わず破棄します（判定より後に確定した場合、`Reply` は Close より先に
  送出されえます）。イシュー
  [#710](https://github.com/Fandhe-AI/fandhe-backend/issues/710)

## [0.4.1] - 2026-09-26

公開対象 13 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.5 節）。
実 publish（`v0.4.1` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-09-26 に実施完了（release run 36232494978、13 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.5 節・8 節チェックリスト参照）。

BREAKING CHANGE はありません（後方互換な API 追加とセキュリティ修正のみ）。

### Added

- `fandhe-backend-plugin-websocket`: サーバー起点で任意タイミングにメッセージを
  push できる送信ハンドル `WsSender` を追加しました。`run_session` の受信ループへ
  bounded mpsc の outbound チャネルを合流させ、cancel（最優先）→
  （クライアント受信 or アイドル期限）→ outbound（push）の優先順で処理します
  （イシュー [#670](https://github.com/Fandhe-AI/fandhe-backend/issues/670)、PR
  [#682](https://github.com/Fandhe-AI/fandhe-backend/pull/682)）
- `fandhe-backend-plugin-websocket`: `WsMessageHandler::on_open`（既定 no-op）と
  `WsOpenContext` を追加し、101 応答送出成功後に `WsSender` をハンドラへ渡す経路を
  確立しました（ハンドシェイク失敗・101 送出前キャンセルでは呼ばれないフェイル
  クローズ契約。チャネル容量は `handler::DEFAULT_OUTBOUND_CAPACITY = 8` 固定、
  イシュー [#671](https://github.com/Fandhe-AI/fandhe-backend/issues/671)、PR
  [#684](https://github.com/Fandhe-AI/fandhe-backend/pull/684)）
- `fandhe-backend-plugin-websocket`: `WebSocketConfig::with_path_pattern` +
  `pattern::PathPattern` により `{name}` パスパラメータ付きパターン登録・
  マッチングに対応しました（CDP 互換サーバーの `/devtools/page/{id}` 等、イシュー
  [#675](https://github.com/Fandhe-AI/fandhe-backend/issues/675)、PR
  [#683](https://github.com/Fandhe-AI/fandhe-backend/pull/683)）
- `fandhe-backend-plugin-websocket`: `WsOpenContext::param` / `params`
  （非デコード契約、`Debug` 出力には含めない）で、`with_path_pattern` が抽出した
  パスパラメータを `on_open` ハンドラから読めるようにしました。完全一致パスのみの
  設定では従来どおりパラメータは空です（イシュー
  [#676](https://github.com/Fandhe-AI/fandhe-backend/issues/676)、PR
  [#687](https://github.com/Fandhe-AI/fandhe-backend/pull/687)）

上記 4 件に伴い、`fandhe-backend-plugin-websocket` の `tokio` feature へ
`sync`（bounded mpsc 用）を追加しました（`io-util` / `time` / `sync` の 3 つ、
新規クレート増分なし）。

### Security

- `fandhe-backend-plugin-static`: URL セグメントの字句検証で `:` を拒否し、
  Windows のドライブ相対パスへの迂回と NTFS ADS 構文を遮断しました
  （`is_safe_segment` / `is_safe_segment_relaxed`）。あわせて `canonicalize` 後の
  実パスを root 配下で再検証する `resolved_path_is_safe` を追加し、8.3 短縮
  ファイル名エイリアスによるドットファイル保護のバイパスも防ぎます。二層防御が
  3 OS（`ubuntu-latest` / `macos-latest` / `windows-latest`）で一貫して機能する
  ことをテストで確認済みです（本番コードは元々 `cfg(unix)` 非依存。イシュー
  [#680](https://github.com/Fandhe-AI/fandhe-backend/issues/680)、PR
  [#689](https://github.com/Fandhe-AI/fandhe-backend/pull/689)）

## [0.4.0] - 2026-08-13

公開対象 13 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.4 節）。
実 publish（`v0.4.0` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-08-13 に実施完了（release run 31681376502、13 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.4 節・8 節チェックリスト参照）。

### BREAKING CHANGES

1. **`fandhe-backend-http`**: `RequestHead` の `method` / `target` フィールドを
   `pub String` から非公開へ変更し、`RequestHead::method()` /
   `RequestHead::target()` の `&str` を返すアクセサ経由でのみ取得する契約に
   しました（イシュー
   [#591](https://github.com/Fandhe-AI/fandhe-backend/issues/591)、性能改善
   ツリー [#579](https://github.com/Fandhe-AI/fandhe-backend/issues/579)
   Phase 3。設計は
   [`docs/design/zero-copy-request-head.md`](docs/design/zero-copy-request-head.md)）。
   内部表現をヘッド部 1 個の所有バッファ（`Box<str>`）+ 各フィールドを
   `Range<usize>` として保持する方式へ変更し、1 リクエストあたりの追加
   ヒープアロケーションをヘッダ本数 N に依存しない定数個（`buf` 1 +
   `headers` 1）へ削減しています。`version` は `Copy` 型で alloc 削減の
   動機がないため引き続き `pub` のまま維持します。
   - **移行手順**: `head.method` / `head.target` によるフィールド直接
     アクセスは全てコンパイルエラーになります。`head.method()` /
     `head.target()`（いずれも `&str` を返す）へ書き換えてください。
     `String` を要する箇所（所有権が必要な場合等）は `head.method()
     .to_owned()` のように明示的に変換してください。値の意味・検証内容
     （RFC 9110 tchar トークン検証・制御文字非許可等）に変更はありません。
   - **互換性方針**: 本変更は `fandhe-backend-http` の 0.x 系における
     破壊的変更として次回 lockstep バンプ（マイナーバージョン、
     `docs/design/crates-io-release.md` 7 節）で 13 クレート一斉に反映
     します。crates.io 公開済みバージョンからの更新時は上記移行手順に
     従ってビルドエラーを解消してください。
   - **拡張点 trait への影響なし**（イシュー
     [#592](https://github.com/Fandhe-AI/fandhe-backend/issues/592)）: 4 拡張点
     trait（`Middleware` / `UpgradeHandler` / `RequestGate` / `Interceptor`）
     および `Handler::handle` / `Handler::handle_streaming` は、いずれも
     引数が `&RequestHead`（共有参照）のままでシグネチャ変更はありません。
     これら trait を実装するプラグイン・利用者コードは、実装本体内で
     `head.method` / `head.target` を直接参照している箇所のみ
     `head.method()` / `head.target()` へ書き換えれば移行が完了します
     （workspace 内 core/routes/plugin-\* クレートの追随は
     [#602](https://github.com/Fandhe-AI/fandhe-backend/pull/602) で先行実施
     済み。詳細な棚卸し結果は
     [`docs/design/zero-copy-request-head.md`](docs/design/zero-copy-request-head.md)
     の「#592 実施記録」節を参照）。

### Docs

- **`fandhe-backend-core`**: `BoundServer::run_until`（最終 graceful shutdown）
  および `RebindHandle::rebind`（旧世代 drain）における idle keep-alive 接続
  の扱いをリファレンスへ明記しました（イシュー
  [#518](https://github.com/Fandhe-AI/fandhe-backend/issues/518)）。挙動の
  変更はなく、#313 実装当初から一貫していた既存挙動を**公開契約**として
  明文化したものです：drain 開始を理由に idle keep-alive 接続を即座には
  閉じない・grace 期限内に処理が完了する範囲で後続リクエストを受理・完走し
  `Connection: close` を伴って応答する（grace 超過時は強制クローズが優先し
  処理途中でも abort されうる）・Upgrade リクエストは 503 で拒否される・
  接続は grace + ε 以内に必ず閉じる、の 4 点。詳細・判断根拠は
  [`docs/design/graceful-shutdown.md`](docs/design/graceful-shutdown.md) 7.2 節、
  rebind 経由の同一契約は
  [`docs/design/rebind.md`](docs/design/rebind.md) 5.6 節、利用者向け解説は
  [`docs/guide/graceful-shutdown.md`](docs/guide/graceful-shutdown.md) を参照してください。

## [0.3.0] - 2026-08-05

公開対象 13 クレートを lockstep バンプ（`docs/design/crates-io-release.md` 7.3 節）。
実 publish（`v0.3.0` タグ push → verify → dry-run → GitHub Environments
`crates-io-release` の required reviewers 承認 → `cargo publish --workspace`）は
2026-08-05 に実施完了（release run 31012481870、13 クレートすべてが crates.io
インデックスへ反映されたことを確認済み。詳細は
[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md) 7.3 節・8 節チェックリスト参照）。

### BREAKING CHANGES

1. **`fandhe-backend-core`**: `RequestGate::check` のシグネチャへ `ctx: &GateContext`
   引数を追加しました（イシュー
   [#486](https://github.com/Fandhe-AI/fandhe-backend/issues/486)）。
   `GateContext::peer_addr()` で accept したソケットの実 peer address を
   `RequestGate` 実装から参照できるようになります（`X-Forwarded-For` 等の
   偽装可能なヘッダとは別物で、実 TCP 接続の peer を運びます）。
   - **移行手順**: 既存の `fn check(&self, head: &RequestHead) -> GateOutcome` を
     `fn check(&self, head: &RequestHead, _ctx: &GateContext) -> GateOutcome`
     へ書き換えるだけで従来どおり動作します。peer address に基づく判定
     （CIDR 照合等）を追加したい実装は `ctx.peer_addr()` を参照してください。
     `tokio::io::duplex` 等の非ソケット経路（`handle_connection`）では常に
     `None` になるため、peer addr を判定に必須とする実装は `None` の場合に
     必ず `GateOutcome::Reject` を返してください（フェイルクローズ、
     `GateContext` の doc を参照）。実 peer address を注入したい呼び出し元は
     新設の `handle_connection_with_peer_addr` を使ってください。
2. **`fandhe-backend-plugin-websocket`**: `handle_upgrade` のシグネチャへ
   キャンセル `Future` 引数 `cancel: C where C: Future<Output = ()>` を
   追加しました（イシュー
   [#492](https://github.com/Fandhe-AI/fandhe-backend/issues/492)、設計は
   [#490](https://github.com/Fandhe-AI/fandhe-backend/issues/490)・
   `docs/design/ws-cancellation-propagation.md`）。コア（`fandhe-backend-core`）
   の `UpgradeHandler` 経由の呼び出しは自動的に世代キャンセルシグナルを渡す
   ため影響を受けません。`handle_upgrade` を直接呼び出しているコード
   （テスト等）が対象です。
   - **移行手順**: キャンセル不要な呼び出しは第 5 引数に
     `std::future::pending::<()>()` を渡してください（従来と同じ「キャンセル
     されない」挙動になります）。キャンセル発火時は、ハンドシェイク開始前
     なら 101 応答を送出せず終了、セッション確立後なら正常な Close
     ハンドシェイク（close code 1001 Going Away・固定 reason）を送出し、
     応答（または EOF）を最大 `WebSocketConfig::close_grace`（既定 10 秒、
     イシュー [#500](https://github.com/Fandhe-AI/fandhe-backend/issues/500)
     でビルダー設定可能化）待ってから終了します。

### Changed

- `fandhe-backend-plugin-websocket`: `handle_upgrade` のキャンセル `Future`
  （イシュー [#492](https://github.com/Fandhe-AI/fandhe-backend/issues/492)）
  の適用範囲を、受信待ちだけでなくユーザーハンドラ（`WsMessageHandler::
  on_message`）実行中・`WsOutcome::Reply`/`WsOutcome::Close` の送出中にも
  拡大し、即座に打ち切って正常な Close ハンドシェイク（close code 1001
  Going Away）へ分岐するようにしました（イシュー
  [#499](https://github.com/Fandhe-AI/fandhe-backend/issues/499)、設計は
  `docs/design/ws-cancellation-propagation.md` 10 節）。シグネチャ変更は
  ありません。
  - **移行時の注意（BREAKING CHANGE ではないが挙動変更）**: `on_message` が
    返す `Future` は shutdown・rebind 世代 drain の発火時に**任意の
    `await` 点で drop されうる**契約へ変更されました。中断されると困る
    副作用（完了保証が必要な書き込み等）を伴うハンドラ実装は、当該処理を
    `tokio::spawn` でセッションから切り離してください
    （`WsMessageHandler::on_message` の doc を参照）。

### Added

- `fandhe-backend-plugin-websocket`: `WebSocketConfig::with_close_grace` を
  追加し、キャンセル発火時・アイドルタイムアウト発火時の両経路が共有する
  Close handshake ドレイン猶予（既定 10 秒）を利用者が設定可能にしました
  （イシュー [#500](https://github.com/Fandhe-AI/fandhe-backend/issues/500)）。
  `Duration::ZERO`（即終端）・既定より大きい値も受け付けます（クランプなし。
  DoS 観点の考慮は `WebSocketConfig::close_grace` の doc を参照）。無効化
  （無期限待ち）を許す `Option<Duration>` にはせず、常に有界な `Duration`
  として設計しています（フェイルクローズ）
- `fandhe-backend-core`: 稼働中の `BoundServer` へ listener 差し替え（rebind）を
  指示できる `BoundServer::rebind_handle` / `RebindHandle::rebind` を追加
  （イシュー [#485](https://github.com/Fandhe-AI/fandhe-backend/issues/485)）。
  `rebind()` は呼び出し側で新規 `TcpListener` を bind してから accept ループへ
  差し替えを依頼する構造のため、bind 失敗時は旧 listener・in-flight 接続に
  一切影響しない（fail-closed）。差し替え直前までの「旧世代」接続は
  `Server::shutdown_grace_period` を上限に完走を待ち、超過分は強制クローズする
  （`run_until` 自体はブロックしない、詳細は
  `docs/design/rebind.md` を参照）。`rebind_handle` を一度も呼ばなければ
  `mpsc` チャネルは生成されず、既存の `run()` / `run_until` の挙動は不変
  （pay-for-what-you-use）
- `fandhe-backend-plugin-compression`: `CompressionConfigBuilder::blocking_threshold`
  （既定 64 KiB）を追加し、`apply_compression` を `plan_compression` /
  `compress_body` / `attach_compressed` の 3 関数へ分割公開（イシュー
  [#468](https://github.com/Fandhe-AI/fandhe-backend/issues/468)）
- `fandhe-backend-core`: `UpgradeHandler` 経由で WebSocket へ委譲された接続へ、
  最終 graceful shutdown（#313）・rebind 世代 drain（#485/#488）双方の世代
  キャンセルシグナルを配線しました（イシュー
  [#491](https://github.com/Fandhe-AI/fandhe-backend/issues/491)、設計は
  [#490](https://github.com/Fandhe-AI/fandhe-backend/issues/490)・
  `docs/design/ws-cancellation-propagation.md`）。世代ごとの
  `tokio::sync::watch` チャネルを drain 開始時（最終 shutdown は
  `shutdown_flag` を立てた直後、rebind は背景 drain タスクの冒頭）に 1 回
  発火し、委譲済み WS 専用タスクへ伝播します。新規依存・tokio feature 追加は
  ゼロ（コアの既存 `sync` feature 内で完結、`plugin-websocket` への委譲境界は
  キャンセル `Future` として渡し `sync` feature を要求しない）。
- `fandhe-backend-plugin-websocket`: `handle_upgrade` がキャンセル `Future`
  発火時に正常な Close ハンドシェイク（close code 1001 Going Away → 応答を
  最大 10 秒待つ有界ドレイン）で切断するようになりました（イシュー
  [#492](https://github.com/Fandhe-AI/fandhe-backend/issues/492)）。#491 が
  導入した中間実装（キャンセル発火時に `Future` を drop する TCP
  ハードクローズ）を置き換え、WS プロトコルレベルで正常な切断を行います
  （breaking change、上記 BREAKING CHANGES 節を参照）。両経路（最終
  shutdown・rebind 世代 drain）の end-to-end 検証は、Close に応答しない
  居座りクライアントの有界終端・rebind 反復での permit 単調消費なしを
  含めてイシュー [#493](https://github.com/Fandhe-AI/fandhe-backend/issues/493)
  の統合テスト（`crates/core/tests/ws_cancellation.rs`）が担保します
  （`BoundServer::run_until` / `RebindHandle::rebind` の doc「既知の限界」
  から、解消済みの WS 除外記述も同イシューで更新済み）。
- `fandhe-backend-plugin-webrtc`: `close_active_peers` / `drain_for_shutdown`
  （`drain` モジュール）を追加しました。`WebRtcConfig::registry` 上のアクティブな
  `RTCPeerConnection` を、1 接続あたり有界タイムアウトで明示的に `close()`
  します。`drain_for_shutdown` は加えて `WebRtcConfig::begin_terminal_drain`
  を呼び、以降のシグナリング成功をレジストリへ登録させずフェイルクローズで
  拒否します（イシュー
  [#498](https://github.com/Fandhe-AI/fandhe-backend/issues/498)）。追加のみで
  breaking change ではありません
- `fandhe-backend-core`: WS 委譲タスクの世代キャンセル機構（#489〜#497）を WS
  以外の長時間委譲プラグインへ水平展開する第 1 弾として、`SessionDrain`
  （`webrtc` feature ゲート、`GenerationCancel`/`UpgradeCancel` とは独立した
  新シーム）を追加しました。`Server::webrtc` 登録済みの `WebRtcConfig` へ、
  最終 graceful shutdown（#313）は `crate::plugin::SessionDrain::fire(true)`
  （`drain_for_shutdown` 相当）、rebind 世代 drain（#485/#488）は
  `fire(false)`（`close_active_peers` 相当）を発火します（イシュー
  [#498](https://github.com/Fandhe-AI/fandhe-backend/issues/498)、設計は
  `docs/design/ws-cancellation-propagation.md` 10 節）。棚卸しの結果、他の
  プラグイン（graphql / openapi / cors / compression / static / tracing /
  webrtc-proxy）は展開不要と判断しています（同 10.1 節）。新規依存・tokio
  feature 追加はゼロ

### Changed

- `fandhe-backend-core`: `finalize_response`（非公開シーム）が body 長
  `blocking_threshold` 以上の gzip 圧縮を `tokio::task::spawn_blocking` へ
  切り離すようになりました。接続タスクの tokio ワーカスレッドが巨大応答の
  圧縮で長時間占有され他タスクのテールレイテンシへ波及する問題への対処
  （しきい値未満は従来どおりインライン実行、応答は不変。実測根拠は
  `benches/reports/issue468-compression-blocking.md`・`docs/design/
  plugin-boundary.md` 5.10.7 節、イシュー
  [#468](https://github.com/Fandhe-AI/fandhe-backend/issues/468)）

### Fixed

- `fandhe-backend-core`: `rebind()`（イシュー
  [#485](https://github.com/Fandhe-AI/fandhe-backend/issues/485)）で listener を
  差し替える際、旧 listener の accept backlog に滞留していた「3-way handshake
  完了済みだが未 `accept()`」の接続が RST を受け取っていた事象を緩和しました。
  差し替え直前に非ブロッキング・有界（`REBIND_BACKLOG_DRAIN_LIMIT` 件・
  `max_connections` の permit ゲート範囲内）に旧 backlog を drain してサーブする
  ようになります。permit 枯渇時の滞留分は引き続き RST（`docs/design/rebind.md`
  7 節、イシュー
  [#501](https://github.com/Fandhe-AI/fandhe-backend/issues/501)）

## [0.2.0] - 2026-08-01

イシュー [#437](https://github.com/Fandhe-AI/fandhe-backend/issues/437) で公開対象
13 クレートを lockstep バンプし、`v0.2.0` タグ push → verify → dry-run →
GitHub Environments `crates-io-release` の承認を経て `release.yml` から
crates.io へ公開済み（[`docs/design/crates-io-release.md`](docs/design/crates-io-release.md)
6 節・7.1 節）。

### BREAKING CHANGES

1. **`fandhe-backend-core`**: `GateOutcome::Reject` を `{ status: u16, body: Vec<u8> }` から、
   構築時検証済みの `Response`（`fandhe-backend-http`）を運ぶ `{ response: Response }` へ
   変更しました（イシュー [#424](https://github.com/Fandhe-AI/fandhe-backend/issues/424)、
   PR [#431](https://github.com/Fandhe-AI/fandhe-backend/pull/431)）。
   - **移行手順**: ヘッダ不要の拒否応答は `GateOutcome::reject(status, body)` ヘルパへ
     書き換えてください（従来と同じワイヤ出力になります）。ヘッダ付き拒否応答
     （例: レート制限の `429 + Retry-After`）は `Response` を構築し
     `GateOutcome::Reject { response }` を返してください。拒否応答が必ず `Response`
     構築時のヘッダ検証（CR/LF/NUL 拒否・予約ヘッダ拒否）を通るようになり、
     `RequestGate` 実装からのヘッダインジェクションを型レベルで防ぐセキュリティ強化を
     兼ねています。
2. **`fandhe-backend-plugin-static`**: 非 `#[non_exhaustive]` の公開 enum
   `StaticConfigError` へ `InvalidMimeMapping` バリアントを追加しました（イシュー
   [#423](https://github.com/Fandhe-AI/fandhe-backend/issues/423)、PR
   [#430](https://github.com/Fandhe-AI/fandhe-backend/pull/430)）。
   - **移行手順**: `StaticConfigError` を網羅 `match` しているコードに
     `InvalidMimeMapping` の腕（または `_` フォールバック）を追加してください。

### Added

- `fandhe-backend-core`: 3 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）で
  表現できないリダイレクト・レスポンス改変向けの拡張点 `Interceptor` を追加
  （`intercept` / `map_response` の 2 フック、`Server::interceptor` で複数登録可）
  （イシュー [#420](https://github.com/Fandhe-AI/fandhe-backend/issues/420)、PR
  [#428](https://github.com/Fandhe-AI/fandhe-backend/pull/428)）
- `fandhe-backend-core`: `Interceptor::map_response` を `Handler::handle_streaming` の
  ストリーミング応答ヘッドにも適用（PR
  [#443](https://github.com/Fandhe-AI/fandhe-backend/pull/443)）
- `fandhe-backend-core`: `static` / `compression` feature 有効時に設定型
  `StaticFilesConfig` / `CompressionConfig` を `plugin_static` / `plugin_compression`
  として再エクスポート（プラグインクレートへの直接依存を追加不要に）（イシュー
  [#421](https://github.com/Fandhe-AI/fandhe-backend/issues/421)、PR
  [#429](https://github.com/Fandhe-AI/fandhe-backend/pull/429)）
- `fandhe-backend-plugin-static`: `StaticFilesConfigBuilder::mime(ext, content_type)` で
  内蔵 MIME テーブルにない拡張子を利用者が追加登録可能に。内蔵テーブルへ
  `.webmanifest` 等の PWA/SSG 頻出拡張子も追加（イシュー
  [#423](https://github.com/Fandhe-AI/fandhe-backend/issues/423)、PR
  [#430](https://github.com/Fandhe-AI/fandhe-backend/pull/430)）
- `fandhe-backend-plugin-static`: `StaticFilesConfigBuilder::fallthrough_on_miss`
  （既定 `false`）で未ヒット GET を下流 `Handler` へフォールスルー可能に（mount `/` +
  動的エンドポイント共存構成、イシュー
  [#419](https://github.com/Fandhe-AI/fandhe-backend/issues/419)、PR
  [#427](https://github.com/Fandhe-AI/fandhe-backend/pull/427)）
- `fandhe-backend-plugin-compression`: `CompressionConfigBuilder::compress_streaming`
  （既定 `false`、opt-in）で `Handler::handle_streaming` の chunked ストリーミング
  応答へチャンク単位の gzip 圧縮を適用可能に。body 全体をバッファリングしない
  専用エンコーダ（`StreamingGzipEncoder`）+ コア側の第 5 のシーム
  （`prepare_streaming_compression`）で、既存のバックプレッシャ・応答完全性契約を
  壊さずに接続（HTTP/1.1 chunked 経路限定、HTTP/1.0 は対象外。イシュー
  [#461](https://github.com/Fandhe-AI/fandhe-backend/issues/461)）

### Fixed

- `fandhe-backend-plugin-static`: 末尾スラッシュ 1 個（`<mount>/dir/`）のディレクトリ
  URL で `index.html` を解決するよう修正（連続スラッシュ拒否は維持、イシュー
  [#418](https://github.com/Fandhe-AI/fandhe-backend/issues/418)、PR
  [#426](https://github.com/Fandhe-AI/fandhe-backend/pull/426)）

## [0.1.0] - 2026-07-21

公開対象 13 クレートの初回 publish。


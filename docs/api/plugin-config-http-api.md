# HTTP 系プラグイン設定 API リファレンス

[プラグイン設定 API](./plugin-config-api.md)（索引）の分冊。節番号は索引と共通。
全プラグインの早見表・横断の契約・セキュリティ観点は索引にある。

## 2.2 plugin-graphql（`graphql`）

`POST /graphql`（`GRAPHQL_PATH` 定数）のパスインターセプト。async-graphql による実クエリ実行。

| 項目 | 内容 |
|------|------|
| Config 型 | `GraphQlConfig` |
| 構築 | `GraphQlConfig::new(executor)`（`executor: Executor + Clone + Send + Sync + 'static`。`async_graphql::Schema` が満たす） |
| 認証結果の受け渡し | `GraphQlConfig::with_request_data(executor, attach)`（0.7.0 以降）。`attach: Fn(&RequestExtensions, async_graphql::Request) -> async_graphql::Request`。[コード例](../guide/feature-samples.md#認証ゲートの結果を-resolver-で読む) |
| 既定値 | なし（スキーマ必須。深さ・複雑度制限の既定値も**提供しない**） |

- 注意: クエリ深さ・複雑度制限（`Schema::limit_depth` / `limit_complexity`）と introspection 無効化（`Schema::disable_introspection`）はスキーマ登録者の責務
- `Content-Type` が `application/json`（パラメータ可）のちょうど 1 件でなければ 415 + 固定エラー body（欠落・重複を含む。0.8.0 以降）。`variables` がオブジェクトでも `null` でもなければ 400
- 不正な body は 400 + 固定エラー body（リクエスト由来の値を一切エコーしない）。未登録時は feature 有効でもフォールスルー
- 注意: CORS のプリフライトには `Router` への `POST /graphql` の登録が要る（[説明](../guide/feature-samples.md#別オリジンのブラウザから呼ぶ)）
- 注意: Cookie で認証する構成では、`CsrfGate` を登録する（[認証・CSRF 系の分冊](./plugin-config-auth-api.md) の 2.12 節）
- 応答の `Content-Type`: プラグインが返す応答（エラー応答を含む）は常に `application/json`（`charset` などのパラメータなし。`application/graphql-response+json` ではない）。クエリの検証エラーや resolver のエラーも 200 で返し、エラーは body の `"errors"` で表す。不正な body だけが 400
- 注意（resolver が付けた HTTP ヘッダ）: resolver が `Context::insert_http_header` / `append_http_header` で付けたヘッダは、プラグインが body だけを直列化するため**応答に反映されず捨てられる**。ヘッダを足したいときは `Interceptor::map_response` を使う。ただし `map_response` で足せるのはパスで絞った固定のヘッダだけで、resolver が決めた値は読めない。`map_response` の後に CORS、圧縮の順で適用される。要求に由来する値をヘッダに反映しないこと

## 2.3 plugin-openapi（`openapi`）

`GET /openapi.json` / `GET /openapi.yaml` の静的サービング（明示登録時のみ）。`HEAD` も同じ status・ヘッダを本文なしで返し、利用者の `Handler`・`Router` より先に応答する。パスは完全一致で比べ、クエリ付きの要求（`/openapi.json?v=1` など）は対象にせず、次の処理（`static` を登録していれば静的ファイル配信、その後に `Handler`）へ進む。

| 項目 | 内容 |
|------|------|
| 登録（組み込みスキーマ） | `Server::openapi()`（`ApiDoc` 由来の埋め込み `OPENAPI_JSON` / `OPENAPI_YAML` を配信） |
| 登録（独自スキーマ） | `Server::openapi_with(OpenApiDoc)` |
| Config 型 | `OpenApiDoc` |
| 構築 | `OpenApiDoc::from_json(json)`（構築時 JSON 検証、`Result<_, OpenApiDocError>`）+ `with_yaml(yaml)`（任意） |

- 注意: `openapi()` が配信するのはフレームワークの見本スキーマ。利用者自身の OpenAPI は `openapi_with()` で配信する
- 注意: `openapi()` と `openapi_with()` は排他ではなく**後勝ち**（最後に呼んだ方の登録が残る）。YAML 変換依存は開発用 `gen-cli` feature に閉じ、サーバ経路には現れない

## 2.4 plugin-cors（`cors`）

実リクエスト応答への CORS ヘッダ付与（レスポンス後処理型）+ プリフライト応答関数の 2 点構成。外部依存ゼロ。

| 項目 | 内容 |
|------|------|
| Config 型 | `CorsConfig`（`CorsConfig::builder()` 経由でのみ構築） |
| builder メソッド | `allow_origin`（完全一致・複数回可） / `allow_any_origin` / `allow_methods` / `allow_headers` / `allow_credentials` / `max_age` / `expose_headers` / `build` |
| 既定値 | オリジン空リスト（何も許可しない）、`methods = None`（プリフライトは対象パスの実登録メソッドを反映）、credentials 無効、`max_age` なし |
| 構築時検証 | `build()` は `Result<CorsConfig, CorsConfigError>`。`allow_any_origin()` と `allow_credentials(true)` の併用は `AnyOriginWithCredentials` で拒否（トークン窃取経路を型レベルで排除） |
| プリフライト | `preflight_response` を利用者が `Router::options_fallback` へ直接配線する（`is_preflight` で判定可能）。配線例は [feature 構成別サンプル](../guide/feature-samples.md) |

- 注意: オリジン照合はバイト完全一致でありワイルドカード部分一致はない。ヘッダ付与に失敗した場合は当該ヘッダを付与しない側へ倒す（フェイルクローズ）
- 許可リスト方式では、`Origin` がない要求や不許可の要求への応答にも `Vary: Origin` を付ける（既存の `Vary` とは重複させない）。`allow_any_origin` では付けない。ゲートの拒否応答と、`options_fallback` を配線していないときのプリフライトの `405` は対象外
- ハンドラや `Interceptor` が `Access-Control-Allow-Origin` を付けていれば、プラグインは同じヘッダの行を足さない。許可リスト方式でリストにあるオリジンへの応答では、既存の値が `*` かそのオリジンならそのオリジンの 1 行にまとめ、ほかの値なら出さない。それ以外の応答（`Origin` なし・リスト外・`allow_any_origin`）では既存の値を残す
- 設定が許可したオリジンへの応答で、既存の `Access-Control-Allow-Origin` を使うとき、`Access-Control-Allow-Credentials` は設定に従う
- 注意: 認証ゲート（`JwtGate` / `TenantGate`）は `Router` より前に評価されるため、プリフライトも既定では `401` になる。`exempt_cors_preflight()` の使い方は [feature 構成別サンプル](../guide/feature-samples.md#認証ゲートと併用するときのプリフライト)
- 注意: ゲートの拒否応答・パースエラーの応答・Upgrade の 501 と 503 には CORS ヘッダが付かない（意図した設計。`docs/design/plugin-boundary.md` 5.9.4 節）

## 2.5 plugin-compression（`compression`）

条件充足レスポンスの gzip 圧縮（レスポンス後処理型の第 2 インスタンス、CORS の後に逐次適用）。外部依存は `flate2`（純 Rust の `rust_backend`）のみ。

| 項目 | 内容 |
|------|------|
| Config 型 | `CompressionConfig`（`CompressionConfig::builder()` 経由） |
| builder メソッド | `min_size` / `compressible_types`（丸ごと差し替え） / `add_compressible_type` / `blocking_threshold` / `compress_streaming` / `build`（失敗しない） |
| 既定値 | `min_size = 1024` バイト、圧縮対象 `Content-Type` は `text/`（プレフィックス）・`application/json`・`application/javascript`・`application/xml`・`application/xhtml+xml`・`image/svg+xml`、`blocking_threshold = 64 KiB`、`compress_streaming = false` |
| 圧縮判定 | ステータス・`Content-Type`・body サイズ・`Accept-Encoding`（`q` 値解釈込み）をすべて満たす場合のみ圧縮。部分応答（`206` または `Content-Range` 付き）は圧縮しない。解釈不能・条件未充足は無圧縮のまま返す（フェイルセーフ） |
| `ETag` | 圧縮した応答でだけ、強い `ETag` に `W/` を付けて弱くする（RFC 9110 8.8.3）。既に弱い値と、圧縮しない応答の値は変えない |
| `blocking_threshold(usize)` | 圧縮が確定した通常応答の body 長がこの値**以上**なら、コアが gzip 処理を `tokio::task::spawn_blocking` へ切り離す。未満は接続タスク上で同期実行する。単位はバイトで、任意の `usize` を指定できる（構築時検証なし）。`0` は圧縮する応答を常に切り離し、`usize::MAX` は実質的に常に同期実行になる。`min_size` より小さくてもよい（`min_size` 未満はそもそも圧縮しない）。既定値の根拠は `docs/design/plugin-boundary.md` 5.10.7 節 |
| `compress_streaming(bool)` | `true` で `Handler::handle_streaming` の HTTP/1.1 chunked 応答をチャンク単位で gzip 圧縮する（既定は無効の opt-in）。チャンクごとに sync flush するため、逐次配信を保つ代わりに圧縮率は劣る。総 body 長が分からないので `min_size` は適用されず、`blocking_threshold` も対象外（常に接続タスク上で圧縮する）。HTTP/1.0 応答は無圧縮のまま。エンコーダが失敗したら接続を閉じる |

- 注意: gzip のみ（br はスコープ外）。秘密情報とリクエスト反映値を同一圧縮 body に同居させると BREACH 類似の情報漏洩リスクがある（rustdoc に明記）。SSE 等で両者を同じストリームに流す場合は `compress_streaming` を有効にしない

## 2.6 plugin-static（`static`）

`GET`・`HEAD`（大文字の完全一致）の静的ファイル配信（パスインターセプト型 + `spawn_blocking` 変種）。外部依存ゼロ（`fandhe-backend-http` + `tokio` の `rt` feature のみ）。

| 項目 | 内容 |
|------|------|
| Config 型 | `StaticFilesConfig`（`StaticFilesConfig::builder(mount, root)` 経由でのみ構築） |
| builder メソッド | `max_file_bytes` / `mime(ext, content_type)`（内蔵 MIME テーブルより優先する拡張マッピング） / `fallthrough_on_miss(bool)`（0.2.0 以降） / `build` |
| `fallthrough_on_miss` | 既定 `false`。`true` にすると、配信するファイルを確定できなかった要求（未検出・`index.html` のないディレクトリ・サイズ超過・root の外・字句検査での拒否・`spawn_blocking` の失敗）をすべて 404 にせず `None` として既定の `Handler` へ渡す。有効にすると 404 を返す責任は下流の `Handler` に移る。失敗の種類は区別しないので、ファイルの有無を推測する手掛かりにはならず、二層防御そのものも変わらない。mount `/` と動的エンドポイントを共存させる構成で使う |
| 既定値 | `max_file_bytes = DEFAULT_MAX_FILE_BYTES`（8 MiB。プラグインが持つ本文 1 つ分の上限。送信時のコピーを含む `GET` のピークは約 2 倍）。`mime` 未登録時は内蔵テーブル（`.webmanifest` 等を含む）+ 既定 `application/octet-stream` |
| 構築時検証 | `build()` は `Result<_, StaticConfigError>`。`mount` の形式不正（`InvalidMount`）・`root` の canonicalize 失敗（`RootNotAccessible`）・非ディレクトリ（`RootNotADirectory`）・`mime` マッピングの拡張子/Content-Type 不正（`InvalidMimeMapping`、CR/LF 等のヘッダインジェクション対策込み）を起動前に検出 |

- 注意: 二層防御（I/O 前の字句検証 + canonicalize 後の root 配下検証）でパストラバーサル・シンボリックリンク脱出を拒否。先頭ドットセグメント（`.env`・`.git/config` 等）も配信拒否。未検出・検証失敗・サイズ超過は**一律 404**（存在秘匿）
- 注意（先頭がドットの名前と ConfigMap）: 字句検査に加え、canonicalize した後の**実体のパス**についても、root から先の各要素に先頭が `.` のものがあれば 404 にする。root そのもののパスに先頭がドットの要素があっても影響しない。Kubernetes の ConfigMap・Secret のボリュームは `<mount>/<key>` が `..data/<key>` を指し、`..data` が `..<タイムスタンプ>/` を指すシンボリックリンクなので、マウント先をそのまま root にすると**すべてのキーが 404** になる（`fallthrough_on_miss(true)` では `Handler` に渡るだけで、ファイルは配信されない）。対処は次のどちらか。ドットファイルの拒否を緩める設定はない
  - 推奨: イメージに焼き込む、または initContainer で `cp -rL` などにより実体を emptyDir にコピーし、そこを root にする
  - 次善: root に `<mount>/..data` を指定する。ただし `build()` 時点のタイムスタンプのディレクトリに固定されるので、ConfigMap が更新されて kubelet が古いディレクトリを消すと、再起動するまで 404 になる。`..data` は kubelet の内部構成で、安定した契約ではない
- 注意: `HEAD` の扱いと、自作の `HEAD` ルートとの優先順位は [feature 構成別サンプル](../guide/feature-samples.md#head-への応答) を参照（0.7.0 以降。0.6.1 までは `GET` だけを扱う）

## 2.7 plugin-tracing（`tracing`）

サンプリング付きトレーシング（Middleware 型の第 1 号）。決定的カウンタ方式 + 非同期・バッファ済み I/O。

| 項目 | 内容 |
|------|------|
| Config 型 | `TracingConfig`（公開フィールド `sample_interval: NonZeroU64` / `exclude_paths: Vec<String>`） |
| 構築・builder | `TracingConfig::default()` / `TracingConfig::new(sample_interval)` / `exclude_path(path)`（チェーン可能） |
| 既定値 | `sample_interval = 100`（100 リクエストに 1 回記録）、`exclude_paths` 空 |
| 出力初期化 | `init_tracing(TracingOutput) -> WorkerGuard`（tracing-appender の non_blocking writer。`WorkerGuard` は drop までログをフラッシュし続けるため保持必須） |

記録するのは応答 1 件につき 1 イベント（サンプリングで採択した要求だけ）で、フィールドは次の 4 つに限る。span は作らず、ヘッダ値・ボディ・クエリ文字列は記録しない。

| フィールド | 内容 |
|------------|------|
| `method` | リクエストメソッド |
| `path` | クエリ文字列を除いたパス。C1 制御文字（U+0085 を含む）・U+2028・U+2029・双方向の書式文字（U+202A〜U+202E・U+2066〜U+2069）・`\` は、`\u{85}` の形にエスケープする |
| `status` | 実際に送出したステータスコード（数値。`Interceptor::map_response` の適用後の最終値） |
| `elapsed_ms` | リクエスト受理から応答送出までのミリ秒（小数） |

- 注意: 応答が完走しなかった要求（Upgrade 委譲・書き込み失敗・ストリーミング打ち切り・パースエラー応答等）は記録されない（[`Middleware::on_response_with_status`](./extension-api.md) の契約）
- 注意: `exclude_paths` はクエリ除去後パスとの**完全一致**のみ（プレフィックス・glob 非対応。ログ抑制範囲の意図しない拡大を防ぐ安全側の設計）。除外パスはサンプラーのカウンタも消費しない

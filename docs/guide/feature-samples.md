# feature 構成別サンプルガイド

fandhe-backend は「最小コア + Cargo feature 駆動プラグイン」で構成されます。
本文書は feature ごとに、有効化方法・実行可能なサンプル・動作確認手順・
pay-for-what-you-use（[`.claude/rules/pay-for-what-you-use.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/.claude/rules/pay-for-what-you-use.md)）の
検証方法を一覧します。実行できる example は `crates/core/examples/*` にある
既存のものを使い、本文書にコード全文は複製しません（[`README.md`](./README.md) の原則）。

`crates/core/examples/*` は最小 example ですが、独立したプロジェクトとして
`cargo run` できる standalone 版が
[`examples/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/examples/)
（`with-<feature>` 命名、1 サンプル = 1 機能）に、複数 feature を同時配線した
実運用形の雛形が
[`templates/app/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/templates/app/)
にあります。重複回避方針の詳細は
[`examples/README.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/examples/README.md)
を参照してください（本文書では再掲しません）。

> 掲載する example の多くは NFR（性能）計測専用として追加されたものです
> （doc comment に「計測専用」と明記されています）。production 配線の書き方
> そのものは各 example のコードと [`getting-started.md`](./getting-started.md) の
> `Server` builder 呼び出し例を参照してください。

## websocket（`fandhe-backend-plugin-websocket`）

RFC 6455 ハンドシェイク検証・101 応答を `UpgradeHandler` 拡張点経由で提供します。
`{name}` 付きパス（`with_path_pattern`）は[API リファレンス](../api/plugin-config-websocket-api.md)を参照。

```bash
cargo run --release --example ws_echo -p fandhe-backend-core --features websocket
curl -v http://127.0.0.1:3007/health   # 200 応答
```

`GET /ws`（既定パス）へ WebSocket クライアントで接続するとエコーセッションが
確立します。負荷試験用の派生 example として `ws_nfr6`（`current_thread` ランタイム、
baseline との RPS 比較専用）もあります。

`fandhe-backend-plugin-websocket` へ直接依存しなくても、`websocket` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_websocket::WebSocketConfig` として同じ型を
参照できます。

Cookie で認証する場合は、別サイトからの接続を `Origin` で拒否してください
（[コード例](#cookie-認証の-websocket-は-origin-を別に検査する)）。

## graphql（`fandhe-backend-plugin-graphql`）

`POST /graphql` をパスインターセプトし、`async-graphql` で実クエリを実行します。
応答の `Content-Type` と resolver が付けたヘッダの扱いは[API リファレンス](../api/plugin-config-http-api.md)を参照。

```bash
cargo run --release --example graphql_nfr6 -p fandhe-backend-core --features graphql
curl -v http://127.0.0.1:3003/                                          # 200 応答（無関係パス）
curl -v -X POST http://127.0.0.1:3003/graphql -H 'Content-Type: application/json' -d '{"query":"{ hello }"}' # クエリ実行
```

`POST /graphql` は `Content-Type: application/json` が必須です（それ以外・欠落は 415、`variables` はオブジェクトのみ）。
ブラウザから別オリジンで呼ぶと、このヘッダによりプリフライトが発生します。

`Server::graphql` にスキーマを登録した場合のみ `POST /graphql` を処理し、未登録時は
feature 有効でもフォールスルーします（`crates/plugin-graphql` の doc を参照）。

`fandhe-backend-plugin-graphql` へ直接依存しなくても、`graphql` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_graphql::GraphQlConfig` として同じ型を
参照できます。

### 認証ゲートの結果を resolver で読む

`GraphQlConfig::with_request_data` で、ゲートが検証した結果を resolver へ渡せます
（0.7.0 以降）。

```bash
cargo run --example graphql_auth -p fandhe-backend-core --features graphql
curl -s localhost:3006/graphql -H 'Content-Type: application/json' -H 'Authorization: Bearer demo-alice' -d '{"query":"{ me }"}'
curl -si localhost:3006/graphql -H 'Content-Type: application/json' -d '{"query":"{ me }"}'   # 401
```

この example は固定のデモ用トークンを使います。`JwtGate` と組み合わせるときは、渡す型を
`GateVerified`（`TenantGate` なら `TenantVerified`）に置き換えます。

```rust,ignore
use fandhe_backend_core::plugin_graphql::GraphQlConfig;
use fandhe_backend_plugin_jwt::{GateVerified, NoExtraClaims};

type Verified = GateVerified<NoExtraClaims>;

let graphql = GraphQlConfig::with_request_data(schema, |extensions, request| {
    match extensions.get_shared::<Verified>() {
        Some(verified) => request.data(verified),
        None => request,
    }
});

// resolver の中。共有された値なので Arc で読む
let verified = ctx.data_opt::<Arc<Verified>>().ok_or("unauthenticated")?;
let sub = verified.claims().sub().ok_or("unauthenticated")?;
```

値がないときは固定の文言でエラーにしてください。`ctx.data` のエラーは Rust の型名を応答に出します。
フックに渡るのはゲートが入れた値だけで、`Authorization` などのヘッダは渡りません。

Cookie で認証する構成では、`CsrfGate` を登録してください（「csrf」の節を参照）。

### 別オリジンのブラウザから呼ぶ

`POST /graphql` は `Router` の外で処理されますが、プリフライトの `OPTIONS /graphql` は `Router` に
届きます。`Router` に同じパスのルートがないと `404` になるので、「cors」の節の配線に
加えて `POST /graphql` を登録してください。

```rust,no_run
// プリフライトに応答するための登録。POST は先に GraphQL プラグインが処理する
let router = router.route("POST", "/graphql", |_head, _body| Response::empty(404));
```

## webrtc-proxy（`fandhe-backend-plugin-webrtc-proxy`、MVP 推奨）

WebRTC シグナリングを別プロセスに切り出すプロキシ型プラグインです。単体で完結する
runnable example は本ガイド整備時点では未整備です（[8 章「スコープ外」](#スコープ外)
を参照）。有効化・登録手順は次の最小コード断片のとおりです。

```rust,no_run
let server = Server::new()
    .handler(router)
    .webrtc_proxy(fandhe_backend_plugin_webrtc_proxy::ProxyConfig::default());
```

詳細な設計方針（別プロセス切り出し型を選ぶ理由・攻撃表面の考え方）は
[`docs/design/webrtc-process-isolation.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/webrtc-process-isolation.md) を参照してください。

`fandhe-backend-plugin-webrtc-proxy` へ直接依存しなくても、`webrtc-proxy`
feature を有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_webrtc_proxy::ProxyConfig` として同じ型を
参照できます。

## webrtc（`fandhe-backend-plugin-webrtc`、in-process 型）

接続の枠と認証ゲートの組み合わせは[API リファレンス](../api/plugin-config-webrtc-api.md)を参照。

`webrtc-rs` に直接依存する in-process 型です。攻撃表面が大きいため、通常は
上記 `webrtc-proxy` を推奨します（[`docs/repo-structure/crates-http.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/repo-structure/crates-http.md) の `plugin-webrtc` 参照）。

```bash
cargo build --release --example webrtc_nfr6 -p fandhe-backend-core --features webrtc
```

`POST /rtc/offer` へのシグナリングを扱います。動作確認手順は
`crates/core/examples/webrtc_nfr6.rs` の doc comment を参照してください。

データチャネルの動作はエコー固定です。受け取ったメッセージをそのまま送り返し、アプリ独自の処理を
登録する口はありません。

`fandhe-backend-plugin-webrtc` へ直接依存しなくても、`webrtc` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_webrtc::WebRtcConfig` として同じ型を
参照できます。

## tracing（`fandhe-backend-plugin-tracing`）

サンプリング付き可観測性を `Middleware` 拡張点経由で提供します。

```bash
cargo run --release --example tracing_nfr -p fandhe-backend-core --features tracing
curl -v http://127.0.0.1:3006/           # 200 応答（無関係パス）
curl -v http://127.0.0.1:3006/health     # 200 応答（計測対象パス）
```

決定的カウンタ方式のサンプリング + 既定で非同期・バッファ済み I/O
（`tracing-appender` の non-blocking writer）により、RPS への影響を抑えています
（[`docs/design/tracing-integration.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/tracing-integration.md) 参照）。
採択した応答ごとに `method`・`path`（クエリ文字列を除く）・`status`・`elapsed_ms` を
1 イベントとして記録します。ヘッダ・ボディは記録しません。

`fandhe-backend-plugin-tracing` へ直接依存しなくても、`tracing` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_tracing::TracingConfig` として同じ型を
参照できます。

## openapi（`fandhe-backend-plugin-openapi`、`gen-cli` feature）

OpenAPI ドキュメントは `utoipa::path` 定義から `gen-openapi` CLI で生成し、
`crates/plugin-openapi/openapi.json` / `openapi.yaml`（仕様が明記する「json と
同等に yaml も提供」への対応）に静的埋め込みします。`Server::openapi()` を登録すると
`GET` / `HEAD` の `/openapi.json` と `/openapi.yaml` の両方が同一スキーマ源（`ApiDoc`）から
配信されます。パスは完全一致で比べるため、`/openapi.json?v=1` のようなクエリ付きの要求は
対象にならず、次の処理（`static` を登録していれば静的ファイル配信、その後に `Handler`）へ進みます。

`Server::openapi()` が返すのは**フレームワークの見本スキーマ**で、利用者の API ではありません。
自分のアプリのスキーマを配信するには `Server::openapi_with(doc)` を使います。

```bash
# openapi.json / openapi.yaml を再生成する
cargo run -p fandhe-backend-plugin-openapi --bin gen-openapi --features gen-cli

# CI と同じ 2 段階検証（--check → 全 feature ビルド。json/yaml 両方の鮮度を検証）
scripts/openapi-two-stage.sh
```

TypeScript 向け型定義（`ts/src/generated/schema.d.ts`）を連携させる場合は
[`docs/design/openapi-typescript-pipeline.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/openapi-typescript-pipeline.md) を参照してください。

利用者アプリ独自スキーマを登録する `Server::openapi_with(doc)` 用の設定型
`OpenApiDoc` は、`fandhe-backend-plugin-openapi` へ直接依存しなくても、
`openapi` feature を有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_openapi::OpenApiDoc` として参照できます。

## cors（`fandhe-backend-plugin-cors`）

CORS（Cross-Origin Resource Sharing）を「プリフライト」と「実リクエストへの
ヘッダ付与」の 2 点で配線するプラグインです（[`docs/design/plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md)
5.9 節「レスポンス後処理型パターン」参照）。

```bash
cargo run --example cors_demo -p fandhe-backend-core --features cors

# プリフライト（204 + Access-Control-Allow-* を確認）
curl -si -X OPTIONS localhost:3004/todos \
  -H 'Origin: https://app.example.com' \
  -H 'Access-Control-Request-Method: POST'

# 実リクエスト（許可オリジン、不許可オリジンでヘッダ有無を比較）
curl -si localhost:3004/todos -H 'Origin: https://app.example.com'
curl -si localhost:3004/todos -H 'Origin: https://evil.example'
```

配線は 2 点のみです（`crates/core/examples/cors_demo.rs` を参照）:

1. `Router::options_fallback(|head, allow, _body| preflight_response(head, allow, &config))`
   でプリフライトを CORS プラグインへ委譲する
2. `Server::new().handler(router).cors(config)` で実リクエスト応答への
   ヘッダ付与を有効化する（未登録なら feature が有効でも完全フォールスルー、
   opt-in）

`CorsConfig::builder()` は許可オリジンの完全一致リスト（既定）・明示 opt-in の
`allow_any_origin()`・`allow_credentials`・`allow_headers`・`max_age` 等を
提供します。`allow_any_origin()` と `allow_credentials(true)` の併用は
`build()` が `Err` を返します（フェイルクローズ、credentials 付き全開放の防止）。

独立プロジェクトとしてそのまま `cargo run` できる standalone 版は
[`examples/with-cors/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/examples/with-cors/)
にあります。

`fandhe-backend-plugin-cors` へ直接依存しなくても、`cors` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_cors::CorsConfig` として同じ型を
参照できます。

### 認証ゲートと併用するときのプリフライト

`RequestGate` は `Router` より前に評価されます。`JwtGate` や `TenantGate` を登録すると、
`Authorization` を持たないプリフライト（`OPTIONS`）も `401` になり、`options_fallback` に
届きません。ブラウザは本体のリクエストを送らなくなります。

`exempt_cors_preflight()` を呼ぶと、プリフライトだけを認証の対象外にできます（既定は無効。
0.7.0 以降）。`TenantGate` にも同じメソッドがあります。

```rust,no_run
use fandhe_backend_core::Server;
use fandhe_backend_core::plugin_cors::preflight_response;

// router はルートを登録済み、cors は CorsConfig、jwt_gate は「jwt」の節を参照
let preflight_cors = cors.clone();
let router = router
    .options_fallback(move |head, allow, _body| preflight_response(head, allow, &preflight_cors));
let server = Server::new()
    .handler(router)
    .cors(cors)
    .gate(jwt_gate.exempt_cors_preflight());
```

- 対象は厳密なプリフライトだけです。`Origin` か `Access-Control-Request-Method` が欠けた・重複した
  `OPTIONS` や、`Authorization`・`DPoP`・`Cookie`・`Upgrade` を伴う要求は `401` のままです
- 免除した要求は認証済みではなく、`JwtGate::verified`・`TenantGate::verified` は `NotAdmitted` を返します。
  `Router` の中では `options_fallback` だけに届き、明示登録した `OPTIONS` のルートには届きません。
  `options_fallback` が未配線なら `403`、未登録のパスは `404` です
- `Router` を包む独自の `Handler` は、`handle_exempt_preflight` を内側の `Router` へ委譲してください。
  実装しないと `403` です（`handle` には届きません）
- 有効にすると、認証していない相手もパスの有無と登録メソッドを知りえます。許せない構成では使わないでください

ゲートの拒否応答（`401`・`403` など）には CORS ヘッダが付きません。拒否応答を最小情報に保つための
設計です（[`plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md)
5.9.4 節）。別オリジンのブラウザ上のスクリプトからは、ステータスを読めずネットワークエラーに見えます。

## compression（`fandhe-backend-plugin-compression`）

gzip でレスポンスを圧縮するプラグインです（[`docs/design/plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md)
5.10 節「レスポンス後処理型パターンの第 2 インスタンス」参照）。CORS と同じ
「レスポンス後処理型」シームで配線し、複数登録時は CORS → 圧縮の順に適用
されます。ストリーミング応答は、HTTP/1.1 で、設定の `compress_streaming`（既定は無効）を
有効にした場合だけ圧縮します。

```bash
cargo run --example compression_demo -p fandhe-backend-core --features compression

# 閾値以上の text/plain・Accept-Encoding: gzip → Content-Encoding: gzip
curl -si localhost:3008/large -H 'Accept-Encoding: gzip' | head -20

# Accept-Encoding なし → 無圧縮のまま
curl -si localhost:3008/large

# 閾値未満の応答（既定 1024 バイト未満）→ 無圧縮のまま
curl -si localhost:3008/small -H 'Accept-Encoding: gzip'
```

配線は 1 点のみです（`crates/core/examples/compression_demo.rs` を参照）:

`Server::new().handler(router).compression(config)` で登録すると、ステータス・
`Content-Type`・body サイズ・`Accept-Encoding` の判定基準を満たすレスポンスを
gzip 圧縮します（未登録なら feature が有効でも完全フォールスルー、opt-in）。

`CompressionConfig::builder()` は最小圧縮対象サイズ `min_size`（既定 1024
バイト）・圧縮対象 `Content-Type` リスト `compressible_types`
（既定 `text/*`・`application/json` 等）を提供します。秘密情報を含みやすい
レスポンスは BREACH 類似の情報漏洩リスクがあるため、対象 `Content-Type` から
除外することを推奨します（`crates/plugin-compression/src/lib.rs` の crate
doc を参照）。

`fandhe-backend-plugin-compression` へ直接依存しなくても、`compression`
feature を有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_compression::CompressionConfig` として同じ型を
参照できます。

body 長が `blocking_threshold`（既定 64 KiB、`CompressionConfigBuilder::
blocking_threshold` で調整可）以上の巨大応答は、gzip 圧縮を
`tokio::task::spawn_blocking` へ切り離し、接続タスクの tokio ワーカ
スレッドを長時間占有しないようにします。しきい値未満は従来どおり接続
タスク上でインライン実行します（実測根拠・設計判断は
`docs/design/plugin-boundary.md` の「巨大応答の gzip 圧縮を
spawn_blocking へ切り離す」節を参照）。

## static（`fandhe-backend-plugin-static`）

ConfigMap のマウントを root にするとすべて 404 になる点は[API リファレンス](../api/plugin-config-http-api.md)を参照。

SPA フロントエンド等の静的ファイルを配信するプラグインです
（[`docs/design/plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md)
5.11 節「パスインターセプト型の `spawn_blocking` ファイル I/O 変種」参照）。

```bash
cargo run --example static_demo -p fandhe-backend-core --features static

# index.html（mount そのまま）
curl -si localhost:3005/static

# 通常ファイル（Content-Type 推定 + X-Content-Type-Options: nosniff を確認）
curl -si localhost:3005/static/app.js

# パストラバーサル試行（404 を確認）
curl -si --path-as-is localhost:3005/static/../Cargo.toml
```

配線は `Server::new().static_files(config)` の 1 点のみです（未登録なら feature が
有効でも完全フォールスルー、opt-in）。`StaticFilesConfig::builder(mount, root)` は
`root` を構築時に `canonicalize` し、不在・非ディレクトリを `Err` で早期拒否します。

- パストラバーサル対策は二層防御（I/O 前の字句検証 + `canonicalize` 後の実パスが
  正規化済み root 配下であることの確認）で行い、シンボリックリンク経由の脱出も
  拒否します
- 字句検証では先頭が `.` のセグメント（ドットファイル・ドットディレクトリ）も
  一律拒否します。`root` 配下に `.env`・`.git/config` 等の機密ファイルが誤って
  置かれていても配信されません
- ファイル未検出・検証失敗・サイズ超過（`max_file_bytes`、既定 8 MiB）は一律 404
  （存在オラクルを作らないフェイルクローズ）
- ディレクトリはインデックス（`index.html`）を試行し、それ以外はディレクトリ
  リスティングを実装しません
- ファイル I/O は `tokio::task::spawn_blocking` に閉じ、非同期ランタイム
  スレッドをブロックしません
- `mount` を `"/"` に登録した場合、既定（`fallthrough_on_miss` 未指定 =
  `false`）だと未ヒット GET も静的層で一律 404 確定し、`Router` に登録した
  動的エンドポイント（例 `GET /healthz`）へ到達できません。「静的サイト +
  少数の動的エンドポイント」構成にしたい場合は
  `StaticFilesConfig::builder("/", root).fallthrough_on_miss(true)` を使い、
  配信対象を確定できない GET を既定 `Handler` へフォールスルーさせます

`fandhe-backend-plugin-static` へ直接依存しなくても、`static` feature を
有効化した `fandhe-backend-core` から
`fandhe_backend_core::plugin_static::StaticFilesConfig` として同じ型を
参照できます。

### HEAD への応答

`HEAD` には `GET` と同じステータスとヘッダを、本文なしで返します（0.7.0 以降）。
`mount` 配下の `HEAD` は静的層が先に応答するため、同じパスにファイルがあると自作の `HEAD` ルートには
届きません。ファイルのないパスは、`GET` と同じく `fallthrough_on_miss(true)` のときだけ届きます。
`Router` は、`HEAD` のルートがなければ同じパスの `GET` のルートで応答します。

### Content-Type の推定とカスタムマッピング

配信時の `Content-Type` は外部依存のない内蔵テーブルを拡張子ベースで引いて
推定します。PWA・SSG 配信で頻出する形式もあらかじめ収録しており、たとえば
Web App Manifest の `.webmanifest` は `application/manifest+json` として
そのまま配信できます。テーブルに一致しない拡張子・拡張子なしファイルは
`application/octet-stream` へフェイルクローズし、常時 `X-Content-Type-Options:
nosniff` を併せて付与します。

内蔵テーブルにない拡張子や既定の推定を上書きしたい拡張子は、
`StaticFilesConfigBuilder::mime(ext, content_type)` で個別に登録できます。

```rust,no_run
use fandhe_backend_plugin_static::StaticFilesConfig;

let config = StaticFilesConfig::builder("/static", "./public")
    .mime("webmanifest", "application/manifest+json")
    .build()
    .unwrap();
```

- 登録したマッピングは内蔵テーブルより優先されるため、既存拡張子の推定を
  上書きすることもできます
- `ext` は先頭の `.` の有無どちらでもよく、大文字小文字も区別しません。
  同一拡張子を複数回登録した場合は最後の登録が勝ちます
- `content_type` は `&'static str` 限定です。リクエスト由来の動的な文字列が
  レスポンスヘッダへ流入する経路を型レベルで排除しています
- 拡張子・`Content-Type` の形式検証は `build()` に集約されており、不正な
  値は早期に `Err` として拒否されます

## jwt（`fandhe-backend-plugin-jwt`）

`Authorization: Bearer` の JWT（RS256 / ES256）を検証する `RequestGate`（`JwtGate`）です。
`fandhe-backend-core` の feature ではなく、クレートを依存に足して `Server::gate` へ登録します。

```bash
cargo add fandhe-backend-plugin-jwt
```

```rust,no_run
use std::time::Duration;

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_jwt::{
    Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtAuthenticator, JwtGate, JwtPolicy,
    NoExtraClaims, SharedKeySet, TokenType,
};
use fandhe_backend_routes::Router;

// jwks_json は発行元の JWKS（JSON 文字列）。取得は利用側の責務
let policy = JwtPolicy::new(
    Issuer::new("https://issuer.example")?,
    Audiences::single("my-api")?,
    AllowedAlgorithms::only(Algorithm::Es256),
    TokenType::AccessToken, // ヘッダの typ が at+jwt のトークンだけを受ける
)
.with_clock_skew(Duration::from_secs(30))?;
let auth =
    JwtAuthenticator::<NoExtraClaims>::builder(SharedKeySet::from_json(jwks_json)?, policy).build();
let jwt_gate = JwtGate::new(auth);

let router = Router::new().route("GET", "/me", |head, _body| {
    // ゲートが検証したクレームを読む（再検証しない）
    match JwtGate::<NoExtraClaims>::verified(head) {
        Ok(claims) => Response::new(200, claims.sub().unwrap_or("").as_bytes().to_vec()),
        Err(_) => Response::empty(401),
    }
});
let server = Server::new().handler(router).gate(jwt_gate);
```

- トークンがない・検証に失敗した要求は `401` です。ゲートはサーバ全体に効き、パス単位の除外は
  ありません
- ブラウザから別オリジンで呼ぶ場合は
  [プリフライトの扱い](#認証ゲートと併用するときのプリフライト)を確認してください
- 時刻のずれ・有効期間の上限・未知 `kid` の通知間隔などの設定は
  [認証・CSRF 系プラグイン設定 API](../api/plugin-config-auth-api.md) の 2.11 節にあります
- 鍵のローテーションは [`jwks-refresh.md`](./jwks-refresh.md)、DPoP は [`dpop.md`](./dpop.md)、
  WebSocket から検証結果を読む方法は [`ws-gate-extensions.md`](./ws-gate-extensions.md) を参照してください

## csrf（`fandhe-backend-plugin-csrf`）

Cookie で認証する画面向けに、状態を変える要求の送信元を `Sec-Fetch-Site` / `Origin` で検査する
`RequestGate`（`CsrfGate`）です。こちらも core の feature ではなく、依存に足して登録します。

```bash
cargo add fandhe-backend-plugin-csrf
```

```rust,no_run
use fandhe_backend_core::Server;
use fandhe_backend_plugin_csrf::CsrfGate;

let csrf = CsrfGate::builder()
    .allow_origin("https://app.example.com")
    .exempt_path("/token") // 完全一致。Cookie を使わない要求のパスだけに限る
    .build()?;
let server = Server::new().handler(router).gate(csrf);
```

- 送信元を確かめられない要求は、`curl` などブラウザ以外からのものも含めて `403` です
- 認証ゲートと併用するときは `CsrfGate` を先に登録します。`exempt_path` が飛ばすのは CSRF の検査だけで、
  後ろのゲートは評価されます

### Cookie 認証の WebSocket は Origin を別に検査する

`CsrfGate` は `GET`・`HEAD`・`OPTIONS` を検査せずに通します。WebSocket の接続要求は `GET` なので、
**別サイトのページから張られた WebSocket は `CsrfGate` では止まりません**。ブラウザは接続要求に
Cookie を付けうるため、Cookie で認証する WebSocket では `with_handshake_check` で `Origin` を検査します
（`websocket` feature が必要です）。

```rust,no_run
use fandhe_backend_core::plugin_websocket::{WebSocketConfig, WsHandshakeContext};
use fandhe_backend_http::response::Response;

let websocket = WebSocketConfig::default().with_handshake_check(
    |ctx: &WsHandshakeContext<'_>| match ctx.header("origin") {
        Some("https://app.example.com") => Ok(()),
        _ => Err(Response::empty(403)), // 欠落・重複・不一致は拒否
    },
);
let server = Server::new().handler(router).gate(csrf).websocket(websocket);
```

## hub-wiring（`fandhe-backend-plugin-hub-wiring`）

マルチテナント JWT 検証（RS256 / JWKS）・テナント境界強制を `RequestGate` 拡張点
（`TenantGate`）だけで実現するプラグインです。

```bash
cargo run --release -p fandhe-backend-plugin-hub-wiring --example hub_service_demo
```

`GET /items`・`GET /items/{id}`・`POST /items` を持つダミー hub サービスが起動します。
配線コードの範囲は `crates/plugin-hub-wiring/examples/hub_service_demo.rs` の
`// --- wiring:begin ---` 〜 `// --- wiring:end ---` を参照してください。

ブラウザから別オリジンで呼ぶ場合は
[プリフライトの扱い](#認証ゲートと併用するときのプリフライト)を確認してください。

## pay-for-what-you-use の検証

各 feature を無効化した状態で、当該プラグインの依存が依存グラフから完全に消えることを
確認できます。

```bash
# 既定（feature なし）構成で plugin-* 依存が一切出ないことを確認する
cargo tree -p fandhe-backend-core

# 個別 feature を有効化した場合のみ対応する依存が現れることを確認する
cargo tree -p fandhe-backend-core --features websocket
```

## スコープ外

- `webrtc-proxy` feature 単体で完結する runnable example の新設は本ガイド整備の
  対象外です。現時点ではコード断片 + 設計ドキュメント参照で代替しています。

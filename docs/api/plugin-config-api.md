# プラグイン設定 API リファレンス

## 1. 目的と位置づけ

- 本ページは fandhe-backend の各プラグイン（`crates/plugin-*`）の feature 名・登録方法・Config 型・既定値・注意点を一覧化するリファレンスである
- 一次情報源は各クレートの rustdoc（`crates/plugin-*/src/lib.rs` ほかの doc comment・doc test）であり、本ページは横断比較と契約の要約を担う
- 登録先 `Server` の全体像は [サーバ API](./server-api.md)、配線パターンの設計判断は `docs/design/plugin-boundary.md`（<https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md>）を参照
- curl 例を含む使い方の詳細は [feature 構成別サンプル](../guide/feature-samples.md) を参照し、本ページでは重複させない
- 各プラグインの設定は主題別の分冊にある。本ページは索引・早見表・横断の契約をまとめる:
  - [WebSocket](./plugin-config-websocket-api.md): 2.1 節
  - [HTTP 系（GraphQL・OpenAPI・CORS・圧縮・静的配信・tracing）](./plugin-config-http-api.md): 2.2〜2.7 節
  - [WebRTC 系](./plugin-config-webrtc-api.md): 2.8・2.9 節
  - [認証・CSRF 系](./plugin-config-auth-api.md): 2.10〜2.12 節

### 全プラグイン対応早見表

| プラグイン | feature 名 | 登録メソッド | 配線パターン種別 |
|-----------|-----------|-------------|-----------------|
| plugin-websocket | `websocket` | `Server::websocket(WebSocketConfig)` | Upgrade 型（`UpgradeHandler` 拡張点） |
| plugin-graphql | `graphql` | `Server::graphql(GraphQlConfig)` | パスインターセプト型 |
| plugin-openapi | `openapi` | `Server::openapi()` / `Server::openapi_with(OpenApiDoc)` | 設定登録型（静的サービング） |
| plugin-cors | `cors` | `Server::cors(CorsConfig)`（+ `Router::options_fallback` 配線） | レスポンス後処理型（`finalize_response` シーム） |
| plugin-compression | `compression` | `Server::compression(CompressionConfig)` | レスポンス後処理型（CORS の後に逐次適用） |
| plugin-static | `static` | `Server::static_files(StaticFilesConfig)` | パスインターセプト型 + `spawn_blocking` 変種 |
| plugin-tracing | `tracing` | `Server::tracing(TracingConfig)` | Middleware 型（`Middleware` 拡張点） |
| plugin-webrtc-proxy | `webrtc-proxy` | `Server::webrtc_proxy(ProxyConfig)` | パスインターセプト型（別プロセス委譲） |
| plugin-webrtc | `webrtc` | `Server::webrtc(WebRtcConfig)` | パスインターセプト型（in-process） |
| plugin-hub-wiring | なし（依存逆転型） | `Server::gate(TenantGate::new(config))` | Gate 型（`RequestGate` 拡張点） |
| plugin-jwt | なし（依存逆転型） | `Server::gate(JwtGate::new(auth))` | Gate 型（`RequestGate` 拡張点） |
| plugin-csrf | なし（依存逆転型） | `Server::gate(CsrfGate)` | Gate 型（`RequestGate` 拡張点） |

- 表の feature 名はすべて `fandhe-backend-core` の Cargo feature（`hub-wiring`・`jwt`・`csrf` を除く。この 3 つはクレートを依存に足して使う）。無効時は依存・コード・バイナリ増がゼロになる（pay-for-what-you-use）
- いずれも**登録時のみ動作する opt-in**。feature 有効でも未登録ならフォールスルーし、既定挙動を変えない

## 2. プラグイン別リファレンス

### 2.1 plugin-websocket（`websocket`）

[plugin-config-websocket-api.md](./plugin-config-websocket-api.md#21-plugin-websocketwebsocket) を参照。

### 2.2 plugin-graphql（`graphql`）

[plugin-config-http-api.md](./plugin-config-http-api.md#22-plugin-graphqlgraphql) を参照。

### 2.3 plugin-openapi（`openapi`）

[plugin-config-http-api.md](./plugin-config-http-api.md#23-plugin-openapiopenapi) を参照。

### 2.4 plugin-cors（`cors`）

[plugin-config-http-api.md](./plugin-config-http-api.md#24-plugin-corscors) を参照。

### 2.5 plugin-compression（`compression`）

[plugin-config-http-api.md](./plugin-config-http-api.md#25-plugin-compressioncompression) を参照。

### 2.6 plugin-static（`static`）

[plugin-config-http-api.md](./plugin-config-http-api.md#26-plugin-staticstatic) を参照。

### 2.7 plugin-tracing（`tracing`）

[plugin-config-http-api.md](./plugin-config-http-api.md#27-plugin-tracingtracing) を参照。

### 2.8 plugin-webrtc-proxy（`webrtc-proxy`）

[plugin-config-webrtc-api.md](./plugin-config-webrtc-api.md#28-plugin-webrtc-proxywebrtc-proxy) を参照。

### 2.9 plugin-webrtc（`webrtc`）

[plugin-config-webrtc-api.md](./plugin-config-webrtc-api.md#29-plugin-webrtcwebrtc) を参照。

### 2.10 plugin-hub-wiring（feature なし・依存逆転型）

[plugin-config-auth-api.md](./plugin-config-auth-api.md#210-plugin-hub-wiringfeature-なし依存逆転型) を参照。

### 2.11 plugin-jwt（core の feature なし・依存逆転型）

[plugin-config-auth-api.md](./plugin-config-auth-api.md#211-plugin-jwtcore-の-feature-なし依存逆転型) を参照。

### 2.12 plugin-csrf（core の feature なし・依存逆転型）

[plugin-config-auth-api.md](./plugin-config-auth-api.md#212-plugin-csrfcore-の-feature-なし依存逆転型) を参照。

## 3. 契約・不変条件（横断）

- **opt-in 契約**: すべてのプラグインは feature 有効化 + `Server::xxx(...)` 登録の 2 段階が揃って初めて動作する。未登録時のリクエスト挙動は feature 無効時と同一
- **構築時検証（フェイルクローズ）**: 不正設定は実行時ではなく構築時に `Result` で拒否する（`CorsConfigError` / `StaticConfigError` / `OpenApiDocError`）。実行時に初めて失敗する経路を作らない
- **DoS 上限内蔵**: サイズ・接続数・タイムアウトの上限は既定で有効。無効化・緩和は明示操作のみ
- **レスポンス後処理の適用順**: `finalize_response` シームで CORS → compression の順に逐次適用される

## 4. セキュリティ観点

| プラグイン | 主な観点 |
|-----------|---------|
| websocket | メッセージ / フレームサイズ上限・アイドルタイムアウト既定有効（メモリ枯渇・接続占有 DoS 対策） |
| graphql | 深さ・複雑度制限と introspection 無効化は登録者責務（既定値を提供しないことを明示）。エラー応答にリクエスト由来値を含めない |
| cors | `Any` オリジン + credentials の最悪構成を構築時拒否。オリジンはバイト完全一致のみ |
| compression | BREACH 類似リスク（秘密 + 反映値の同居 body）を rustdoc に明記。判定不能は無圧縮側へ倒す |
| static | 二層防御によるパストラバーサル・シンボリックリンク脱出拒否、機密ファイル（先頭ドット）遮断、一律 404 による存在秘匿 |
| tracing | 除外は完全一致のみ（可観測性の穴の拡大防止）。ログに機密を出さない運用前提 |
| webrtc / webrtc-proxy | ペイロードサイズ・接続数・タイムアウト上限（`webrtc` はデータチャネル送信バッファ上限も内蔵。既定 1 MiB・到達時はバックプレッシャ）。攻撃表面の観点で proxy 型を推奨 |
| hub-wiring | RS256 + JWKS・鍵ローテーション・検証失敗の非キャッシュ・越境アクセスのフェイルクローズ遮断と監査 |
| jwt | `iss`・`aud`・`typ`・許可 `alg` が必須。`none`・HS 系は型として表せない |
| csrf | 送信元を確かめられない要求は拒否。`GET`（WebSocket の接続要求を含む）は対象外 |

## 5. スコープ外・関連ドキュメント

- **スコープ外**: 各プラグインのプロトコル仕様詳細（RFC 6455 / GraphQL over HTTP / SDP 等）、curl での動作確認手順（[feature 構成別サンプル](../guide/feature-samples.md)）、hub-wiring の JWT / JWKS / outbox の詳細契約（rustdoc）、TLS 終端・multipart（v1 スコープ外。`docs/design/v1-scope-tls-multipart.md`）
- `Server` 本体の設定（接続数・body 上限・タイムアウト・graceful shutdown）: [サーバ API](./server-api.md)、[graceful shutdown ガイド](../guide/graceful-shutdown.md)
- ルーティングとの接続（`options_fallback` / パスインターセプトの前提）: [ルーティング API](./router-api.md)
- 拡張点の契約（`Middleware` / `UpgradeHandler` / `RequestGate`）: [拡張 API](./extension-api.md)、[拡張点ガイド](../guide/extension-points.md)
- 配線パターンの設計判断・境界検証: `docs/design/plugin-boundary.md`（<https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md>）
- 入門: [Getting Started](../guide/getting-started.md)、[チュートリアル](../guide/tutorial.md)

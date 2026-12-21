# 認証・CSRF 系プラグイン設定 API リファレンス

[プラグイン設定 API](./plugin-config-api.md)（索引）の分冊。節番号は索引と共通。
全プラグインの早見表・横断の契約・セキュリティ観点は索引にある。

## 2.10 plugin-hub-wiring（feature なし・依存逆転型）

hub 共通配線（テナント境界強制・同意ゲート・outbox・監査。JWT / JWKS の検証は `fandhe-backend-plugin-jwt` へ委譲し、`jwt` として再エクスポート）。他プラグインと異なりコア側 feature を持たず、**利用側サービスが本クレートを依存に追加してコアの `RequestGate` 拡張点へ登録する**（プラグイン → コアの一方向依存）。

| 項目 | 内容 |
|------|------|
| 登録 | `Server::gate(TenantGate::new(TenantGateConfig::from_jwks_json(jwks_json, policy)?))`（`policy` は `jwt::JwtPolicy`。`iss`・`aud`・`typ`・許可 `alg` の指定が必須） |
| `TenantGate` | `RequestGate` 実装。Bearer JWT の検証（`iss`・`aud`・`typ`・`exp`・`nbf`・署名）と `org_id` によるテナント境界強制を同期・I/O なしで行う |
| `TenantGateConfig` | `new(SharedKeySet, JwtPolicy)` / `from_jwks_json(&str, JwtPolicy)` で構築（ポリシーなしでは作れない）。`from_authenticator(Authenticator)` で構築済みの認証器から組み立てる（DPoP を設定した `JwtAuthenticator` を `Authenticator::from_jwt` で包んで渡す入口。opt-in feature `dpop` は `fandhe-backend-plugin-jwt/dpop` の転送のみ、設定例は `docs/guide/dpop.md`）。`authenticator()` で `Authenticator`（検証結果キャッシュ。ゲート通過時に温まり、ハンドラ側の再検証で RS256 署名検証を再実行しない）を取得 |
| `SharedKeySet`（`jwt::`） | 再起動なしの鍵ローテーション対応 JWKS 保持（`snapshot` / `set`）。JWKS の HTTP 取得は利用側の責務。取り直し（定期取得・未知 `kid` 契機）は `fandhe-backend-plugin-jwt` の opt-in feature `jwks-refresh` で使える |
| `ConsentStore` / `OutboxStore` | ゲート通過後にハンドラ層から呼ぶストレージ抽象 trait。同梱はテスト用インメモリ実装（`InMemoryConsentStore` / `InMemoryOutboxStore`）のみで、DB 実装は利用側が提供 |
| `filter_fields` | 同意済みのフィールドだけを残す関数（0.7.0 以降）。ハンドラが応答を返す前に呼ぶ。`Vec<(K, V)>`・`HashMap`・`BTreeMap`・`serde_json::Map` に使える。判定が `Ok(true)` 以外のものと、`org_id` が空のときの全フィールドを除く。見るのは最上位の名前だけ |
| `AuditSink` | 越境アクセス監査ログの出力先 trait（`MemoryAuditSink` 同梱）。外部応答は正当な 404 と越境 404 で完全同一のまま、監査ログのみで区別する |

- 注意: 検証**失敗**はキャッシュしない（キャッシュ汚染防止）。各型の詳細契約は rustdoc（`crates/plugin-hub-wiring/src/{gate,auth,consent,outbox,audit}.rs`・`crates/plugin-jwt/src/`）を参照
- `TenantGate::exempt_cors_preflight()`（0.7.0 以降）は 2.11 節の `JwtGate` の同名メソッドと同じ

## 2.11 plugin-jwt（core の feature なし・依存逆転型）

汎用 JWT 検証（RS256 / ES256）。組み込みのコード例は [feature 構成別サンプル](../guide/feature-samples.md)。

| 項目 | 内容 |
|------|------|
| 登録 | `Server::gate(JwtGate::new(auth))`。ハンドラは `JwtGate::<E>::verified(head)` で検証済みクレームを読む |
| `JwtPolicy` | `new(Issuer, Audiences, AllowedAlgorithms, TokenType)`（4 つとも必須） |
| `JwtPolicy::with_clock_skew(Duration)` | `exp`・`nbf` の判定で許す時計のずれ。既定 0 秒、上限 300 秒（`MAX_CLOCK_SKEW`。超過は `ClockSkewTooLarge`） |
| `JwtAuthenticator::builder(SharedKeySet, JwtPolicy)` | `cache_capacity(usize)`（検証キャッシュの容量。既定 `CACHE_CAPACITY` = 1024、上限 `MAX_CACHE_CAPACITY` = 65,536。0・超過は `CacheCapacityError`） / `unknown_key_notifier` / `unknown_key_min_interval` / `jwks_refresh_trigger`（feature `jwks-refresh`） / `dpop`（feature `dpop`） / `build` |
| `unknown_key_min_interval(Duration)` | `unknown_key_notifier` を呼ぶ最小間隔。既定 10 秒、1 秒未満は 0（毎回通知）。feature は不要。`jwks_refresh_trigger` には効かず、取り直しの間隔は `RefreshConfig` の `min_interval` で決まる |
| クレートの feature | `jwks-refresh`（[ガイド](../guide/jwks-refresh.md)）、`dpop`（[ガイド](../guide/dpop.md)）。どちらも既定で無効 |

0.7.0 で加わった設定:

- `JwtPolicy::with_max_lifetime(Duration)`: 有効期間（`exp - iat`）の上限。既定は無効。設定すると超過・`iat` の欠落・`exp < iat` を拒否する。秒単位で比べ、1 秒未満は `MaxLifetimeTooShort`。残り時間の上限ではない
- `JwtGate::exempt_cors_preflight()`: CORS プリフライトだけを認証の対象外にする。既定は無効。[使い方と注意](../guide/feature-samples.md#認証ゲートと併用するときのプリフライト)

## 2.12 plugin-csrf（core の feature なし・依存逆転型）

状態を変える要求の送信元検査。組み込みのコード例は [feature 構成別サンプル](../guide/feature-samples.md)。

| 項目 | 内容 |
|------|------|
| 登録 | `Server::gate(CsrfGate::builder().allow_origin("https://app.example.com").build()?)`。認証ゲートより先に登録する |
| `allow_origin(origin)` | `Sec-Fetch-Site` がない要求で許す `Origin`。完全一致、最大 64 件。空なら `Sec-Fetch-Site` だけで判定する |
| `exempt_path(path)` | 検査しないパス（`CsrfGateBuilder` の設定）。クエリを除いたパスとの完全一致で、接頭辞一致ではない。最大 64 件。飛ばすのは CSRF の検査だけ |
| 構築時検証 | `build()` は `Result<CsrfGate, CsrfConfigError>`。件数超過と形式不正を拒否する |

- 注意: `GET`・`HEAD`・`OPTIONS` は検査しない。別サイトからの WebSocket 接続は止まらないため、Cookie 認証の WebSocket では `WebSocketConfig::with_handshake_check` で `Origin` を検査する（[コード例](../guide/feature-samples.md#cookie-認証の-websocket-は-origin-を別に検査する)）

# Repository Structure: crates/ のその他のプラグイン

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
│   ├── plugin-tracing                 # 可観測性（サンプリング付きトレーシング）プラグイン（TASK-10.1、#56。
│   │                                    # REQ-10・PoC-10（サンプリングなし構成で RPS 劣化 31.6%）を踏まえ、
│   │                                    # 決定的カウンタ方式のサンプリング + 既定で非同期・バッファ済み I/O
│   │                                    # （tracing-appender の non_blocking writer）を提供。記録は
│   │                                    # method・path・status・elapsed_ms の 1 イベント。`crates/core` の
│   │                                    # `tracing` feature 経由で `Middleware` 拡張点配線、Middleware 型
│   │                                    # プラグイン境界パターンの第 1 号、`docs/design/plugin-boundary.md` 5.7 節）
│   ├── plugin-cors                    # CORS プラグイン（イシュー #305。`Middleware::on_response` が
│   │                                    # レスポンスへの参照を持たない観測専用契約のため使えず、
│   │                                    # 「レスポンス後処理型」という新パターン（`crate::plugin::
│   │                                    # finalize_response`、固定シグネチャの非公開シーム。
│   │                                    # ストリーミング応答は `finalize_streaming_head`）で配線。
│   │                                    # プリフライトは利用者が `preflight_response` を
│   │                                    # `Router::options_fallback`（#304）へ直接配線する 2 層構成。
│   │                                    # `crates/core` の `cors` feature 経由で `Server::cors(config)`
│   │                                    # 登録時のみ実リクエストへ CORS ヘッダを付与。外部依存ゼロ、
│   │                                    # `docs/design/plugin-boundary.md` の該当節を参照）
│   ├── plugin-compression             # レスポンス圧縮プラグイン（イシュー #321。`plugin-cors` が
│   │                                    # 確立した「レスポンス後処理型」シームの第 2 インスタンス、
│   │                                    # `finalize_response` で CORS の後に逐次適用。ストリーミング応答は
│   │                                    # `prepare_streaming_compression`、既定は無効）。gzip のみ実装
│   │                                    # （br はスコープ外）、外部依存は `flate2`（`rust_backend`、
│   │                                    # 純 Rust の miniz_oxide 実装に固定）のみ。ステータス・
│   │                                    # `Content-Type`・body サイズ・`Accept-Encoding` を判定基準に
│   │                                    # フェイルセーフに圧縮可否を決定。`crates/core` の
│   │                                    # `compression` feature 経由で `Server::compression(config)`
│   │                                    # 登録時のみ動作。BREACH 類似の情報漏洩リスクを doc に明記、
│   │                                    # `docs/design/plugin-boundary.md` 5.10 節を参照）。
│   │                                    # `StreamingGzipEncoder` +
│   │                                    # `begin_streaming_compression` で
│   │                                    # `Handler::handle_streaming`（#319）の chunked
│   │                                    # ストリーミング応答向けチャンク単位 gzip 圧縮も提供
│   │                                    # （イシュー #461、`compress_streaming` opt-in・
│   │                                    # 既定 OFF、`crates/core` 側の配線は `docs/repo-structure/crates-core.md` の `core` 参照。
│   │                                    # `docs/design/plugin-boundary.md` 5.10.6 節を参照）。
│   │                                    # イシュー #468 で圧縮処理を
│   │                                    # `plan_compression` / `compress_body` /
│   │                                    # `attach_compressed` の 3 関数へ分割公開し、
│   │                                    # `CompressionConfigBuilder::blocking_threshold`
│   │                                    # （既定 64 KiB）で `crates/core` 側の
│   │                                    # `spawn_blocking` オフロード判定に使うしきい値を
│   │                                    # 設定可能にした（本クレート自体は `tokio` に依存
│   │                                    # せず、依存最小構成を維持。実測根拠は
│   │                                    # `docs/design/plugin-boundary.md` 5.10.7 節）
│   ├── plugin-static                  # 静的ファイル配信プラグイン（イシュー #318。パス
│   │                                    # インターセプト型（`try_intercept`）+ `spawn_blocking`
│   │                                    # 変種。`crates/core` の `static` feature 経由で
│   │                                    # `Server::static_files(config)` 登録時のみ `GET` を
│   │                                    # 配信。二層防御（I/O 前の字句検証（先頭ドット
│   │                                    # セグメント拒否で `.env`・`.git/config` 等の機密
│   │                                    # ファイル配信も遮断）+ canonicalize 後の root 配下
│   │                                    # 検証）でパストラバーサル・シンボリックリンク脱出を
│   │                                    # 拒否し、未検出・検証失敗・サイズ超過は一律 404。
│   │                                    # 末尾スラッシュ 1 個（`<mount>/dir/`）はディレクトリ
│   │                                    # 要求として index.html を解決（連続スラッシュ拒否は
│   │                                    # 維持、イシュー #418）。内蔵 MIME テーブルへ
│   │                                    # `.webmanifest`（`application/manifest+json`）等の
│   │                                    # PWA/SSG 頻出拡張子を追加し、`StaticFilesConfigBuilder::
│   │                                    # mime(ext, content_type)` で内蔵テーブルにない拡張子を
│   │                                    # 利用者が追加登録できる（`content_type` は `&'static str`
│   │                                    # 限定・`build()` 時に拡張子/値の形式検証でヘッダ
│   │                                    # インジェクションを遮断、イシュー #423）。
│   │                                    # `StaticFilesConfigBuilder::fallthrough_on_miss`
│   │                                    # （既定 `false`、イシュー #419）を有効にすると
│   │                                    # 未ヒット GET を一律 `None` で下流 `Handler`
│   │                                    # （`Router` 等）へフォールスルーし、mount `/`
│   │                                    # + 動的エンドポイント共存構成を可能にする。外部依存ゼロ
│   │                                    # （`fandhe-backend-http` + `tokio` の `rt` feature のみ）、
│   │                                    # `docs/design/plugin-boundary.md` 5.11 節を参照）。
│   │                                    # イシュー #680 で `is_safe_segment` へ `:` 拒否
│   │                                    # （Windows ドライブプレフィックスによる `root` 拘束
│   │                                    # 崩壊対策・NTFS ADS 構文防止）と、`canonicalize` 後の
│   │                                    # 実パスを再検証する `resolved_path_is_safe`（8.3 短縮
│   │                                    # ファイル名エイリアスによるドットファイル保護バイパス
│   │                                    # 対策）を追加し、二層防御が 3 OS（親 #679・PR #685 の
│   │                                    # `ubuntu-latest`/`macos-latest`/`windows-latest`
│   │                                    # test matrix）で一貫して機能することをテストで保証した
│   │                                    # （本番コードは元々 `cfg(unix)` 非依存。テスト側のみ
│   │                                    # `test_symlink_file`/`test_symlink_dir` ヘルパで OS
│   │                                    # 分岐、詳細は `docs/design/plugin-boundary.md` 5.11.3.2 節）
│   ├── plugin-jwt                     # 汎用 JWT 検証プラグイン（REQ-16、イシュー #811〜#821）。
│   │                                    # Gate 型・依存逆転型（`RequestGate` 実装 `JwtGate`、
│   │                                    # core に feature も再エクスポートも置かず、利用側が
│   │                                    # 直接依存して `Server::gate` で登録）。RS256・ES256、
│   │                                    # `iss`/`aud`/`typ`/許可 `alg` 必須の `JwtPolicy`、JWKS
│   │                                    # 鍵集合（`SharedKeySet` で差し替え）、検証結果キャッシュ、
│   │                                    # 未知 `kid` 通知口。hub-wiring から唯一の plugin→plugin
│   │                                    # 依存を受ける。0.5.0 で初公開。設計は
│   │                                    # `docs/design/jwt-verify-plugin.md`。opt-in で `JwtPolicy::with_max_lifetime` による
│   │                                    # 有効期間（`exp - iat`）の上限検査（既定無効、イシュー #968、設計 10 章）。opt-in feature
│   │                                    # `jwks-refresh`（イシュー #893〜#898、0.6.0 で公開済み）で
│   │                                    # ゲートの外の JWKS 取り直しタスク（`JwksRefresher`・
│   │                                    # 取得関数 trait `JwksFetcher`・`RefreshConfig`・
│   │                                    # `RefreshTrigger`）を提供。HTTP・TLS は持たず取得関数は
│   │                                    # アプリが書く（実装例 `docs/guide/jwks-refresh.md`）。
│   │                                    # 追加依存は optional の `tokio`（time・sync）のみ。
│   │                                    # opt-in feature `dpop`（RFC 9449 の DPoP 結合トークン検証、
│   │                                    # イシュー #900〜#907、0.6.0 で公開済み、新規依存なし）で
│   │                                    # `JwtAuthenticatorBuilder::dpop`・`DpopConfig`/`DpopMode`・
│   │                                    # `ReplayStore`（`jti` の有界な保持）を提供。拒否は 401 +
│   │                                    # `WWW-Authenticate: DPoP`。`jti` はプロセス内のみで
│   │                                    # インスタンス間では共有しない既知の限界、DPoP を設定しない
│   │                                    # 下流は結合トークンも bearer として受理する（ガイド
│   │                                    # `docs/guide/dpop.md`、設計 `jwt-verify-plugin.md` 9 章）
│   │   └── fuzz/                      # cargo-fuzz 専用クレート（root workspace から exclude、
│   │                                    # `crates/http/fuzz` と同パターン、イシュー #818。DPoP proof
│   │                                    # 解析部の target `dpop_*` 3 本を追加、イシュー #902）
│   │                                    # lock はコミットせず、監査時に生成する（設定は専用の `deny.toml`、#1584）
│   ├── plugin-hub-wiring              # hub 共通配線（テナント境界ゲート等、Gate 型）。opt-in feature
│   │                                    # `dpop`（イシュー #905、既定無効）は `fandhe-backend-plugin-jwt/dpop`
│   │                                    # の転送のみで新規依存なし。有効化は
│   │                                    # `--features dpop`。有効にしただけでは挙動は変わらず、DPoP を
│   │                                    # 設定した認証器を別途 `TenantGateConfig::from_authenticator`
│   │                                    # に渡したときだけ DPoP 検証と `WWW-Authenticate: DPoP`
│   │                                    # チャレンジが働く（`docs/design/jwt-verify-plugin.md` 9.10 節）。
│   │                                    # 未同意のフィールドを応答から除く `filter_fields` を持つ
│   │                                    # （`src/consent.rs`。ハンドラから呼ぶ）
│   ├── plugin-csrf                    # CSRF 検査ゲートプラグイン（REQ-17、イシュー #825/#826）。
│   │                                    # Gate 型・依存逆転型（`RequestGate` 実装 `CsrfGate`、
│   │                                    # core に feature なし、利用側が直接依存して
│   │                                    # `Server::gate` で登録）。`GET`/`HEAD`/`OPTIONS` 以外を
│   │                                    # `Sec-Fetch-Site` / `Origin` で検査し、両ヘッダなしは拒否、
│   │                                    # 除外パスは完全一致のみ、拒否は本文なしの `403`。外部依存なし・
│   │                                    # `#![forbid(unsafe_code)]`。推奨は CSRF ゲートを認証ゲートより
│   │                                    # 先に登録。0.5.0 で初公開。設計は
│   │                                    # `docs/design/plugin-boundary.md` 5.6.6 節、受け入れは
│   │                                    # `docs/acceptance/req17-csrf-gate.md`
│   ├── plugin-*                       # 他の feature 着脱プラグイン（TASK-2.1 以降で追加予定）
│   └── axum-ref                       # 性能比較用参照実装（TASK-1.2 で追加）
```

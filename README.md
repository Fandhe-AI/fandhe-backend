# fandhe-backend

AI によるセキュリティ脆弱性発見リスクに備え、Rust で新規構築する軽量・高速・高並行なバックエンドフレームワークです。axum 級の性能を目標に、プラグインによる拡張（WebRTC / WebSocket）、GraphQL、OpenAPI 自動生成と、それを経由した TypeScript 型生成（openapi-typescript）、容易なロギングを備えます。

> 正式名称は **`fandhe-backend`** に確定しています（決定経緯・可用性証跡・
> 新旧マッピングは
> [`docs/design/framework-naming.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/framework-naming.md) 参照）。

## インストール

crates.io（v0.7.3、2026-12-21 公開済み。変更履歴は `CHANGELOG.md` 参照）から
最小コアのみを使う場合は:

```bash
cargo add fandhe-backend-core
```

プラグインは Cargo feature で着脱します（pay-for-what-you-use。無効な feature の依存・コードはバイナリに一切含まれません）:

```bash
# 例: WebSocket プラグインを有効化
cargo add fandhe-backend-core --features websocket

# 例: 複数 feature の同時有効化
cargo add fandhe-backend-core --features graphql,openapi,cors
```

公開対象クレートは `fandhe-backend-http` / `fandhe-backend-routes` / `fandhe-backend-core` と
`fandhe-backend-plugin-*`（websocket / graphql / openapi / webrtc / webrtc-proxy / tracing /
hub-wiring / jwt / csrf / cors / compression / static）の 15 クレートで、すべて同一バージョン
（lockstep）で公開します。現時点の crates.io 公開版は 0.7.3（2026-12-21 公開、15 クレート。
`fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` は 0.5.0 で初公開。
変更履歴は `CHANGELOG.md`、公開手順は `docs/design/crates-io-release.md` 参照）です。
通常は `fandhe-backend-core` の feature 経由で利用し、
個別クレートを直接依存に追加する必要はありません
（Gate 型の `fandhe-backend-plugin-hub-wiring` ・`fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` は
core の feature を持たない独立クレートで、直接依存に加えて `Server::gate` で登録します）。

`fandhe-backend-plugin-jwt` には、JWKS を定期的・未知の `kid` を契機に取り直す opt-in の
feature `jwks-refresh` があります（`cargo add fandhe-backend-plugin-jwt --features jwks-refresh`。
crates.io 公開版 0.6.0 以降で利用できます）。HTTP クライアントは持たず、取得関数を
アプリが渡します。書き方は
[JWKS の取り直しガイド](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/jwks-refresh.md)
を参照してください。

`fandhe-backend-plugin-jwt` には、DPoP（RFC 9449）で結合されたアクセストークンを検証する opt-in の
feature `dpop` もあります（`cargo add fandhe-backend-plugin-jwt --features dpop`。新規依存なし。
crates.io 公開版 0.6.0 以降で利用できます）。DPoP を設定していないゲートは結合
トークンも bearer として受理するため、強制したい下流は必ず設定してください。`jti` の保持は
インスタンス間で共有しない既知の限界があります。設定例は
[DPoP ガイド](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/dpop.md)
を参照してください。

`fandhe-backend-plugin-hub-wiring` には、DPoP の検証を使える opt-in の feature `dpop` があります
（`cargo add fandhe-backend-plugin-hub-wiring --features dpop`。`fandhe-backend-plugin-jwt/dpop` の
転送のみで新規依存はありません。crates.io 公開版 0.6.0 以降で利用できます）。有効にしただけでは挙動は変わらず、DPoP を設定した認証器を別途
`TenantGateConfig::from_authenticator` に渡したときだけ DPoP の検証と `WWW-Authenticate: DPoP` の
チャレンジが働きます（設定例は上記の
[DPoP ガイド](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/dpop.md)）。

## Getting Started

crates.io からの依存追加〜最小サーバ起動までの最短手順は [`docs/guide/getting-started.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/getting-started.md) を、
feature 構成別のサンプル（websocket / graphql / webrtc 系 / tracing / openapi / cors / compression / static / hub-wiring）は
[`docs/guide/feature-samples.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/feature-samples.md) を、
拡張点の実装まで含むチュートリアルは [`docs/guide/tutorial.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/guide/tutorial.md) を参照してください。
利用者向けドキュメントサイトは <https://fandhe-ai.github.io/fandhe-backend/> にあります。

## 仕様

仕様書（ブレスト〜PoC〜要件定義〜タスク分解〜ロードマップ）は [Fandhe-AI/fandhe-backend-spec](https://github.com/Fandhe-AI/fandhe-backend-spec) で管理し、`docs/spec/` にサブモジュールとして取り込んでいます。
仕様書リポジトリは非公開で、取得は関係者だけの任意の作業です（開発・ビルド・テストには不要で、
`make setup` も取得しません）。権限のある方は `make spec`（`git submodule update --init docs/spec`）で
取得できます。下表の `docs/spec/*` へのリンクは関係者のみ参照できます。

| ドキュメント | 内容 |
|-------------|------|
| [`docs/spec/04-behavior/`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/04-behavior/README.md) | ビヘイビア定義（振る舞いの正本。優先度・ステータス付き。旧要件定義 REQ-1〜17 の移行先） |
| [`docs/spec/archive/04-requirements.pre-behavior.md`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/archive/04-requirements.pre-behavior.md) | 旧要件定義（MoSCoW 優先度付き要件・受け入れ基準。アーカイブ） |
| [`docs/spec/05-tasks.md`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/05-tasks.md) | タスク分解（全 56 タスク・依存関係・工数） |
| [`docs/spec/06-roadmap.md`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/06-roadmap.md) | マイルストーン MS-1〜MS-6・着手判定 |

## 開発の進め方

`docs/spec/06-roadmap.md` のマイルストーン MS-1〜MS-6 は仕様書上の計画区分で、いずれも実装済みです。現在の変更は GitHub Issue 起点で進めます（手順は [`CONTRIBUTING.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/CONTRIBUTING.md) の「開発フロー」）。

- **MS-1**: 基盤構築（`cargo workspace`・CI・依存監査ベースライン）・最小コア（HTTP/1.1・3 種拡張点。のちに `Interceptor` を加えて 4 種）・プラグイン機構
- **MS-2〜MS-4**: Must 要件（性能ベンチマーク・セキュリティ・OpenAPI 自動生成ほか）
- **MS-5〜MS-6**: Should 要件（GraphQL・OpenAPI 経由の TypeScript 型生成（[`ts/`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/openapi-typescript-pipeline.md)）・WebRTC / WebSocket プラグイン・micro-service-hub 共通配線）

## 開発環境の構築

開発タスクは `Makefile` に集約しています。クローン後に `make setup` を実行すると
git hooks（lefthook）の配線が完了します（lefthook が PATH に無い場合は `npx`（Node.js）で実行します）。
仕様書 submodule は関係者だけが `make spec` で任意に取得します。

```bash
git clone git@github.com:Fandhe-AI/fandhe-backend.git
cd fandhe-backend
make setup    # lefthook install（pre-commit / commit-msg フック配線）

make help     # ターゲット一覧（Make 非依存の一覧は scripts/help.sh）
make build    # デフォルト構成のビルド
make test-all # 全 feature 有効のテスト（doc test 含む）
make lint     # cargo fmt --check + clippy -D warnings（CI と同一コマンド）
```

git hooks は [lefthook](https://lefthook.dev/)（`lefthook.yml`）で管理し、pre-commit で
staged の `.rs` に対する `rustfmt --check`、commit-msg で Conventional Commits 形式検証
（`scripts/commit-msg-check.sh`、外部依存なし）を行います。`--no-verify` での
スキップは禁止です（[`CONTRIBUTING.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/CONTRIBUTING.md) 参照）。

ホスト環境に Rust ツールチェーンを入れずに開発する場合は Docker を使えます
（`Dockerfile` / `compose.yaml`）:

```bash
make docker-build  # 開発用イメージのビルド
make docker-shell  # コンテナのシェルに入る（リポジトリを /work にマウント）
make docker-test   # コンテナ内で make test-all を実行
```

エディタ設定は `.editorconfig` で統一しています（Rust は rustfmt と同じ 4 スペース）。

ビルド成果物（`target/`）は肥大化しやすいため、ルート `Cargo.toml` の
`[profile.dev.package."*"]` で依存クレート（workspace 外）のデバッグ情報を行番号のみに
しています（`dev`・`test` に効き、本リポのクレートは full debuginfo のままです。panic 位置・
バックトレースの行番号は残り、デバッガで依存の変数・型を見られなくなるだけです）。
溜まった古い成果物は `cargo install cargo-sweep` のうえ `cargo sweep --time 14`
（14 日以上使われていない成果物を削除）や `cargo sweep --installed`（rustup に現存しない
ツールチェーンでビルドした成果物を削除）で消せます。

## コントリビュート

開発フロー・コミット規約・設計原則は [`CONTRIBUTING.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/CONTRIBUTING.md) を参照してください。

## ライセンス

本プロジェクトは [MIT ライセンス](https://github.com/Fandhe-AI/fandhe-backend/blob/main/LICENSE-MIT) と
[Apache License 2.0](https://github.com/Fandhe-AI/fandhe-backend/blob/main/LICENSE-APACHE) の
デュアルライセンスで提供されます。あなたが本プロジェクトへ提出する Contribution は、明示的な
別段の定めがない限り、上記デュアルライセンスの下で提供されるものとみなされます
（詳細は [`CONTRIBUTING.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/CONTRIBUTING.md) を参照）。

crates.io への公開手順（名前確保・所有権・リリース CI）は
[`docs/design/crates-io-release.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/crates-io-release.md)
で定めています。

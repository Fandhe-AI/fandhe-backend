# 利用者向けガイド

`docs/guide/` は fandhe-backend を**使う**ための入口です。
内部の要件・設計記録（`docs/design/`・`docs/spec/`）とは責務が異なり、
本ディレクトリは「どう使うか」だけを扱います。

## 対象読者

`docs/spec/04-behavior/README.md` の「適用範囲（利用者区分）」に合わせ、次の 3 層を読者として想定します。

- **一次消費者**: Fandhe 内製サービスからフレームワークを使うチーム
- **二次消費者**: 一次消費者が構築したサービスを利用するチーム
- **外部ユーザー**: OSS 公開後に本リポジトリを直接利用するユーザー

いずれの読者も、まずは [`getting-started.md`](./getting-started.md) から読み進めてください。

## 文書一覧

| 文書 | 内容 |
|------|------|
| [`getting-started.md`](./getting-started.md) | crates.io からの依存追加〜最小サーバ起動〜動作確認までの最短手順 |
| [`feature-samples.md`](./feature-samples.md) | Cargo feature とプラグイン（websocket / graphql / openapi / webrtc 系 / tracing / cors / compression / static / jwt / csrf / hub-wiring）ごとの最小サンプルと実行手順 |
| [`tutorial.md`](./tutorial.md) | 最小サーバ→拡張点の実装→feature 有効化まで段階的に学ぶチュートリアル |
| [`extension-points.md`](./extension-points.md) | 4 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate` / `Interceptor`）と、I/O を待って要求を通すか決める検査点 `AsyncRequestCheck` の契約の比較と自作手順 |
| [`streaming.md`](./streaming.md) | `handle_streaming` による chunked ストリーミング応答の使い方と、`handle` との使い分け |
| [`graceful-shutdown.md`](./graceful-shutdown.md) | `BoundServer::run_until` による安全な停止、猶予時間の設定、稼働中の listener 差し替え |
| [`jwks-refresh.md`](./jwks-refresh.md) | `fandhe-backend-plugin-jwt` の `jwks-refresh` feature。JWKS 取得関数の実装例（SSRF・サイズ上限・時間切れの契約）と取り直しタスクの配線 |
| [`dpop.md`](./dpop.md) | `fandhe-backend-plugin-jwt` の `dpop` feature。DPoP 結合トークンの検証の設定・配線例、`jti` を共有しない既知の限界 |
| [`build-optimization.md`](./build-optimization.md) | 推奨ビルド設定（LTO fat・`codegen-units = 1`）、PGO の手順、BOLT・アロケータの効果と代償（測定値は出典付き） |
| [`per-core-capacity.md`](./per-core-capacity.md) | 実験 feature `unstable-per-core` の容量計画（飽和値・スケール指標・余裕）と既定構成への切り戻しの条件・手順 |
| [`ws-gate-extensions.md`](./ws-gate-extensions.md) | ゲートの検証結果を WebSocket のフック・`on_open`・`on_message_with_ctx`・`on_close` から読む方法と、セッション中は `exp` を再検証しない既知の限界 |

## サンプルコードの原則（二重管理をしない）

本ガイドはサンプルコードの全文を markdown に複製しません。実行可能なサンプルは
`crates/core/examples/*`（`cargo run --example <name>` で実行できる）と
`crates/core/src/lib.rs` のクレート doc（`cargo test --doc` で検証される doc test）を
「正」とし、本ガイドはそれらへの導線と実行手順のみを提供します。
markdown に複製したコードは `cargo test --doc` の対象にならないため、本ガイドと `docs/api` の
Rust のコード例は、独立クレート `tools/doc-examples` が CI の `cargo doc` ジョブでコンパイルして
検査します（[`tools/doc-examples/README.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/tools/doc-examples/README.md)、
`bash scripts/doc-examples-check.sh`）。fence が `rust` の例は実行し、`rust,no_run` の例はコンパイルだけします。
ただし `rust` の例でも、関数や impl だけを並べた例（登録表の `Wrap::ITEMS`）はコンパイルだけで、実行しません。
`rust,ignore` は検査から外す例で、理由は `tools/doc-examples/src/manifest.rs` に書きます。
Rust の例を足すときは、同じファイルの登録（前置きや除外の理由）も足してください。登録のない例や、
言語名のない fence はビルドエラーになります。変更が入った場合は
サンプル側を更新すればガイドの記載（コマンド・パス・feature 名）はそのまま有効です。

検査から外している例は 5 つの文書の計 6 例です。
[`build-optimization.md`](./build-optimization.md) の `#[global_allocator]` の 2 例（外部のアロケータ crate が
必要で、1 バイナリに 1 つしか置けません）、[`jwks-refresh.md`](./jwks-refresh.md) の取得関数
（利用側が選ぶ HTTP クライアントに依存し、フレームワークの依存に加えられません）、
[`extension-points.md`](./extension-points.md) のゲートとハンドラの受け渡し（`impl` の外の断片を
並べた説明）、[`feature-samples.md`](./feature-samples.md) の GraphQL の resolver
（async-graphql への直接依存が必要です）、[`streaming.md`](./streaming.md) のハートビート（受信側と
`tokio::select!` を含む断片で、`crates/core/tests/streaming_heartbeat.rs` が同じ流れを検査します）。これらも呼び出し形は rustdoc の doc test を「正」とします。
4 スペースの字下げだけのコードブロックは検出できないため、Rust の例は必ず fence で書いてください。

`crates/core/examples/*` は feature 単体の実装パターンを示す最小 example ですが、
独立したプロジェクトとしてそのまま `cargo run` したい場合は
[`examples/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/examples/)
（Next.js 流の `with-<feature>` 独立サンプル集）を、複数 feature を組み合わせた
実運用形の雛形は
[`templates/app/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/templates/app/)
を参照してください。サンプル置き場の重複回避方針の詳細は
[`examples/README.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/examples/README.md)
にまとめてあります（本節では再掲しません）。

## 設計・要件との対応

- 実装がどう作られているかは [`docs/design/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/docs/design/) を参照（例:
  [`plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md) はプラグイン境界パターンの
  詳細）
- 振る舞い・受け入れ基準は [`docs/spec/04-behavior/`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/04-behavior/README.md) を参照
  （旧要件定義は [`archive/04-requirements.pre-behavior.md`](https://github.com/Fandhe-AI/fandhe-backend-spec/blob/main/archive/04-requirements.pre-behavior.md) に保存）

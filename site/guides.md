# ガイド一覧

Guides セクションは fandhe-backend を**使う**ための利用者向けガイド群です。
「どう作るか」を扱う `docs/design/` や「何を作るか」を扱う `docs/spec/` とは
責務が異なり、本セクションは「どう使うか」だけを扱います。まず読む対象を
決めかねる場合は [Getting Started](../docs/guide/getting-started.md) から
着手してください（crates.io からの導入〜最小サーバ起動〜動作確認までの最短手順。クローンは不要）。

## 収録ガイド

- [ガイドの読み方](../docs/guide/README.md) — 対象読者（一次消費者・二次消費者・
  外部ユーザー）の想定、`docs/design/`・`docs/spec/` との責務分離、サンプルコードを
  markdown に複製しない原則
- [Getting Started](../docs/guide/getting-started.md) — crates.io からの
  導入・最小サーバの起動・動作確認までの最短手順（リポジトリのクローンは不要）
- [feature 構成別サンプル](../docs/guide/feature-samples.md) — websocket /
  graphql / openapi / webrtc 系 / tracing 等、Cargo feature ごとの有効化方法・
  実行可能なサンプル・pay-for-what-you-use の検証手順
- [チュートリアル](../docs/guide/tutorial.md) — 最小サーバから始め、拡張点
  （`Middleware`）の実装、feature 有効化までを段階的に学ぶ
- [拡張点自作ガイド](../docs/guide/extension-points.md) — 4 拡張点
  （`Middleware` / `UpgradeHandler` / `RequestGate` / `Interceptor`）と、I/O を待って決める検査点
  `AsyncRequestCheck` の契約と自作手順
- [レスポンスストリーミング](../docs/guide/streaming.md) — chunked
  ストリーミング送信（`handle_streaming`）の使い方
- [graceful shutdown](../docs/guide/graceful-shutdown.md) —
  `BoundServer::run_until` による安全な停止手順と grace 上限設定
- [JWKS の取り直し（jwks-refresh）](../docs/guide/jwks-refresh.md) —
  `fandhe-backend-plugin-jwt` の opt-in feature。取得関数（HTTP クライアント）の
  安全な書き方と、取り直しタスクの配線手順
- [DPoP 結合トークンの検証（dpop）](../docs/guide/dpop.md) —
  `fandhe-backend-plugin-jwt` の opt-in feature。DPoP の設定・配線例と、`jti` を
  インスタンス間で共有しない既知の限界
- [ゲートの値を WebSocket で使う](../docs/guide/ws-gate-extensions.md) —
  `RequestGate` の検証結果を WebSocket のフックとハンドラから読む方法と、セッション中は
  `exp` を再検証しない既知の限界
- [推奨ビルド設定と PGO](../docs/guide/build-optimization.md) —
  release profile の推奨設定、PGO の手順、BOLT・アロケータの効果と代償（効果の小さい項目はそう書く）

- [per-core の容量計画と切り戻し](../docs/guide/per-core-capacity.md) —
  実験 feature `unstable-per-core` の飽和値の参考値・スケール指標・既定構成への切り戻し手順

GitHub 上の実体は
[`docs/guide/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/docs/guide)
を参照してください。

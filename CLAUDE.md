# CLAUDE.md

## Overview

**fandhe-backend**（正式名称確定、#200。命名根拠・可用性証跡・反映方針は
[`docs/design/framework-naming.md`](docs/design/framework-naming.md)
参照）は、AI によるセキュリティ脆弱性発見リスクに備え、Rust で新規構築する
軽量・高速・高並行なバックエンドフレームワーク。axum 級の性能を目標に、
**最小コア + Cargo feature 駆動プラグイン** 設計で、WebSocket / GraphQL / WebRTC /
OpenAPI 自動生成 / hub 配線 / 可観測性を段階的に拡張できる。

核となる 2 原則:
- **pay-for-what-you-use**: feature を無効化したら依存・コード・`unsafe`・バイナリ増をゼロにする
- **AI ファースト保守性**: doc test・網羅テスト・CI ガードレールで AI が安全に保守できる状態を保つ

公開対象 15 クレート（http / routes / core / plugin-* 12 種。plugin-jwt・plugin-csrf は
0.5.0 で初公開）を crates.io へ lockstep
バージョニングで公開する（恒久非公開: axum-ref / ws-load-client）。現行公開版は
0.6.1（2026-10-28）。手順・区分は `docs/design/crates-io-release.md` 参照。

仕様書は [Fandhe-AI/fandhe-backend-spec](https://github.com/Fandhe-AI/fandhe-backend-spec) を
`docs/spec/`（submodule）に取り込む。実装は `docs/spec/06-roadmap.md` の MS-1〜MS-6 に従い、
最初のタスクは TASK-1.1（`cargo workspace`・CI 基盤整備）。

## Repository Structure

```
fandhe-backend/
├── CLAUDE.md              # 本ファイル（Claude Code 運用ガイド）
├── AGENTS.md              # 横断的設計規約（TASK-2.3）+ AI エージェント向け変更ガイド
│                            # （モジュール境界・変更手順・判定基準・エスカレーション基準、TASK-11.3）
├── README.md
├── LICENSE-MIT            # MIT ライセンス（デュアルライセンスの一方、イシュー #94）
├── LICENSE-APACHE         # Apache License 2.0（デュアルライセンスの一方、イシュー #94）
├── CONTRIBUTING.md        # 貢献ガイド（開発フロー・コミット規約・設計原則・ライセンス同意、イシュー #94）
├── skills-lock.json       # 導入スキルのロック
├── Makefile               # 開発タスクの入口（setup / build / test / lint / audit / docker-*。
│                            # CI と同一コマンドをローカル再現、`make help` で一覧。薄い入口で
│                            # 複数行処理は scripts/ へ。編集方針は .claude/rules/makefile.md）
├── lefthook.yml           # git hooks 定義（pre-commit: staged .rs の rustfmt --check、commit-msg:
│                            # Conventional Commits 検証。`make hooks` で配線。編集方針は
│                            # .claude/rules/git-hooks.md）
├── .editorconfig          # エディタ設定統一（Rust 4 スペース・YAML/TOML 等 2 スペース）
├── .gitattributes         # `* text=auto eol=lf` でチェックアウト時の改行を LF に正規化
│                            # （`fuzz/corpus/**`・CRLF フィクスチャは `-text` で除外、
│                            # Windows matrix ランナーでの `cargo fmt --check` 偽陽性防止、
│                            # イシュー #679）
├── Dockerfile             # 開発用コンテナイメージ（rust:slim + rustfmt/clippy。本番配布用ではない）
├── compose.yaml           # 開発用 Docker Compose（`make docker-shell` / `make docker-test`。
│                            # cargo レジストリ・target をボリュームで高速化）
├── docs/
│   ├── spec/               # 仕様書 submodule（要件・タスク・ロードマップ）
│   ├── design/             # リポジトリ側設計ドキュメント（実装フェーズの設計判断を記録）
│   │   ├── crates-io-release.md  # crates.io 公開手順（名前確保・所有権・リリース CI、イシュー #94）
│   │   ├── interceptor-extension-point.md  # ユーザー向けインターセプト・レスポンス改変
│   │   │                            # 拡張点 `Interceptor` の設計判断（イシュー #420。3 拡張点で
│   │   │                            # 表現できない根拠・評価順序・fail-closed 除外を記録）
│   │   ├── finalize-seam-public-api.md  # `finalize_response` / `finalize_streaming_head`
│   │   │                            # （レスポンス後処理型シーム）の公開 API 化の採否検討
│   │   │                            # （イシュー #462。`Interceptor::map_response` との棲み分け・
│   │   │                            # 不採用根拠・再検討条件を記録。結論は不採用）
│   │   ├── docs-site-redesign.md  # （1〜13 節は移行前の自前生成器の設計記録。現行の
│   │   │                            # 運用手順は 14 節）GitHub Pages docs サイト刷新設計（イシュー #388、
│   │   │                            # 親 #384。3 カラムレイアウト・依存ゼロ全文検索・
│   │   │                            # 公開範囲規約（issue/TASK 番号記述の docs/design/ への
│   │   │                            # 集約）を fandhe-frontend 設計正典から翻訳、#389〜#399 の根拠）
│   │   ├── v1-scope-tls-multipart.md  # TLS 終端・multipart/form-data の v1 スコープ方針
│   │   │                            # （フレームワーク本体では扱わず、TLS はリバース
│   │   │                            # プロキシ前提・multipart は raw body 受理のみ、
│   │   │                            # イシュー #322。docs/spec 除外事項表 #8・#9 と対応）
│   │   ├── bench-load-tools.md  # 開ループ（M1'）・pipelining（M2）の負荷ツール選定と A/A の方法
│   │   │                            # （イシュー #1084。oha 採用・wrk 暫定・CO 実証）
│   │   ├── bench-hosted-runner.md  # GitHub Actions 無料枠ホステッドランナーでの
│   │   │                            # ベンチ運用方式（イシュー #611、ベンチ判定安定化
│   │   │                            # ツリー #607 Phase 1。issue593 9 節が観測した共有
│   │   │                            # self-hosted ホスト固有の p95 判定不安定性が、週次
│   │   │                            # ベンチ（`bench-schedule.yml`）移行後（#554）の全 run
│   │   │                            # （成功・失敗を問わず母集団を列挙、n=3 が全数）では
│   │   │                            # 再現しないことを確認し、axum 比判定を主判定として
│   │   │                            # 維持しつつ、その構造的弱点（baseline・core が同方向に
│   │   │                            # 悪化する run を検知できない）を明示的な受容条件・
│   │   │                            # 再検討トリガ付きで残存リスクとして記録した上で、
│   │   │                            # 交互ペア測定（#613、方式 1 FAIL 時の退行帰属限定）・
│   │   │                            # 決定的計測（#615、カデンツ未確定）・しきい値再設計
│   │   │                            # （#612）の役割分担を確定）
│   │   ├── ws-cancellation-propagation.md  # WS 委譲タスクへのキャンセル伝播機構の設計
│   │                            # （イシュー #490、REQ-4。最終 graceful shutdown（#313）・
│   │                            # rebind 世代 drain（#485/#488）双方の grace 超過
│   │                            # 強制クローズ対象外にある WebSocket 委譲セッション
│   │                            # へキャンセルを伝播する機構を設計。世代別
│   │                            # `tokio::sync::watch` + 委譲境界はキャンセル
│   │                            # `Future` として受け渡す方式を採用、`UpgradeHandler`
│   │                            # シグネチャ変更は不要（3 層構造）、
│   │                            # `fandhe_backend_plugin_websocket::handle_upgrade`
│   │                            # は breaking change として扱う方針を記録。コード
│   │                            # 実装は #491（コア配線）・#492（plugin-websocket
│   │                            # の Close ハンドシェイク実装）・#493（両経路の
│   │                            # 統合テスト・既知の限界 doc 更新）で完了済み。
│   │                            # #499（10 節）でキャンセルの適用範囲を受信待ちから
│   │                            # ユーザーハンドラ実行中・返信/Close 送出中へ拡大し、
│   │                            # `race_cancel` による即時打ち切り意味論を採用）
│   │   ├── accept-loop-on-worker.md  # `run` / `run_until` の accept ループを tokio worker
│   │   │                        # タスクで回す設計（イシュー #1203。shutdown は呼び出し側で
│   │   │                        # poll して oneshot で中継、外部キャンセルは abort、
│   │   │                        # シグネチャ不変）
│   │   ├── per-core-runtime-decision.md  # P5 per-core accept モデルの採否検討
│   │   │                        # （イシュー #589、親 #581 Phase 2、ルート #579。
│   │   │                        # actix-web/ntex 帯（約 54 万 RPS）到達に必要な構造を、
│   │   │                        # accept 並列化（`SO_REUSEPORT` + コアごとの accept
│   │   │                        # 経路、`Send` 契約維持、軸 A）とハンドラの `!Send`
│   │   │                        # 許容（`Rc`/`RefCell`、軸 B）の独立した 2 軸に分解
│   │   │                        # して評価。軸 A 単独は 4 拡張点 trait・
│   │   │                        # `crates/routes` ハンドラ型・13 公開クレートの
│   │   │                        # バージョニングに影響せず、accept/bind 層と
│   │   │                        # graceful shutdown（#313）・rebind 世代 drain
│   │   │                        # （#485/#488）・WS 世代キャンセル（#489〜#499）・
│   │   │                        # `SessionDrain`（#498）の 4 並行機構に影響範囲を
│   │   │                        # 限定できる。軸 B を伴う一般形のみ全公開契約・
│   │   │                        # 13 公開クレートの breaking change に波及し影響範囲を
│   │   │                        # 限定できないため、軸 A + 軸 B の一般形を不採用と
│   │   │                        # 結論（軸 A 単独案は否定せず、opt-in feature 化案の
│   │   │                        # 第一候補として再検討条件に明記）。fail-closed 原則を
│   │   │                        # 根拠に記録。状態は「一部を ADR-3
│   │   │                        # （`per-core-runtime-v2.md`）で上書き、結論は保留」
│   │   │                        # （#1111・#1112。上書きは根拠 4 と再検討条件のみ、
│   │   │                        # 本文は旧判断の記録として残す）
│   │   ├── per-core-runtime-v2.md  # ADR-3（per-core 実行モデル v2、承認済み・結論は保留）（イシュー
│   │   │                        # #1110、承認は #1111）。冒頭に承認してほしいこと（腕の選択・
│   │   │                        # 障害の契約・ワーカ単位の接続上限・`AC-L3-3` の許容差）の
│   │   │                        # 推奨と根拠を置く。S1 の総合判定「保留（hold）」を踏まえ腕は
│   │   │                        # 保留を推奨（決まらない場合の第一候補は腕 (b)）。Go になった
│   │   │                        # 場合の設計（ランタイムの所有・対応 OS・`unstable-per-core` と
│   │   │                        # 切り戻し）と判定を覆すのに要る計測を記録。#589 の旧判断を上書きする予定
│   │   ├── zero-copy-request-head.md  # P1 ヘッダゼロコピー化（`RequestHead` の Range
│   │   │                        # 保持）の設計検討（イシュー #588、性能改善ツリー #579
│   │   │                        # Phase 2。公開 API 影響の全量調査（72 参照ファイル）・
│   │   │                        # ライフタイム設計 3 案比較（借用+Range／所有バッファ
│   │   │                        # +Range／Cow）・段階移行 3 案比較・alloc プロファイル
│   │   │                        # 実測（現状 N=10 ヘッダで 27 alloc/req → 採用案で
│   │   │                        # 定数 2 alloc/req 見込み）・fuzz/DoS 上限/UTF-8 検証の
│   │   │                        # 不変条件・`unsafe` 不使用方針を記録。採用案は所有
│   │   │                        # ヘッドバッファ + `Range<usize>` 保持（ライフタイム
│   │   │                        # パラメータ非導入、4 拡張点 trait シグネチャ無変更）。
│   │   │                        # Phase 3 実装 issue（#590〜#593）の受け入れ基準確定
│   │   │                        # まで含む、ドラフト・PR レビューで最終承認、コード
│   │   │                        # 変更は Phase 3（ユーザー承認後）が担う）
│   │   ├── deterministic-microbench.md  # 決定的マイクロベンチ（per-request alloc カウンタ）
│   │   │                        # の方式選定・カデンツ確定（イシュー #615、
│   │   │                        # `docs/design/bench-hosted-runner.md` Phase 1 が
│   │   │                        # 「方式 3」として導入を指定した引き渡し事項への対応）。
│   │   │                        # `stats_alloc`（`crates/http/tests/alloc_count.rs` の
│   │   │                        # 先例、PR #602 レビュー指摘 P0 対応）を採用し
│   │   │                        # `benches/microbench/` を `#![forbid(unsafe_code)]` に
│   │   │                        # できた経緯・iai-callgrind 見送り根拠・`crates/core`
│   │   │                        # 非同期経路を対象外とする既知の限界・toolchain 差異時の
│   │   │                        # ベースライン更新運用・カデンツ「ci.yml で PR/push
│   │   │                        # 毎回実行」の確定を記録
│   │   ├── jwt-verify-plugin.md  # 汎用 JWT 検証プラグイン（REQ-16、イシュー #811）の
│   │   │                            # 設計記録（設計のみ）。Gate 型配置・必須引数ポリシー型・
│   │   │                            # RS256/ES256 の JWK 分類・hub-wiring 移行方針・
│   │   │                            # REQ-16 受け入れ基準と Phase 2・3 issue の対応表
│   │   │                            # 8 章に `jwks-refresh`（JWKS の取り直し、#893）の設計と Phase 1 の対応表
│   │   │                            # 9 章に `dpop`（DPoP 結合トークンの検証、#900）の設計と Phase 2 の対応表
│   │   ├── bench-two-host-environment.md  # 2 台構成計測環境（クラウド metal / 自前常設）の構成案・
│   │   │                            # 費用見積もり・損益分岐・鍵の方針（イシュー #1075、設計のみ・承認待ち）
│   │   ├── world-fastest-plan.md  # 世界最速に向けた性能改善計画 v4（2026-12-12 承認、ルート
│   │   │                            # #1067、イシュー #1069）の正本。層 P・L0〜L6、指標 M1〜M5・
│   │   │                            # 飽和の 4 条件・採否の規則、受入基準 AC1〜AC18（L3 条件付きの
│   │   │                            # AC12・AC-L3-1〜7 を含む）、Phase P/0/0'/1〜5、退行検知 4 層、
│   │   │                            # 決定 9 件、推測・未確認の一覧を記録。L2・S2・ADR-2 と Go・C++
│   │   │                            # 比較実装は対象外（保留）。Phase と Issue ツリーの対応表を含む
│   │   ├── sans-io-io-uring-decision-input.md  # sans-IO 化（L4）・io_uring（L5）に進むかの
│   │   │                            # 判断材料（イシュー #1115、決定は #1116）。io_uring の取り分の見積もり・
│   │   │                            # unsafe 方針との衝突と ADR-4 の要否・選択肢ごとの費用リスクと推奨
│   │   ├── bench-regression-detection.md  # 退行検知 4 層・BLOCKED 規則・警報のチケット化・
│   │   │                            # 検知力の評価・退行予算の案（イシュー #1092）。12 章は運用開始（#1130）の記録
│   │   ├── world-fastest-benchmark-definition.md  # ADR-1 草案（イシュー #1093）。M1〜M5 の定義・
│   │   │                            # 飽和の閾値・比較条件・MDE の求め方・AC3 の M1 目標値（選択肢と推奨案）・
│   │   │                            # 退行予算。ベースライン（#1091）と A/A（#1090）の数値が根拠。未承認（承認は #1094）
│   │   ├── diagnostics-sink.md  # ライブラリ内部の実行時診断（accept 失敗・
│   │                            # TCP_NODELAY 設定失敗・graceful shutdown / rebind の
│   │                            # grace 超過強制クローズの 4 箇所）を `eprintln!` 直書きから
│   │                            # 利用側で差し替え可能な診断シンク `Server::diagnostics` へ
│   │                            # 移行した設計（イシュー #720。`tracing` / `log` への外部
│   │                            # 依存追加案と比較し、新規依存ゼロの trait 登録口方式を
│   │                            # 採用した理由・panic 境界・grace 超過 2 箇所での通知順序
│   │                            # 変更（強制クローズ確定後に通知）・将来の `tracing` 転送
│   │                            # シンク同梱案を記録）
│   │   └── response-date-header.md  # 応答への `Date` ヘッダ付与（RFC 9110 6.6.1、イシュー #1064、
│   │   │                        # PR #1162）の設計判断と拡張点閉包の理由記載
│   ├── guide/              # 利用者向けガイド（Getting Started・feature 構成別サンプル・
│   │                        # チュートリアル、TASK-11.5 / #95）。「どう作るか」の docs/design/ とは
│   │                        # 責務分離、「どう使うか」を扱う。`jwks-refresh.md`（JWKS 取り直し）・
│   │                        # `dpop.md`（DPoP 結合トークンの検証、イシュー #907）・
│                            # `ws-gate-extensions.md`（ゲートの値を WebSocket で使う、イシュー #935）・
│                            # `build-optimization.md`（推奨ビルド設定・PGO・アロケータ）を含む
│   ├── dep-impact/         # 依存インパクト（依存数・バイナリサイズ・unsafe 件数）記録台帳（TASK-15.2）
│   └── acceptance/         # REQ-1 等・NFR-7 等の受け入れ検証結果レポート（TASK-1.6-2 で追加、
│                            # NFR-7 分は #263、NFR-6 分は #282 で追加）。issue399-docs-site-visual.md は
│                            # docs サイト刷新（親 #384）の視覚確認・受け入れレポート（イシュー #399。
│                            # ライト/ダーク × 複数解像度のスクリーンショット証跡 `assets/issue399/`・
│                            # 実ブラウザ描画でのみ発見できた CSS カスケード順序バグの検出・修正記録）。
│                            # req16-jwt-verify.md は REQ-16 の受け入れ結果で、末尾に追加要件
│                            # `jwks-refresh`（#897）と `dpop`（#907）の追補を持つ
├── Cargo.toml             # cargo workspace ルート（TASK-1.1 で構築、resolver = "3"）。
│                            # `[workspace.package] version` + `[workspace.dependencies]`
│                            # （内部 15 クレートを path + version で定義）で lockstep
│                            # バージョン・path 依存の version 併記を一元管理し、各クレートは
│                            # `version.workspace = true` + `{ workspace = true }` で継承する
│                            # （イシュー #452。`docs/design/crates-io-release.md` 7.2 節参照）
├── rust-toolchain.toml    # stable + rustfmt/clippy
├── crates/                # cargo workspace
│   ├── core                           # 最小コア。`webrtc-proxy`（TASK-2.1、#18）・`webrtc`
│   │                                    # （TASK-8.1、#26）・`websocket`（TASK-4.1、#22）・
│   │                                    # `graphql`（TASK-2.4、#21）・`openapi`（TASK-2.1、#256）・
│   │                                    # `cors`（イシュー #305）・`compression`
│   │                                    # （イシュー #321）・`static`（イシュー #318）の
│   │                                    # 8 feature で `dep:` 構文により
│   │                                    # 各プラグインを着脱可能に配線済み（`webrtc-proxy` 優先評価）。
│   │                                    # `openapi` は `Server::openapi()` の明示登録
│   │                                    # （opt-in）時のみ `GET /openapi.json` と
│   │                                    # `GET /openapi.yaml`（#279）を返す。`cors` は
│   │                                    # `Server::cors(config)` 登録時のみ「レスポンス後処理型」
│   │                                    # シーム（`crate::plugin::finalize_response`）経由で実
│   │                                    # リクエストへ CORS ヘッダを付与し、プリフライトは利用者が
│   │                                    # `fandhe_backend_plugin_cors::preflight_response` を
│   │                                    # `Router::options_fallback`（#304）へ直接配線する 2 点構成。
│   │                                    # `compression` は `Server::compression(config)` 登録時のみ
│   │                                    # 同一シーム（CORS の後、逐次適用）経由で条件充足レスポンスを
│   │                                    # gzip 圧縮する（`fandhe-backend-plugin-compression`、
│   │                                    # 外部依存は `flate2` のみ）。
│   │                                    # `BoundServer::run_until(shutdown)` で graceful shutdown
│   │                                    # （accept 停止 → in-flight 完了待ち → grace 超過時強制
│   │                                    # クローズ）に対応（既存 `run()` は `run_until` への薄い
│   │                                    # 委譲として後方互換を維持、`Server::shutdown_grace_period`
│   │                                    # で待機上限を設定可能、イシュー #313。
│   │                                    # `docs/design/graceful-shutdown.md` 参照）。
│   │                                    # `Handler::handle_streaming`（opt-in 既定メソッド）+
│   │                                    # `streaming::{StreamingResponse, BodyWriter}` で
│   │                                    # レスポンス側 chunked ストリーミング送信を提供（bounded
│   │                                    # mpsc によるバックプレッシャ・`finish` 省略時は終端
│   │                                    # チャンクなしで打ち切りクローズ、既存 `Handler::handle`
│   │                                    # 実装は無変更で後方互換維持、イシュー #319）。
│   │                                    # `static` / `compression` feature 有効時は設定型
│   │                                    # `StaticFilesConfig` / `CompressionConfig` を
│   │                                    # `plugin_static` / `plugin_compression` モジュールとして
│   │                                    # 再エクスポートし、プラグインクレートへの直接依存を
│   │                                    # 追加せずに構築可能にする（イシュー #421）。イシュー #435 で
│   │                                    # 本パターンを残り全設定登録型 feature（`websocket` /
│   │                                    # `graphql` / `cors` / `tracing` / `openapi` / `webrtc` /
│   │                                    # `webrtc-proxy`）へ水平展開し、対応する `plugin_*`
│   │                                    # モジュール経由でも各設定型を構築可能にした。
│   │                                    # `Interceptor`（`interceptor` モジュール、イシュー #420）で
│   │                                    # 3 拡張点で表現できないリダイレクト・レスポンス改変を
│   │                                    # ユーザー向けに提供。`intercept`（ルーティング・プラグイン
│   │                                    # 評価前、`RequestGate`/`UpgradeHandler` より後・
│   │                                    # `plugin::try_intercept` より前）と `map_response`
│   │                                    # （最終応答確定後・`finalize_response` より前）の 2 フック、
│   │                                    # `Server::interceptor` で複数登録可（登録順評価）。feature
│   │                                    # ゲート不要（外部依存ゼロ、pay-for-what-you-use）。
│   │                                    # `RequestGate::check` の拒否応答 `GateOutcome::Reject` は
│   │                                    # イシュー #424 で `status`/`body` の個別フィールドから
│   │                                    # 検証済み `Response`（`crates/http`）をそのまま運ぶ形へ
│   │                                    # 変更し、レート制限の `429 + Retry-After` 等ヘッダ付き
│   │                                    # 拒否応答をゲート実装から返せるようにした（`GateOutcome::
│   │                                    # reject(status, body)` ヘルパでヘッダなしの従来相当の
│   │                                    # 構築も可能。ヘッダ検証は `Response::with_header` の
│   │                                    # 既存フェイルクローズ機構に委ねる）。`map_response` は
│   │                                    # イシュー #434 で `Handler::handle_streaming`
│   │                                    # によるストリーミング応答のヘッド（ステータス・
│   │                                    # `Content-Type`・追加ヘッダ）にも適用対象を拡張した
│   │                                    # （`write_streaming_response` がヘッド確定時に 1 回・
│   │                                    # 登録順で適用。body は chunked framing がコアの直接
│   │                                    # 書き出しループを経由するため反映されず破棄する契約。
│   │                                    # `finalize_response`（CORS → 圧縮を逐次適用する
│   │                                    # 通常応答経路専用シーム）自体は引き続き未適用。
│   │                                    # イシュー #451 で第 4 のシーム
│   │                                    # `finalize_streaming_head` を新設し、`map_response`
│   │                                    # 適用直後のヘッドへ CORS ヘッダ付与を適用する
│   │                                    # ようにした。イシュー #461 で第 5 のシーム
│   │                                    # `prepare_streaming_compression` を追加し、body
│   │                                    # 全体を保持しない専用エンコーダ
│   │                                    # （`StreamingGzipEncoder`）経由でチャンク単位の
│   │                                    # ストリーミング gzip 圧縮を接続した
│   │                                    # （`CompressionConfigBuilder::compress_streaming`
│   │                                    # opt-in・既定 OFF、HTTP/1.1 chunked 経路限定、
│   │                                    # `docs/design/interceptor-extension-point.md`・
│   │                                    # `docs/design/plugin-boundary.md` 5.9.7 節・
│   │                                    # 5.10.6 節参照）。イシュー #468 で `finalize_response`
│   │                                    # を `async fn` へ変更し、body 長がしきい値
│   │                                    # （`CompressionConfigBuilder::blocking_threshold`、
│   │                                    # 既定 64 KiB）以上の gzip 圧縮を
│   │                                    # `tokio::task::spawn_blocking` へ切り離すように
│   │                                    # した（巨大応答の圧縮による tokio ワーカ
│   │                                    # スレッド長時間占有の緩和、しきい値未満は
│   │                                    # 従来どおりインライン実行。実測根拠は
│   │                                    # `benches/reports/
│   │                                    # issue468-compression-blocking.md`・
│   │                                    # `docs/design/plugin-boundary.md` 5.10.7 節）。
│   │                                    # イシュー #486 で `RequestGate::check` へ
│   │                                    # `ctx: &GateContext` 引数を追加し、accept した
│   │                                    # ソケットの実 peer address（`GateContext::
│   │                                    # peer_addr`）を gate 実装から参照可能にした
│   │                                    # （BREAKING CHANGE、`CHANGELOG.md` 移行手順・
│   │                                    # `docs/design/gate-peer-addr.md` 参照）。
│   │                                    # `tokio::io::duplex` 等の非ソケット経路では
│   │                                    # `None` になるフェイルクローズ契約。実 peer
│   │                                    # address を注入したい呼び出し元向けに新設の
│   │                                    # 公開 API `handle_connection_with_peer_addr`
│   │                                    # も追加した。イシュー #485 で
│   │                                    # `BoundServer::rebind_handle` /
│   │                                    # `RebindHandle::rebind` を追加し、稼働中の
│   │                                    # accept ループを止めずに listening アドレスを
│   │                                    # 差し替え可能にした（`rebind()` は呼び出し側で
│   │                                    # 新規 `TcpListener` を bind してから差し替えを
│   │                                    # 依頼する構造のため bind 失敗時は旧 listener・
│   │                                    # in-flight に無影響、fail-closed）。差し替え
│   │                                    # 直前までの「旧世代」接続は
│   │                                    # `Server::shutdown_grace_period` を上限に
│   │                                    # `run_until` 自体をブロックせず背景 drain し、
│   │                                    # 超過分は強制クローズする（既存の graceful
│   │                                    # shutdown・拡張点の評価順序は不変、
│   │                                    # `docs/design/rebind.md` 参照）。WS 委譲タスクの
│   │                                    # 世代キャンセル機構（`GenerationCancel`/
│   │                                    # `UpgradeCancel`、`websocket` feature ゲート、
│   │                                    # イシュー #489〜#497）に続き、イシュー #498 で
│   │                                    # `SessionDrain`（`webrtc` feature ゲート、独立
│   │                                    # シーム）を新設し、`Server::webrtc` 登録済みの
│   │                                    # `PeerConnection`（`plugin-webrtc` の
│   │                                    # `WebRtcConfig::registry`）へも最終 graceful
│   │                                    # shutdown・rebind 世代 drain 両経路から有界な
│   │                                    # 明示 close を伝播するようにした（WS 以外の
│   │                                    # 長時間委譲プラグインへの水平展開第 1 弾、
│   │                                    # `docs/design/ws-cancellation-propagation.md`
│   │                                    # 10 節参照）。`RebindHandle::rebind` の doc に
│   │                                    # 「`Server::webrtc` 登録済みの場合、rebind と
│   │                                    # 無関係な進行中の WebRTC 通話もレジストリ全件が
│   │                                    # 強制切断される」という副作用を明記した
│   │                                    # （レビュー対応。実接続を確立し
│   │                                    # `BoundServer::rebind_handle().rebind()` 経由で
│   │                                    # force-close されることを end-to-end で検証する
│   │                                    # `crates/plugin-webrtc/tests/rebind_force_close.rs`
│   │                                    # を一時追加したが、`fandhe-backend-core`
│   │                                    # （`webrtc` feature）への dev-dependency
│   │                                    # 追加が package レベルの循環を生み、`cargo
│   │                                    # metadata` ベースの pay-for-what-you-use
│   │                                    # 検証（`cargo geiger`）を偽陽性で FAIL させる
│   │                                    # ことが判明したため削除した（実ビルドの依存
│   │                                    # グラフ自体は汚染されない。standalone crate
│   │                                    # 化による再設計は別途 Issue で追跡）。同
│   │                                    # クレートの `WebRtcConfig::activate_slot` は
│   │                                    # `terminal_draining` の判定を `registry` の
│   │                                    # `Mutex` ロック外で読んでいたため、終端 drain
│   │                                    # （`drain_for_shutdown`）と並行するシグナリング
│   │                                    # 完了が drain 後に `Active` 化してしまう TOCTOU
│   │                                    # が起こりえた。判定を `Active` 遷移と同一ロック
│   │                                    # 区間へ統合し修正した（この回帰テストは
│   │                                    # `crates/plugin-webrtc/src/config.rs` の
│   │                                    # `activate_slot_rejects_pc_even_after_
│   │                                    # take_active_peers_already_ran` として
│   │                                    # 引き続き実 `PeerConnection` で検証する）。
│   │                                    # イシュー #518 で、drain（最終 graceful
│   │                                    # shutdown・rebind 旧世代 drain の両経路）
│   │                                    # 開始時点で idle（リクエスト待ち）状態にある
│   │                                    # keep-alive 接続の扱いを `BoundServer::
│   │                                    # run_until` の doc へ公開契約として明記した
│   │                                    # （#313 実装当初から一貫していた既存挙動の
│   │                                    # 明文化であり挙動変更なし。即座には閉じない・
│   │                                    # grace 期限内に完了する範囲で後続リクエストを
│   │                                    # 受理・完走し `Connection: close` を伴う
│   │                                    # （grace 超過時は強制クローズが優先し処理
│   │                                    # 途中でも abort されうる）・Upgrade は 503
│   │                                    # 拒否・grace + ε 以内に必ず閉じる、の 4 点。
│   │                                    # `docs/design/graceful-shutdown.md` 7.2 節・
│   │                                    # `docs/design/rebind.md` 5.6 節参照）。イシュー
│   │                                    # #728 で、WebSocket の Upgrade 委譲経路
│   │                                    # （`plugin::try_handle_upgrade`）へ accept した
│   │                                    # ソケットの実 peer address（`GateContext::
│   │                                    # peer_addr` と同一由来、イシュー #486）を渡す
│   │                                    # ようにした（新関数 `fandhe_backend_plugin_
│   │                                    # websocket::handle_upgrade_with_peer_addr` へ
│   │                                    # 委譲、既存 `handle_upgrade` は無変更のまま
│   │                                    # `None` で委譲する後方互換ラッパー。
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 15 節参照）。イシュー #720 で、accept 失敗・
│   │                                    # TCP_NODELAY 設定失敗・graceful shutdown /
│   │                                    # rebind の grace 超過強制クローズの 4 箇所に
│   │                                    # あった `eprintln!` 直書きを、利用側で差し替え
│   │                                    # 可能な診断シンクへ移行した（新規モジュール
│   │                                    # `diagnostics`。trait `Diagnostics`・イベント型
│   │                                    # `DiagnosticEvent`（`#[non_exhaustive]`）・既定
│   │                                    # シンク `StderrDiagnostics` を追加し、
│   │                                    # `Server::diagnostics(sink)` で登録する。未登録時
│   │                                    # （既定）は `StderrDiagnostics` が現行の
│   │                                    # `eprintln!` 出力と文言・接頭辞・出力先が完全
│   │                                    # 互換。新規外部依存の追加なし、feature ゲート
│   │                                    # 不要（`Interceptor` と同じ「外部依存ゼロの純
│   │                                    # コア機能」の位置づけ）。grace 超過 2 箇所は
│   │                                    # 強制クローズの完了後に通知する順序へ変更した
│   │                                    # （利用側シンクの異常・遅延がフェイルクローズを
│   │                                    # 妨げないため）。設計は
│   │                                    # `docs/design/diagnostics-sink.md` 参照）。イシュー #721 で `Middleware` に
│   │                                    # `on_response_with_status`（送出ステータス付き
│   │                                    # 観測フック）を追加した。既定実装が既存
│   │                                    # `on_response`（同じく既定 no-op を新設）へ
│   │                                    # 委譲するため、`on_response` だけを実装した
│   │                                    # 既存コードは無変更で動作する（コアは新フックの
│   │                                    # みを呼び出す非破壊追加）。イシュー #924 で
│   │                                    # `RequestGate::check` に第 3 引数
│   │                                    # `extensions: &mut RequestExtensions` を追加した
│   │                                    # （**BREAKING**）。ゲートが得た検証結果を同じリクエストの
│   │                                    # ハンドラへ渡す経路で、コアは全ゲート `Allow` 時のみ器を
│   │                                    # `RequestHead` へ移す（移行手順は `CHANGELOG.md`、
│   │                                    # 設計は `docs/design/gate-request-extensions.md`）。
│   ├── http / routes                  # HTTP プリミティブ・ルーティング（`Router::route_param` で
│   │                                    # `{name}` パスパラメータ対応、TASK-176、#176。末尾
│   │                                    # ワイルドカードセグメント `{*name}` にも対応し、`/` を含む
│   │                                    # 残りパス全体を 1 個以上のセグメント条件で束縛（中間配置は
│   │                                    # 登録時エラー、静的ファイル配信プラグイン等の前提整備、
│   │                                    # イシュー #317）。chunked
│   │                                    # Transfer-Encoding 対応（sans-IO `ChunkedDecoder`、
│   │                                    # DoS 上限・fuzz target 追加、イシュー #181）。`RequestHead::path`
│   │                                    # / `query` でクエリ文字列を分離し `Router::dispatch` の
│   │                                    # パス照合をクエリ付きリクエストに対応させる（/search 前提整備、
│   │                                    # イシュー #258）。`query::parse_query` でクエリ文字列
│   │                                    # key-value 分解を sans-IO 純関数として提供（ゼロコピー・
│   │                                    # DoS 上限内蔵・非デコード、イシュー #306）。
│   │                                    # `form::parse_form` で `application/x-www-form-urlencoded`
│   │                                    # ボディパーサを提供（`query`/`percent` を合成し `+` → 空白
│   │                                    # 変換等のフォーム固有デコード仕様・DoS 上限・Content-Type
│   │                                    # 検証ヘルパを内蔵、イシュー #308）。`form::
│   │                                    # parse_form_with_limit` + `FormLimits` で上限を呼び出し側が
│   │                                    # 指定でき（既定 8 KiB・256 組は不変）、`FormError` は
│   │                                    # `IntoResponse` で 413（上限超過）/ 400（不正入力）の固定
│   │                                    # メッセージ応答になる（イシュー #831）。
│   │                                    # `Router::options_fallback` で OPTIONS
│   │                                    # プリフライトを opt-in フックへ委譲可能にし、明示登録された
│   │                                    # OPTIONS ルートを常に優先しつつ未登録なら従来どおり
│   │                                    # 405 + `Allow` を維持（CORS プラグイン前提整備、イシュー #304）。
│   │                                    # `Response::with_set_cookie` + 構築時検証済み専用型
│   │                                    # `cookie::SetCookie` で `Set-Cookie` ヘッダを安全に構築
│   │                                    # （RFC 6265 cookie-name/cookie-value/path-value 検証、
│   │                                    # `HttpOnly`/`Secure`/`SameSite`/`Path`/`Max-Age` 属性対応、
│   │                                    # 認証・セッション実装前提整備、イシュー #303）。
│   │                                    # `cookie::parse_cookie_header` で RFC 6265 準拠の
│   │                                    # Cookie ヘッダ読み取りパーサを提供（cookie-pair 構文検証・
│   │                                    # DoS 上限内蔵・非デコード。`RequestHead::cookies` が複数
│   │                                    # `Cookie` ヘッダの結合・累積上限適用を担う、イシュー #309）。
│   │                                    # `error::IntoResponse` / `error::error_response` で
│   │                                    # エラーレスポンス共通化ヘルパを提供（serde 非依存、
│   │                                    # JSON エラーボディ標準形 `{"error":"..."}` を手実装
│   │                                    # エスケープで直列化、`message` は `&'static str` 限定で
│   │                                    # スタックトレース・内部情報の流出経路を型レベルで排除、
│   │                                    # イシュー #310）。`Router::fallback` /
│   │                                    # `Router::fallback_with` で静的・パラメータいずれのルートにも
│   │                                    # 一致しなかったリクエストの共通処理（カスタム 404・SPA の
│   │                                    # index.html 返却等）を登録可能にし、`FallbackPolicy` で
│   │                                    # 405（メソッド不一致）も委譲するかを個別選択（既定は 404
│   │                                    # のみ委譲する安全側、イシュー #316）。`Router::route_async` /
│   │                                    # `route_param_async` で async ハンドラを登録可能にし、
│   │                                    # 既定ハンドラ契約（`crates/core` の `Handler::handle`）を
│   │                                    # `fandhe_backend_routes::HandlerFuture`（boxed future）
│   │                                    # 返却へ移行（`Router::route`/`route_param` の同期登録 API は
│   │                                    # 内部アダプタで非破壊のまま維持。3 拡張点
│   │                                    # （`Middleware`/`UpgradeHandler`/`RequestGate`）は意図的に
│   │                                    # 同期のまま据え置き、`sqlx` 等の非同期 I/O をハンドラ本体で
│   │                                    # 直接 await 可能にする、イシュー #315、
│   │                                    # `docs/design/async-handler.md`）。
│   │                                    # `Response::serialize_chunked_head` /
│   │                                    # `serialize_streaming_head_http10` +
│   │                                    # `chunked::{encode_chunk, encode_terminator}`（sans-IO
│   │                                    # エンコーダ）でレスポンス側 chunked ストリーミング送信を
│   │                                    # 提供（`crates/core` の `Handler::handle_streaming` opt-in
│   │                                    # 拡張点から使用、既存の Content-Length 応答は無変更で
│   │                                    # 後方互換維持、イシュー #319）。
│   │                                    # `Response::serialize_into` +
│   │                                    # `buffer::SendBuffer`（`crates/core` の非公開実装。
│   │                                    # `Vec<u8>` を包む内部専用型で公開 API 面には出さない、
│   │                                    # イシュー #595 P1 対応）で通常応答経路の
│   │                                    # レスポンス直列化バッファを接続単位で再利用
│   │                                    # できるようにした（イシュー #584。`RecvBuffer`
│   │                                    # と対になる送信側、64 KiB 縮小上限を共用）。
│   │                                    # 整数（status / Content-Length）は
│   │                                    # `to_string()` の alloc を避ける非公開ヘルパ
│   │                                    # `write_decimal` で手書き直列化する（itoa 等の
│   │                                    # 依存追加なし）。既存 `Response::serialize` は
│   │                                    # `serialize_into` への薄い委譲として後方互換を
│   │                                    # 維持。`crates/core` の接続ループ
│   │                                    # （`handle_connection_with_permit`）が
│   │                                    # 通常応答・gate 拒否応答の 2 経路で `SendBuffer`
│   │                                    # を使う（エラー/503/501 等の直後に接続を
│   │                                    # 閉じる一発応答経路は対象外のまま）。`Router` の
│   │                                    # 静的ルート lookup を借用キー化 + FxHash 化した
│   │                                    # （イシュー #583。`routes` フィールドを
│   │                                    # `HashMap<(String, String), _>` から
│   │                                    # `FxHashMap<Box<str>, FxHashMap<Box<str>, _>>`
│   │                                    # （外側 path・内側 method のネスト map、ハッシャは
│   │                                    # `rustc-hash`）へ変更し、`dispatch` の静的ルート
│   │                                    # 照合をリクエストごとの `String` 確保ゼロの `&str`
│   │                                    # 借用 2 段照合にした。405 応答の `Allow` 集約も
│   │                                    # 全キー線形走査から対象パスの inner map 参照へ縮小。
│   │                                    # 外部依存は `rustc-hash`（推移依存ゼロ・unsafe
│   │                                    # ゼロ）のみ追加。FxHash は衝突攻撃耐性を持たないが
│   │                                    # 本 map のキーは起動時登録の固定集合でリクエストは
│   │                                    # 照合側にしか現れないため HashDoS は成立しない）。
│   │                                    # `find_subslice`（リクエストヘッド終端 `\r\n\r\n`・
│   │                                    # ヘッダ行区切り `\r\n` 探索）を `memchr::memmem::find`
│   │                                    # ベースへ変更した（イシュー #586。SIMD 最適化された
│   │                                    # 探索へ委譲、シグネチャ・空 needle 時 `None` の契約は
│   │                                    # 不変。`memchr` は既に workspace 依存ツリーに存在した
│   │                                    # v2.8.3 へ統一解決され新規バージョンの流入なし、
│   │                                    # `docs/dep-impact/records.md` 参照）。`RequestHead`
│   │                                    # の内部表現をヘッド部 1 個の所有バッファ
│   │                                    # （`Box<str>`）+ method / target / 各ヘッダ名・値を
│   │                                    # `Range<usize>` として保持する方式へ変更した（イシュー
│   │                                    # #591、性能改善ツリー #579 Phase 3。設計は
│   │                                    # `docs/design/zero-copy-request-head.md`）。1 リクエスト
│   │                                    # あたりの追加ヒープアロケーションがヘッダ本数 N に
│   │                                    # 依存しない定数個（`buf` 1 + `headers` 1）になったことを
│   │                                    # `crates/http/tests/alloc_count.rs`（`GlobalAlloc`
│   │                                    # を実装する計測専用 dev-dependency `stats_alloc`
│   │                                    # 経由で N=1/N=30 の alloc 差分を直接計測する常設
│   │                                    # テスト。`unsafe` は crate 内部に閉じ本クレートには
│   │                                    # 導入しない、PR #602 レビュー指摘 P0 対応。理由記載は
│   │                                    # `docs/design/zero-copy-request-head.md` 11 節）で
│   │                                    # 固定した。`method` / `target` は非公開
│   │                                    # フィールド化し、`RequestHead::method()` /
│   │                                    # `RequestHead::target()`（`&str` 返却）のアクセサ
│   │                                    # 経由でのみ取得させる（**BREAKING CHANGE**、旧
│   │                                    # `pub method: String` / `pub target: String` は廃止、
│   │                                    # 移行手順は `CHANGELOG.md` 参照）。`Router::merge`
│   │                                    # で複数クレートが公開する `Router` を 1 つに合成
│   │                                    # できるようにし、重複するルート登録・両方への
│   │                                    # fallback/options_fallback 登録は `RouterMergeError`
│   │                                    # でフェイルクローズに検出する（イシュー #722）。
│   │                                    # イシュー #1221 でヘッド部の UTF-8 検証を先頭 1 回へ集約し `is_tchar` を表引き化、
│   │                                    # `crates/http` へ `#![forbid(unsafe_code)]` を追加（差分テスト・corpus 再生で等価性を固定）。
│   │                                    # イシュー #829 で `Response::with_vary`（全 Vary 行と `*` を
│   │                                    # 考慮し重複なく足す）/ `with_no_store`（何度呼んでも 1 つ）を
│   │                                    # 加法的に追加。plugin 側の移行は #830。
│   │                                    # `SetCookie` は `__Host-`/`__Secure-` 接頭辞を構築時
│   │                                    # 検証する（イシュー #810。`new` は接頭辞付き名を拒否、
│   │                                    # `host_prefixed`/`secure_prefixed` が `Secure`・`Path=/`
│   │                                    # を自動付与、`CookieError` は `#[non_exhaustive]` 化の
│   │                                    # BREAKING CHANGE、`CHANGELOG.md` 参照）。イシュー #827 で
│   │                                    # `SetCookie::session`/`session_removal`（`HttpOnly`・`Secure`・
│   │                                    # `SameSite=Lax`・`Path=/` の既定値と同属性の削除用、`SessionSameSite`
│   │                                    # は `None` を型で排除）を加法的に追加。イシュー #828 で
│   │                                    # `location::SameOriginLocation`（`/` 始まりのみ受理・`//`・`\`・制御文字を
│   │                                    # 拒否・非デコード）と `Response::see_other`（303）、fuzz target
│   │                                    # `same_origin_location` を加法的に追加
│   │                                    # イシュー #924 で `extensions::RequestExtensions` と
│   │                                    # `RequestHead::extensions()` / `extensions_mut()` を加法的に追加
│   │                                    # （ゲートが入れたリクエスト単位の値の器。パーサは常に空で構築、
│   │                                    # `Debug` は件数のみ、`PartialEq` の比較対象外）
│   │   └── fuzz/                      # cargo-fuzz 専用クレート（root workspace から exclude、TASK-15.3-1、#87）
│   ├── plugin-webrtc-proxy            # WebRTC シグナリングプロキシプラグイン（別プロセス切り出し型、
│   │                                    # TASK-8.2-2、#74。`crates/core` の `webrtc-proxy` feature 経由で配線、TASK-2.1、#18）
│   ├── plugin-webrtc                  # in-process WebRTC プラグイン（`webrtc-rs` 0.21 系を直接依存、TASK-8.1、#26。
│   │                                    # `crates/core` の `webrtc` feature 経由で配線。攻撃表面が大きいため
│   │                                    # `plugin-webrtc-proxy` が MVP 推奨、クレート境界で完全分離）。
│   │                                    # イシュー #870 で webrtc 0.17 → 0.21 へ移行し RUSTSEC-2026-0387 を解消した
│   │                                    # （`webrtc` の型は公開 API に出さず `handler.rs` の `SignalingHandler` に閉じ込める。
│   │                                    # UDP バインドアドレスが必須化され `WebRtcConfig::with_udp_bind_addrs`
│   │                                    # を追加、既定は `0.0.0.0:0`（IPv4 のみ）で空リストは `POST /rtc/offer` が 500 で拒否。
│   │                                    # 0.21 は `close()` せず drop するとドライバが残るため、枠の除去と `close()` は必ず対。
│   │                                    # 方針は `docs/design/webrtc-rs-version-strategy.md` 3.1 節）。
│   │                                    # イシュー #874 で `WebRtcConfig::with_data_channel_send_buffer_limit`
│   │                                    # （1 チャネルあたりの送信バッファ上限、既定 1 MiB、`0` は無制限）を追加し、
│   │                                    # `PeerConnection` 生成時に webrtc へ配線した（上限到達時は `send` が待つバックプレッシャ）。
│   │                                    # イシュー #877 で `WebRtcConfig::with_max_data_channels_per_connection`
│   │                                    # （1 接続あたりの同時データチャネル数、既定 16、`0` は無制限）を追加した。超過分は
│   │                                    # `on_data_channel` で即 close し接続は維持（webrtc 0.21 に設定 API がないため自前計数）。
│   │                                    # イシュー #888 で webrtc 0.21.1 にもストリーム数の設定 API がないことを確認し自前計数を維持
│   │                                    # （API 公開時の併用方針は `docs/design/webrtc-rs-version-strategy.md` 3.2 節）。
│   │                                    # イシュー #889 で webrtc 0.21.1 にも SCTP の RTO の設定 API がない（rtc-sctp の const 固定）ことを確認して不採用
│   │                                    # （再検討条件は `docs/design/webrtc-rs-version-strategy.md` 3.3 節）。
│   │                                    # `close_active_peers` / `drain_for_shutdown`（`drain` モジュール）で
│   │                                    # `WebRtcConfig::registry` 上のアクティブな `PeerConnection` を
│   │                                    # 1 接続あたり有界タイムアウトで明示的に close する API を追加した
│   │                                    # （イシュー #498。WS 委譲タスクの世代キャンセル機構（#489〜#497）を
│   │                                    # WS 以外の長時間委譲プラグインへ水平展開する第 1 弾。`crates/core` 側は
│   │                                    # `SessionDrain`（`webrtc` feature ゲート、独立シーム）が最終 graceful
│   │                                    # shutdown・rebind 世代 drain の両経路から発火する。`drain_for_shutdown`
│   │                                    # のみ `WebRtcConfig::begin_terminal_drain` で以降の新規登録を拒否する
│   │                                    # フェイルクローズ判定を伴う。設計・棲み分けは
│   │                                    # `docs/design/ws-cancellation-propagation.md` 10 節を参照）
│   │   └── tests-e2e/                  # `RebindHandle::rebind` 経由の実接続 force-close e2e
│   │                                    # テスト専用 standalone crate（root workspace から
│   │                                    # exclude、`crates/http/fuzz` と同パターン、イシュー
│   │                                    # #507）。core（`webrtc` feature）と本クレートを
│   │                                    # 同時参照するテストを通常 dev-dependencies に置くと
│   │                                    # package レベルの循環で `cargo metadata`（`cargo
│   │                                    # geiger` 等）ベースの pay-for-what-you-use 検証を
│   │                                    # 偽陽性 FAIL させる（PR #506）ため独立 workspace 化
│   │                                    # した。実行は `scripts/webrtc-e2e.sh`（CI は
│   │                                    # `webrtc-e2e` ジョブ）
│   ├── plugin-graphql                 # GraphQL プラグイン（パスインターセプト型、TASK-2.4、#21 で境界確立。
│   │                                    # REQ-2 の「2 種のプラグイン着脱」受け入れ基準は当初 webrtc-proxy と
│   │                                    # 共に実証（#21。実 WebSocket が並行実装中だったための代替ペア）、
│   │                                    # 現在は仕様が名指しする websocket と共に実ペアで再実証済み
│   │                                    # （イシュー #261、`docs/acceptance/req2-plugin-mechanism.md`）。
│   │                                    # TASK-5.1、#38 で async-graphql による実クエリ実行へ実装。
│   │                                    # `Server::graphql` にスキーマ登録した場合のみ `POST /graphql` を
│   │                                    # 処理し、未登録時は feature 有効でもフォールスルー）
│   ├── plugin-openapi                 # OpenAPI ドキュメント生成プラグイン（ApiDoc + utoipa::path 定義、TASK-3.1、#30。
│   │                                   # gen-openapi CLI・openapi.json 静的埋め込み、TASK-3.2、#31。
│   │                                   # `crates/core` の `openapi` feature 経由で配線、TASK-2.1、#256。
│   │                                   # `Server::openapi()` 登録時のみ `GET /openapi.json` を配信。
│   │                                   # `GET /openapi.yaml` も同一 opt-in・同一スキーマ源
│   │                                   # （ApiDoc）で配信（#279。YAML 変換依存は開発用
│   │                                   # `gen-cli` feature に閉じ、サーバ経路には現れない）。
│   │                                   # `OpenApiDoc::from_json`（構築時 JSON 検証済み）+
│   │                                   # `Server::openapi_with(doc)` で利用者アプリ独自の
│   │                                   # OpenAPI スキーマも `GET /openapi.json` /
│   │                                   # `GET /openapi.yaml` として配信可能（`Server::openapi()`
│   │                                   # とは後勝ちで排他、イシュー #320）
│   ├── plugin-websocket                # WebSocket プラグイン（RFC 6455 ハンドシェイク検証・101 応答・
│   │                                    # tokio-tungstenite へのフレーミング委譲、TASK-4.1、#22。
│   │                                    # `crates/core` の `websocket` feature 経由で `UpgradeHandler`
│   │                                    # 拡張点配線、Upgrade 型プラグイン境界パターンの第 1 号。
│   │                                    # ユーザー定義メッセージハンドラ API（`WsMessageHandler`、
│   │                                    # `WebSocketConfig::with_handler`、既定は `EchoHandler` で
│   │                                    # 後方互換維持、Issue #179）を追加）。`handle_upgrade`
│   │                                    # がキャンセル `Future` 引数（第 5 引数、BREAKING
│   │                                    # CHANGE）を受け取り、コアの世代キャンセルシグナル
│   │                                    # （最終 graceful shutdown・rebind 世代 drain）発火時に
│   │                                    # 正常な Close ハンドシェイク（close code 1001 Going
│   │                                    # Away → 応答を最大 10 秒待つ有界ドレイン）で切断する
│   │                                    # （イシュー #492。`crates/core` 側の配線・設計は
│   │                                    # `docs/design/ws-cancellation-propagation.md` 参照）。
│   │                                    # イシュー #499 でキャンセルの適用範囲を受信待ちから
│   │                                    # ユーザーハンドラ実行中・`WsOutcome::Reply`/`Close`
│   │                                    # 送出中へ拡大し、`race_cancel` で当該 `Future` を
│   │                                    # 即座に打ち切って Close ハンドシェイクへ分岐する
│   │                                    # （シグネチャ変更なし。`on_message` が返す `Future`
│   │                                    # は任意の `await` 点で drop されうる契約へ変更、
│   │                                    # `docs/design/ws-cancellation-propagation.md` 10 節）。
│   │                                    # イシュー #670（親 #669「サーバー起点で任意タイミングに
│   │                                    # push できる WebSocket API」の第 1 段）で `run_session`
│   │                                    # の受信ループへサーバー起点メッセージ用の bounded mpsc を
│   │                                    # 合流させる内部配線を追加した。送信ハンドル `WsSender`
│   │                                    # （`handler` モジュール、clone 可能・`send` は満杯時に
│   │                                    # 待機するバックプレッシャ契約）を新設し、受信ループは
│   │                                    # cancel（最優先）→ (クライアント受信 or アイドル期限) →
│   │                                    # outbound（push）の優先順で 1 イベントずつ処理する
│   │                                    # （`race2` による手動 2-Future race、`tokio::select!` は
│   │                                    # 使わず `tokio` の `macros` feature を要求しない）。
│   │                                    # `idle_timeout` はクライアントから実際にフレームを受信
│   │                                    # した場合にのみ延長し、outbound push ではリセットしない
│   │                                    # （Issue #175 の DoS 対策を後退させない）。cancel 発火・
│   │                                    # アイドルタイムアウト発火時は Close ハンドシェイクへ
│   │                                    # 分岐する前に outbound の受信側を明示的に drop し、満杯
│   │                                    # チャネルでブロック中の `WsSender::send` を `close_grace`
│   │                                    # の満了を待たず即座に解放する。`tokio` feature に `sync`
│   │                                    # （bounded mpsc 用）を追加（`io-util`/`time`/`sync` の
│   │                                    # 3 つ、新規クレート増分なし）。イシュー #671（親 #669 の
│   │                                    # 第 2 段）で `WsMessageHandler::on_open`（既定 no-op）を
│   │                                    # 追加し、`handle_upgrade` が 101 応答送出成功後に
│   │                                    # `handler::channel` でチャネルを生成して `WsOpenContext`
│   │                                    # 経由で `WsSender` をハンドラへ渡す公開経路を確立した
│   │                                    # （ハンドシェイク失敗・101 送出前キャンセルでは呼ばれない
│   │                                    # フェイルクローズ契約。チャネル容量は既定
│   │                                    # `handler::DEFAULT_OUTBOUND_CAPACITY = 8`、
│   │                                    # 利用者調整 API はイシュー #709 で追加）。
│   │                                    # イシュー #675 で `WebSocketConfig::
│   │                                    # with_path_pattern` + `pattern::PathPattern` により
│   │                                    # `{name}` パスパラメータ付きパターン登録・マッチングに
│   │                                    # 対応し（CDP 互換サーバーの `/devtools/page/{id}` 等）、
│   │                                    # イシュー #676 で抽出したパラメータを `WsOpenContext::
│   │                                    # param` / `params`（非デコード契約、`Debug` 出力には
│   │                                    # 含めない）経由で `on_open` ハンドラへ渡す経路を確立した
│   │                                    # （`handshake::match_config_path` が完全一致/パターン照合
│   │                                    # と抽出結果を一箇所に集約し、`matches`（真偽値のみ返す
│   │                                    # 契約は不変）・`handle_upgrade` の双方から共有）。
│   │                                    # イシュー #703（親 #702）で、接続単位ハンドラ
│   │                                    # （`on_message_with_ctx`、既定実装は既存
│   │                                    # `on_message` へ委譲）・切断通知
│   │                                    # （`on_close(ctx, CloseReason)`、全終了経路を
│   │                                    # 網羅する対応表付き）・送信キュー消化中のデッドロック解消の API を
│   │                                    # 設計した（`docs/design/
│   │                                    # ws-connection-context-and-close.md`。設計のみで
│   │                                    # コード変更なし、実装は #704〜#707 が担う。バージョン
│   │                                    # 方針は非破壊追加のみのため 0.4.2）。イシュー #704 で
│   │                                    # `WsConnId` / `WsConnContext` と
│   │                                    # `on_message_with_ctx`（provided、非破壊）を追加し、
│   │                                    # `on_message` 処理中に接続 ID・`WsSender`・パス
│   │                                    # パラメータを参照可能にした。PR #725 レビュー
│   │                                    # 指摘対応として、#706（設計 6 節）が予定していた
│   │                                    # 送信キュー消化の内側ループ
│   │                                    # （`session::run_handler_with_outbound_drain`）も
│   │                                    # 前倒しで実装し、`on_message_with_ctx` 実行中の
│   │                                    # 自己送信（容量 8 超）がデッドロックしないように
│   │                                    # した。イシュー #726（親 #705、#703 の 3 分割の
│   │                                    # 1 つ）で終了理由型 `handler::CloseReason` /
│   │                                    # `FailureKind`（いずれも `#[non_exhaustive]`）を
│   │                                    # 追加し、`session::run_session` を内部実装
│   │                                    # `run_session_inner`（脱出点ごとに `CloseReason`
│   │                                    # を返す）と既存公開シグネチャを保つ薄いラッパーへ
│   │                                    # 分割した（`SessionFailure` が
│   │                                    # `tungstenite::Error` を受信/送信方向別に分類）。
│   │                                    # イシュー #729（#726 に依存）で切断通知フック
│   │                                    # `WsMessageHandler::on_close(&self, ctx:
│   │                                    # &WsConnContext, reason: CloseReason)`（既定
│   │                                    # no-op）を追加し、`session::run_session` ラッパーが
│   │                                    # `run_session_inner` の戻り値を分解して
│   │                                    # ちょうど 1 回呼ぶようにした。`on_open` が呼ばれた
│   │                                    # 接続についてのみ、全終了経路（クライアント Close・
│   │                                    # EOF・idle timeout・shutdown/rebind キャンセル・
│   │                                    # プロトコルエラー・ハンドラの Close/エラー・受信
│   │                                    # サイズ上限超過）を網羅して通知する（ハンドシェイク
│   │                                    # 検証失敗・101 送出前キャンセルでは `on_open` と
│   │                                    # 対称に呼ばれないフェイルクローズ契約。`crates/core`
│   │                                    # は無変更のまま実装、
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 9 節参照）。イシュー #710（親 #708）で
│   │                                    # `WsSender::close(code, reason)` を追加し、
│   │                                    # `on_open` から spawn したタスク等、
│   │                                    # `on_message` の外からも任意タイミングで
│   │                                    # サーバー起点の Close ハンドシェイクを開始できる
│   │                                    # ようにした。送信キューを流れる要素を内部表現
│   │                                    # `OutboundItem`（`Message`/`Close` の 2 variant）へ
│   │                                    # 統一し、`send`/`close` を単一の bounded mpsc へ
│   │                                    # reserve + 共有 `Mutex`（close 状態）経由で直列
│   │                                    # enqueue することで、「close 前にキュー済みの push は
│   │                                    # Close より前に送出される」という順序保証を
│   │                                    # 構造的に成立させた（TOCTOU なし。close の要求から
│   │                                    # `close_grace` 超過・世代キャンセル・idle timeout・
│   │                                    # 送出失敗で打ち切られた場合は残りと Close を送らない）。
│   │                                    # close code は RFC 6455 7.4 節・IANA 登録に基づく
│   │                                    # 自前の判定 `is_sendable_close_code`（`1014` を含む
│   │                                    # `1000..=1003`・`1007..=1009`・`1011..=1014`・
│   │                                    # `3000..=4999` のみ許可。`1010` はクライアント専用の
│   │                                    # ため拒否）で検証、reason は 123 バイト
│   │                                    # 上限で検証し、失敗時・2 回目以降の呼び出し・
│   │                                    # セッション終了後の呼び出しは `WsCloseError`
│   │                                    # （`#[non_exhaustive]`）を返す。終了理由に
│   │                                    # `CloseReason::SenderClose` を追加（非破壊）、
│   │                                    # `WsSender::is_closed()` は `close()` 確定時点も
│   │                                    # `true` を返す対象に拡張した。設計は
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 12 節参照）。イシュー #709（親 #708）で
│   │                                    # `WebSocketConfig::with_outbound_capacity`
│   │                                    # （0・上限 `MAX_OUTBOUND_CAPACITY` = 4096
│   │                                    # 超は `OutboundCapacityError` で構築時に
│   │                                    # 拒否、既定は変わらず 8）を追加し、
│   │                                    # `WsSender` の送信キュー容量を接続ごとに
│   │                                    # 指定可能にした。あわせて
│   │                                    # `WsSender::try_send` を追加し、`send`
│   │                                    # とは異なり待たずに「満杯
│   │                                    # （`WsTrySendError::Full`）」と「セッション
│   │                                    # 終了・close 確定済み
│   │                                    # （`WsTrySendError::Closed`）」を区別して
│   │                                    # 返すようにした（送れなかった `WsMessage`
│   │                                    # を保持し再試行・破棄を選べる。順序保証・
│   │                                    # push 消化契約は `send` と同一）。イシュー #713
│   │                                    # （親 #712）で `WebSocketConfig::with_ping_interval`
│   │                                    # を追加し、サーバー起点で `interval` ごとに Ping を
│   │                                    # 送出し `pong_timeout` 以内に Pong が届かない接続を
│   │                                    # `CloseReason::PongTimeout` で切断する死活監視を
│   │                                    # 追加した（既定は無効・後方互換。`idle_timeout` は
│   │                                    # サーバー起点の送出ではリセットしないため、
│   │                                    # push を受けているだけの受信専用クライアントの
│   │                                    # 死活監視には本設定が必要）。イシュー #728 で
│   │                                    # `handle_upgrade_with_peer_addr`（既存
│   │                                    # `handle_upgrade` の 5 引数 + `peer_addr:
│   │                                    # Option<SocketAddr>`、既存関数は無変更のまま
│   │                                    # `None` で委譲する後方互換ラッパー）と
│   │                                    # `WsOpenContext::peer_addr()` を追加し、
│   │                                    # コアが accept したソケットの実 peer
│   │                                    # address（`GateContext::peer_addr` と同一由来、
│   │                                    # イシュー #486）を `on_open` から参照可能に
│   │                                    # した（`tokio::io::duplex` 等の非ソケット
│   │                                    # 経路・旧 API 経由では常に `None` のフェイル
│   │                                    # クローズ契約。接続元 IP は偽装できないが
│   │                                    # PII に近いため `WsOpenContext::Debug` には
│   │                                    # 含めない。`docs/design/
│   │                                    # ws-connection-context-and-close.md` 15 節参照）。
│   │                                    # イシュー #716 で `WebSocketConfig::
│   │                                    # with_handshake_check`（新規 trait
│   │                                    # `WsHandshakeCheck`・コンテキスト型
│   │                                    # `WsHandshakeContext`）を追加し、RFC 6455 検証
│   │                                    # （`handshake::validate`）を通過した upgrade 要求を
│   │                                    # `handle_upgrade_with_peer_addr` が 101 応答を
│   │                                    # 送出する直前に一度だけ同期で評価するハンドシェイクの
│   │                                    # 受理判定フックを追加した。フックからは `{name}` パス
│   │                                    # パラメータ（`with_path_pattern` 由来）・リクエスト
│   │                                    # ヘッダ・接続元アドレス（イシュー #728 の
│   │                                    # `handle_upgrade_with_peer_addr` 経由）を参照でき、
│   │                                    # 拒否時はフックが返す `Response` を送出して upgrade
│   │                                    # しない（1xx/2xx はクライアントが upgrade 成功と
│   │                                    # 誤認しないよう `normalize_rejection` で
│   │                                    # `400 Bad Request` へフェイルクローズに正規化、
│   │                                    # 3xx/4xx/5xx はそのまま送出。304・範囲外の値も
│   │                                    # `400` へ正規化）。`RequestGate`
│   │                                    # 拡張点はパスパラメータを持たないためそれを代替する
│   │                                    # `plugin-websocket` 内蔵の拒否経路として設計した
│   │                                    # （コア拡張点は増やさない）。未登録時（既定）は
│   │                                    # 挙動が変わらない後方互換追加。設計は
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 16 節参照。
│   │                                    # イシュー #717 で `WsOpenContext`/
│   │                                    # `WsConnContext` の双方へ `host()`/
│   │                                    # `origin()`/`user_agent()`/`query()`
│   │                                    # （`WsConnContext` は `peer_addr()` も）を
│   │                                    # 追加した。固定 5 項目のみを保持する許可
│   │                                    # リスト方式（任意ヘッダを取得する汎用
│   │                                    # アクセサは無い）で、ヘッダ値 1024 バイト・
│   │                                    # query 2048 バイトの上限超過は切り詰めず
│   │                                    # `None`（フェイルクローズ、部分一致
│   │                                    # バイパス防止）。両コンテキストは内部型
│   │                                    # `ConnRequestInfo` を `Arc` 共有し抽出は
│   │                                    # 1 接続 1 回のみ。新規値はいずれも
│   │                                    # `Debug` 出力に含めない（`docs/design/
│   │                                    # ws-connection-context-and-close.md` 17 節
│   │                                    # 参照）。
│   │                                    # イシュー #719 で、受信メッセージ/フレームが
│   │                                    # `max_message_size`/`max_frame_size` を超えた
│   │                                    # ときに Close フレームを送らず drop していた
│   │                                    # 不具合を修正した。close code 1009（Message Too
│   │                                    # Big）を送出後、生ストリームの半閉鎖 + 有界な
│   │                                    # 読み捨てを行い、frame 上限超過時に送信途中の
│   │                                    # 巨大 payload が残ったままの close で Close 1009
│   │                                    # が RST によって失われるのを防ぐ（`session::
│   │                                    # handle_message_too_big`。戻り値は従来どおり
│   │                                    # `Err(WsError::Protocol(Capacity(_)))` のままの
│   │                                    # 非破壊修正、`docs/design/plugin-boundary.md`
│   │                                    # 5 節参照）。PR #744 の codex/review 指摘 2 件に
│   │                                    # 対応し、(1) 読み捨て全体の期限は
│   │                                    # `WsSender::close` の要求を既に観測済みなら
│   │                                    # その要求時点 + `close_grace`（[`CloseBound`]）を
│   │                                    # 引き継ぎ、検出時点から新たに `close_grace` を
│   │                                    # 与え直さないようにし、(2) 読み捨てループ自体は
│   │                                    # `LINGER_IDLE`（2 秒固定）単位の無通信タイムアウトで
│   │                                    # 打ち切るようにした（Apache httpd の lingering
│   │                                    # close と同型。Close 応答を返して TCP を
│   │                                    # 開けたままにする協調的なクライアントや、
│   │                                    # 応答しない相手が `close_grace` 一杯まで接続・
│   │                                    # タスク・メモリを占有できないようにする DoS 対策）。
│   │                                    # 極小フレームを送り続けて無通信を作らない相手
│   │                                    # （トリクラー）は `LINGER_IDLE` の無通信検知が
│   │                                    # 一度も働かないため、(2) だけでは `close_grace`
│   │                                    # （要求済みならその継承先の期限）一杯まで読み捨て
│   │                                    # ループが延長され続けうる。PR #744 の codex/review
│   │                                    # 再指摘に対応し、読み捨てループへ入る直前に
│   │                                    # `LINGER_TOTAL`（3 秒固定）を用いて
│   │                                    # `min(deadline, now + LINGER_TOTAL)` を 1 回だけ
│   │                                    # 計算した `linger_deadline` へ以後の全 read を
│   │                                    # 固定し、無通信タイムアウト（(2)）とは独立に
│   │                                    # トリクラーを含む全相手を総上限
│   │                                    # `min(close_grace 相当の残り期限, LINGER_TOTAL)`
│   │                                    # で終了させる契約へ更新した（`close_and_drain`
│   │                                    # の他の終了経路は本総上限の対象外で従来どおり）。
│   │                                    # イシュー #723 で
│   │                                    # `on_message` の戻り値型 `BoxFuture` を
│   │                                    # 独自の型エイリアスとして公開し
│   │                                    # （`futures_util::future::BoxFuture` と
│   │                                    # 同一の型、後方互換）、利用者が
│   │                                    # `futures-util` を直接依存に加えずに
│   │                                    # ハンドラを実装できるようにした
│   │                                    # （`docs/design/plugin-boundary.md`
│   │                                    # 5.5.1 節参照）。イシュー #934 で
│   │                                    # `WsOpenContext`/`WsConnContext` に `extensions()`
│   │                                    # （ゲートの検証結果の読み取り専用口）を追加（0.6.1 で公開済み）。実 TCP の
│   │                                    # 統合テストは `crates/core/tests/ws_gate_extensions.rs`
│   │                                    # （#935。plugin は core に依存しないため core 側に置く）、
│   │                                    # ガイドは `docs/guide/ws-gate-extensions.md`。
│   ├── plugin-tracing                 # 可観測性（サンプリング付きトレーシング）プラグイン（TASK-10.1、#56。
│   │                                    # REQ-10・PoC-10（サンプリングなし構成で RPS 劣化 31.6%）を踏まえ、
│   │                                    # 決定的カウンタ方式のサンプリング + 既定で非同期・バッファ済み I/O
│   │                                    # （tracing-appender の non_blocking writer）を提供。`crates/core` の
│   │                                    # `tracing` feature 経由で `Middleware` 拡張点配線、Middleware 型
│   │                                    # プラグイン境界パターンの第 1 号、`docs/design/plugin-boundary.md` 5.6 節）
│   ├── plugin-cors                    # CORS プラグイン（イシュー #305。`Middleware::on_response` が
│   │                                    # レスポンスへの参照を持たない観測専用契約のため使えず、
│   │                                    # 「レスポンス後処理型」という新パターン（`crate::plugin::
│   │                                    # finalize_response`、固定シグネチャの非公開シーム）で配線。
│   │                                    # プリフライトは利用者が `preflight_response` を
│   │                                    # `Router::options_fallback`（#304）へ直接配線する 2 層構成。
│   │                                    # `crates/core` の `cors` feature 経由で `Server::cors(config)`
│   │                                    # 登録時のみ実リクエストへ CORS ヘッダを付与。外部依存ゼロ、
│   │                                    # `docs/design/plugin-boundary.md` の該当節を参照）
│   ├── plugin-compression             # レスポンス圧縮プラグイン（イシュー #321。`plugin-cors` が
│   │                                    # 確立した「レスポンス後処理型」シームの第 2 インスタンス、
│   │                                    # `finalize_response` で CORS の後に逐次適用）。gzip のみ実装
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
│   │                                    # 既定 OFF、`crates/core` 側の配線は上記参照。
│   │                                    # `docs/design/plugin-boundary.md` 5.10.6 節を参照）。
│   │                                    # イシュー #468 で `apply_compression` を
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
│   ├── plugin-hub-wiring              # hub 共通配線（テナント境界ゲート等、Gate 型）。opt-in feature
│   │                                    # `dpop`（イシュー #905、既定無効）は `fandhe-backend-plugin-jwt/dpop`
│   │                                    # の転送のみで新規依存なし。有効化は
│   │                                    # `--features dpop`。有効にしただけでは挙動は変わらず、DPoP を
│   │                                    # 設定した認証器を別途 `TenantGateConfig::from_authenticator`
│   │                                    # に渡したときだけ DPoP 検証と `WWW-Authenticate: DPoP`
│   │                                    # チャレンジが働く（`docs/design/jwt-verify-plugin.md` 9.10 節）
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
├── templates/              # 利用者向け配布テンプレート（イシュー #364）
│   └── app                            # feature 一式（cors / compression / static / openapi）を
│                                        # 組み合わせた実運用形 ToDo API 雛形。root workspace
│                                        # 非メンバー（`[workspace] members = ["."]` の standalone
│                                        # workspace）+ `publish = false`。依存は `version` + `path`
│                                        # 併記で、リポジトリ内では常に最新実装に対して検証する。
│                                        # release profile は LTO fat・`codegen-units = 1`（`panic` は unwind のまま）
├── examples/               # Next.js 流 `with-<feature>` 独立サンプル群（イシュー #365）。
│                            # 1 サンプル = 1 機能で、各サンプルは templates/app と同じ
│                            # standalone workspace 構成（root workspace 非メンバー・
│                            # `publish = false`）。3 種のサンプル置き場との重複回避方針は
│                            # examples/README.md を参照
│   ├── with-cors                      # CORS の 2 層配線を見せる最小 ToDo API サンプル
│   ├── with-graphql                   # GraphQL の配線（`Server::graphql` へのスキーマ登録 +
│   │                                    # `POST /graphql` 最小クエリ実行）を見せるサンプル
│   │                                    # （イシュー #360）
│   ├── with-websocket                 # ユーザー定義 WebSocket メッセージハンドラ
│   │                                    # （`WebSocketConfig::with_handler`）を見せるサンプル
│   └── with-interceptor               # コア拡張点 `Interceptor` の 2 フック（`intercept`
│                                        # によるリダイレクト・`map_response` によるレスポンス
│                                        # 改変）を見せる最小サンプル（イシュー #433）
├── site/                   # GitHub Pages ドキュメントサイトコンテンツ（index.md・nav.toml。
│                            # `tools/docs-site-gen` の生成対象。base_path=/fandhe-backend。
│                            # ヘッダー・フッターのブランド名・リポジトリ URL・タグライン等は
│                            # `nav.toml` の `[site]` で指定する。
│                            # CSS・JS・検索インデックスは生成器が出力するため `site/assets/` に
│                            # `site.css` 等の予約アセット名を置かない）
│   ├── guides.md                      # Guides セクション索引ページ（イシュー #393）。要約付き
│   │                                    # リンク一覧を持ちセクション先頭に配置、既存
│   │                                    # `docs/guide/README.md` は /guides/reading/ へ再登録し
│   │                                    # 他ページからの .md リンク互換を維持
│   ├── api.md                         # API Reference セクション索引ページ（イシュー #393）。
│   │                                    # 要約付きリンク一覧を持ちセクション先頭に配置
│   └── examples/                      # Examples セクション原稿（イシュー #392）。索引
│                                        # （examples.md）+ with-cors / with-graphql /
│                                        # with-websocket / templates-app の 4 紹介ページ。
│                                        # `examples/README.md`・各 README を再構成し、
│                                        # GitHub 上の実体への絶対 URL 導線を張る
├── tools/
│   └── docs-site-gen/      # 公開 docs サイトの生成器一式（setup-github-pages スキルが配置・更新、
│                            # PR #757）。`build-local.sh`（CI と同一の入口）が fandhe-frontend の
│                            # docs-site を `FF_REV` の commit に固定して匿名 `cargo install --git`
│                            # （`--locked`、インストール先は `target/docs-site-install`。registry
│                            # 依存 0 件を事前検査）で取得し、`--no-page-sections` で生成する
│                            # （リンク検査は fail-closed）。ブランド表示は `site/nav.toml` の
│                            # `[site]` で指定し、生成後の置換は行わない（旧構成の wrapper crate・
│                            # `rebrand_site.py`・`brand.toml` は agent-util-skills イシュー #57 の
│                            # 移行で廃止）。配下はすべてスキル所有ファイルで、手で編集すると
│                            # スキルの更新が競合する（`.scaffold-manifest.json` が配置時の
│                            # ハッシュを記録）。
│                            # fandhe-frontend のデザイン変更にはスキルの再実行で追従する
├── THIRD-PARTY-LICENSES    # 生成サイトに含まれる fandhe-frontend docs-site 出力（MIT）の帰属表記。
│                            # `build-local.sh --write-third-party` が生成する
├── ts/                     # openapi-typescript 連携パイプライン（TASK-6.1、#54、REQ-6）。
│                            # crates/plugin-openapi/openapi.json → openapi-typescript →
│                            # ts/src/generated/schema.d.ts（コミット対象）→ openapi-fetch
│                            # ベースの型安全クライアント（src/client.ts）の一方向パイプライン。
│                            # ビルド時専用で Rust バイナリ・依存ツリーに一切影響しない
│                            # （docs/design/openapi-typescript-pipeline.md 参照）
├── benches/               # 負荷生成・計測ハーネス（TASK-1.2 で追加、bench-builder 管轄）
│   ├── README.md                      # 再現手順・複数回計測/中央値評価の規約
│   ├── lib/common.sh                  # 共通関数（サーバ起動/停止・中央値算出・依存ツール検査）
│   ├── lib/exclusive.sh               # NFR-6 専有計測用の相互排他（flock）・静穏確認・環境
│   │                                    # スナップショット（#178。並列 issue 実装ワークフロー下の
│   │                                    # host contention による NFR-6 判定不確定への対処）
│   ├── nfr6-exclusive.sh               # 専有実行枠で webrtc/graphql/hub の NFR-6 を順次計測・
│   │                                    # 判定確定する wrapper（#178、docs/design/
│   │                                    # nfr6-exclusive-measurement.md 参照）
│   ├── jwt-nfr6-bench.sh               # plugin-jwt の `JwtGate` 有効時の NFR-6 計測（イシュー #821）。
│   │                                    # 全系統へ同一の有効トークンを付けて比較し、`TARGETS=jwt` で
│   │                                    # nfr6-exclusive.sh から opt-in 実行。プロセス内の検証コスト計測は
│   │                                    # `crates/plugin-jwt/examples/jwt_verify_bench.rs`。
│   │                                    # イシュー #906 で opt-in `JWT_DPOP=1`（DPoP の
│   │                                    # `AllowUnboundBearer` 系列）と、`Required` の proof 経路を
│   │                                    # プロセス内で測る `jwt_dpop_bench.rs`（`--features dpop`）を追加
│   ├── bench-accept-exclusive.sh       # 専有実行枠で bench-accept.sh（REQ-1/NFR-1/NFR-2 判定）を
│   │                                    # 実行する wrapper。REQ-2 基準 5（両 feature 無効時のコア
│   │                                    # 性能維持）の再計測に使用（#260、benches/reports/
│   │                                    # task-2.4-plugin-accept.md）。`FAIL_RETRIES`（既定 0）で
│   │                                    # 単発 FAIL の限定再試行に対応（#285、`.github/workflows/
│   │                                    # bench-schedule.yml` から週次 + workflow_dispatch で定期
│   │                                    # 実行し、REQ-1/NFR-1 の性能退行を継続検知する）。ビルド
│   │                                    # 成功直後・静穏確認前に baseline/core バイナリの実在を
│   │                                    # 検査する fail-fast を追加（イシュー #480。self-hosted
│   │                                    # runner のホスト共有 `CARGO_TARGET_DIR` 注入により決め打ち
│   │                                    # パスに成果物が見つからない事象への対処、
│   │                                    # `benches/lib/common.sh` の `BENCH_TARGET_DIR` 導出と対）。
│   │                                    # `MAJORITY_TRIALS=3`（イシュー #614）で
│   │                                    # `lib/exclusive.sh` の `nfr6_run_with_majority`
│   │                                    # （最大 3 試行の多数決、PASS/FAIL/BLOCKED/
│   │                                    # INCONCLUSIVE の 4 値対応）経由に切り替え、
│   │                                    # `bench-accept.sh` を `P95_BAND=1` 付きで実行する
│   │                                    # （既定 0 では従来の `FAIL_RETRIES` 経路のまま
│   │                                    # 後方互換。`bench-schedule.yml` の週次一次判定
│   │                                    # ジョブから使用）
│   ├── lib/env-manifest.sh / noise-controls.sh  # 計測環境マニフェスト JSON 採取と
│   │                                    # ノイズ源固定の dry-run/apply/restore（イシュー #1078）
│   ├── lib/cpu-probe.sh                # 外部 CPU 占有率プローブ（イシュー #613）。
│   │                                    # `/proc/stat`（`steal` 込み）+ サーバ/oha 帰属
│   │                                    # jiffies から計測窓の外部占有率を算出し、
│   │                                    # `EXT_CPU_MAX_PCT` 超過窓を `WINDOW_REMEASURE_MAX`
│   │                                    # 回上限に有界再計測する（`bench-http.sh` の
│   │                                    # `CPU_PROBE=1` opt-in から使用。実証は
│   │                                    # `benches/reports/issue593-p1-zero-copy-bench.md`
│   │                                    # 9.7 節、`docs/design/bench-hosted-runner.md`）
│   ├── lib/interleave.sh               # 交互（interleave）ペア測定エンジン（イシュー #613）。
│   │                                    # baseline/core（または A/B）を `PAIRS` 回交互
│   │                                    # セッション計測し、`bench-http.sh` をサブプロセス
│   │                                    # 委譲することで測定ロジック・RESULT_JSON スキーマの
│   │                                    # 二重実装を避ける。`bench-accept.sh` の
│   │                                    # `INTERLEAVE=1` opt-in・`bench-pair.sh`（新設二次
│   │                                    # 判定エントリポイント）の双方から使用
│   ├── bench-pair.sh                   # 交互ペア測定による二次判定（イシュー #613、新設）。
│   │                                    # `BIN_A`（pre）/`BIN_B`（cur）の p95 cur/pre 比の
│   │                                    # 採用ペア中央値を `PAIR_M2` で判定（`docs/design/
│   │                                    # bench-p95-criteria.md` 5.2 節）。汚染窓を含む
│   │                                    # ペアは理由・生値付きで除外（silent drop 禁止）。
│   │                                    # `bench-accept.sh`（一次判定、exit 0/1/2/3）とは
│   │                                    # 独立した経路として exit 3（INCONCLUSIVE）を導入。
│   │                                    # `bench-schedule.yml` へイシュー #614 で接続した
│   │                                    # （週次 `bench-accept` ジョブの FAIL/INCONCLUSIVE
│   │                                    # 確定時の追撃・月次 `bench-pair-monthly` ジョブの
│   │                                    # 無条件二次判定の 2 経路。二次判定の結果は
│   │                                    # 一次判定・ジョブの成否を変更しない証跡専用）
│   ├── bench-reject.sh                 # M5（拒否経路: gate 401/403/429・404・413・不正 400）の
│   │                                    # RPS・CPU/req を正常経路との比つきで計測し、結果 JSON
│   │                                    # スキーマ v1 で出すハーネス（イシュー #1086）。計測対象
│   │                                    # `reject/`（standalone crate・`publish = false`、テスト用
│   │                                    # `RequestGate` と生ソケット閉ループ負荷クライアントを含む）
│   │                                    # は公開クレートへ影響しない。負荷は loopback のみ。
│   │                                    # セルフテストは `scripts/tests/run-bench-reject-tests.sh`
│   ├── bench-http.sh / bench-rss.sh / bench-footprint.sh  # RPS・負荷時 RSS・起動時間/バイナリサイズ計測。
│                                        # `bench-http.sh` は `CPU_PROBE=1`（イシュー #613、
│                                        # opt-in・既定 OFF）で `lib/cpu-probe.sh` 経由の
│                                        # 窓単位プローブ・有界再計測を行い、RESULT_JSON へ
│                                        # `endpoints[].cpu_probe.{ext_cpu_pct,contaminated,
│                                        # remeasure_count}` を追加する（既存フィールドは
│                                        # 無変更、後方互換な追加のみ）。`bench-accept.sh` は
│                                        # `INTERLEAVE=1`（HTTP 計測を baseline/core 交互
│                                        # セッションへ切替、判定ロジック無変更）・
│                                        # `SECTION_QUIESCENCE=1`（baseline/core 各区間開始前に
│                                        # `lib/exclusive.sh` の静穏確認を実行、未達は
│                                        # BLOCKED でフェイルクローズ。`INTERLEAVE=1` 併用時は
│                                        # 区間開始前 1 回だけでは PAIRS 回にわたるドリフト・
│                                        # 汚染を検出できないため、`interleave_run_pairs` へ
│                                        # 静穏ゲートフックを渡し各ペア開始直前にも実行する）
│                                        # の 2 opt-in を追加した
│                                        # （issue593 レポート 7 節申し送り対応）。3 機構とも
│                                        # 既定 OFF で現行挙動を変えない。しきい値は #616 の
│                                        # 較正ランで実測発火のあった範囲のみ確定（値の変更
│                                        # なし・緩和なし。未発火の防御パラメータは暫定値の
│                                        # まま維持で確定扱いしない —
│                                        # 区分は `benches/reports/
│                                        # issue616-hosted-runner-calibration.md` 11 節参照）。
│                                        # `interleave_run_pairs`
│                                        # の A/B いずれかのセッション実行失敗は、性能退行
│                                        # FAIL（exit 1）と誤分類させず BLOCKED（exit 2）へ
│                                        # 変換する（`bench-pair.sh` と同一パターン。途中
│                                        # セッションの失敗をループ最終コマンドの終了コードに
│                                        # 引きずられて握りつぶさないよう、各セッション個別に
│                                        # 終了コードを検査する、PR #620 レビュー指摘対応）
│   ├── infra/                          # gcloud で計測用 2 台構成（サーバ 8 vCPU・負荷生成機 8〜16 vCPU、
│   │                                    # c3/c4）を作って測って消す手動実行専用スクリプト（イシュー #1077、
│   │                                    # `run.sh`・`lib/gcp.sh`・`remote/bootstrap.sh`・README）。trap・
│   │                                    # `--max-run-duration` 自己削除・watchdog・`verify-clean` の多段停止、
│   │                                    # 1 回 10 USD 上限の作成前拒否、`--dry-run` を持つ。セルフテストは
│   │                                    # `scripts/tests/run-bench-infra-tests.sh`（gcloud スタブ、CI 非配線）。
│   │                                    # #1214 で PMU 指定（C4）・`collect-profile`・measure の CPU 固定（taskset）を追加
│   ├── loadgen-ceiling.sh              # 2 台構成で負荷生成機の天井を較正するハーネス（イシュー #1089、
│   │                                    # `lib/loadgen_ceiling.py`）。server / client / assemble / render。
│   │                                    # probe-epoll を固定応答サーバとして oha の接続数掃引と到着率の段階を
│   │                                    # 測り、結果 JSON スキーマ v1 と Markdown を作る。手動専用・CI 非配線。
│   │                                    # セルフテストは `scripts/tests/run-bench-loadgen-ceiling-tests.sh`
│   ├── regress-dedicated.sh            # 層 3（専有機 2 台の退行判定）を手元から手動で実行し、判定を履歴
│   │                                    # （`reports/data/regress-dedicated/`）に残す（イシュー #1130）。BLOCKED は計測せず記録
│   ├── lib/regression_judge.py         # 層 3 の判定器（同 run 内の比、T は A:A2 のみ、verdict.json の検証、検知力評価）
│   ├── infra/compare-gcp.sh            # bench-compare.sh を手元から GCP の使い捨て VM で 1 回回し、
│   │                                    # 結果の履歴を保存する手動専用ラッパー（イシュー #1171。
│   │                                    # `infra/run.sh` の create/prepare/detach/status/get/destroy を
│   │                                    # 束ね、VM 上の本体は `infra/remote/compare-job.sh`。trap で
│   │                                    # 回収 -> VM -> NAT・Router 削除 -> 残存 0 件確認。履歴は未加工を
│   │                                    # リポジトリ外、匿名化済み JSON を `reports/data/compare-gcp/` へ）
│   ├── microbench.sh                   # 決定的マイクロベンチ（`microbench/`、per-request
│   │                                    # alloc カウンタ）のビルド・実行・ベースライン比較
│   │                                    # ラッパー（イシュー #615）。実時間ベンチ（VM ノイズ
│   │                                    # 依存）とは異なり 1 回実行・しきい値ゼロのラチェット
│   │                                    # 比較で退行を検知する。`--check`（ベースライン比較、
│   │                                    # ci.yml `microbench` ジョブが使用）・
│   │                                    # `--update-baseline`（レビュー承認前提）に対応
│   ├── build-compare.sh                # 全比較実装を `bench-compare` プロファイル（LTO fat・
│   │                                    # codegen-units=1・panic=unwind、イシュー #1080）でビルドし
│   │                                    # 設定ダンプを出力。一致検査は `lib/build-profile.sh`
│   │                                    # （`bench-compare.sh` が `BUILD_PROFILE_JSON` で照合）
│   ├── bench-adversarial.sh            # M4 敵対的負荷（slowloris・読まない pipelining・巨大ヘッダ・
│   │                                    # 接続保持）の計測ハーネス（イシュー #1085）。loopback のリテラル
│   │                                    # IP 限定のガード付き。結果 JSON（スキーマ v1）を出力し判定は持たない。
│   │                                    # 攻撃クライアントは `lib/adversarial_client.py`、セルフテストは
│   │                                    # `scripts/tests/run-bench-adversarial-tests.sh`
│   ├── validate-result.sh              # 結果 JSON（`schema/bench-result-v1.schema.json`、イシュー #1079）の
│   │                                    # スキーマ + 意味検査の入口（前提: python3 と pin 済み
│   │                                    # `jsonschema`、自動導入なし）。サンプルは `schema/examples/v1/`
│   │                                    # （飽和・未飽和・取得不可）、生データは git 管理外の
│   │                                    # `benches/out/<run-id>/`。セルフテストは
│   │                                    # `scripts/tests/run-bench-result-schema-tests.sh`
│   ├── bench-compare.sh                # 他フレームワーク横並び比較（axum-ref / core-bench /
│   │                                    # `refs/` の actix-ref・rocket-ref・hyper-ref・ntex-ref・xitca-ref を `NAME=BIN` で受け、
│   │                                    # bench-http / bench-rss / bench-footprint を順に実行して
│   │                                    # Markdown 比較表を出力）。PASS/FAIL 判定を持たない
│   │                                    # 情報提供用で CI には組み込まない（記事・対外説明用）
│   ├── aa-mde.sh                       # 同一機 A/A（同一バイナリ 2 系統の独立セッション交互測定）で
│   │                                    # MDE・S3 の Go 閾値 T を求める駆動（`lib/aa_mde.py` が解析、
│   │                                    # セルフテストは `scripts/tests/run-bench-aa-mde-tests.sh`、イシュー #1073）
│   │                                    # 2 台構成（serve/drive/assemble/build-arms、`lib/aa_remote.py`・
│   │                                    # `lib/aa_mde_v2.py`、3 系統 A/A2/B・aa-mde/v2）はハーネスのみ、実測は未実施（イシュー #1090）
│   ├── bench-open-loop.sh              # M1'（開ループ・到着率一定）計測雛形（イシュー #1084）。
│   │                                    # oha `-q --latency-correction`、`MODE=aa`（A/A）・`MODE=co`
│   │                                    # （SIGSTOP 注入の CO 検証）。TARGET_HOST はループバック限定。
│   │                                    # 選定は `docs/design/bench-load-tools.md`、結果は
│   │                                    # `benches/reports/issue1084-load-tool-aa.md`
│   ├── bench-pipeline.sh               # M2（pipelining 深さ 16）計測雛形（#1084）。wrk + `lib/pipeline.lua`、
│   │                                    # wrk 未導入なら案内して終了（自動ダウンロードなし）
│   ├── baseline-2host.sh               # 2 台構成（GCP）で比較実装 4 種（fandhe・axum・hyper・actix）の
│   │                                    # M1・M1'・M5 と perf の内訳を取る手動専用ハーネス（イシュー #1091。
│   │                                    # `lib/baseline_2host.py` が serve・drive・assemble・render を持ち、
│   │                                    # 結果は結果 JSON スキーマ v1。結果・手順は `benches/reports/
│   │                                    # issue1091-baseline.md`。CI には組み込まない）
│   ├── alloc-compare.sh / alloc-unsafe.sh  # グローバルアロケータ（システム・mimalloc・jemalloc）の M1・M3 を
│   │                                    # 2 台構成で前後比較し、依存側の unsafe 増分を数える手動専用ハーネス
│   │                                    # （イシュー #1140。計測用バイナリは `benches/refs/alloc-ref`、公開クレートの
│   │                                    # 依存には入れない。結果は `benches/reports/issue1140-allocator.md`）
│   ├── pgo-bolt.sh                     # fandhe の PGO・BOLT の効果を 2 台構成（GCP）で測り、ビルドの
│   │                                    # 再現性・来歴への影響を記録する手動専用ハーネス（イシュー #1139）。
│   │                                    # `build`（計装ビルド・学習・プロファイル・再ビルド・再現性の対照）・
│   │                                    # `serve`・`analyze`・`render`（`lib/pgo_bolt.py`）。負荷側は
│   │                                    # `baseline-2host.sh drive --rounds N`（ラウンド内で測定順を回す）。
│   │                                    # `core-bench` は SIGTERM/SIGINT で正常終了する（計装バイナリの
│   │                                    # プロファイル書き出しに必要）。結果は `benches/reports/issue1139-pgo-bolt.md`
│   ├── webrtc-dc-churn.sh              # 拒否データチャネルの大量開閉時の server RSS 長時間採取
│   │                                    # （イシュー #887。`crates/plugin-webrtc/examples/
│   │                                    # datachannel_churn.rs` の server/client 役を使い、
│   │                                    # `--detach` / `--wait` で長時間実行。PASS/FAIL 判定を
│   │                                    # 持たない情報提供用で CI には組み込まない。結果は
│   │                                    # `benches/reports/issue887-webrtc-dc-churn.md`）
│   ├── spikes/handoff-check/            # S1 前調査（イシュー #1097）の使い捨てスパイク（standalone workspace・
│   │                                    # CI 非対象・公開クレート非依存）。accept したソケットを `into_std` /
│   │                                    # `from_std` で別ランタイム（`LocalRuntime`）へ渡せるかを検証する。結果は
│   │                                    # `benches/reports/issue1097-s1-handoff-preflight.md`
│   ├── refs/                           # 他フレームワーク参照実装（actix-web / Rocket / hyper 素実装 / ntex / xitca-web、standalone
│   │                                    # workspace。`microbench/` と同パターンで root workspace
│   │                                    # から exclude 済み。受け入れ判定の baseline は axum-ref
│   │                                    # のまま変えない）
│   ├── spikes/probe-null/              # 上限プローブ（イシュー #1065。固定応答サーバ 3 本
│   │                                    # 〔tokio・monoio の epoll / io_uring〕と fandhe を、
│   │                                    # リクエストあたり CPU と頭打ち時の RPS で比べ、
│   │                                    # フレームワークの処理・実行モデル・io_uring の
│   │                                    # 取り分の上限を見積もる。standalone workspace で
│   │                                    # root workspace から exclude 済み、CI には組み込まない。
│   │                                    # 実行は `run-probe.sh`〔Linux 前提〕）
│   │                                    # イシュー #1101: `profile-l1.sh`（perf record の dwarf で fandhe と
│   │                                    # tokio 版の user 時間を項目別に分け、`l1-buckets.tsv` の規則で
│   │                                    # `classify-l1.sh` が集計する。保存済みの folded は `PROFILE_RECLASSIFY=1` で再採取なしに
│   │                                    # 再分類できる（#1178）。結果は `benches/reports/issue1101-l1-breakdown.md`）
│   ├── spikes/per-core/                # S1 腕 (a)（`current_thread` × N + `SO_REUSEPORT`）・腕 (b)（1 か所で accept しワーカへ配る）のスパイク
│   │                                    # （standalone crate・`publish = false`・CI 非対象、イシュー
│   │                                    # #1098・#1099）。core-bench と同一ハンドラ・既定上限で動かし、設定
│   │                                    # ダンプとワーカ別統計を出す。`--arm baseline` で現行経路も同一
│   │                                    # バイナリから動かせる。腕 (b) は `--arm b`
│   │                                    # イシュー #1238 で `--max-connections`・`--blocking-threads` と計測補助
│   │                                    # エンドポイント（`/wid`・`/baff`・`/spawn`・`/spawn4`）を追加した
│   ├── spikes/skew-client/             # 特定ワーカへ寄せた負荷（`AC-L3-2`、イシュー #1238）の計測用クライアント
│   │                                    # （standalone crate・`publish = false`・CI 非対象。`/wid` で接続の行き先を
│   │                                    # 調べ、狙ったワーカへ着いた接続だけで負荷をかける。依存は tokio のみ）
│   ├── adr3-extra.sh                    # ADR-3（`docs/design/per-core-runtime-v2.md`）を判断し直すための追加計測
│   │                                    # （イシュー #1238）の build / serve / drive。スライス（aa・ctrl・ws・blk・mc・
│   │                                    # scale1/3/6・thr・skew）ごとに実装名・ワーカ数・CPU 固定・cgroup の CPU 上限を
│   │                                    # 切り替える。手動専用（CI 非対象）。集計は `lib/adr3_summary.py`、結果は
│   │                                    # `benches/reports/issue1238-adr3-extra.md`
│   ├── spikes/zero-tax/                # S3 の使い捨てスパイク群（patch と実行スクリプトで再現、CI 非対象。
│   │                                    # 公開クレートは変更しない）。#1104: 同期ハンドラを Box せず直接呼ぶ
│   │                                    # `dispatch_direct`（`run-1104.sh`）。#1103: 登録済み拡張点から導出した
│   │                                    # フラグで未登録処理を飛ばす（`derived-flags/` を `variant.sh` が BASE へ当てる）
│   ├── spikes/zero-tax/time/           # S3 時刻取得スパイク（イシュー #1105。接続ループの時刻取得を減らす。
│   │                                    # `00-baseline-instrument.patch`〔計数・純関数化、挙動不変〕と
│   │                                    # `01-share-now.patch`〔時刻の共有〕を `BASE_REV` へ一時展開して
│   │                                    # 適用する。作業ツリーの `crates/` は変更しない、CI 非対象。
│   │                                    # 実行は `run.sh`〔`--test` / `--count` / `--build-bench`〕）
│   ├── spikes/zero-tax/s3/             # S3 項目ごとの計測ハーネス（イシュー #1107）。`build-arms.sh` が各腕
│   │                                    # （base・base-aa・derived-flags・sync-direct・s3-time）を同じ書き出し先で
│   │                                    # ビルド・AC18/設定ダンプ検査し、`s3-measure.sh` が交互・実行内 A/A で
│   │                                    # 測って Go / No-Go を判定する（解析は `benches/lib/s3_measure.py`）。
│   │                                    # 実測値は未取得。セルフテストは `scripts/tests/run-bench-s3-measure-tests.sh`
│   │                                    # イシュー #1196 で本番を 3 回の VM 実行に分ける道具を追加（`s3-carry.sh`
│   │                                    # = run-dir の梱包・照合・展開、`s3-vm.sh` = VM 側の 1 回ぶん、`s3-handoff.sh`
│   │                                    # = 手元の持ち越し・回収・照合、`s3-measure.sh --next-run` / `--run-sessions`
│   │                                    # = 匿名の実行番号、`benches/infra/run.sh` の detach / status / exec / put / get
│   │                                    # = 切り離し計測）。セルフテストは `scripts/tests/run-bench-s3-handoff-tests.sh`
│   └── microbench/                     # 決定的マイクロベンチ本体（standalone crate、
│                                        # `crates/http/fuzz` と同パターンで root workspace
│                                        # から exclude 済み、イシュー #615）。
│                                        # `parse_request_head` → `Router::dispatch` →
│                                        # `Response::serialize` の同期・決定的パス限定で
│                                        # per-request の alloc 回数・バイト数を計測する
│                                        # （`crates/core` の非同期経路は対象外、
│                                        # `docs/design/deterministic-microbench.md` 参照）。
│                                        # カウンティング `#[global_allocator]` は
│                                        # `crates/http/tests/alloc_count.rs`（PR #602
│                                        # レビュー指摘 P0 対応）と同一の計測専用 dev 相当
│                                        # 依存 `stats_alloc` に委ね、本クレート自体は
│                                        # `#![forbid(unsafe_code)]`。`baseline.json`
│                                        # （コミット対象、rustc バージョン付き）としきい値
│                                        # ゼロで比較するラチェット方式
│                                        # （`scripts/unsafe-triage.sh` と同型）。カデンツは
│                                        # ci.yml の `microbench` ジョブとして PR/push ごと
│                                        # 毎回実行で確定（`docs/design/bench-hosted-runner.md`
│                                        # 5 節 2 項の受容条件 (a) を充足）
├── scripts/               # CI・運用スクリプト（TASK-15.2 で追加）
│   ├── README.md                      # 使い方・前提ツール・CI との対応
│   ├── help.sh                        # Make 非依存の操作一覧（`make help` と手動同期）
│   ├── hooks.sh                       # lefthook install（`make hooks` / `make setup` から）
│   ├── unbounded-limits-check.sh      # 非テストコードの無制限値検出 + 許可リスト、package-contents-check.sh は
│   │                                    # `cargo package --list` への benches 等の混入検査（ci.yml `limits-package-check`、イシュー #1087。
│   │                                    # 既定上限の golden は `crates/core/tests/limits_golden.rs`・`Server::limits`）
│   ├── dep-audit.sh                   # 全 feature 構成の cargo audit / cargo deny check（ci.yml dep-audit ジョブ）
│   ├── dep-audit-refs.sh              # benches/refs 配下の独立 workspace を自動発見して cargo deny / cargo audit
│   │                                    # （dep-audit.sh から呼ばれる。ignore の正本は各 deny.toml、reason 必須、#1083）
│   ├── unstable-feature-check.sh      # 実験 feature（`unstable-*`）の漏れ検査（`cargo tree --format {f}`、0 件でも実行・判定不能は FAIL、
│   │                                    # ci.yml unsafe-triage ジョブ、イシュー #1088）。`unsafe-triage.sh` は依存 crate 込みの unsafe ラチェット
│   │                                    # （`unsafe-deps-baseline.json`）も担う。`deny.toml` の `bans` でアロケータ・io_uring・別ランタイムを禁止
│   ├── ci-cache-slim-target.sh        # ビルドキャッシュ保存前の target 縮小（ワークスペース成果物を除去、ci.yml）
│   ├── ci-cache-prune-generations.sh  # main の旧世代ビルドキャッシュ削除（cache-prune.yml、
│   │                                    # セルフテストは tests/run-ci-cache-tests.sh。方針は .claude/rules/ci.md）
│   ├── bench-alarm-issue.sh           # 退行警報を人を呼ばない issue として起票（層 3・4、完全一致のタイトルで重複抑止、既定は表示のみ、#1130）
│   ├── dep-impact.sh                  # 依存クレート数・バイナリサイズ・unsafe 件数の計測（markdown 出力）
│   ├── setup-required-checks.sh       # main の実際の保護 ruleset `main-protection`（TASK-14.1、
│   │                                    # #39・TASK-14.3、#41）の定義・適用・`--check` による
│   │                                    # live 差分検出（イシュー #693。required status check
│   │                                    # 18 件・PR 必須化・force push/削除禁止を対象）
│   ├── commit-msg-check.sh            # Conventional Commits 形式のシェル検証（lefthook の
│   │                                    # commit-msg フックから呼ばれる。外部依存なし）
│   ├── openapi-two-stage.sh           # gen-openapi --check → cargo build --all-features の 2 段階ビルド検証（TASK-3.2、#31）
│   ├── openapi-ts.sh                  # gen-openapi --check → ts/ の schema.d.ts 鮮度検証 → tsc --noEmit の openapi-typescript 連携パイプライン検証（TASK-6.1、#54）
│   ├── openapi-ts-negative.sh         # openapi-ts.sh の陰性対照（意図的な型不一致の tsc --noEmit エラー検出）CI 常設検証（TASK-6.2、#55）
│   ├── clean-worktrees.sh             # .claude/worktrees/ 残存ワークツリーの棚卸し・退避・削除（既定 dry-run、--apply で実削除、イシュー #221）
│   ├── standalone-crates-io-check.sh  # templates/・examples/ の path 依存を除去し crates.io 公開版のみで build/test 検証（standalone-crates-io.yml から週次 + PR paths で実行、イシュー #371。対象クレート直下に `.standalone-crates-io-skip`（理由必須）があれば crates.io 未再公開の新 API 依存を理由に build/test を SKIP し、全件 SKIP なら fail-closed で異常終了する。次回 crates.io 再公開時の削除手順は docs/design/crates-io-release.md 8 節、イシュー #433）
│   ├── docs-site-visual.sh            # （ビルドは公開サイトと同じ `tools/docs-site-gen/build-local.sh`。
│   │                                    # PR #757 で旧生成器から切り替え）docs サイトを headless chromium でライト/ダーク/no-JS ×
│   │                                    # 複数解像度撮影し `docs/acceptance/issue399-docs-site-visual.md`
│   │                                    # の視覚証跡一式を生成（イシュー #399。CI 常設化はしない）
│   ├── webrtc-e2e.sh                  # `crates/plugin-webrtc/tests-e2e`（standalone crate）で
│   │                                    # `RebindHandle::rebind` の実接続 force-close e2e テストを
│   │                                    # `cargo test` 実行する（stable のみ、イシュー #507）
│   └── accept/            # 受け入れ検証スクリプト（TASK-1.6-2 で追加、以降 REQ-2/5/6/8/13 分も収録）
│       ├── README.md                  # 検証基準・前提ツール・実行方法
│       ├── lib/common.sh              # PASS/FAIL/SKIP/WARN 集計の共通関数
│       └── core-deps-unsafe-audit.sh  # 依存数比・unsafe・audit/deny・LoC・拡張点・プラグイン非依存の検証本体
├── .github/
│   ├── actionlint.yaml                 # actionlint の設定。`runs-on` のセルフホストのラベルとして
│   │                                    # 軽量 job 用の `gha-light-public` だけを許可する
│   ├── workflows/
│   │   ├── pages.yml                   # docs サイトのビルド・GitHub Pages デプロイ（setup-github-pages
│   │   │                                # スキルが管理。main への push と手動実行で起動。監視パスの
│   │   │                                # 追加は `sgp:user-paths` 区間の中だけに書く。PR 段階の
│   │   │                                # ビルド・リンク検査は ci.yml の `docs-site-build` ジョブが担う）
│   │   ├── cache-prune.yml             # main の旧世代ビルドキャッシュ削除（main への push で起動した
│   │   │                                # CI の完了後に `workflow_run` で起動。ci.yml のジョブにすると
│   │   │                                # PR の HEAD に required 外の skipped check-run が残り、
│   │   │                                # implement-issue-tree の自動マージ前ゲートを止めるため分離。
│   │   │                                # 方針は .claude/rules/ci.md「キャッシュ方針」）
│   │   ├── main-red-notify.yml         # main の CI が赤（success 以外）になったら Issue で知らせる
│   │   │                                # （Fandhe-AI/actions の main-red-issue を `@latest` で呼ぶ。
│   │   │                                # CI の完了後に `workflow_run` で起動し、緑に戻ったら close。
│   │   │                                # cache-prune.yml と同じ理由で ci.yml から分離）
│   │   └── ai-review.yml               # Fandhe-AI/actions の `ai-review-multi.yml` を
│   │                                    # `@latest` で 1 つ呼ぶ薄い wrapper（旧 codex-review.yml、
│   │                                    # #528/#529 で移行）。codex・antigravity が同時に
│   │                                    # レビューし、集約の判定 `ai-review / ai-review-gate`
│   │                                    # が必須チェック。各 provider の `review` ジョブは
│   │                                    # self-hosted の sudo なし専用 runner（ラベルは provider
│   │                                    # 名）で動き、fork PR では実行しない。`preflight` /
│   │                                    # `post_feedback` / `ai-review-gate` は資格情報に触れない
│   │                                    # ため既定は ubuntu-latest。別枠の限定許可として wrapper の
│   │                                    # `post-feedback-runner` / `gate-runner` に限り
│   │                                    # `gha-light-public`（light-public）可（承認済み 2026-12-09。
│   │                                    # 軽量の job の単独の `runs-on: gha-light-public` は別枠で
│   │                                    # 可〔承認済み 2026-12-10〕。`.claude/rules/ci.md` 参照）
│   └── ai-review/
│       └── prompts/review.md           # レビュー制御ファイル（旧 `.github/codex/prompts/review.md`。
│                                        # schema は独自定義を廃止し ai-review 同梱既定を使用）。
│                                        # AGENTS.md「レビュー基準」節とともにリポジトリに残置し、
│                                        # PR の base コミット参照（`git show <base-sha>:<path>`）
│                                        # で消費される fail-closed 構成（自己参照防止、イシュー #524）
└── .claude/
    ├── agents/            # 目的別 sub-agent（research/implement/testing/quality/docs）
    ├── rules/             # 運用ルール（委譲・Rust 規約・セキュリティ 等）
    ├── skills/            # 導入スキル（.agents/skills への symlink）
    ├── workflows/         # implement-issue-tree.js（symlink）
    └── settings.json      # SessionStart / PostToolUse hooks
```

## 委譲方針（必読）

main（あなた）のコンテキストは有限。**調査・読解・実装・レビューは subagent へ委譲し、
main は判断・統合・ユーザー対話に集中する**。詳細は [rules/delegation.md](.claude/rules/delegation.md)
（調査・設計）と [rules/delegation-impl.md](.claude/rules/delegation-impl.md)（作成・編集）を参照。

### パスベースの委譲先（要約）

| 対象 | 委譲先 Agent |
|------|-------------|
| `crates/core`・`http`・`routes` の実装 | `core-builder` |
| `crates/plugin-*` の実装 | `plugin-builder` |
| `axum-ref`・ベンチ・負荷試験 | `bench-builder` |
| コード・仕様の横断調査 | `explorer` |
| 外部仕様（crate / RFC）の調査 | `reference-researcher` |
| テスト・カバレッジ | `test-runner` |
| ファジング | `fuzz-runner` |
| 差分レビュー | `reviewer` |
| セキュリティ・依存監査 | `security-auditor` |
| 整形・lint | `linter` |
| ドキュメント | `docs-writer` |

### model 配分

| 用途 | model |
|------|-------|
| 複雑な横断判断・アーキテクチャ設計 | opus または fable（fable は大規模設計・複雑な横断判断の最上位 tier） |
| 調査・生成・実装・レビュー | sonnet |
| 機械的集計・lint・ドキュメント更新 | haiku |

## Sub-agents

`.claude/agents/<category>/<name>.md` に定義。

| カテゴリ | subagent_type | model | 役割 |
|---------|--------------|-------|------|
| research | `explorer` | sonnet | workspace・仕様の横断調査（読み取り専用） |
| research | `reference-researcher` | sonnet | 外部仕様（crate / RFC / axum 等）調査 |
| implement | `core-builder` | sonnet | HTTP コア・ルーティング・3 拡張点 |
| implement | `plugin-builder` | sonnet | feature 着脱プラグイン（ws/graphql/openapi/webrtc/hub/tracing） |
| implement | `bench-builder` | sonnet | 参照実装・Criterion ベンチ・負荷試験 |
| testing | `test-runner` | sonnet | cargo test・llvm-cov |
| testing | `fuzz-runner` | sonnet | cargo-fuzz / afl（パーサ検証） |
| quality | `reviewer` | sonnet | 差分の品質・アーキテクチャ準拠レビュー |
| quality | `security-auditor` | sonnet | cargo audit/deny/geiger・OWASP・unsafe 監査 |
| quality | `linter` | haiku | cargo fmt --check・clippy -D warnings |
| docs | `docs-writer` | haiku | CLAUDE.md / AGENTS.md / doc comment |

## Rules

`.claude/rules/` に定義。

| ファイル | 内容 |
|---------|------|
| [delegation.md](.claude/rules/delegation.md) | 調査・設計フェーズの委譲原則・パスベース切り替え |
| [delegation-impl.md](.claude/rules/delegation-impl.md) | 作成・編集フェーズの委譲マッピング・実装後フロー |
| [coding-rust.md](.claude/rules/coding-rust.md) | Rust 規約（安全性・並行性・拡張点・テスト） |
| [pay-for-what-you-use.md](.claude/rules/pay-for-what-you-use.md) | feature 無効時の依存・unsafe・バイナリ完全除外原則 |
| [security.md](.claude/rules/security.md) | OWASP Top 10・メモリ安全性・秘密情報混入防止 |
| [japanese-style.md](.claude/rules/japanese-style.md) | 日本語出力スタイル |
| [conventional-commits.md](.claude/rules/conventional-commits.md) | Conventional Commits 詳細規約 |
| [code-comment-style.md](.claude/rules/code-comment-style.md) | コメント・doc comment 規約 |
| [out-of-scope-tracking.md](.claude/rules/out-of-scope-tracking.md) | 実装対象外の追跡（Issue 化）規約 |
| [improvement-proposal.md](.claude/rules/improvement-proposal.md) | 改善提案フロー・起票・承認の運用規約 |
| [feature-modification.md](.claude/rules/feature-modification.md) | 機能要求→実装→テスト→ドキュメント追随→完遂判定の一貫改修フロー運用規約 |
| [feasibility-guardrail.md](.claude/rules/feasibility-guardrail.md) | 対応可否自律判断ガードレール（曖昧要求・危険要求の不可判定規約） |
| [ci.md](.claude/rules/ci.md) | CI 実行環境規約（ホステッド既定・ai-review の review ジョブ例外と gate / preflight / post_feedback の light-public 限定許可・軽量 job の `runs-on: gha-light-public` 許可・timeout・schedule 負荷抑制・必須チェックと `ci-complete`・発火条件・ジョブ追加チェックリスト） |
| [git-hooks.md](.claude/rules/git-hooks.md) | Git hooks（lefthook）編集ルール（時間予算・CI との役割分担・例外） |
| [makefile.md](.claude/rules/makefile.md) | Makefile / scripts 編集ルール（薄い入口・ターゲット変更手順・契約・スクリプト規約） |

## Current Skills

`npx skills add` で導入済み（`skills-lock.json` 管理、`.agents/skills` → `.claude/skills` symlink）。

- **開発フロー**: `create-commit` / `create-pr` / `create-issue` / `create-issue-tree` /
  `create-plan` / `implement-issue` / `implement-issue-tree` / `implement-review` /
  `implement-review-pr` / `update-issue-tree`
- **プロジェクト管理**: `project-init` / `project-add-items` / `project-create-issues` /
  `project-update-items` / `project-view-status` / `project-sync-issues` / `project-archive-done`
- **ビルド・ツール**: `make`（Makefile / scripts 設計。`.claude/rules/makefile.md`）
- **ドキュメント・コメント**: `update-docs` / `comment-code` / `setup-github-pages`
- **.claude 体系**: `init-claude` / `update-claude`
- **スキル運用**: `contribute-skill` / `sync-skills-lock`
- **リファレンス**: `rust` / `github-docs` / `commitlint` / `lefthook` / `editorconfig`

## Conventions

- **言語**: ユーザーとのやりとり・コメント・コミット/PR/Issue 本文は日本語（[japanese-style](.claude/rules/japanese-style.md)）
- **コミット**: Conventional Commits 厳守・`--no-verify` 禁止（[conventional-commits](.claude/rules/conventional-commits.md)）。
  作成は `create-commit`、PR は `create-pr` skill
- **セキュリティ**: 変更ごとに OWASP Top 10・依存監査（[security](.claude/rules/security.md)）。
  `security-auditor` に委譲
- **設計原則**: pay-for-what-you-use を全実装で遵守（[pay-for-what-you-use](.claude/rules/pay-for-what-you-use.md)）
- **ユーザー承認フロー**: `implement-issue` 等は計画をユーザー承認後に実装。Issue 起票も承認前提
- **スコープ管理**: スコープ外課題は放置せず [out-of-scope-tracking](.claude/rules/out-of-scope-tracking.md) に従い Issue 化

## hooks（settings.json）

- **SessionStart**: 日本語 / 委譲 / pay-for-what-you-use / Conventional Commits（`--no-verify` 禁止） /
  implement-issue の計画承認フローをリマインド
- **PostToolUse**（Edit|Write）: `.rs` ファイル編集時に `rustfmt` で自動整形（rustfmt 未導入時は no-op）

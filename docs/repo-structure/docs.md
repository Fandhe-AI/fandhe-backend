# Repository Structure: docs/

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── docs/
│   ├── spec/               # 仕様書 submodule（要件・タスク・ロードマップ）
│   ├── design/             # リポジトリ側設計ドキュメント（実装フェーズの設計判断を記録）
│   │   ├── crates-io-release.md  # crates.io 公開手順（名前確保・所有権・リリース CI）
│   │   ├── interceptor-extension-point.md  # ユーザー向けインターセプト・レスポンス改変拡張点
│   │   │                            # `Interceptor` の設計判断（イシュー #420）
│   │   ├── finalize-seam-public-api.md  # `finalize_response` /
│   │   │                            # `finalize_streaming_head`（レスポンス後処理型シーム）の公開
│   │   │                            # API 化の採否検討（イシュー #462）
│   │   ├── docs-site-redesign.md  # （1〜13 節は移行前の自前生成器の設計記録。現行の
│   │   │                            # 運用手順は 14 節）GitHub Pages docs サイト刷新設計（イシュー #388、
│   │   │                            # 親 #384。3 カラムレイアウト・依存ゼロ全文検索・
│   │   │                            # 公開範囲規約（issue/TASK 番号記述の docs/design/ への
│   │   │                            # 集約）を fandhe-frontend 設計正典から翻訳、#389〜#399 の根拠）
│   │   ├── async-request-check.md  # 要求を通すかを `await` して決める検査点の設計（イシュー #1544）
│   │   ├── v1-scope-tls-multipart.md  # TLS 終端・multipart/form-data の v1
│   │   │                            # スコープ方針（フレームワーク本体では扱わず、TLS
│   │   │                            # はリバースプロキシ前提・multipart は raw body 受理のみ）
│   │   ├── bench-load-tools.md  # 開ループ（M1'）・pipelining（M2）の負荷ツール選定と A/A
│   │   │                            # の方法（イシュー #1084）
│   │   ├── bench-hosted-runner.md  # GitHub Actions
│   │   │                            # 無料枠ホステッドランナーでのベンチ運用方式（イシュー #611、
│   │   │                            # ベンチ判定安定化ツリー #607 Phase 1）
│   │   ├── ws-cancellation-propagation.md  # WS 委譲タスクへのキャンセル伝播機構の設計（イシュー
│   │                            # #490、REQ-4）
│   │   ├── accept-loop-on-worker.md  # `run` / `run_until` の accept ループを tokio
│   │   │                        # workerタスクで回す設計（イシュー #1203）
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
│   │   │                        # （`per-core-runtime-v2.md`）で上書き。ADR-3 は腕 (b) の実験実装へ進む判定」
│   │   │                        # （#1111・#1112。上書きは根拠 4 と再検討条件のみ、
│   │   │                        # 本文は旧判断の記録として残す）
│   │   ├── per-core-runtime-v2.md  # ADR-3（per-core 実行モデル v2、再判定済み・腕 (b) の実験実装へ進む。2026-12-16）。
│   │   ├── listen-backlog-default.md  # listen backlog の既定を 128 のまま据え置く判断の記録（#1277）。
│   │   ├── worker-set-coordination.md  # ワーカ集合の協調層の境界（L3 第 1 段の設計、責務・trait・順序契約・公開しない範囲。#1122）。
│   │   ├── zero-copy-request-head.md  # P1 ヘッダゼロコピー化（`RequestHead` の Range保持）
│   │   │                        # の設計検討（イシュー #588、性能改善ツリー #579 Phase 2）
│   │   ├── deterministic-microbench.md  # 決定的マイクロベンチ（per-request alloc カウンタ）
│   │   │                        # の方式選定・カデンツ確定（イシュー #615、
│   │   │                        # `docs/design/bench-hosted-runner.md` Phase 1 が「方式
│   │   │                        # 3」として導入を指定した引き渡し事項への対応）。
│   │   ├── jwt-verify-plugin.md  # 汎用 JWT 検証プラグイン（REQ-16）の設計記録（設計のみ）。
│   │   ├── bench-two-host-environment.md  # 2 台構成計測環境（クラウド metal / 自前常設）の構成案・
│   │   │                            # 費用見積もり・損益分岐・鍵の方針（イシュー #1075、設計のみ・承認待ち）
│   │   ├── world-fastest-plan.md  # 世界最速に向けた性能改善計画 v4（2026-12-12 承認、ルート#1067）
│   │   │                            # の正本。
│   │   ├── sans-io-io-uring-decision-input.md  # sans-IO 化（L4）・io_uring（L5）に進むかの判断材料。
│   │   ├── bench-regression-detection.md  # 退行検知 4 層・BLOCKED 規則・警報のチケット化・
│   │   │                            # 検知力の評価・退行予算の案。
│   │   ├── bench-changepoint-detection.md  # 層 3 の履歴からの変化点検知（#1145）。
│   │   ├── world-fastest-benchmark-definition.md  # ADR-1 草案。
│   │   ├── world-fastest-benchmark-definition-basis.md  # ADR-1 の 5〜7 章の本文（原文のまま移動）。
│   │   ├── world-fastest-benchmark-definition-q-errors.md  # ADR-1 8.5 節: 条件 4 を Q にも課すかの比較（#1262）。
│   │   ├── world-fastest-benchmark-definition-rationale.md  # ADR-1 の判断の根拠（8.1 節の補足・8.2 節・10.1 節の原因と比較）の本文（原文のまま移動）。
│   │   ├── world-fastest-benchmark-results.md  # ADR-1 の判定の回の記録（8.4・8.6〜8.8 節）の本文（原文のまま移動）。新しい回はここへ追記。
│   │   ├── diagnostics-sink.md  # ライブラリ内部の実行時診断（accept 失敗・TCP_NODELAY 設定失敗・
│   │                            # graceful shutdown / rebind のgrace 超過強制クローズの 4 箇所）を
│   │                            # `eprintln!` 直書きから利用側で差し替え可能な診断シンク
│   │                            # `Server::diagnostics` へ移行した設計（イシュー #720）
│   │   └── response-date-header.md  # 応答への `Date` ヘッダ付与（RFC 9110 6.6.1、PR #1162）
│   │   │                        # の設計判断と拡張点閉包の理由記載
│   ├── guide/              # 利用者向けガイド（Getting Started・feature 構成別サンプル・
│   │                        # チュートリアル、TASK-11.5 / #95。`per-core-capacity.md` は
│   │                        # `unstable-per-core` の容量計画と切り戻し、#1129）。
│   ├── dep-impact/         # 依存インパクト（依存数・バイナリサイズ・unsafe 件数）記録台帳（TASK-15.2）
│   ├── repo-structure/     # CLAUDE.md の Repository Structure から移したツリーの詳細（領域別）
│   ├── rules/              # .claude/rules から原文のまま移した節（背景・早見表・記録書式・チェックリスト）
│   └── acceptance/         # REQ-1 等・NFR-7 等の受け入れ検証結果レポート（TASK-1.6-2 で追加、NFR-7
│                            # 分は #263、NFR-6 分は #282 で追加）。
│                            # `per-core-l3.md`: per-core の受入基準と CI・専有機の対応表（#1128）。
│                            # `req1-core-loc-record.md`: コアの行数の推移・上限の経緯・速度のために見送った整理。
```

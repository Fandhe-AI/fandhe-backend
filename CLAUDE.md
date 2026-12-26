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
0.8.1（2026-12-22）。手順・区分は `docs/design/crates-io-release.md` 参照。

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
├── lefthook.yml           # git hooks 定義（pre-commit: staged .rs の rustfmt --check、commit-msg:
│                            # Conventional Commits 検証。`make hooks` で配線。編集方針は
├── .editorconfig          # エディタ設定統一（Rust 4 スペース・YAML/TOML 等 2 スペース）
├── .gitattributes         # `* text=auto eol=lf` でチェックアウト時の改行を LF に正規化
│                            # （`fuzz/corpus/**`・CRLF フィクスチャは `-text` で除外、
├── Dockerfile             # 開発用コンテナイメージ（rust:slim + rustfmt/clippy。本番配布用ではない）
├── compose.yaml           # 開発用 Docker Compose（`make docker-shell` / `make docker-test`。
│                            # cargo レジストリ・target をボリュームで高速化）
├── docs/                  # 仕様・設計・ガイド・受け入れ記録（詳細: docs/repo-structure/docs.md）
│   ├── spec/               # 仕様書 submodule（要件・タスク・ロードマップ）
│   ├── design/             # リポジトリ側設計ドキュメント（実装フェーズの設計判断を記録）
├── Cargo.toml             # cargo workspace ルート（TASK-1.1 で構築、resolver = "3"）。
│                            # `[workspace.package] version` + `[workspace.dependencies]`
├── rust-toolchain.toml    # stable + rustfmt/clippy
├── crates/                # cargo workspace（詳細: docs/repo-structure/crates-*.md）
│   ├── core                           # 最小コア。`webrtc-proxy`（TASK-2.1、#18）・`webrtc`
│   ├── http / routes                  # HTTP プリミティブ・ルーティング（`Router::route_param` で
│   ├── plugin-*               # feature で着脱するプラグイン群（webrtc-proxy・webrtc・graphql・openapi・websocket・tracing・cors・compression・static・jwt・hub-wiring・csrf）。axum-ref は性能比較用参照実装
├── templates/              # 利用者向け配布テンプレート（イシュー #364）
├── examples/               # Next.js 流 `with-<feature>` 独立サンプル群（イシュー #365）。
│                            # 1 サンプル = 1 機能で、各サンプルは templates/app と同じ
├── site/                   # GitHub Pages ドキュメントサイトコンテンツ（index.md・nav.toml。
│                            # `tools/docs-site-gen` の生成対象。base_path=/fandhe-backend。
├── tools/                 # docs-site-gen・doc-examples（公開 docs サイトの生成器・文書の Rust 例の検査。詳細: docs/repo-structure/misc-dirs.md）
├── THIRD-PARTY-LICENSES    # 生成サイトに含まれる fandhe-frontend docs-site 出力（MIT）の帰属表記。
│                            # `build-local.sh --write-third-party` が生成する
├── ts/                     # openapi-typescript 連携パイプライン（TASK-6.1、#54、REQ-6）。
│                            # crates/plugin-openapi/openapi.json → openapi-typescript →
├── benches/               # 負荷生成・計測ハーネス（TASK-1.2 で追加、bench-builder 管轄）
├── scripts/               # CI・運用スクリプト（TASK-15.2 で追加）
├── .github/               # workflows・actions・ai-review・ISSUE_TEMPLATE・actionlint（詳細: docs/repo-structure/github.md）
└── .claude/
    ├── agents/            # 目的別 sub-agent（research/implement/testing/quality/docs）
    ├── rules/             # 運用ルール（委譲・Rust 規約・セキュリティ 等）
    ├── skills/            # 導入スキル（.agents/skills への symlink）
    ├── workflows/         # implement-issue-tree.js（symlink）
    └── settings.json      # SessionStart / PostToolUse hooks
```

<!-- update-docs:tree-details docs/repo-structure/docs.md docs -->
<!-- update-docs:tree-details docs/repo-structure/crates-core.md crates -->
<!-- update-docs:tree-details docs/repo-structure/crates-http.md crates -->
<!-- update-docs:tree-details docs/repo-structure/crates-websocket.md crates -->
<!-- update-docs:tree-details docs/repo-structure/crates-plugins.md crates -->
<!-- update-docs:tree-details docs/repo-structure/misc-dirs.md templates examples site tools ts -->
<!-- update-docs:tree-details docs/repo-structure/benches.md benches -->
<!-- update-docs:tree-details docs/repo-structure/scripts.md scripts -->
<!-- update-docs:tree-details docs/repo-structure/github.md .github -->
ツリーの詳細（各エントリの全文）は次のファイルへ原文のまま移した。ツリーを更新するときは、該当するファイルを編集し、CLAUDE.md には各エントリの冒頭だけを残す（`.claude/` の部分は CLAUDE.md に置く）。

| 触る場面 | 読むファイル |
|---------|------------|
| ルート直下のファイル（Makefile・lefthook・設定・ライセンス・Cargo.toml） | `docs/repo-structure/root-files.md` |
| `docs/`（design の一覧など） | `docs/repo-structure/docs.md` |
| `crates/core` | `docs/repo-structure/crates-core.md` |
| `crates/http`・`routes`・`plugin-webrtc-proxy`・`plugin-webrtc`・`plugin-graphql`・`plugin-openapi` | `docs/repo-structure/crates-http.md` |
| `crates/plugin-websocket` | `docs/repo-structure/crates-websocket.md` |
| 他のプラグイン（tracing・cors・compression・static・jwt・hub-wiring・csrf）・`axum-ref` | `docs/repo-structure/crates-plugins.md` |
| `templates/`・`examples/`・`site/`・`tools/`・`ts/` | `docs/repo-structure/misc-dirs.md` |
| `benches/` | `docs/repo-structure/benches.md` |
| `scripts/` | `docs/repo-structure/scripts.md` |
| `.github/` | `docs/repo-structure/github.md` |


## 委譲方針（必読）

main（あなた）のコンテキストは有限。**調査・読解・実装・レビューは subagent へ委譲し、
main は判断・統合・ユーザー対話に集中する**。詳細は [rules/delegation.md](.claude/rules/delegation.md)
（調査・設計）と [rules/delegation-impl.md](.claude/rules/delegation-impl.md)（作成・編集）を参照。

パスベースの委譲先の要約は `docs/claude-md-details.md`。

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
| [ci.md](.claude/rules/ci.md) | CI 実行環境規約（ホステッド既定・ai-review の review ジョブ例外と gate / preflight / post_feedback の light-public 限定許可・軽量 job の `runs-on: gha-light-public` 許可・timeout・schedule 負荷抑制・必須チェックと `ci-complete`・変更検知・PR の OS。発火条件・ジョブ追加チェックリスト・計測は ci-jobs.md、キャッシュ方針は ci-cache.md） |
| [ci-jobs.md](.claude/rules/ci-jobs.md) | CI 発火条件の方針・ジョブ・ワークフロー追加チェックリスト・計測方法・棚卸し結果（ci.md の続き） |
| [ci-cache.md](.claude/rules/ci-cache.md) | CI キャッシュ方針（容量と課金・効果測定・保存は main だけ・キー設計・サイズ・計測・チェックリスト。ci.md の続き） |
| [context-budget.md](.claude/rules/context-budget.md) | context 予算規約（常時ロードの上限・書き足す前の原則・大きいファイルの読み方） |
| [git-hooks.md](.claude/rules/git-hooks.md) | Git hooks（lefthook）編集ルール（時間予算・CI との役割分担・例外） |
| [makefile.md](.claude/rules/makefile.md) | Makefile / scripts 編集ルール（薄い入口・ターゲット変更手順・契約・スクリプト規約） |
| [worktree.md](.claude/rules/worktree.md) | worktree を作成・削除・棚卸しする前に必ず読む（`paths:` 付き。置き場は `_/worktrees/`、操作は `manage-worktrees`） |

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
- **運用・原則**: `manage-worktrees` / `dev-principles` / `decide-before-ask`

## Conventions

- **言語**: ユーザーとのやりとり・コメント・コミット/PR/Issue 本文は日本語（[japanese-style](.claude/rules/japanese-style.md)）
- **コミット**: Conventional Commits 厳守・`--no-verify` 禁止（[conventional-commits](.claude/rules/conventional-commits.md)）。
  作成は `create-commit`、PR は `create-pr` skill
- **セキュリティ**: 変更ごとに OWASP Top 10・依存監査（[security](.claude/rules/security.md)）。
  `security-auditor` に委譲
- **設計原則**: pay-for-what-you-use を全実装で遵守（[pay-for-what-you-use](.claude/rules/pay-for-what-you-use.md)）
- **ユーザー承認フロー**: `implement-issue` 等は計画をユーザー承認後に実装。Issue 起票も承認前提
- **スコープ管理**: スコープ外課題は放置せず [out-of-scope-tracking](.claude/rules/out-of-scope-tracking.md) に従い Issue 化
- 開発原則: 設計・実装・レビュー・デバッグで判断に迷ったら、`dev-principles` の索引から場面に合う原則を選び、`references/<群>.md` の該当節だけを読む（本書と rules の規約が優先）
- 確認の前: ユーザーに質問・確認する前に `decide-before-ask` の手順で判定し、判断記録と判断軸で決まるものは決めて報告する（計画承認・安全上の確認・手順や規約が定める確認は省かない）

## hooks（settings.json）

- **SessionStart**: 日本語 / 委譲 / pay-for-what-you-use / Conventional Commits（`--no-verify` 禁止） /
  implement-issue の計画承認フローをリマインド
- **PostToolUse**（Edit|Write）: `.rs` ファイル編集時に `rustfmt` で自動整形（rustfmt 未導入時は no-op）

# CI 完遂判定基準（TASK-14.1、#39、REQ-14）

## 対応する仕様

- `docs/spec/archive/04-requirements.pre-behavior.md` REQ-14「AI 改修の検証ゲート」
- `docs/spec/05-tasks.md` TASK-14.1「CI 完遂判定基準実装」

REQ-14 は AI による改修の完遂判定基準を次のように定義する（PoC-9 由来）。

> 完遂の判定基準を「CI（`cargo test` / `clippy -- -D warnings` / `fmt --check`）が全て
> 通過し、追加機能が受け入れ基準を満たすこと」と定義する。

この基準は 2 つの要素からなり、機械判定できるかどうかが異なる。

| 要素 | 機械判定 | 本タスクでの担保方法 |
|------|---------|----------------------|
| CI（`cargo test` / `clippy -D warnings` / `fmt --check`）の全通過 | 可能 | `.github/workflows/ci.yml` の集約ゲートジョブ `ci-complete` + `scripts/setup-required-checks.sh` による required status check |
| 追加機能が受け入れ基準を満たすこと | 不可能（人間の判断を要する） | レビューゲート（TASK-14.3、#41）。運用定義は `docs/design/review-gate.md` を参照。本タスクのスコープ外 |

## 実装: 集約ゲートジョブ `ci-complete`

### 課題

`.github/workflows/ci.yml` には `fmt` / `clippy` / `test` / `doc` / `dep-audit` の各ジョブが
個別に存在するが、「全て通過」を単一の成否として判定する仕組みがなかった。
individual ジョブ名を required status check として個別に登録する運用は、ジョブの追加・改名の
たびに required check 設定を同期させる必要があり、同期漏れで CI 赤のままマージできる状態が
発生しうる（設定腐敗）。

### 設計

`.github/workflows/ci.yml` に `ci-complete` ジョブを追加し、判定対象ジョブ全てを `needs` に
列挙して結果を集約する。

- **fail-closed**: `if: always()` で `needs` のジョブが失敗してもゲート自体は実行し、
  `success` 以外（`failure` / `cancelled` / `skipped`）を一律「未完遂」として扱う。
  GitHub の required status check は「skipped は pass 扱いになりうる」という既知の落とし穴が
  あるため、ゲート側で明示的に弾く。
- **判定対象**: REQ-14 が明記する 3 条件（`fmt` / `clippy` / `test`）に加え、
  - `doc`（TASK-11.2-2、#76: `missing_docs` + rustdoc lint の機械強制。全 feature と feature なしの両構成。イシュー #1444: `docs/guide`・`docs/api` の Rust のコード例のコンパイル検査も含む）
  - `dep-audit`（TASK-15.2、#17: 依存監査、REQ-15）
  - `limits-package-check`（イシュー #1087: 既定の DoS 上限の golden 固定・無制限値の検出・公開物への
    benches 等の混入検査。`ci-complete` の `needs` と判定に組み込み、ruleset にも個別に登録済み）
  - `standalone-path-deps`（イシュー #1438: `templates/app`・`examples/with-*` を path 依存のまま
    `cargo test`。ruleset への登録は管理者が
    マージ直前に `scripts/setup-required-checks.sh` で apply する）

  も CI 上の既存の品質ゲートであるため判定に含める。「CI が全て通過」を実質的な意味で
  満たすには、spec が明記した 3 条件だけでなくリポジトリが実際に運用している全ゲートを
  対象にする必要があると判断した。
- **依存ゼロ**: `ci-complete` ジョブ自体は checkout も外部 action も使わず、シェル組み込みの
  みで判定する（サプライチェーン表面ゼロ、pay-for-what-you-use と整合）。
- **schedule 除外**: `schedule` イベント（日次 dep-audit のみ実行）では `fmt`/`clippy`/`test`
  が意図的に `skipped` になる（`doc` ジョブには schedule 除外の `if` がなく実際には実行される
  既存挙動だが、`ci-complete` 自体が schedule 時は丸ごとスキップされるため fail-closed 判定の
  ロジックには影響しない）ため、`ci-complete` 自体も schedule 時は実行しない
  （`if: github.event_name != 'schedule'`）。required status check は `pull_request`/`push`
  イベントのみを対象にすればよい。
- **PR での step の省略**: PR の変更がすべて検査の読まないパス（`.agents/**`・`.claude/**`・
  `skills-lock.json`・`CLAUDE.md`・`AGENTS.md`）のとき、`clippy`・`test`・`pay-for-what-you-use`・
  `fuzz-smoke`・`coverage` はジョブとしては実行して success を返すが、`cargo clippy` / `cargo test`
  などの重い step を changed-paths の判定で省く（step レベルの `if`）。省くのは検査の入力が変わらない
  PR だけなので、その PR の時点の main に対する検査結果は変わらない。ジョブの結果は success のまま
  なので、`ci-complete` の判定（success 以外は未完遂）と required check は変わらない。main への push は
  常に全体を検査する。ruleset は最新の main への追従（strict）を必須にしていないため、PR の後に main が
  進んだ分の検証は main の全体実行が担う。対象・一覧・制約は `.claude/rules/ci.md`
  「変更検知による step の省略」を正とする。
- **PR の OS は ubuntu だけ**: `fmt`・`clippy`・`test` の matrix は、PR では `ubuntu-latest` だけ、
  main への push と `workflow_dispatch` では macOS・Windows を加えた 3 OS になる（2026-12-08 の組織の
  決定）。PR には macOS・Windows の leg がそもそも作られないので、`ci-complete` の判定（success 以外は
  未完遂）は変えない。main への push では 1 OS の失敗で `ci-complete` が落ち、`main-red-notify.yml` が
  Issue にする。以前の「PR の macOS は判定ジョブ `macos-changes` で該当する変更のときだけ起動する」形は
  廃止した。対象・制約は `.claude/rules/ci.md`「PR の OS（ubuntu だけ）」を正とする。

### ジョブ追加・改名時の運用

新しい品質ゲートジョブを追加する場合、`ci-complete` の `needs` と判定ステップの `env` /
ループ対象に 1 行追加するだけで判定対象を拡張できる。**個別ジョブ名も required status
check として ruleset に個別登録されている**（`ci-complete` のみを required にする運用では
ない。#693 で main の実際の保護 ruleset `main-protection` と一致するよう改めた。matrix 化
した fmt/clippy/test の ubuntu の 3 件・`ai-review / ai-review-gate` 1 件等、required contexts の全量は
`scripts/setup-required-checks.sh --print-desired` を正とする）。ジョブ名を改名する場合は
`ci-complete` の `needs` に加えて `scripts/setup-required-checks.sh` の required contexts
定義も同じ PR で更新し、マージ前に管理者が `--check` → apply（`scripts/setup-required-
checks.sh`、差分がある場合のみ書き込み）を実行する必要がある（旧名が required のままだと
当該 PR 自身がマージできなくなる。#679/PR #685 で実際に発生した事例、手順の詳細は
`docs/design/review-gate.md` §2.1）。`ci-complete` というジョブ名自体を改名する場合も
同様に required contexts 定義の該当エントリを更新すること。

## 実装: required status check の設定

`scripts/setup-required-checks.sh` が default branch の repository ruleset
`main-protection` に required status check を設定する。詳細は `scripts/README.md` を参照。

- 本タスク（TASK-14.1）時点では required_status_checks（`ci-complete` のみ）を設定した。
- PR 必須化・force push 禁止・ブランチ削除禁止の追加ルールは TASK-14.3（#41）で
  `scripts/setup-required-checks.sh` に追加済み。詳細・人間判断ダイヤル（承認数・
  strict policy）は `docs/design/review-gate.md` を参照。
- #693 で、スクリプトの宛先を実際の運用 ruleset `main-protection` に一致させ、
  required status check を `ci-complete` を含む 25 件（#693 時点。現行は 19 件。matrix 化した fmt/clippy/test〔ubuntu のみ〕・
  codex 系等）へ拡張した。実際の保護はこの時点までリポジトリの外
  （GitHub UI）で手作業運用されており、スクリプトの定義とは乖離していた
  （`docs/design/review-gate.md` §2・4.3 参照）。live との差分は
  `scripts/setup-required-checks.sh --check`（読み取り専用）で検出できる。
- 実装時点（2026-07-16）で main ブランチは無保護（branch protection 404 / ruleset 0 件）
  だったため、本スクリプトの実行により初めて `ci-complete` が必須化される。
  管理者権限を持つトークンで `gh` にログインした状態でのみ成功する。403 になる場合は
  リポジトリ管理者が手動で実行する必要がある。

## 危険な `unsafe` パターンの機械的ブロックについて

REQ-14 の「危険な `unsafe` パターンをビルド段階で機械的にブロックする多層防御」は
TASK-14.2（#40）で実施済み。ルート `Cargo.toml` の `[workspace.lints.clippy]` に
forbid（`#[allow]` による抑制も不可）/ deny（局所例外可）の 2 層で lint を設定した。
選定根拠・ネガティブ検証の記録は `docs/design/unsafe-deny-lints.md` を参照。
`clippy -- -D warnings` が `ci-complete` の判定対象に含まれるため、当該 lint の違反は
`clippy` ジョブの失敗として自動的に本ゲートに反映される（CI ワークフロー自体の変更は不要）。

## 実行時間アサートを持つテストとカバレッジ計装

アルゴリズム的計算量 DoS の退行検知として実行時間上限をアサートするテストは、
cargo-llvm-cov のカバレッジ計装下で実行時間が約 11 倍に膨らみ、共有 self-hosted
runner の並行負荷と重なると上限を限界的に超過する flaky を起こす（`crates/docs-site/tests/markdown_render.rs` の走査幅上限テスト群で、
PR #350 の `llvm-cov` ジョブが実測 21.4〜22.7 秒 vs 上限 20 秒。同クレートは削除済みで
当該テストは現存しない）。
cargo-llvm-cov が設定する `CARGO_LLVM_COV` 環境変数で計装実行を判別し、その場合のみ上限を緩める
（20 秒 → 60 秒。O(n^2) 退行時は計装下で 770 秒超になるため退行検知力は維持
される）。今後、時間上限アサートを持つテストを追加する場合も同じパターンに従う。

## 受け入れ基準との対応

`docs/spec/archive/04-requirements.pre-behavior.md` REQ-14 の受け入れ基準（抜粋）:

- [x] AI が生成した変更は、`cargo test` / `clippy -- -D warnings` / `fmt --check` の全通過を
      必須条件としてマージされる → `ci-complete` + `scripts/setup-required-checks.sh`
- [x] 危険な `unsafe` パターンが `cargo clippy` の deny lint で機械的に検出される
      → TASK-14.2（#40）、ルート `Cargo.toml` の `[workspace.lints.clippy]` +
      `docs/design/unsafe-deny-lints.md`
- [x] 自律実装のマージには、CI 通過に加えてレビューゲート（人間承認または追加レビュー）を
      経る運用が定義されている → TASK-14.3（#41）、`docs/design/review-gate.md`

CI が実際に赤くなるケースでゲートが機能することを確認する受け入れテストは、
TASK-14.3（#41）で `scripts/tests/run-review-gate-tests.sh` としてスクリプト化し、
`docs/design/review-gate.md` の実施記録に結果を残した。

受け入れ検証レポート: `docs/acceptance/req14-verification-gate.md`（#264）。
REQ-14 受け入れ基準 3 項目のうち基準 1 の証跡として本文書を集約転記している。

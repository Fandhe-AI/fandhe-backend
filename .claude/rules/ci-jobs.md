---
paths:
  - ".github/workflows/**"
  - ".github/actions/**"
  - ".github/actionlint.yaml"
description: >
  GitHub Actions のジョブ・ワークフローを編集する際の規約（ci.md の続き）。発火条件の方針・ジョブ追加チェックリスト・計測方法・棚卸し結果。
---


# CI 発火条件・ジョブ追加チェックリスト・計測

`ci.md` から分けた節（原文のまま）。ci.md の索引から辿る。

## 発火条件の方針

- `pull_request`（`branches: [main]`）と `push`（`branches: [main]`）のみ。feature ブランチへの
  `push` トリガーは付けない（PR と二重実行になる）。`pull_request` の `branches: [main]` は外さない
  （changed-paths の skip の check-run は head の commit に付くため、他のブランチへ向けた PR の skip の
  結果が main 向けの必須チェックを満たしてしまう）。向き先を main へ付け替えた PR は `edited` のため
  CI が起動しない（`edited` は `types` に足さない）。付け替えた後は push するか、close/reopen して起動する。
  例外: main 専用の保守・通知の workflow
  （`cache-prune.yml`・`main-red-notify.yml`）は `workflow_run`（CI の `completed`、`branches: [main]`）で起動する
- `concurrency` は `group: <workflow>-${{ github.ref }}` +
  `cancel-in-progress: ${{ github.event_name == 'pull_request' }}`（PR のみ打ち切り。
  schedule・tag・release 系は打ち切らない）。リリース・pages・bench 系は `cancel-in-progress: false`。
  `ci.yml` の group は `ci-${{ github.workflow }}-` に、PR は `pr-<番号>`・push は ref・schedule と
  `workflow_dispatch` は `run-<run_id>`（run ごとに別 group で、push とも互いにも打ち切らない。
  dep-audit の Issue 起票を止めない）を続け、`cancel-in-progress` は PR のときだけ true。main への push は
  打ち切らない（実行中の 1 本 + 最新の 1 本の待ち。macOS・Windows は main への push でだけ走るため、
  実行中の run を取り消さずに結果を `main-red-notify.yml` へ届ける）。待っている run は、さらに新しい
  push が来ると GitHub が取り消して最新の 1 本に置き換える。`main-red-notify.yml` は置き換えられた run を
  通知しない。PR は最新の main への追従を必須にしていない（ruleset の
  `strict_required_status_checks_policy` が false）ため、続けてマージしたときに置き換えられた途中の
  コミットの組み合わせは検証されない。先端の run が赤なら、原因のマージは先端までの差分から切り分ける。`ci-complete` の fail-closed の
  判定（`always()` で動き、success 以外は未完遂）と PR の required check は変えていない。
  例外: `main-red-notify.yml` は concurrency を付けない（待機枠の置き換えで新しい run の完了通知が
  取り消され、取りこぼすため。`cancel-in-progress: false` でも付けない）
- draft PR の扱い: 現状は draft でも実行する（required check の skipped 化は `ci.md` 「必須チェックと集約ジョブ」の通り
  マージ不能リスクがあるため、導入する場合はユーザー判断）
- schedule は軽量に保つ（`ci.md` 「運用ルール」）。頻度: ci.yml 日次 / update-external.yml 日次 /
  bench-schedule.yml 週次 + 月次 / standalone-crates-io.yml 週次。増やさない
- `merge_group` は未使用（merge queue 未導入）

## ジョブ・ワークフロー追加チェックリスト

1. 新しいワークフローを増やさず、既存 `ci.yml` へジョブを追加する（トリガーが同じなら統合）
    （例外: PR で常に skipped になる main 専用の保守ジョブは、PR の HEAD に required 外の check-run を
    残さないよう `workflow_run` 等の別ワークフローへ置く。先行事例は `cache-prune.yml` と
    `main-red-notify.yml`（main の CI が success 以外で終わったら `Fandhe-AI/actions/main-red-issue` で
    Issue を起票し、緑に戻ったら close する。job の権限は、Issue の操作に `issues: write`・run の一覧に
    `actions: read`・ブランチの ref の読み取りに `contents: read`）。両ファイルは `ci.yml` の
    `name: CI` に名前で結合しているため、`ci.yml` の `name:` を変えるときは同時に直す。`main-red-notify.yml` は `ci.yml` の workflow ID も固定値で持つため、
    `ci.yml` を作り直して ID が変わったときも書き換える）
2. `ci-complete` の `needs` と判定へ追加し、ruleset の required check へ追加する（ユーザー判断事項）
3. `runs-on` は `ubuntu-latest`（`ci.md` の runner 方針。OS の matrix は `ci.md` 「PR の OS（ubuntu だけ）」）、`timeout-minutes` を設定、`permissions` は最小
4. 不要な `needs` を作らない（直列化すると wall-clock が伸びる。集約は `ci-complete` のみ）
5. checkout は既定の `fetch-depth: 1`、submodule は必要なジョブだけ取得する（例外: changed-paths で
    step を省くジョブは `fetch-depth: 2`、履歴を要する `unsafe-triage` は `fetch-depth: 0`。
    `ci.md`「変更検知による step の省略」）
6. ビルドを伴うなら `ci-cache.md`「キャッシュ方針」の 3 ステップ（`Cache cargo registry and target`
    = `actions/cache/restore`、`Slim cargo target for cache`、`Save ... (main only)` =
    `actions/cache/save`）を既存ジョブからコピーして付ける。
    `cargo install` で導入するツールは `./.github/actions/cargo-tool-install-cached` を使う
    （`~/.cargo/bin/<tool>*` をバージョン込みキーでキャッシュし、導入検証は
    `Fandhe-AI/actions/cargo-tool-install` に委ねる）。素の `cargo install` をステップに書かない
7. action のピン止めは既存と同じ（サードパーティはコミット SHA。`Fandhe-AI/actions` は例外なく `@latest`。
    `release.yml` の `crates-release.yml` も同じで、2026-12-11 に SHA 固定の例外を撤回した。
    権限・`timeout-minutes` の扱いは `AGENTS.md`「Fandhe-AI/actions の参照方式（@latest）」）
8. 処理の定義は `scripts/*.sh` に置き、ワークフローは呼ぶだけにする（ローカルで再現できること。
    [[makefile]] 参照）。lefthook と重複する検査は CI 側を正とする（[[git-hooks]]）
9. 変更後は `actionlint`（`bash scripts/actionlint.sh`）を通し、PR の CI で前後の所要時間を比較する

## 計測方法

```bash
gh run list --workflow ci.yml --limit 30 --json databaseId,conclusion,createdAt,updatedAt,event
gh run view <run-id> --json jobs   # ジョブ・ステップ別の startedAt / completedAt
```

## 棚卸し結果（2026-10-11、直近 30 run 実測）

| workflow | 中央値 | 最大 | 備考 |
| --- | --- | --- | --- |
| ci.yml | 15.3 分 | 20.6 分 | クリティカルパスは `cargo test (windows-latest)` 16 分（cargo-nextest のソースビルド 7.4 分） |
| ai-review.yml | 1.6 分 | 32.9 分 | review ジョブは self-hosted の専用 runner（review ジョブの例外。計測時は codex のみ。計測後に gate / preflight / post_feedback の light-public 限定許可が加わった） |
| pages.yml / standalone-crates-io.yml / update-external.yml | 1.3〜1.8 分 | 3.5 分 | 軽量 |
| bench-schedule.yml | 20.2 分 | 89.2 分 | 週次・月次のみ |
| release.yml | 16.9 分 | 62.5 分 | 旧構成（タグ push 起動）の実測。現在は手動起動のみ |

`cargo install` 由来のソースビルドが最長ジョブの大半を占めていたため、ツールバイナリを
キャッシュする方針を採った（`cargo-nextest` / `cargo-geiger` / `cargo-llvm-cov` / `cargo-fuzz` /
`cargo-audit` / `cargo-deny` / `oha`）。release.yml は検証経路の保守性を優先し対象外。


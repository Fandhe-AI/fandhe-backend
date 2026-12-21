---
paths:
  - ".github/workflows/**"
  - ".github/actions/**"
  - ".github/actionlint.yaml"
description: >
  GitHub Actions を編集する際の規約。runner 方針（public は GitHub ホステッド。軽量の job は light-public 可）・必須チェック名と
  集約ジョブ ci-complete・変更検知による step の省略（changed-paths）・PR の OS（ubuntu だけ）を規定する。
  発火条件・ジョブ追加チェックリスト・計測方法は ci-jobs.md、キャッシュ方針は ci-cache.md へ分けた。
---

# CI 実行環境規約

## Runner 方針（GitHub ホステッド既定）

GitHub Actions のジョブは **GitHub ホステッドランナー（`runs-on: ubuntu-latest` 等の
標準スペック）を既定とする**（ユーザー指示 2026-08-08。本リポジトリは 2026-08-08 に
public 化されており、public リポジトリでは標準ホステッドランナーが無料・分数消費なし）。

本規約は組織 runner 方針（ユーザー決定 2026-08-07）「リポジトリの**可視性**で runner を
決める: public は GitHub ホステッド（`ubuntu-latest` 等）、private は self-hosted」の
**public 側**の適用である。方針の正は Fandhe-AI/actions の
[`docs/runner-policy.md`](https://github.com/Fandhe-AI/actions/blob/main/docs/runner-policy.md)
（Fandhe-AI/actions#33 の成果物。対象リポジトリ一覧・ai-review（旧 codex-review）の
self-hosted 専用 runner 例外を含む）を参照し、本節では書き写さない（ドリフト防止）。

- 新規ジョブ追加時もホステッドランナーを使用し、`runs-on: self-hosted` を使わない。
  larger runner（有料の大型ホステッドランナー）も使わない。この repo の workflow 自身の
  `runs-on` は `ubuntu-latest` 等のホステッドを既定とし、例外は軽量の job の単独の
  `runs-on: gha-light-public` だけ（下の「light-public の軽量 job への許可」。承認済み 2026-12-10）。
  次の 2 項（review ジョブの provider 専用 runner・gate / preflight / post_feedback の wrapper 入力）は
  Fandhe-AI/actions の reusable workflow 側のジョブに対する別々の扱いで、この repo の `runs-on` の例外ではない
- **self-hosted の例外その 1（ai-review の review ジョブ）**: `ai-review.yml`（旧 codex-review.yml。
  Fandhe-AI/actions の `ai-review-multi.yml` を 1 つ呼ぶ）が呼び出す reusable workflow の
  `review` ジョブ（provider: codex・antigravity・local LLM）のみ、
  認証情報を runner 上の決まったパスに置く構成のため self-hosted な sudo なし専用 runner
  （ラベルは provider 名。local LLM は `llm`）の使用を認める（`docs/runner-policy.md` §3 の
  明文例外。適用条件は Fandhe-AI/actions の `ai-review/docs/runner-exception.md`）。この例外
  （provider 専用 runner）は `review` ジョブに閉じ、他のジョブを self-hosted 化する根拠にしない
- **light-public の限定許可（ai-review の gate / preflight / post_feedback。ユーザー承認済み
  2026-12-09）**: 上の review ジョブの例外とは**別枠**。資格情報に触れず PR のコードを checkout・
  実行しない `preflight` / `post_feedback` と集約の判定 `ai-review-gate` に限り、org の軽量
  ランナーの public 用（ラベル `gha-light-public`。`light-public` グループ）の使用を認める。
  `.github/workflows/ai-review.yml`（wrapper）に書く値は
  `post-feedback-runner: gha-light-public`（preflight と post_feedback）と
  `gate-runner: gha-light-public`（gate）の 2 つだけで、未指定の既定は従来どおり
  `ubuntu-latest`（ホステッド）。`runs-on`・`runner`・`runner-label` など他の runner 宣言は
  従来どおりホステッドで、wrapper の入力として `gha-light-public` を渡してよいのはこの 2 つだけ。
  この repo の job の `runs-on` への指定は、次項の軽量 job の許可に従う。
  載せられるジョブの条件（public repo だけを許可・呼び出せる reusable workflow の制限など）は
  Fandhe-AI/actions の `docs/runner-policy.md` §3（「本 org の public リポジトリの `gha-light-public`」）
  を正とし、本節では書き写さない
- **light-public の軽量 job への許可（ユーザー承認済み 2026-12-10）**: 上の 2 項とは**別枠**。
  軽量の job（条件は Fandhe-AI/actions の `docs/runner-policy.md` §3。ビルド・テスト・Docker・sudo・
  apt・`GITHUB_TOKEN` 以外の secrets・公開などの影響の大きい書き込み・PR のコードを扱う
  `pull_request_target` / `issue_comment` を使わない job）は、`runs-on: gha-light-public`
  （単独のラベル。`[self-hosted, gha-light-public]` は割り当たらない）と書いてよい。
  `self-hosted` など他のセルフホストのラベルは従来どおり使わない。メモリ・ツールの不足などで
  落ちる job は `ubuntu-latest` に戻す。条件は本節では書き写さない。前提は repo の PR の作成が `collaborators_only`（fork PR が来ない。§3 の前提）で、この設定を外さない
- 旧方針（private 前提の self-hosted 既定、PR #549）は public 化に伴い廃止。既存
  ワークフローの移行はトラッキングイシュー #550（子 #551〜#556）で実施した
- この repo の workflow は `runs-on` に self-hosted のカスタムラベルを使わない。例外は軽量の job の
  単独の `gha-light-public` だけで、`.github/actionlint.yaml`（`self-hosted-runner.labels`）にはこの
  ラベルだけを許可する（ai-review の `review` ジョブの `runs-on` は Fandhe-AI/actions の reusable
  workflow 側にあり、actionlint の対象外。wrapper の `post-feedback-runner` / `gate-runner` は
  `runs-on` ではなく reusable workflow への `with:` 入力で、同じく actionlint のラベル検査には現れない）。
  それ以外の未知のラベルは `scripts/actionlint.sh` が runner-label エラーで検知する（fail-closed。
  `scripts/tests/run-actionlint-tests.sh` が許可と拒否の両方を確かめる）。`self-hosted` は actionlint の
  組み込みラベルで、actionlint では検知できず、下の検証の `grep` が拾う
- ai-review の専用 runner は org（Fandhe-AI）レベルで登録されている。リポジトリの runner
  一覧（`gh api repos/{owner}/{repo}/actions/runners`）が 0 件でも正常

## ホステッド前提への読み替え（旧 self-hosted 前提だった箇所）

- ホステッドランナーはジョブごとにクリーンな使い捨て VM のため、ツールの
  「導入済みならスキップ」冪等判定（`Fandhe-AI/actions/cargo-tool-install` 等）は
  常に新規インストール側へ倒れる。バージョン固定・検証付きの毎ジョブ導入が主経路に
  なるため、既存の導入ステップは削除・弱体化しない
- Rust toolchain の導入は `dtolnay/rust-toolchain`（コミット SHA 固定）を正とする
  （self-hosted の永続環境前提だった `Fandhe-AI/actions/rust-toolchain-setup` の代替。
  イシュー #551 で確立。旧 `docs-site.yml` build ジョブが先行事例で、同 workflow は
  `pages.yml` へ移行済み）
- ビルドを伴うジョブは cargo registry / `target` をキャッシュしてよい。キー設計・保存条件・
  容量の扱いは「キャッシュ方針」（`ci-cache.md`）に従う。キャッシュは最適化であり正当性の前提にしない
  （miss はフルビルドへフォールバック、fail-open）

## 運用ルール（runner 種別に依らず維持）

- **全ジョブに `timeout-minutes` を設定する**。ハングしたジョブが runner を無期限に
  占有するのを防ぐ（TASK-11.4 / NFR-10 の多層防御。テスト実行は cargo-nextest の
  テスト単位タイムアウトと併用する）
- **schedule 実行は軽量に保つ**。日次 schedule では dep-audit のみを走らせ、
  ビルドを伴うジョブ（fmt/clippy/test/openapi 系）は `if: github.event_name != 'schedule'`
  で除外する（旧 self-hosted 時代は runner 負荷抑制が動機。ホステッドでも無駄な
  ジョブ実行・Actions キュー消費を避ける原則として維持する）
- schedule 系ワークフロー同士は cron をずらして負荷を分散する
  （例: ci.yml 00:30 UTC / update-external.yml 00:27 UTC / bench-schedule.yml
  週次一次判定 02:00 UTC 日曜・月次二次判定 04:00 UTC 毎月 1 日、イシュー #614。
  日曜と重なる月初でも `concurrency` の直列化により同時実行しない）
- **週次ベンチ workflow（`bench-schedule.yml`、イシュー #285）は「日次 schedule は
  dep-audit のみ」方針の例外ではない**。REQ-1/NFR-1 性能ベンチ（`benches/
  bench-accept-exclusive.sh`）はビルド + 専有計測を伴い重いため、ci.yml の日次
  schedule には相乗りさせず、別 workflow・週次実行に切り出すことで両立させる
  （設計比較は `docs/design/bench-scheduled-run.md` 参照）
  同じ週次 cron（`0 2 * * 0`）で `fuzz-long`（接続差分 fuzz の長時間版、イシュー #1124）も回す
  （新しい workflow・cron を増やさない。required にしない）
- **セキュリティ**: ワークフローの `permissions` は最小権限（原則 `contents: read`）とし、
  fork からの PR に対してシークレットを露出するトリガー（`pull_request_target` 等）を
  追加しない（[[security]]。public 化により fork PR の可能性が現実化したため、旧
  self-hosted 時代より重要度が上がっている。ai-review の provider ごとの専用 runner
  （review ジョブの self-hosted 例外）と light-public のランナー（gate / preflight /
  post_feedback の限定許可と軽量 job の許可）は永続環境のため、fork PR での実行拒否等の多層防御を弱体化しない）

## 検証

| 検証 | コマンド |
|------|---------|
| runs-on の確認 | `grep -rhE "^[[:space:]]*runs-on:" .github/workflows/ \| sed -E 's/^[[:space:]]*runs-on:[[:space:]]*//' \| sort -u \| grep -vxE 'ubuntu-latest' \| grep -vxE 'gha-light-public' \| grep -vxE '\$\{\{[[:space:]]*matrix\.os[[:space:]]*\}\}'`（移行完了後は出力が空であること。値全体（`runs-on:` 接頭辞のみ `sed` で除去した行全体。旧 `awk '{print $2}'` の先頭トークン切り出しでは matrix 式の `${{` のみが残り self-hosted ラベルと機械的に区別できなかったため、値全体比較へ変更した）を `ubuntu-latest` と軽量 job の `gha-light-public`（承認済み 2026-12-10。単独のラベルのリテラル）のリテラルと `${{ matrix.os }}`（イシュー #679 で `ci.yml` の `fmt`/`clippy`/`test` ジョブに導入、matrix 値は `ubuntu-latest`/`macos-latest`/`windows-latest` の GitHub ホステッドのみ。PR では `ubuntu-latest` だけ。下記「PR の OS（ubuntu だけ）」）の 3 パターンのみ許可リストとして除外する。許可リストはこの `matrix.os` 参照 1 式に限定したリテラル一致（フェイルクローズ、他の matrix フィールド名や未知の `${{ }}` 展開は自動では許可されず要目視判定）で、self-hosted ラベル（例: `runs-on: self-hosted`）はもちろん `${{ matrix.os }}` 以外の任意の `${{ }}` 展開もこの 1 パターンに一致しないため引き続き出力され違反候補として検知される。ただし本ワンライナーは `runs-on:` の値の形が許可パターンに一致するかのみを見ており、`matrix.os` 自体に列挙される値（`ubuntu-latest`/`macos-latest`/`windows-latest` 以外の値、例えば `self-hosted` が `strategy.matrix.os` に追加された場合）までは検査しない。matrix 値一覧の妥当性は本コマンドの検査範囲外であり、次段の `scripts/actionlint.sh` を含め別途目視確認が必要。codex 例外は reusable workflow の `runner-label` input 経由、light-public の gate / preflight / post_feedback は wrapper の `post-feedback-runner` / `gate-runner` 入力経由のため、いずれも `runs-on:` ではなく本コマンドには現れない。配列 `[self-hosted, gha-light-public]` や `self-hosted` は許可リストに一致せず出力される。`runs-on:` のスカラー表記のみ対応し、配列 `[a, b]` 表記は誤検知しうる。#551〜#555 で全ワークフローの移行が完了済みのため、上記 3 パターン以外の出力は常に違反である） |
| ラベル未登録・typo の機械検知 | `bash scripts/actionlint.sh`（actionlint が知らない `runs-on` のラベルを runner-label エラーとして検知。actionlint 未導入環境では前提ツールエラーで exit 2 になる） |
| timeout の確認 | 各ジョブに `timeout-minutes` があることを目視確認 |

CI ジョブ構成の変更時は本ルールへの準拠を `reviewer` が確認する。

## 必須チェックと集約ジョブ

ruleset `main-protection` の required status checks は **ジョブ名（`name:`）** で参照される
（2026-10-11 時点。実体は `gh api repos/Fandhe-AI/fandhe-backend/rulesets` で確認する）。

- `ci.yml` の全ジョブ名と集約ジョブ `ci-complete`。`cargo fmt --check (<os>)` / `cargo clippy (<os>)` /
  `cargo test (<os>)` は PR に出る `(ubuntu-latest)` だけを必須にする（macOS・Windows の leg は
  main への push でだけ作られ、PR には出ないため必須に入れない。下記「PR の OS（ubuntu だけ）」）
- `ai-review.yml` の集約ジョブ `ai-review / ai-review-gate`（codex・antigravity は `needs` で集約し、local LLM は gate のステップが結果を読んで判定する。
  provider ごとの `ai-review / codex / review` 等は必須に入れない）。provider ごとの check は
  required にしない代わりに、implement-issue-tree の args `coveredChecks` で「gate が代表するチェック」
  として宣言し、G0 の client-only と checks 段の判定から外す（Fandhe-AI/agent-cli-skills#1126、
  2026-12-06 オーナー決定）
  - autoMerge で実行するときの宣言: `"externalChecks": []`
    と `"coveredChecks": [{"gate": {"app": "github-actions", "context": "ai-review / ai-review-gate"},
    "covers": ["ai-review / codex / *", "ai-review / antigravity / *", "ai-review / local-llm / *"]}]`
  - 除外が効く条件: gate が required に App ID 束縛で載り、HEAD で success し、PR が `.github` を
    変えていないとき。どれかを満たさなければ従来どおり辞退する（fail-closed）。宣言の無い実行と、
    `coveredChecks` を持たない版の implement-issue-tree（スキルは `update-external.yml` の
    「エージェントスキルを最新に更新」PR で入る）でも止まる
  - 除外の根拠は人の判断: gate（`ai-review-multi.yml@latest` の中）は、codex・antigravity を
    `needs` で集約し、local LLM（`ai-review / local-llm / *`）は `needs` に入れず、gate のステップが
    同じ run の結果を最大 30 分ポーリングで待って読む（2026-12-08 オーナー決定・Fandhe-AI/actions#512）。
    gate を落とすのは local LLM が最後まで完走して P0/P1 を出したときだけで、時間切れ・接続不可・
    未完了・失敗・取り消し・skipped・結果が読めない場合や、codex・antigravity の終了後 30 分以内に
    結果が出ない場合は「未実施」として通す（30 分を過ぎてから出た P0/P1 は止めない）。
    そのため `ai-review / local-llm / *` を required に足さず、`covers` にも載せたままにする。
    gate の判定の中身は呼び出し先の版で変わり、G0 は検出できない。
    その変更は Fandhe-AI/actions 側のレビューと `multi-gate.test.mjs` で扱う
- branch protection（classic）は未設定。ruleset のみが正

守ること:

- **ジョブ名（`name:`）・matrix の os 一覧を変えると required check が pending のまま
  マージ不能になる**。変更は ruleset の更新（`scripts/setup-required-checks.sh`）と同時にユーザー判断を仰ぐ
- ジョブを追加したら `ci-complete` の `needs` とシェル判定（`RESULT_*`）にも追加する
  （[[git-hooks]] の判断手順 3 と同じ）
- **required check を含む workflow に workflow 単位の `paths` / `paths-ignore` を付けない**
  （一致しないとチェックが報告されず pending のままになる）。matrix ジョブをジョブレベルの
  `if` で skipped にすると、展開前の名前（`${{ matrix.os }}` 未展開）で報告され
  `cargo fmt --check (ubuntu-latest)` 等の required check が満たされない。変更検知で省略する
  場合はステップレベルの `if` を使い、ジョブ自体は常に実行して success を返す。
  イベントで OS を変えるときは、matrix の `os` の値をイベントで切り替える（下記「PR の OS（ubuntu だけ）」）
- `standalone-crates-io.yml` は required ではないため workflow 単位の `paths` を許容する

## 変更検知による step の省略

PR の変更がすべて「そのジョブの検査が一切読まないパス」のとき、`ci.yml` の所要時間の長いジョブは
重い step を省く（組織の CI 方針 Fandhe-AI/actions#227。仕様は Fandhe-AI/actions の
`changed-paths/README.md`）。

- 形: checkout を `fetch-depth: 2` にし、直後（PR のコードを実行する前）に `Detect changed paths`
  （`id: paths`、`Fandhe-AI/actions/changed-paths@latest`）を置き、省く step に
  `if: steps.paths.outputs.run != 'false'` を付ける（`== 'true'` は出力が欠けたときに飛ばすので禁止）。
  ジョブレベルの `if`・`needs` での skip・workflow の `paths` は使わない（上記「必須チェックと集約ジョブ」）。
  ジョブは常に success で終わるので、必須チェックの名前・集合と `ci-complete` の判定は変わらない
- `run=false` になるのは `pull_request` で、変更がすべて skip-globs に一致したときだけ。main への push・
  schedule・`workflow_dispatch`、`.github/**`・`.gitmodules`・`.gitattributes`・`.gitignore` の変更、
  symlink の変更、判定できない場合は常に `run=true`（全体を検査する）
- skip-globs（5 ジョブで同一）: `.agents/**`・`.claude/**`・`skills-lock.json`・`CLAUDE.md`・`AGENTS.md`。
  always-run-globs: `.claude/hooks/**`・`.claude/settings*.json`。根拠: 対象ジョブの検査（Rust のソース・
  テスト・`include_str!`/`include_bytes!`・`build.rs`・`Cargo.toml`、`scripts/fuzz.sh`・`coverage.sh`・
  `pay-for-what-you-use-check.sh`・`ci-cache-slim-target.sh`、`.github/actions/`）はこれらのパスを読まない
  （`git grep` で確認）。ビルドキャッシュのキーも `!.agents/**`・`!.claude/**` で除いている。
  `docs/**` は入れない（docs だけの PR が少なく効果が小さい。入れるなら対象ジョブが `docs/` を読まないことを
  確かめ、submodule の `docs/spec` も覆う）。対象ジョブの検査がこれらのパスを読むようにしたら、同じ PR で
  skip-globs から外す
- 省くジョブと step:

  | ジョブ | 省く step | 省かない step |
  | --- | --- | --- |
  | `clippy`（PR は ubuntu、main は 3 OS） | キャッシュの復元・2 つの clippy・Slim | checkout・判定・toolchain の導入 |
  | `test`（PR は ubuntu、main は 3 OS） | キャッシュの復元・nextest・doc test・Slim | checkout・判定・toolchain・`cargo-nextest` の導入 |
  | `pay-for-what-you-use` | キャッシュの復元・`pay-for-what-you-use-check.sh`・Slim | checkout・判定・toolchain・`cargo-geiger` の導入 |
  | `fuzz-smoke` | キャッシュの復元・`fuzz.sh`・Slim | checkout・判定・toolchain・pinned nightly・`cargo-fuzz` の導入 |
  | `coverage` | キャッシュの復元・`coverage.sh`・Slim | checkout・判定・toolchain・`cargo-llvm-cov`・`cargo-nextest` の導入 |

  キャッシュの保存（`Save ... (main only)`）は main への push だけで動き、そのとき判定は常に `run=true`
- 省かないジョブ: `dep-audit`・`microbench`（依存の監査 `cargo audit`/`cargo deny` を含む）、
  `unsafe-triage`（依存込みの unsafe のラチェット・実験 feature の漏れ検査・fail-closed の検査と、`AGENTS.md`・`ci.yml` などを読む
  セルフテスト群）、`actionlint`（workflow の検査）、`fmt`、`doc`、`openapi-two-stage`、`openapi-ts`、
  `webrtc-e2e`、`docs-site-build`、`limits-package-check`（いずれも 1 分前後以下で、省いても短くならない）、`ci-complete`。
  ツールの導入の step は省かない（「ホステッド前提への読み替え」）。迷ったら省かない
- 2 段目の絞り込み（`standalone-path-deps`、#1438）: skip-globs は共通のまま、changed-paths の `code-files`
  （`reason` が `non-skip-path` のとき）を `scripts/standalone-path-deps-check.sh --relevant-from` で関係するパス
  （`templates/`・`examples/`・`crates/` 等。一覧は同スクリプトと `examples/README.md`）と照合し、重い step を
  `steps.relevant.outputs.run != 'false'` で省く。`.github/**` の変更・main への push・判定不能は常に実行する。
  このジョブも名前・集合は不変で、ジョブ自体は常に success を返す
- 制約: ruleset は最新の main への追従（`strict_required_status_checks_policy`）を必須にしておらず、
  merge queue も使っていない。そのため、PR の後に main が進んでも（skip 対象のパスを読む検査が main に
  入っても）、その PR の以前の skip の結果が必須チェックを満たし続ける。main への push の全体実行と
  `main-red-notify.yml` の Issue で検出する前提とする（strict か merge queue の導入はユーザー判断）
- 新しく省く対象を足すときは、所要時間の長いジョブ（目安 1 分超）に限り、skip-globs は全ジョブで
  そろえ、PR 本文に `git grep` の確認と前後の所要時間を書く

## PR の OS（ubuntu だけ）

PR の CI は ubuntu だけで走らせ、macOS・Windows（GitHub ホステッドの `macos-latest`・`windows-latest`）は
main への push（と `workflow_dispatch`）でだけ走らせる（2026-12-08 の組織の決定。macOS・Windows の
待ちで PR がマージできなくなっていたため）。以前の「PR の macOS は該当する変更のときだけ job 単位で
起動する」形（判定ジョブ `macos-changes` と単独ジョブ `fmt-macos` / `clippy-macos` / `test-macos`）は
これに置き換えて廃止した。

- 形: `fmt` / `clippy` / `test` の matrix の `os` をイベントで切り替える
  （`${{ github.event_name == 'pull_request' && fromJSON('["ubuntu-latest"]') || fromJSON('["ubuntu-latest", "macos-latest", "windows-latest"]') }}`）。
  PR では macOS・Windows の leg が作られない（skipped の check-run も残らない）
- `ci-complete`: `needs.<job>.result` は matrix の全 leg の集約なので、判定は変えない（success 以外は
  未完遂）。main への push では macOS・Windows の失敗で `ci-complete` が落ち、`main-red-notify.yml` が
  Issue にする
- 必須チェック: OS つきの名前は `(ubuntu-latest)` の 3 つだけ。`(macos-latest)`・`(windows-latest)` を
  必須に入れると PR が pending のままマージできない
- 制約: macOS・Windows だけで落ちる退行は main で初めて見つかる。見つかったら revert を含めて直ちに
  是正する。リリース用の `release.yml`（`workflow_dispatch`）は本方針の対象外で変更しない
- `runs-on:` に `macos-latest`・`windows-latest` のリテラルは使わない（OS は `matrix.os` で渡す）

## 分けた節（索引）

他のファイル・コメントから「`ci.md`「<節名>」」で参照されている次の節は、`ci.md` から分けた。節名は変えていない。

- 「発火条件の方針」「ジョブ・ワークフロー追加チェックリスト」「計測方法」「棚卸し結果」: `.claude/rules/ci-jobs.md`
- 「キャッシュ方針」（容量と課金・効果測定・保存は main だけ・キー設計・サイズ・追い出されても hit する設計・計測コマンド・チェックリスト・実測）: `.claude/rules/ci-cache.md`

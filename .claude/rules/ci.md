---
paths:
  - ".github/workflows/**"
  - ".github/actions/**"
  - ".github/actionlint.yaml"
description: >
  GitHub Actions を編集する際の規約。runner 方針（public は GitHub ホステッド）・必須チェック名と
  集約ジョブ ci-complete・変更検知による step の省略（changed-paths）・PR の macOS ジョブの job 単位の省略・
  発火条件・ジョブ追加チェックリスト・
  計測方法・キャッシュ方針（上限 10 GB・Org 予算 $0・main のみ保存・キー設計・サイズ）を規定する。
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
  larger runner（有料の大型ホステッドランナー）も使わない
- **唯一の例外（ai-review の review ジョブ）**: `ai-review.yml`（旧 codex-review.yml。
  Fandhe-AI/actions の `ai-review-multi.yml` を 1 つ呼ぶ）が呼び出す reusable workflow の
  `review` ジョブ（provider: codex・antigravity。今後 local LLM が gate の外で加わる）のみ、
  認証情報を runner 上の決まったパスに置く構成のため self-hosted な sudo なし専用 runner
  （ラベルは provider 名。local LLM は `llm`）の使用を認める（`docs/runner-policy.md` §3 の
  明文例外。適用条件は Fandhe-AI/actions の `ai-review/docs/runner-exception.md`）。例外は
  `review` ジョブに閉じる: 資格情報に触れない `preflight` / `post_feedback` と集約の判定
  `ai-review-gate`（いずれも `post-feedback-runner`）は ubuntu-latest を明示指定し、
  この例外を根拠に他ジョブを self-hosted 化しない
- 旧方針（private 前提の self-hosted 既定、PR #549）は public 化に伴い廃止。既存
  ワークフローの移行はトラッキングイシュー #550（子 #551〜#556）で実施した
- self-hosted カスタムラベル（`.github/actionlint.yaml` の `self-hosted-runner.labels`
  ホワイトリスト）は codex 例外のためにのみ残す。未登録ラベルは `scripts/actionlint.sh`
  が runner-label エラーで検知する（fail-closed 構成、不変）。ラベルの実体は
  Fandhe-AI/local-server の gha-runner 手順書で管理する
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
  容量の扱いは下記「キャッシュ方針」に従う。キャッシュは最適化であり正当性の前提にしない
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
  （例: ci.yml 00:30 UTC / update-external.yml 00:00 UTC / bench-schedule.yml
  週次一次判定 02:00 UTC 日曜・月次二次判定 04:00 UTC 毎月 1 日、イシュー #614。
  日曜と重なる月初でも `concurrency` の直列化により同時実行しない）
- **週次ベンチ workflow（`bench-schedule.yml`、イシュー #285）は「日次 schedule は
  dep-audit のみ」方針の例外ではない**。REQ-1/NFR-1 性能ベンチ（`benches/
  bench-accept-exclusive.sh`）はビルド + 専有計測を伴い重いため、ci.yml の日次
  schedule には相乗りさせず、別 workflow・週次実行に切り出すことで両立させる
  （設計比較は `docs/design/bench-scheduled-run.md` 参照）
- **セキュリティ**: ワークフローの `permissions` は最小権限（原則 `contents: read`）とし、
  fork からの PR に対してシークレットを露出するトリガー（`pull_request_target` 等）を
  追加しない（[[security]]。public 化により fork PR の可能性が現実化したため、旧
  self-hosted 時代より重要度が上がっている。codex 専用 runner（唯一の self-hosted
  例外）は永続環境のため、fork PR での実行拒否等の多層防御を弱体化しない）

## 検証

| 検証 | コマンド |
|------|---------|
| runs-on の確認 | `grep -rhE "^[[:space:]]*runs-on:" .github/workflows/ \| sed -E 's/^[[:space:]]*runs-on:[[:space:]]*//' \| sort -u \| grep -vxE 'ubuntu-latest\|macos-latest' \| grep -vxE '\$\{\{[[:space:]]*matrix\.os[[:space:]]*\}\}'`（移行完了後は出力が空であること。値全体（`runs-on:` 接頭辞のみ `sed` で除去した行全体。旧 `awk '{print $2}'` の先頭トークン切り出しでは matrix 式の `${{` のみが残り self-hosted ラベルと機械的に区別できなかったため、値全体比較へ変更した）を `ubuntu-latest`・`macos-latest` のリテラルと `${{ matrix.os }}`（イシュー #679 で `ci.yml` の `fmt`/`clippy`/`test` ジョブに導入、matrix 値は `ubuntu-latest`/`windows-latest` の GitHub ホステッドのみ。`macos-latest` は PR で job 単位に省く単独ジョブ `fmt-macos`/`clippy-macos`/`test-macos` のリテラル。下記「PR の macOS ジョブの省略」）の 3 パターンのみ許可リストとして除外する。許可リストはこの `matrix.os` 参照 1 式に限定したリテラル一致（フェイルクローズ、他の matrix フィールド名や未知の `${{ }}` 展開は自動では許可されず要目視判定）で、self-hosted ラベル（例: `runs-on: self-hosted`）はもちろん `${{ matrix.os }}` 以外の任意の `${{ }}` 展開もこの 1 パターンに一致しないため引き続き出力され違反候補として検知される。ただし本ワンライナーは `runs-on:` の値の形が許可パターンに一致するかのみを見ており、`matrix.os` 自体に列挙される値（`ubuntu-latest`/`windows-latest` 以外の値、例えば `self-hosted` が `strategy.matrix.os` に追加された場合）までは検査しない。matrix 値一覧の妥当性は本コマンドの検査範囲外であり、次段の `scripts/actionlint.sh` を含め別途目視確認が必要。codex 例外は reusable workflow の `runner-label` input 経由のため本コマンドには現れない。`runs-on:` のスカラー表記のみ対応し、配列 `[a, b]` 表記は誤検知しうる。#551〜#555 で全ワークフローの移行が完了済みのため、上記 3 パターン以外の出力は常に違反である） |
| ラベル未登録・typo の機械検知 | `bash scripts/actionlint.sh`（`.github/actionlint.yaml` 未登録の `runs-on` ラベルを runner-label エラーとして検知。actionlint 未導入環境では前提ツールエラーで exit 2 になる） |
| timeout の確認 | 各ジョブに `timeout-minutes` があることを目視確認 |

CI ジョブ構成の変更時は本ルールへの準拠を `reviewer` が確認する。

## 必須チェックと集約ジョブ

ruleset `main-protection` の required status checks は **ジョブ名（`name:`）** で参照される
（2026-10-11 時点。実体は `gh api repos/Fandhe-AI/fandhe-backend/rulesets` で確認する）。

- `ci.yml` の全ジョブ名（`cargo fmt --check (<os>)` / `cargo clippy (<os>)` /
  `cargo test (<os>)` は 3 OS ごと。ubuntu と windows は matrix の展開名、macOS は同じ名前の単独ジョブ
  `fmt-macos` / `clippy-macos` / `test-macos`）と集約ジョブ `ci-complete`
- `ai-review.yml` の集約ジョブ `ai-review / ai-review-gate`（codex・antigravity の結果を見る。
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
  - 除外の根拠は人の判断: gate（`ai-review-multi.yml@latest` の中）が `needs` で代表するのは
    codex・antigravity で、local LLM（`ai-review / local-llm / *`）は gate の外の参考レビューのため
    結果をマージ条件にしない。gate の `needs` の中身は呼び出し先の版で変わり、G0 は検出できない。
    その変更は Fandhe-AI/actions 側のレビューと `multi-gate.test.mjs` で扱う
- 外部アプリの check は現在無い（`Cursor Bugbot` は 2026-12-07 に契約を終了し、必須チェックから外した）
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
  例外は PR の macOS の 3 ジョブだけで、matrix から外した単独ジョブ（名前は matrix の展開名と同じ）に
  job 単位の `if` を付けて省く。skipped の check-run は必須チェックを満たす（下記「PR の macOS ジョブの省略」）
- `standalone-crates-io.yml` は required ではないため workflow 単位の `paths` を許容する

## 変更検知による step の省略

PR の変更がすべて「そのジョブの検査が一切読まないパス」のとき、`ci.yml` の所要時間の長いジョブは
重い step を省く（組織の CI 方針 Fandhe-AI/actions#227。仕様は Fandhe-AI/actions の
`changed-paths/README.md`）。

- 形: checkout を `fetch-depth: 2` にし、直後（PR のコードを実行する前）に `Detect changed paths`
  （`id: paths`、`Fandhe-AI/actions/changed-paths@latest`）を置き、省く step に
  `if: steps.paths.outputs.run != 'false'` を付ける（`== 'true'` は出力が欠けたときに飛ばすので禁止）。
  ジョブレベルの `if`・`needs` での skip・workflow の `paths` は使わない（上記「必須チェックと集約ジョブ」。
  例外は下記「PR の macOS ジョブの省略」の 3 ジョブだけ）。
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
  | `clippy`（3 OS） | キャッシュの復元・2 つの clippy・Slim | checkout・判定・toolchain の導入 |
  | `test`（3 OS） | キャッシュの復元・nextest・doc test・Slim | checkout・判定・toolchain・`cargo-nextest` の導入 |
  | `pay-for-what-you-use` | キャッシュの復元・`pay-for-what-you-use-check.sh`・Slim | checkout・判定・toolchain・`cargo-geiger` の導入 |
  | `fuzz-smoke` | キャッシュの復元・`fuzz.sh`・Slim | checkout・判定・toolchain・pinned nightly・`cargo-fuzz` の導入 |
  | `coverage` | キャッシュの復元・`coverage.sh`・Slim | checkout・判定・toolchain・`cargo-llvm-cov`・`cargo-nextest` の導入 |

  キャッシュの保存（`Save ... (main only)`）は main への push だけで動き、そのとき判定は常に `run=true`
- 省かないジョブ: `dep-audit`・`microbench`（依存の監査 `cargo audit`/`cargo deny` を含む）、
  `unsafe-triage`（unsafe のラチェット・fail-closed の検査と、`AGENTS.md`・`ci.yml` などを読む
  セルフテスト群）、`actionlint`（workflow の検査）、`fmt`、`doc`、`openapi-two-stage`、`openapi-ts`、
  `webrtc-e2e`、`docs-site-build`（いずれも 1 分前後以下で、省いても短くならない）、`ci-complete`。
  ツールの導入の step は省かない（「ホステッド前提への読み替え」）。迷ったら省かない
- 制約: ruleset は最新の main への追従（`strict_required_status_checks_policy`）を必須にしておらず、
  merge queue も使っていない。そのため、PR の後に main が進んでも（skip 対象のパスを読む検査が main に
  入っても）、その PR の以前の skip の結果が必須チェックを満たし続ける。main への push の全体実行と
  `main-red-notify.yml` の Issue で検出する前提とする（strict か merge queue の導入はユーザー判断）
- 新しく省く対象を足すときは、所要時間の長いジョブ（目安 1 分超）に限り、skip-globs は全ジョブで
  そろえ、PR 本文に `git grep` の確認と前後の所要時間を書く

## PR の macOS ジョブの省略（job 単位）

GitHub ホステッドの macOS は待ち（キュー）が長く、PR の待ち時間を決めていた（2026-11 の実測で
キューは最大約 26 分、PR の 11 run のうち 6 run で macOS のジョブが最後に終わった）。step を省いても
ジョブが macOS の runner を取るので待ちは消えない。そこで組織の CI 方針（PR の macOS は該当する
変更のときだけ job 単位の `if` で起動し、判定できなければ起動する）に従い、PR では macOS の
3 ジョブを job 単位で省く。main への push は常に全体を検査する。

- 形: `fmt` / `clippy` / `test` の matrix は `ubuntu-latest` と `windows-latest` だけにし、macOS は
  同じ名前の単独ジョブ `fmt-macos`（`cargo fmt --check (macos-latest)`）・`clippy-macos`
  （`cargo clippy (macos-latest)`）・`test-macos`（`cargo test (macos-latest)`）にする（matrix の
  1 要素だけに job 単位の `if` は付けられないため）。中の step は matrix の macOS の要素と同じに
  保つ（clippy と test は上記「変更検知による step の省略」の step レベルの省略も持つ）
- 判定: 判定ジョブ `macos-changes`（ubuntu-latest。checkout を `fetch-depth: 2`）が
  `Fandhe-AI/actions/changed-paths@latest` で判定し、`outputs.macos` に `true` / `false` を出す。
  macOS の 3 ジョブは `needs: macos-changes` と
  `if: ${{ !cancelled() && github.event_name != 'schedule' && (github.event_name != 'pull_request' || needs.macos-changes.outputs.macos != 'false') }}`
  で起動する（`== 'true'` は出力が欠けたときに省くので禁止）
- `macos=false` になるのは、`pull_request` で、変更がすべて下の skip-globs に一致し、always-run-globs と
  `changed-paths` の組み込みの常時実行（`.github/**`・`.gitmodules`・`.gitattributes`・`.gitignore` など）に
  当たらず、さらに差分の `.rs` の追加・削除の行に OS に依存する記述（`cfg` を含み `unix`・`windows`・
  `target_os` などの `target_*` を含む行、rustfmt が複数行に分けた `cfg` の `unix,`・`target_os = ...,`・
  `any(unix,`・`not(windows)` のように `unix`・`windows`・`target_*`（前に `any(`・`all(`・`not(` が
  付くものを含む）で始まる行、`std::os::`・`libc::`・`nix::`・`windows_sys`・`consts::OS`・
  `MAIN_SEPARATOR`・`std::net`・`tokio::net`・`std::fs`・`tokio::fs`・`signal`・`std::process`・
  `canonicalize`・`symlink` を含む行）が無いときだけ。差分は `git diff --no-renames` で取り、移動した
  ファイルも全行を検査する。grep のエラー（終了コード 2 以上）は起動側に倒す。main への push・
  `workflow_dispatch`、判定ジョブの失敗・出力の欠落、差分を取れないときは起動する（fail-closed）。
  schedule では従来どおり起動しない（日次は dep-audit だけ。`ci-complete` も schedule では動かない）
- 判定ジョブの権限は workflow の `contents: read` だけで、PR のコードを実行しない（checkout の直後に
  `changed-paths` と `git diff` の読み取りだけを行う）
- skip-globs（macOS の検査結果を変えない変更）:
  - ルートの workspace の外: `.agents/**`・`.claude/**`・`skills-lock.json`・`CLAUDE.md`・`AGENTS.md`・
    `README.md`・`CHANGELOG.md`・`CONTRIBUTING.md`・`LICENSE-APACHE`・`LICENSE-MIT`・`THIRD-PARTY-LICENSES`・
    `.editorconfig`・`Dockerfile`・`compose.yaml`・`lefthook.yml`・`deny.toml`・`Makefile`・`docs/**`・
    `site/**`・`ts/**`・`tools/**`・`templates/**`・`examples/**`・`benches/**`・`scripts/**`・
    `crates/http/fuzz/**`。macOS の 3 ジョブはルートの workspace（`crates/*`）と下の always-run だけを
    読み、これらを読まない（`include_str!`・`include_bytes!` はクレートの中のファイルだけ。2026-12-01 に
    `git grep` で確認）
  - OS で結果が変わりうる機能（ソケット・ファイルシステムのパス解決・シグナル）を使わず、常に起動する
    クレートから依存されない（依存元も skip 対象だけの）クレート: `crates/plugin-csrf/**`・
    `crates/plugin-hub-wiring/**`・`crates/plugin-jwt/**`。OS に依存する `cfg` を持たない（ファイルの
    書き出しは plugin-jwt の example の固定パスだけ、スレッドはテストの並行実行だけ。2026-12-01 に
    `git grep` と各 `Cargo.toml` で確認）。`routes`・`plugin-compression`・`plugin-cors`・`plugin-graphql`・
    `plugin-openapi` は OS の機能を使わないが、`core` の依存（feature を含む）で macOS の `core` の検査に
    入るため skip 対象にしない
  - 常に起動する（skip-globs に入れない）: それらの機能を使うクレート（`core`・`http`〔`net` feature の
    ソケット〕・`plugin-static`〔ファイルシステム〕・`plugin-websocket`〔実ソケットの Close・半閉鎖〕・
    `plugin-webrtc`・`plugin-webrtc-proxy`・`plugin-tracing`〔ファイルへの非同期の書き出し〕・`axum-ref`・
    `ws-load-client`）と、それらの依存先（`routes`・`plugin-compression`・`plugin-cors`・`plugin-graphql`・
    `plugin-openapi`）、ルートの `Cargo.toml`・`rust-toolchain.toml`・`.config/**`、skip-globs に無い
    パス（新しいクレート・新しいディレクトリ）
- always-run-globs: `.claude/hooks/**`・`.claude/settings*.json`・`scripts/ci-cache-slim-target.sh`
  （macOS のジョブが実行する）・`crates/*/Cargo.toml`（依存・feature）・`crates/*/build.rs`
- skip-globs のクレートにそれらの機能を使うコードや OS に依存する `cfg` を入れるとき、常に起動する
  クレートが skip-globs のクレートを依存（dev-dependencies を含む）に足すときは、同じ PR で
  skip-globs から外す。skip-globs を広げる・always-run-globs を狭めるときは、PR 本文に `git grep` の
  確認を書く
- `ci-complete`: 判定ジョブ `macos-changes` を `needs` に入れて success を要求する。macOS の 3 ジョブの
  skipped を完遂として扱うのは、`pull_request` で `macos-changes` が success かつ `macos=false` の
  ときだけ。それ以外の skipped・cancelled・failure は未完遂（fail-closed）。他のジョブの skipped は
  従来どおり未完遂
- 判定ジョブ `macos-changes` の check 名は必須チェックに足す（main の run で一度成功してから）
- 制約: 上記「変更検知による step の省略」と同じく、strict と merge queue が無いので、PR の後に main が
  進んだ組み合わせは main への push の全体実行と `main-red-notify.yml` の Issue で検出する。macOS だけで
  落ちる退行は main で初めて見つかることがある。見つかったら revert を含めて直ちに是正する。
  Windows は対象外（PR でも毎回起動する）
- `runs-on: macos-latest` のリテラルは、この 3 ジョブにだけ使う（上記「検証」の `runs-on` の確認は
  リテラルの値しか見ないので、`grep -n 'runs-on: macos-latest' .github/workflows/*.yml` が 3 件である
  ことも確かめる）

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
  例外: 検証だけの `ci.yml` は main への push でも古い run を打ち切る。group は
  `ci-${{ github.workflow }}-` に、PR は `pr-<番号>`・push は ref・schedule と `workflow_dispatch` は
  `run-<run_id>`（run ごとに別 group で、push とも互いにも打ち切らない。dep-audit の Issue 起票を
  止めない）を続け、`cancel-in-progress` は PR と main への push のときだけ true。打ち切られた main の
  run は検証を終えず、打ち切りの時点で終わっていないジョブはキャッシュを保存しないが、置き換えた
  新しい run が先端を検証し、保存する。`main-red-notify.yml`
  は置き換えられた run を通知しない（ただし、打ち切られた run の完了の時点で新しい run がまだ一覧に
  出ていないと「検証されないまま終わった」で起票することがあり、新しい run の success で close する）。
  PR は最新の main への追従を必須にしていない（ruleset の `strict_required_status_checks_policy`
  が false）ため、続けてマージしたときに打ち切られた途中のコミットの組み合わせは検証されない。
  先端の run が赤なら、原因のマージは先端までの差分から切り分ける。`ci-complete` の fail-closed の
  判定（`always()` で動き、success 以外は未完遂）と PR の required check は変えていない。
  例外: `main-red-notify.yml` は concurrency を付けない（待機枠の置き換えで新しい run の完了通知が
  取り消され、取りこぼすため。`cancel-in-progress: false` でも付けない）
- draft PR の扱い: 現状は draft でも実行する（required check の skipped 化は上記の通り
  マージ不能リスクがあるため、導入する場合はユーザー判断）
- schedule は軽量に保つ（上記「運用ルール」）。頻度: ci.yml 日次 / update-external.yml 日次 /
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
3. `runs-on` は `ubuntu-latest`（上記 runner 方針。macOS の単独ジョブは上記「PR の macOS ジョブの省略」）、`timeout-minutes` を設定、`permissions` は最小
4. 不要な `needs` を作らない（直列化すると wall-clock が伸びる。集約は `ci-complete` のみ）
5. checkout は既定の `fetch-depth: 1`、submodule は必要なジョブだけ取得する（例外: changed-paths で
    step を省くジョブは `fetch-depth: 2`、履歴を要する `unsafe-triage` は `fetch-depth: 0`。
    「変更検知による step の省略」）
6. ビルドを伴うなら「キャッシュ方針」の 3 ステップ（`Cache cargo registry and target`
    = `actions/cache/restore`、`Slim cargo target for cache`、`Save ... (main only)` =
    `actions/cache/save`）を既存ジョブからコピーして付ける。
    `cargo install` で導入するツールは `./.github/actions/cargo-tool-install-cached` を使う
    （`~/.cargo/bin/<tool>*` をバージョン込みキーでキャッシュし、導入検証は
    `Fandhe-AI/actions/cargo-tool-install` に委ねる）。素の `cargo install` をステップに書かない
7. action のピン止めは既存と同じ（サードパーティはコミット SHA。`Fandhe-AI/actions` は `@latest`）
    （例外: `release.yml` が呼ぶ `Fandhe-AI/actions` の `crates-release.yml` は 40 桁 SHA で固定し、更新は
    `release.yml` の PR で行う。理由と権限・`timeout-minutes` の扱いは `AGENTS.md`「Fandhe-AI/actions の参照方式（@latest）」）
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
| ai-review.yml | 1.6 分 | 32.9 分 | review ジョブは self-hosted の専用 runner（例外。計測時は codex のみ） |
| pages.yml / standalone-crates-io.yml / update-external.yml | 1.3〜1.8 分 | 3.5 分 | 軽量 |
| bench-schedule.yml | 20.2 分 | 89.2 分 | 週次・月次のみ |
| release.yml | 16.9 分 | 62.5 分 | 旧構成（タグ push 起動）の実測。現在は手動起動のみ |

`cargo install` 由来のソースビルドが最長ジョブの大半を占めていたため、ツールバイナリを
キャッシュする方針を採った（`cargo-nextest` / `cargo-geiger` / `cargo-llvm-cov` / `cargo-fuzz` /
`cargo-audit` / `cargo-deny` / `oha`）。release.yml は検証経路の保守性を優先し対象外。

## キャッシュ方針

### 1. 前提（容量と課金）

- キャッシュ上限はリポジトリあたり **10 GB**（Org 設定も 10 GB）。超えると **最終アクセス時刻の
  古い順（LRU）** に追い出され、7 日間アクセスの無いキャッシュは削除される
- Org の Actions 予算は **$0（超過時停止）** のため、10 GB を超える上限は使えない（上げると 10 GB を
  超えた時点でキャッシュが読み取り専用になる）。上限・予算の変更はユーザー判断
- PR（`refs/pull/<n>/merge`）スコープのキャッシュは同じ PR からしか復元できない。main スコープは
  全 PR から復元できる
- 本リポジトリの現状（2026-10-11）: GitHub ホステッド runner（使い捨て VM）で、`ci.yml` の
  ビルド系ジョブが cargo registry + `target` を `actions/cache/restore`・`save` でキャッシュし、
  `cargo install` するツールは `./.github/actions/cargo-tool-install-cached`（`~/.cargo/bin/<tool>*`）、
  `pages.yml` は docs-site のインストール結果をキャッシュする。#780 前は 12.2〜16.5 GB / 18〜23 件で
  上限超過が常態化し、ツールキャッシュが全滅していた

### 2. 入れる前に効果を測る

- ホステッド runner はジョブ間で何も残らないため、self-hosted のような「runner に残る資産と二重に
  なる」問題は無い。ただし復元時間 > 節約時間のジョブもありうるので、キャッシュを足す・残す前に
  ログ（`Cache Size`・復元ステップの秒数・`Compiling` の件数）で効果を確かめる
- 実測: ツールキャッシュは効果が大きい（`cargo-nextest` のソースビルド最大 7 分強が数秒の復元に
  なる。ワークフロー全体で約 15 分 → 約 8 分）。ビルドキャッシュは `CARGO_INCREMENTAL=0`・
  `line-tables-only` 導入後は cold でも `cargo test` 2.7〜3.9 分・`cargo clippy` 1.3〜1.9 分と
  速く、寄与は小さい。#780 マージ後の main で warm 時の所要時間を測り、効果の無いジョブは外す

### 3. 保存は main への push だけ

- ビルドキャッシュは `actions/cache/restore`（`id: cargo-cache`、全イベント）と `actions/cache/save`
  （`if: github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.cargo-cache.outputs.cache-hit != 'true'`、
  `key: ${{ steps.cargo-cache.outputs.cache-primary-key }}`、`path` は restore と完全一致）に分ける。
  PR から保存すると、その PR しか読めないキャッシュが上限を共有して main の世代を追い出す
- トレードオフ: Cargo.toml を変える PR は 2 回目以降の push でも main の世代からの部分復元になる
- 例外: ツールバイナリ（`cargo-tool-install-cached`、数 MB）は一体型の `actions/cache` のままとし、
  main 未保存のバージョンを PR が導入した場合のみ PR スコープに保存されることを許容する

### 4. キーの設計

- ビルドキャッシュのキーは
  `<family>-${{ runner.os }}-v<N>-${{ steps.toolchain.outputs.cachekey }}-${{ hashFiles('**/Cargo.toml', '!.agents/**', '!.claude/**') }}`、
  restore-keys は `<family>-${{ runner.os }}-v<N>-${{ steps.toolchain.outputs.cachekey }}-`（キーが
  変わっても同じ toolchain の直近世代から部分復元し cold にしない）。`github.sha`・`run_id` は入れない
- 依存の入力: ワークスペース各所の Cargo.toml を入力にする（ルートの Cargo.lock はコミットしているが
  キーには入れない。lock だけの更新ではキーが変わらず、直近世代から復元して差分を再ビルドする）。再帰 glob には必ず `!.agents/**`・`!.claude/**` を付ける。`.agents/skills/make/samples/`
  には Cargo.toml・Cargo.lock があり、`.claude/skills/make` はそこへの symlink のため、除外しないと
  スキル更新だけで全系統のキーが変わる（#779 で 15/15 ジョブ miss → 全保存 → 追い出しを実測）
- ツールチェーン: `dtolnay/rust-toolchain` の `steps.toolchain.outputs.cachekey`（rustc の commit
  日付 + hash）を入れる。toolchain は action が毎回導入するので runner イメージの rustc に依存しない。
  入れないと rustc 更新後も旧成果物に exact hit し続け（exact hit では再保存されない）、依存を毎回
  全再ビルドする。pinned nightly の fuzz は `scripts/fuzz.sh` をハッシュに含めて版を反映する
- ビルド設定（下記の env・slim の対象・ルート `Cargo.toml` の `[profile]`）を変えたら版 `v<N>` を
  上げる（旧設定の成果物を引き継いで初回保存が太るのを防ぐ）。`[profile]` の変更は Cargo.toml の
  ハッシュでキー自体は切り替わるが、restore-keys で旧版の世代を部分復元すると依存が別の
  `-C metadata` で再ビルドされ、slim は依存を消さないため新旧の依存成果物が両方保存される。
  上げるのは設定が効く系統だけでよい（`[profile]` ならルート workspace を dev/test でビルドする系統。
  独立 workspace の fuzz-smoke・webrtc-e2e・microbench と registry のみの dep-audit は不要）。
  現在の版は `ci.yml` の workflow `env` 直前のコメントに記録する
- ツールバイナリは `cargo-tool-<tool>-<version>-<OS>-<arch>`（完全一致のみ）

### 5. サイズを抑える

- `ci.yml` の workflow `env` で `CARGO_INCREMENTAL=0`・`CARGO_PROFILE_DEV_DEBUG=line-tables-only`
  （release ビルド＝pay-for-what-you-use のバイナリサイズ計測・microbench・fuzz には影響しない）。
  依存側はルート `Cargo.toml` の `[profile.dev.package."*"]` でも line-tables-only だが、メンバーまで
  行番号のみにするのは env だけのため env は維持する
- 保存前に `bash scripts/ci-cache-slim-target.sh [--manifest-path <standalone>] <target>` で
  ワークスペース自身の成果物（lib・テスト・example・bin・incremental・`doc/`）を除き、第三者依存
  だけを残す。actions/checkout が mtime をチェックアウト時刻にするため、ワークスペースのクレートは
  復元しても毎回再ビルドされ、保存しても再利用されない。PR でも実行して 3 OS で退行を検知する
  （changed-paths で重い step を省く PR では省く。スクリプト自体の変更は skip 対象外なので必ず実行される）
- main への push で起動した CI の完了後に、`cache-prune.yml`（`workflow_run`。
  `scripts/ci-cache-prune-generations.sh`、`actions: write`）が main スコープの同じ `<family>-<OS>` で
  最大版・最新の 1 件だけを残し、旧世代を即時削除する（品質ゲートではないため required check には
  含めない）。`ci.yml` のジョブにしないのは、PR でも skipped の check-run が PR の HEAD に残り、
  required に無い check-run として implement-issue-tree の自動マージ前ゲート（G0 の client-only 判定）
  を止めるため。`workflow_run` は既定ブランチの定義だけが起動し、check-run も main の commit に付く
- キャッシュ種別・OS を増やすときは「1 件のサイズ × 種別 × OS」を見積もり、main 1 世代が
  10 GB に余裕をもって収まることを確認する

### 6. 追い出されても hit する設計

- 毎回読まれる main の最新世代とツールキャッシュは LRU で最後まで残る。キー切替時は新世代の保存
  直後に `cache-prune` が旧世代を消すため、新旧並存は一時的（1 世代 約 2.0 GB × 2 + ツール）
- 1 run の保存量が空き容量を超えると、run 冒頭に復元したツールキャッシュが直後に保存した大きい
  キャッシュより「古い」と判定されて先に消える（#780 前に全滅した原因）。保存は main 1 世代分に
  限り、その合計を上限より十分小さく保つ。この状態なら上限を上げる必要はない

### 7. 計測コマンド

```bash
gh api repos/Fandhe-AI/fandhe-backend/actions/cache/usage
gh cache list -R Fandhe-AI/fandhe-backend -L 100          # key・サイズ・ref
gh run view <run-id> --log | grep -E "Cache restored from key|Cache not found for input keys|Cache saved with key|Cache Size"
# primary key と一致 = exact、別キー = partial（restore-keys）、Cache not found = miss
bash scripts/ci-cache-prune-generations.sh --dry-run    # main の旧世代
gh cache delete <id> -R Fandhe-AI/fandhe-backend          # 共有状態なので対象を確認してから
```

### 8. チェックリスト

ワークフローにキャッシュを追加・変更する PR では、本文に次を確認したことを書く:
効果の実測（2）、保存条件が main への push のみ（3）、キーの入力・toolchain・`!.agents/**`
`!.claude/**`・版（4）、1 世代のサイズ見積もりと 10 GB への収まり（5）。新しいビルド系ジョブは
既存ジョブの 3 ステップ（`Cache cargo registry and target` / `Slim cargo target for cache` /
`Save ... (main only)`）をコピーして付ける。

### 実測（2026-10-11）

変更前（直近 10 run = PR 7・main push 3、ビルドキャッシュ 150 ステップ）:

| 項目 | 値 |
| --- | --- |
| 使用量 | 16.5 GB / 18 件（上限 10 GB を超過） |
| main スコープ 1 世代 | 約 11.6 GB（`test-Linux` 2.9・`coverage` 2.9・`test-Windows` 2.1・`test-macOS` 1.2〜2.1 GB 等） |
| PR スコープ | マージ済み #778/#779 の 8.2 GB / 6 件（他から復元できない死蔵） |
| `cargo-tool-*` | 0 件（#778 の PR スコープで作成後、LRU で全滅） |
| ヒット率 | exact 95（63%）/ partial 11（7%）/ miss 44（29%） |
| miss の原因 | スキルサンプルの Cargo.toml によるキー変化（#778・#779）と追い出し（38119559192 で `test-Linux-…-` の prefix すら見つからない） |

変更後（#780 の PR CI。PR は保存しないため、保存対象を zstd で圧縮した実測値で見積もり）:

| 系統 | 1 件（registry + target、圧縮後） |
| --- | --- |
| `test-{Linux,macOS,Windows}` | 189 / 165 / 205 MB（変更前 2,873 / 1,188〜2,064 / 2,140 MB） |
| `clippy-{Linux,macOS,Windows}` | 150 / 125 / 160 MB |
| `coverage` / `pay-for-what-you-use` / `openapi-two-stage` | 190 / 263 / 182 MB |
| `doc` / `webrtc-e2e` / `dep-audit` / `microbench` / `openapi-ts` / `fuzz-smoke` | 133 / 121 / 約 82 / 51 / 18 / 14 MB |
| **main 1 世代の合計** | **約 2.0 GB**（変更前 約 11.6 GB）＋ ツール 8 件 約 45 MB |

- キー切替時の並存（新旧 2 世代）でも約 4 GB で、10 GB の半分以下。PR からの保存は 0 件、
  ツールキャッシュは全ジョブで main から exact hit
- `Slim cargo target for cache` は 1〜7 秒。ワークフロー所要は 7.9 分（クリティカルパスは
  fuzz smoke 7.8 分で fuzz 実行時間が支配的）
- ローカル（macOS、`cargo test --workspace --all-features --no-run`、非圧縮）: 従来 7.6 GB →
  incremental 無効 + `line-tables-only` で 4.2 GB → slim 後 1.2 GB（slim 後の再ビルドは
  ワークスペース 15 クレートのみ）

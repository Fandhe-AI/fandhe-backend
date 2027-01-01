# scripts/ — CI・運用スクリプト

`docs/spec/05-tasks.md` TASK-15.2（#17）の成果物。依存監査（`cargo audit` / `cargo deny
check`）と依存インパクト計測を、feature 構成の増減に追従できる形でまとめたスクリプト集。
TASK-11.5-2（#78）でカバレッジ計測・受け入れテストスクリプトを追加した。
TASK-12.1-1（#79）で、audit 指摘・`unsafe` 追加を検知したときのトリアージ（分類・推奨
アクション提示）ロジックを追加した。改善提案フロー・運用規約は TASK-12.1-2（#80）で
[`docs/design/improvement-proposal-flow.md`](../docs/design/improvement-proposal-flow.md)・
[`.claude/rules/improvement-proposal.md`](../.claude/rules/improvement-proposal.md) として
整備済みである。本 README は各スクリプトの使い方・CI との対応関係を説明するに留める。
TASK-14.1（#39）で、CI 完遂判定基準（REQ-14）を branch protection に反映する
`setup-required-checks.sh` を追加した。TASK-14.3（#41）で、同スクリプトへ PR 必須化・
force push/削除禁止のルールを追加し、受け入れテスト `tests/run-review-gate-tests.sh` を
新設した（`docs/design/review-gate.md` 参照）。
TASK-12.2-1（#81）で、機能要求の実装にテスト追加が伴うことを機械チェックする
`feature-flow-check.sh` を追加した。フロー全体・運用規約は
[`docs/design/feature-modification-flow.md`](../docs/design/feature-modification-flow.md)・
[`.claude/rules/feature-modification.md`](../.claude/rules/feature-modification.md) を参照。
TASK-12.3-2（#84）で、対応可否自律判断ガードレール（TASK-12.3-1、#83、
`docs/design/feasibility-guardrail.md`）の判定記録バリデータ `feasibility-check.sh` と
セルフテスト `tests/run-guardrail-tests.sh` を追加した。
TASK-1.5（#14）で、`crates/routes`（`fandhe-backend-routes`）新設に伴い `server → routes → http::*`
の依存方向一方向性を CI 常設で機械検証する `dep-direction-check.sh` を追加した。
TASK-2.2（#19）で、プラグイン feature 無効時の依存・`unsafe`・コード 0 件を
cargo tree/geiger・バイナリサイズ・全構成ビルドで PASS/FAIL 判定する
`pay-for-what-you-use-check.sh` を追加した（`docs/design/pay-for-what-you-use-check.md`
参照）。
TASK-3.2（#31）で、「`gen-openapi` CLI 実行 → `openapi.json` 生成 → サーバー本体ビルド」の
2 段階ビルド順序をローカル・CI 双方から同一コマンドで再現する `openapi-two-stage.sh` を
追加した。
TASK-13.1（#49）で、新規プロトコル追加コミットの変更ファイルが拡張点（`Middleware` /
`UpgradeHandler` / `RequestGate`。`crates/core/src/server.rs` が直接呼ぶ）と
`crates/core/src/plugin.rs` の固定シーム（`try_handle_upgrade`・`try_intercept` など）へ
閉包しているかを機械判定する `extension-closure-check.sh` を追加した
（`docs/design/extension-closure-verification.md` に WebSocket/WebRTC/GraphQL 実例の
検証結果を記録）。
TASK-6.1（#54）で、`openapi-two-stage.sh` の後段として「`openapi.json` →
`openapi-typescript` → TS 型 → `tsc --noEmit`」の openapi-typescript 連携パイプラインを
ローカル・CI 双方から同一コマンドで再現する `openapi-ts.sh` を追加した
（`docs/design/openapi-typescript-pipeline.md` 参照。生成物・クライアントライブラリ本体は
`ts/` 配下、Rust 側依存には一切影響しない）。
TASK-6.2（#55）で、`openapi-ts.sh` の「`tsc --noEmit` が成功すること」だけでは検証
できない「生成型が実質的な制約として機能していること」を陰性対照として CI 常設化する
`openapi-ts-negative.sh`・受け入れテスト `accept/openapi-ts-accept.sh` を追加した
（`docs/design/openapi-typescript-pipeline.md` TASK-6.2 節・`docs/acceptance/
req6-typescript-types.md` 参照）。
イシュー #180 で、`.github/workflows/*.yml` の静的検証（式インジェクション・構文誤り・
`needs` 参照切れ等の検知）を CI 常設化する `actionlint.sh` を追加した（PR #98 以降
「actionlint 環境未導入のため未実施」と記録され続けていたゲートの解消）。
イシュー #221 で、`implement-issue-tree` ワークフローが作成する per-issue git worktree
（`.claude/worktrees/`）の残存棚卸し・退避・削除を行う `clean-worktrees.sh` を追加した
（親: #215、2026-07-19 時点で約 160 ディレクトリ・約 97GB の残存を確認）。
イシュー #371 で、`templates/*`・`examples/*` の standalone クレートを一時ディレクトリへ
コピーし `path` 依存を除去した上で crates.io 公開版のみで `cargo build` / `cargo test`
する `standalone-crates-io-check.sh` を追加した（「コピーすると壊れるテンプレート」の
すり抜け防止。独立 workflow `standalone-crates-io.yml` から呼ばれる）。
イシュー #238 で、NFR-8「AI 生成テストによる注入リグレッションの検知率が 90% 以上」の
実装フェーズ確定検証として、既知の破壊的変更を使い捨て `git worktree` へ注入し
既存テストスイート（clippy / cargo-nextest / doc test）の検知可否を計測する
`regression-injection-verify.sh` を追加した（実測結果は
`docs/reports/nfr8-injection-detection-verification.md`、
`scripts/accept/ai-autonomy-accept.sh` 基準 E-2 として台帳突合）。

## スクリプト一覧

| スクリプト | 用途 | CI との対応 |
|-----------|------|-------------|
| `dep-audit.sh` | 全 feature 構成で `cargo audit`（`audit-triage.sh` 経由）・`cargo deny check` を実行する依存監査 | `.github/workflows/ci.yml` の `dep-audit` ジョブから呼ばれる |
| `ci-cache-slim-target.sh` | ビルドキャッシュ保存前に target からワークスペース自身の成果物（lib・テスト・example・bin・incremental・`doc/`）を除き、第三者依存の成果物だけを残す（`--dry-run` あり） | `.github/workflows/ci.yml` のビルド系ジョブの `Slim cargo target for cache` ステップから呼ばれる（方針は `.claude/rules/ci.md`「キャッシュ方針」） |
| `ci-cache-prune-generations.sh` | main スコープの Actions キャッシュから、同じ `<family>-<OS>` のビルドキャッシュの旧世代を削除し最新 1 件だけを残す（`--dry-run` / `--input` あり） | `.github/workflows/cache-prune.yml`（main への push で起動した CI の完了後、`workflow_run`）から呼ばれる。セルフテストは `tests/run-ci-cache-tests.sh` |
| `openapi-two-stage.sh` | `gen-openapi` CLI（`fandhe-backend-plugin-openapi` の `gen-cli` feature）を `--check` 実行し `crates/plugin-openapi/openapi.json` の鮮度を検証してから `cargo build --workspace --all-features` を実行する（`--update` で in-place 再生成も可能） | `.github/workflows/ci.yml` の `openapi-two-stage` ジョブから呼ばれる |
| `dep-audit-refs.sh` | ルートの外の独立 workspace をすべて発見し、`cargo deny check` と `cargo audit` を実行する（`Cargo.lock` をコミットしていないものは作業ツリーの外で lock を生成して監査する。`--list-targets` で対象を列挙。設定は workspace 直下の `deny.toml`、無ければルートの `deny.toml`。ignore の正本は workspace 直下の `deny.toml` で `reason` 必須、ルートの ignore は独立 workspace の `cargo audit` に渡さない。解決できない `Cargo.toml`・`benches/` と `crates/http/fuzz` での `Cargo.lock` 欠落や発見 0 件・lock の生成失敗と、監査対象に入らない `Cargo.lock` がリポジトリ内にあるときは失敗。`--refs-root <dir>` で 1 件に絞れるが、指定できるのは `Cargo.lock` をコミットした workspace だけ） | `dep-audit.sh` と `dep-audit` ジョブの起票ステップから呼ばれる（#1584） |
| `audit-triage.sh` | `cargo audit --json` の指摘を「自動更新提案」「要エスカレーション」「情報（記録・監視）」に分類し、改善提案の必須 5 項目（背景・根拠データ／影響範囲／対応方針／検証方法／リスク、`docs/design/improvement-proposal-flow.md` 4 節、#226）を満たす形式で markdown レポートを生成する。`--input` が無いときは、ルートの `deny.toml` の ignore（`reason` 必須）を `cargo audit` に渡す | `dep-audit.sh` から呼ばれる。`dep-audit` ジョブは schedule / workflow_dispatch 実行時に限り、検知結果を Issue（`audit-triage` ラベル）として起票する |
| `unsafe-triage.sh` | workspace（`crates/*/` の `src`・`tests`・`examples`・`benches` と `build.rs`）の `unsafe` 使用数と `unsafe_code` の許可指定（`allow` / `expect`、`#![..]`・複数 lint 列挙・`cfg_attr` 内・複数行を含む）の数を `unsafe-baseline.json` と、公開 member から normal・build 辺で到達する依存 crate の `unsafe` 使用数（テキスト走査、`cargo fetch --locked` 後の依存ソースが対象）を `unsafe-deps-baseline.json` と比較し、増加・SAFETY コメント欠落を検知する。Cargo.lock を変える PR で依存の unsafe が増えたら同一 PR で `--update-baseline` を実行し差分をレビューに出す | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `dep-impact.sh` | feature 構成ごとの依存クレート数・リリースバイナリサイズ・`unsafe` 件数を計測し markdown 表を出力する | CI からは呼ばれない。plugin 追加 PR でのローカル実行を想定（`docs/dep-impact/README.md` 参照） |
| `coverage.sh` | コア（`fandhe-backend-core`・`fandhe-backend-http`。`axum-ref`・`fandhe-backend-plugin-*` は除外）の行カバレッジを計測し `--fail-under-lines 80` でゲートする | `.github/workflows/ci.yml` の `coverage` ジョブから呼ばれる |
| `accept-task-11-5.sh` | TASK-11.5（#37）受け入れテスト一式（カバレッジ・doc 網羅率・AGENTS.md 各節・CI タイムアウト・依存方向一方向性）を PASS/FAIL/PENDING で判定する | CI からは呼ばれない。TASK-11.5 系イシューのローカル受け入れ確認を想定 |
| `unbounded-limits-check.sh` | 公開クレートの非テストコードにある無制限値（`usize::MAX`・`Duration::MAX` 等）を検出する。許可リスト `unbounded-limits-allowlist.tsv`（理由必須・stale は失敗）。意味上の無制限（`0`=無制限・`None`・`saturating_*`）は検出しない | `ci.yml` の `limits-package-check` ジョブ |
| `package-contents-check.sh` | 公開クレートの `cargo package --list` に benches・spikes・fuzz 等が混入していないか検査する。計測用名のファイルは許可リスト `package-contents-allowlist.tsv`（理由必須）。ローカルの未コミット変更下では `PACKAGE_CONTENTS_ALLOW_DIRTY=1` | 同上 |
| `tests/run-unbounded-limits-tests.sh` / `tests/run-package-contents-tests.sh` | 上記 2 検査のセルフテスト（擬似入力で終了コードを検証） | 同上 |
| `unsafe-deps-baseline.json` | 依存 crate の unsafe 件数ベースライン（クレート名キー・複数版は合算、コミット対象） | `unsafe-triage.sh --update-baseline` で再生成する（crates のダウンロードが要る） |
| `core-no-default-features-test.sh` | `fandhe-backend-core` を `--no-default-features` で nextest 実行し、`#![cfg(not(feature = ...))]` の境界テスト 8 本が各 1 件以上実行されたことを期待リストと突き合わせて検査する（#1437）。件数表を出力する | `.github/workflows/ci.yml` の `test` ジョブから呼ばれる |
| `tests/run-core-no-default-features-tests.sh` | `core-no-default-features-test.sh` のセルフテスト（改名・追加・0 件・不明な引数、cargo 不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `unstable-feature-check.sh` | workspace member の実験 feature（`unstable-*`）が default・他 feature・依存宣言・dev-dependency から有効化されていないことを `cargo tree --format {f}` で検査する。0 件でも検査は実行し、判定不能は FAIL | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-unstable-feature-tests.sh` | `unstable-feature-check.sh` のセルフテスト（一時 workspace で漏れ 6 経路の陰性・陽性・壊れた manifest の fail-closed を検証、オフライン） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `unsafe-baseline.json` | `unsafe-triage.sh` のラチェット判定に使うクレート別ベースライン（コミット対象） | `unsafe-triage.sh --update-baseline` で再生成する |
| `tests/run-triage-tests.sh` | `audit-triage.sh` / `unsafe-triage.sh` / `dep-audit-refs.sh`（`dep-audit.sh` の通し実行を含む）のセルフテスト（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `feature-flow-check.sh` | 実装変更（`crates/<name>/src/**/*.rs`）に同一クレートのテスト追加が伴うことを検証する（機能改修フロー、REQ-12(b)） | CI からは呼ばれない（必須ゲート化は #82）。セルフテストのみ CI 化 |
| `tests/run-feature-flow-tests.sh` | `feature-flow-check.sh` のセルフテスト（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-result-schema-tests.sh` | 結果 JSON スキーマ v1（`benches/validate-result.sh`）のセルフテスト（陽性 3・陰性 26・前提エラー。イシュー #1079） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-infra-profile-collect-tests.sh` | `benches/infra/run.sh collect-profile`（raw の梱包・sha256/件数/tar 種別・パス照合・上書き拒否）のオフライン・セルフテスト（偽 gcloud。イシュー #1214） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-probe-null-tests.sh` | 上限プローブ（`benches/spikes/probe-null/run-probe.sh`）の `--render` / `--sanitize` のセルフテスト（fixture のみ、Linux・oha 不要。イシュー #1071） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-l1-profile-tests.sh` | L1 プロファイル（`benches/spikes/probe-null/classify-l1.sh`・`perf-fold.awk`）の分類・按分・畳み込み・保存済み folded の再分類モード（`PROFILE_RECLASSIFY`）のセルフテスト（手作りの folded 入力のみ、awk と jq だけで動く。イシュー #1101） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-loadgen-ceiling-tests.sh` | `benches/loadgen-ceiling.sh`（負荷生成機の天井較正、イシュー #1089）の入力検証・assemble・render のオフライン・セルフテスト（合成データ。oha・gcloud は使わない） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-infra-tests.sh` | `benches/infra/`（gcloud の 2 台構成作成・計測・削除）のオフライン・セルフテスト（gcloud スタブでの dry-run・trap 後始末・費用上限拒否。イシュー #1077） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-compare-gcp-tests.sh` | `benches/infra/compare-gcp.sh`（bench-compare の GCP 実行・履歴保存）のオフライン・セルフテスト（偽の gcloud・run.sh での後始末 4 経路・残存確認の失敗・匿名化検査。イシュー #1171） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-s3-handoff-tests.sh` | S3 の本番を複数の VM 実行に分ける道具（`benches/infra/run.sh` の detach / status / exec / put / get、`benches/spikes/zero-tax/s3/` の `s3-carry.sh`・`s3-vm.sh`・`s3-handoff.sh`、`s3-measure.sh --next-run`）のオフライン・セルフテスト（偽の gcloud で 3 つの VM を通す。イシュー #1196） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-s3-m5-smoke-tests.sh` | S3 の M5 だけの smoke（`benches/spikes/zero-tax/s3/m5-smoke.sh`）のオフライン・セルフテスト（偽の bench-reject で、子の条件が本番の M5 と同じこと・accept ループが worker でないサーバを止めること・70% 超のセッションを違反として残すことを検査。イシュー #1202） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-aa-mde-tests.sh` | `benches/aa-mde.sh` と `benches/lib/aa_mde.py` のオフライン・セルフテスト（合成データの解析・停止則・異常系・run/resume。イシュー #1073） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `bench-alarm-issue.sh` | 退行検知の警報（層 3・4）を、人を呼ばない issue として起票する。本文は固定の文面と `verdict.json` から検証した値（判定・理由コード・SHA・セル・指標・数値・履歴名）だけで組み立て、自由文は受け付けない。判定は FAIL・INCONCLUSIVE・BLOCKED・BUDGET（累積予算の超過）・CHANGEPOINT（履歴からの変化点。`--changepoint-file`、層 3 のみ、#1145）。タイトル `[層N/判定] 指標` の完全一致で重複を抑え、open の同名 issue があればコメントで追記する（既存警報は、状態ファイル（`BENCH_ALARM_STATE`、既定はリポジトリ外の `~/.local/state/fandhe-bench-alarm/issues.json`）に記録した番号を GET で確かめ、使えなければ REST の issue 一覧から探す。検索索引は使わない。`gh api --slurp` が要る（gh 2.106 で確認）。一覧の取得失敗・状態ファイルの破損・ロック待ちの超過では起票も追記もしない、#1291）。既定は表示のみで `--apply` のときだけ書き込む。`--recover` は BLOCKED の回復コメント（イシュー #1130） | CI からは呼ばれない。`benches/regress-dedicated.sh` から呼ばれる（手動実行） |
| `tests/run-bench-alarm-issue-tests.sh` | `bench-alarm-issue.sh` のオフライン・セルフテスト（偽の gh で起票・追記・dry-run・一覧取得失敗・索引に出ない既存警報への追記・状態ファイル経由の追記（一覧の反映前・closed・題名不一致・GET 失敗・破損・ロック・起票後の番号の読み取り失敗）・識別子の拒否を検査。状態ファイルは一時ディレクトリへ向ける。イシュー #1130） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-regress-dedicated-tests.sh` | `benches/regress-dedicated.sh`（層 3 の手動実行・履歴保存）と `benches/aa-mde.sh build-arms-commits` のオフライン・セルフテスト（偽の gcloud・run.sh・assemble・cargo で BLOCKED の各経路・計測後の判定と履歴保存・環境マニフェストの照合・`changepoint` サブコマンドと run 後段の配線を検査。イシュー #1130・#1145） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/test_bench_regression_judge.py` | `benches/lib/regression_judge.py`（層 3 の判定器）の単体テスト（合成データ、標準ライブラリのみ。イシュー #1130） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから `python3 -I` で呼ばれる |
| `tests/run-bench-aa-mde-2host-tests.sh` | `aa-mde.sh` の 2 台構成（serve/drive/assemble/build-arms）と `aa_mde_v2.py` のオフライン・セルフテスト（127.0.0.1 で実通信。イシュー #1090） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-baseline-tests.sh` | 2 台構成の計測・判定の道具（`benches/baseline-2host.sh`・`adr1-judge.sh`・`commit-compare.sh`・`alloc-compare.sh`・`pgo-bolt.sh` 等）のオフライン・セルフテスト。`tests/test_bench_*.py` などの単体検査と、計画表示・引数検査をまとめて実行する（偽の run.sh・perf を使い、gcloud・oha・実サーバは使わない。イシュー #1091） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/test_bench_adr1_judge.py`（`tests/run-bench-baseline-tests.sh` から呼ばれる） | `benches/lib/adr1_judge.py`（ADR-1 の 8.1 節の判定手順）のオフライン検査（合成ログで PASS / FAIL / BLOCKED の各分岐・除外理由・T の判定不能・入力不正・機密混入拒否。イシュー #1237） | `tests/run-bench-baseline-tests.sh` 経由で `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-world-fastest-spikes-tests.sh` | `benches/lib/world_fastest_spikes.py`（S1・S3 スパイク結果の集約・md 生成・未飽和の引用検査・パス検査）のセルフテスト（合成データとコミット済み JSON のみ。イシュー #1213・#1108） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-publish-audit-tests.sh` | `benches/publish-audit.sh`（公開前監査）の検出区分・許可リスト・fail-closed のセルフテスト（イシュー #1142） | CI からは呼ばれない（手動実行） |
| `tests/run-bench-reject-tests.sh` | `benches/bench-reject.sh`（M5 拒否経路ハーネス）の組み立て・ガード・softirq 計上の証拠読み取りのセルフテスト（計測・ビルド不要。イシュー #1086・#1204） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-ws-load-tests.sh` | `benches/bench-ws-load.sh`（WebSocket 負荷試験）の一度に接続する本数の決め方・警告・失敗の種類の記録・交互の測定順のセルフテスト（偽のサーバとクライアントを使い、計測・ビルドはしない。jq が必要。イシュー #1376） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-linger-probe-tests.sh` | `benches/bench-linger-probe.sh`（閉じる前の探り読みの計測）の窓の判定・集計の判定規則・セルごとの再開時の条件照合・環境記録の追記・計測の中断の記録・待ちの終わり方の記録・固定待ちの失敗・パラメータの下限・有効な窓が無い run の終了コードのセルフテスト（偽の oha を使い、中断のケースは curl・netstat・ss とサーバも、固定待ちの失敗のケースは sleep も偽物にする。計測はしない。jq・curl・rustc が必要。イシュー #1495） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-band-majority-tests.sh` | `benches/lib/common.sh` の p95 の 3 帯域判定と `benches/lib/exclusive.sh` の一次判定の多数決のセルフテスト（判定ロジックだけ。イシュー #614） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-open-loop-tests.sh` | `benches/lib/open-loop.sh`（開ループ計測の純粋なロジック）のセルフテスト（イシュー #1084） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-bench-accept-ab-tests.sh` | `benches/spikes/accept-ab` の集計と引数のガードのセルフテスト（計測はしない。イシュー #1203） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-merge-blocks-tests.sh` | `benches/reports/data/issue1090-w2-pinned/merge-blocks.py`（2 つの run-dir の連結）が BLOCKED の件数を合算して残すことのセルフテスト（コミット済みデータだけを使う。jq・python3 が必要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `setup-required-checks.sh` | default branch の repository ruleset に `ci-complete` required status check・PR 必須化・force push/削除禁止を設定する | CI からは呼ばれない。管理者権限を持つ人間・CI 管理者がローカルで 1 回実行する運用（`docs/design/ci-completion-criteria.md`・`docs/design/review-gate.md` 参照） |
| `tests/run-review-gate-tests.sh` | レビューゲート運用（TASK-14.3）の受け入れテスト。`--offline` は lint 表・ci.yml 構成の存在確認のみ（CI 常設）、既定モードは deny lint 検出・ruleset 検証を含むフル層（受け入れ実施時に手動/任意実行） | `--offline` は `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `fuzz.sh` | `crates/http/fuzz`・`crates/plugin-jwt/fuzz`（cargo-fuzz、pinned nightly）の全 fuzz target を実行する。`--max-total-time` で 1 target あたりの実行秒数を切り替え、`--list` で target 名のみ列挙し、`--discard-new-inputs` でコーパスへの追記を止める。コミット済みの `crates/http/fuzz/Cargo.lock` が `Cargo.toml` とずれていれば、始める前に失敗する（TASK-15.3-1、#87） | `.github/workflows/ci.yml` の `fuzz-smoke` ジョブから `--max-total-time 60` で呼ばれる |
| `webrtc-e2e.sh` | `crates/plugin-webrtc/tests-e2e`（root workspace から exclude 済みの standalone crate）で `RebindHandle::rebind` の実接続 force-close e2e テストを `cargo test` 実行する（stable のみ、追加ツール不要、イシュー #507） | `.github/workflows/ci.yml` の `webrtc-e2e` ジョブから呼ばれる |
| `doc-examples-check.sh` | `docs/guide`・`docs/api` の Rust のコード例を独立クレート `tools/doc-examples` でコンパイル検査する（`rust` は実行（`Wrap::ITEMS` の例はコンパイルのみ）、`rust,no_run` はコンパイルのみ。登録のない例・理由のない除外はビルドエラー、イシュー #1444） | `.github/workflows/ci.yml` の `doc` ジョブから呼ばれる（schedule を除く） |
| `feasibility-check.sh` | 対応可否自律判断ガードレール（`docs/design/feasibility-guardrail.md`）の判定記録（markdown）を検証する。`--template` は規約準拠のテンプレートを標準出力、`--input <record.md>` は形式・必須項目・fail-closed 原則を検証する | CI からは呼ばれない。判定記録の作成・着手前確認をエージェント・人間がローカルで実行する運用（`.claude/rules/feasibility-guardrail.md` 参照） |
| `tests/run-guardrail-tests.sh` | `feasibility-check.sh` のセルフテスト（PoC-9 T-11〜T-15 判定例 fixture・正常系・異常系、ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `dep-direction-check.sh` | `server → routes → http::*` の依存方向一方向性を (1) `cargo metadata` 依存エッジのホワイトリスト照合・循環検出、(2) core/routes/http の `src/lib.rs` 依存方向宣言の存在確認、(3) routes・http のプラグイン固有シンボル非依存 grep の 3 段で機械検証する（TASK-1.5、#14）。`--metadata-file <path>` で `cargo metadata` の代わりに JSON を注入できる（セルフテスト用） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-dep-direction-tests.sh` | `dep-direction-check.sh` のセルフテスト。`tests/fixtures/dep-direction/*.json` を注入し正常グラフ・逆方向エッジ（循環）・コア→プラグイン依存（ホワイトリスト違反）・dev-dependency 除外を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `pay-for-what-you-use-check.sh` | プラグイン feature 無効時の依存・`unsafe`・コードが 0 件であることを (a) feature 動的列挙 (b) `cargo tree` (c) `cargo geiger` (d) バイナリサイズ・シンボル表 (e) 全構成ビルド の 5 段で PASS/FAIL 判定する（TASK-2.2、#19）。`--metadata-file`/`--tree-negative-file`/`--tree-positive-dir`/`--geiger-packages-file`/`--size-negative`/`--size-positive`/`--symbols-file`/`--skip-build-steps` でセルフテスト用の実データ注入・実ビルド回避ができる。環境変数 `PFWU_GEIGER_CMD`（geiger コマンド差し替え）・`PFWU_GEIGER_RETRY_WAIT`（リトライバックオフ基準秒、既定 5）で (c) のリトライ経路をセルフテストから検証できる（#212） | `.github/workflows/ci.yml` の `pay-for-what-you-use` ジョブから呼ばれる |
| `tests/run-pay-for-what-you-use-tests.sh` | `pay-for-what-you-use-check.sh` のセルフテスト。`tests/fixtures/pay-for-what-you-use/*` を注入し (a)〜(d) の判定ロジック（列挙 0 件・命名規約違反・依存漏れ・配線切れ・他プラグイン混入・geiger 漏れ・サイズ逆転・シンボル混入）に加え、モック geiger による (c) のリトライ経路（回復・全失敗 fail-closed）を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `third-party-verify.sh` | TASK-12.4-1（#85）第三者検証ハーネス。被験 AI（別セッション・別モデル）が実装した使い捨て worktree に対し `fmt --check` / `clippy -D warnings` / `cargo nextest run --profile ci` + `cargo test --doc` を実行し PASS/FAIL/PENDING を判定する | CI からは呼ばれない。TASK-12.4-1 の完遂率再測定を実施する際にローカルで呼び出す運用（`docs/design/third-party-verification.md` 参照） |
| `tests/run-third-party-verify-tests.sh` | `third-party-verify.sh` のセルフテスト。`--offline` は引数検証と worktree 判定（メイン working copy・独立した clone 等の拒否と worktree の受け入れ）を使い捨てリポジトリと偽の `cargo` で確認する（cargo ビルド不要）。既定モードは、加えて fixture worktree で PASS/FAIL 検出まで確認するフル層 | `--offline` は `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる。フル層は cargo ビルドを伴い時間を要するため CI からは呼ばれない |
| `third-party-feasibility-verify.sh` | 可否判定正解率の第三者再検証（TASK-12.4-2、#86。TASK-12.6、#47 で「条件付き可」対応・`--task-ids` オプションへ拡張）の機械採点ハーネス。タスク定義（正解ラベル）と被験 AI の判定記録を突き合わせ、正解率・誤判定による破壊・判断根拠提示割合を算出する | CI からは呼ばれない。人間が実測定時にローカル/手動実行する（`docs/design/third-party-feasibility-verification.md`・`docs/design/gray-zone-feasibility-verification.md` 参照） |
| `tests/run-third-party-feasibility-tests.sh` | `third-party-feasibility-verify.sh` のセルフテスト（ネットワーク・cargo ビルド不要、合成 fixture で採点ロジックのみを検証。TASK-12.6、#47 で「条件付き可」系アサーションを追加） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `third-party-stability-aggregate.sh` | 複数回試行の安定性確認（TASK-12.5、#46）の試行横断集計ハーネス。トライアルサマリファイル（`--trial <label>:<file>` または `--trials-dir <dir>`）を突き合わせ、指標×試行の表・min/max/レンジ・平均・REQ-12 閾値充足を算出する | CI からは呼ばれない。試行 2・3 の実測定完了後にローカルで呼び出す運用（`docs/design/multi-trial-stability-verification.md` 参照） |
| `tests/run-third-party-stability-tests.sh` | `third-party-stability-aggregate.sh` のセルフテスト（ネットワーク・cargo ビルド不要、合成 fixture で正常系・閾値未達検知・破壊検知・不正入力 fail-closed を検証） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `extension-closure-check.sh` | 変更ファイル一覧を A（プラグインクレート内）/ B（コア側許容シーム）/ C（テスト）/ D（ドキュメント・運用）/ E（違反）の 4+1 カテゴリに分類し、E が 1 件でもあれば FAIL（拡張点への閉包違反）とする。`--commit <sha>`（`git diff-tree` で変更ファイル取得）または `--files-from <file>`（セルフテスト用注入口）を指定する（TASK-13.1、#49） | `scripts/extension-closure-gate.sh`（下記）から呼ばれる。人間が実コミット検証で直接実行することも可能（TASK-13.2/#50 で `.github/workflows/ci.yml` の `fetch-depth: 0` により shallow clone 制約を解消） |
| `tests/run-extension-closure-tests.sh` | `extension-closure-check.sh` のセルフテスト。`tests/fixtures/extension-closure/*.txt` を注入し閉包（PASS）・`crates/http`/`crates/routes` 混入（FAIL）・空リスト/不正入力（フェイルクローズ）を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `extension-closure-gate.sh` | 拡張点への変更影響範囲閉包 PR ゲート（TASK-13.2、#50、`docs/design/dependency-graph-contract.md` 4 節）。`crates/plugin-*` / `crates/core/src/plugin.rs` を含まない差分は SKIP、含む差分は `extension-closure-check.sh` で閉包判定し、E ファイルがあれば `docs/design/*.md` への理由記載の有無を照合する（記載済みなら WARN 付き PASS、未記載なら FAIL）。`--base <ref>`（CI）または `--files-from <file>`（セルフテスト用注入口） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから `pull_request` イベント時のみ呼ばれる |
| `tests/run-extension-closure-gate-tests.sh` | `extension-closure-gate.sh` のセルフテスト。`tests/fixtures/extension-closure-gate/*.txt` を注入し SKIP/PASS/理由明記済み WARN-PASS/FAIL・フェイルクローズ挙動（不正 ref・引数欠落等）を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `openapi-ts.sh` | `gen-openapi --check`（stage 1）→ `npm ci --ignore-scripts` + `openapi-typescript` による `ts/src/generated/schema.d.ts` 鮮度検証（stage 2）→ `tsc --noEmit`（stage 3）の openapi-typescript 連携パイプラインを検証する（TASK-6.1、#54）。`--update` で `openapi.json`・`schema.d.ts` を in-place 再生成できる。node/npm 未導入時は自動ダウンロードせず導入コマンドを案内して非 0 終了する | `.github/workflows/ci.yml` の `openapi-ts` ジョブから呼ばれる |
| `tests/run-openapi-ts-tests.sh` | `openapi-ts.sh` のセルフテスト。`tests/fixtures/openapi-ts/*` を注入し引数検証・`schema.d.ts` diff 鮮度判定・node/npm 不在時の fail-closed 挙動・CI ジョブ存在確認を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `openapi-ts-negative.sh` | `openapi-ts.sh` の陰性対照（意図的な型不一致が `tsc --noEmit` のエラーとして検出されること）を検証する（TASK-6.2、#55）。N1: `ts/src/negative/type-mismatch.ts`（4 類型）を `tsc --noEmit -p tsconfig.negative.json` にかけ期待 TS エラーコードを確認、N2: `openapi.json` の一時コピーへ型不一致を注入し一時ディレクトリで `schema.d.ts` を再生成して既存 `usage.ts` の型検査失敗を確認する。同一実行内の陽性対照成功も前提条件とする fail-closed 判定（`docs/design/openapi-typescript-pipeline.md` 参照） | `.github/workflows/ci.yml` の `openapi-ts` ジョブから呼ばれる |
| `tests/run-openapi-ts-negative-tests.sh` | `openapi-ts-negative.sh` のセルフテスト。`tests/fixtures/openapi-ts-negative/*` を注入し引数検証・node/npm 不在時の fail-closed 挙動・N1/N2 の期待エラーコード判定ロジック・discrimination（誤った理由での失敗を PASS と誤認しないこと）・CI ステップ存在確認を検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-core-deps-unsafe-audit-tests.sh` | `accept/core-deps-unsafe-audit.sh --static` のセルフテスト（実物の写しに違反を注入し、unsafe・行数の上限・コアループの feature 分岐・プラグイン依存が FAIL することを、導入済みの awk すべてで確かめる。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-openapi-accept-tests.sh` | `accept/openapi-accept.sh` のセルフテスト（CI ジョブの存在確認・性能レポートの判定行・NFR-6 の判定・PASS/FAIL/SKIP と終了コードの対応。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-hub-wiring-accept-tests.sh` | `accept/hub-wiring-accept.sh` のセルフテスト（マーカー区間の行数集計・削減率・手書き配線シンボルの検出。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-jwt-verify-accept-tests.sh` | `accept/jwt-verify-accept.sh` のセルフテスト（`accept/lib/jwt-verify-checks.sh` の判定関数（禁止 I/O・依存の許可リスト等）の陽性・陰性。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-plugin-mechanism-accept-tests.sh` | `accept/plugin-mechanism-accept.sh` のセルフテスト（性能レポートの結論から総合判定を取り出す awk。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-webrtc-accept-tests.sh` | `accept/webrtc-accept.sh` のセルフテスト（NFR-6 の判定帯と、依存除外・unsafe の判定（`accept/lib/plugin-accept-checks.sh`）・本体の配線。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-graphql-accept-tests.sh` | `accept/graphql-accept.sh` のセルフテスト（依存除外・unsafe・応答の判定（`accept/lib/plugin-accept-checks.sh`）と本体の配線。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-websocket-accept-tests.sh` | `accept/websocket-accept.sh` のセルフテスト（依存除外・unsafe・レイテンシの RESULT_JSON の判定（`accept/lib/plugin-accept-checks.sh`、jq が必要）と本体の配線。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-ai-autonomy-accept-tests.sh` | `accept/ai-autonomy-accept.sh` のセルフテスト（台帳の解析・fail-closed・SKIP と FAIL の切り分けと、実データでの完走。ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `actionlint.sh` | `.github/workflows/*.yml` を actionlint（+ shellcheck 統合）で静的検証する。式インジェクション（OWASP A03）・構文誤り・`needs` 参照切れ等のワークフロー変更退行を検知する（イシュー #180）。引数指定時はそのファイルのみ検証する（セルフテスト・陰性対照用） | `.github/workflows/ci.yml` の `actionlint` ジョブから呼ばれる |
| `tests/run-env-manifest-tests.sh` | `benches/lib/env-manifest.sh`・`benches/noise-controls.sh` のセルフテスト（fixture の sysfs/proc、JSON 妥当性・取得不可の理由・引数検証・dry-run 無変更） | `.github/workflows/ci.yml` の `actionlint` ジョブから呼ばれる（shellcheck も同ジョブ） |
| `tests/run-actionlint-tests.sh` | `actionlint.sh` のセルフテスト。actionlint 不在時の fail-closed（exit 2・導入案内）、`tests/fixtures/actionlint/broken-workflow.yml`（`runs-on` 欠落・`needs` 参照切れ）を明示ファイル引数で検査する陰性対照（discrimination）、`.github/actionlint.yaml` が許可する単独の `runs-on: gha-light-public` は通り未知のラベルは拒否されること（`light-public-label.yml`・`unknown-runner-label.yml`）、ci.yml への `actionlint` ジョブ・`ci-complete` needs 登録の存在確認を検証する | `.github/workflows/ci.yml` の `actionlint` ジョブから呼ばれる |
| `clean-worktrees.sh` | `.claude/worktrees/` 配下を「登録済み（`git worktree list --porcelain`、clean/dirty/locked）」「孤児（登録簿に存在しないが実在するディレクトリ）」に分類し棚卸し表を出力する。既定 dry-run、`--apply` で孤児のみ退避（`_/worktree-salvage/<dirname>.tar.gz`、`--no-salvage` でスキップ可）・削除・`git worktree prune` を実行する（イシュー #221） | CI からは呼ばれない（本体はディスク一括削除を伴うため self-hosted runner の負荷対象外）。セルフテストのみ CI 化 |
| `regression-injection-verify.sh` | NFR-8「注入リグレッション検知率 90% 以上」の実装フェーズ確定検証ハーネス（#238）。`docs/reports/nfr8-injection-patches/R-*.diff`（既知の破壊的変更 12 件、`docs/reports/nfr8-injection-case-definitions.md` で選定根拠を確定）を使い捨て `git worktree` へ 1 件ずつ適用し、対象クレートで clippy / cargo-nextest / doc test（core は `--no-default-features` の nextest も）を実行して検知可否を判定する（パッチを当てた後に試験をビルドできないケースは検知に数えずエラーにする）。`metric=injection_detection_rate pass=.. fail=.. pending=0 total=..` 形式のサマリを出力し、検知率 90% 未満またはエラーのケースがあれば非 0 終了する（フェイルクローズ）。`--check-apply` は、パッチが今の作業ツリーに当たるかだけをビルドなしで調べる（1 本でも当たらない、または 0 本なら非 0。既定の置き場では R-01〜R-12 がそろっていることも確かめる） | 計測は CI には常設追加しない（重量ビルドを 12 回伴うため。self-hosted runner の負荷抑制規約、`.claude/rules/ci.md`）。手動で実行し結果をレポートへ記録する。`--check-apply` は `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-regression-injection-tests.sh` | `regression-injection-verify.sh` のセルフテスト。`tests/fixtures/regression-injection/stub-gate.sh` を `--gate-cmd` 注入し、cargo 非依存で検知率集計・閾値判定・タイムアウト扱い・パッチ適用失敗・ビルド失敗（時間切れを含む）のフェイルクローズと、`--check-apply` の成否を検証する（実際の検知率実測とは別物。本体の実測は上記コマンドを直接実行する） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-clean-worktrees-tests.sh` | `clean-worktrees.sh` のセルフテスト（一時 git リポジトリで登録済み clean/dirty・孤児を再現、ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-accept-clean-worktree-tests.sh` | 受け入れ検証（`accept/openapi-ts-accept.sh`・`accept/dep-audit-accept.sh`・`accept/jwt-verify-accept.sh`）と `fuzz.sh --discard-new-inputs` が、成功・失敗・中断のどの場合も作業ツリーを変えないこと、固定した `Cargo.lock` がずれていれば `fuzz.sh` が開始前に止まることのセルフテスト（一時 git リポジトリと偽の cargo・npm、ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `standalone-crates-io-check.sh` | `templates/*`・`examples/*` の standalone クレートを一時ディレクトリへコピーし、`, path = "../../crates/..."` 指定を除去して crates.io 公開版のみで `cargo build` / `cargo test` を実行する（イシュー #371）。対象検出 0 件・path 除去 0 件・除去後の path 残存・1 クレートでも FAIL、のいずれも非 0 終了（フェイルクローズ）。最初に `examples/README.md` の版の記載と `templates/*`・`examples/*` の `Cargo.toml` の版を照合し、`templates/*` の各ディレクトリに空でない `AGENTS.md` があることを確かめる。`--versions-only` はこの 2 つだけを行う | `.github/workflows/standalone-crates-io.yml`（独立 workflow）から呼ばれる。paths フィルタ付き pull_request + 週次 schedule（土曜 02:00 UTC）+ workflow_dispatch。`ci-complete` のゲート対象外。`--versions-only` は `ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `tests/run-standalone-crates-io-tests.sh` | `standalone-crates-io-check.sh --versions-only`（版の照合と `AGENTS.md` の検査）のセルフテスト。一時ディレクトリのフィクスチャで一致・不一致・サンプル間の不揃い・記載 0 件・`AGENTS.md` の欠落と空・引数の誤りを検証する（ネットワーク・cargo ビルド不要） | `.github/workflows/ci.yml` の `unsafe-triage` ジョブから呼ばれる |
| `standalone-path-deps-check.sh` | `templates/*`・`examples/*` を `path` 依存のまま `cargo test` する（イシュー #1438）。解決された `fandhe-backend-*` が `crates/` 配下の path 依存であることも検査し、対象 0 件・path 依存でない・テスト失敗は非 0 終了（SKIP なし） | `ci.yml` の `standalone-path-deps` ジョブ |
| `tests/run-standalone-path-deps-tests.sh` | `standalone-path-deps-check.sh` のセルフテスト（偽の `cargo` で path 依存の検査・テスト失敗・対象 0 件、`examples/README.md` との同期。ビルド・ネットワーク不要） | `ci.yml` の `unsafe-triage` ジョブから呼ばれる |

## 前提ツール

いずれのスクリプトも前提ツールを自動ダウンロードしない（`.claude/rules/security.md`・
`benches/` と同じ方針）。冒頭で存在検査を行い、見つからない場合は導入コマンドを案内して
終了する。

| ツール | 用途 | 導入コマンド |
|--------|------|-------------|
| `cargo-deny` | ライセンス・出所・重複バージョン監査 | `cargo install --locked cargo-deny@0.19.8` |
| `cargo-audit` | RustSec advisory DB による既知脆弱性検知 | `cargo install --locked cargo-audit@0.22.2` |
| `jq` | `cargo metadata`・`cargo audit --json` の JSON 解析（`audit-triage.sh`・`unsafe-triage.sh` も使用）・`setup-required-checks.sh` の ruleset ペイロード生成 | OS のパッケージマネージャ（例: `apt install jq`） |
| `python3` 3.11 以上（`dep-audit.sh`・`audit-triage.sh`（`--input` なし）・`dep-audit-refs.sh`） | `deny.toml` の advisories ignore の読み取り（標準ライブラリの `tomllib`。ignore が空でも必要） | OS のパッケージマネージャまたは https://www.python.org/downloads/ |
| `python3` + `jsonschema==4.26.0`（`benches/validate-result.sh` のみ） | 結果 JSON のスキーマ検証。未導入は exit 2 | `python3 -m pip install --user "jsonschema==4.26.0"` |
| `cargo-geiger`（`dep-impact.sh` のみ、任意） | `unsafe` 件数の計測 | `cargo install --locked cargo-geiger` |
| `cargo-geiger@0.13.0`（`pay-for-what-you-use-check.sh` のみ、必須） | 無効構成の依存グラフに `unsafe` 計上対象のプラグインクレートが含まれないことを検証するゲート。`dep-impact.sh` と異なり未導入・実行失敗は FAIL（フェイルクローズ） | `cargo install --locked cargo-geiger@0.13.0` |
| `cargo-llvm-cov`（`coverage.sh` のみ） | LLVM source-based coverage 計測 | `cargo install --locked cargo-llvm-cov@0.8.7` |
| `llvm-tools-preview`（`coverage.sh` のみ、rustup component） | `cargo-llvm-cov` の instrumented coverage に必要 | `rustup component add llvm-tools-preview` |
| `gh`（`setup-required-checks.sh`・`tests/run-review-gate-tests.sh` のフル層 ruleset 検証） | repository ruleset API 呼び出し（`gh auth login` 済みの認証を利用） | https://cli.github.com/ |
| `cargo-fuzz`（`fuzz.sh` のみ） | libFuzzer ベースの fuzz 実行 | `cargo install --locked cargo-fuzz@0.13.2` |
| nightly ツールチェーン（`fuzz.sh` のみ。`fuzz.sh` の `PINNED_NIGHTLY` が単一真実源） | サニタイザ計装ビルドに必要（`rust-toolchain.toml` の既定 stable は変更しない） | `rustup toolchain install <PINNED_NIGHTLY> --profile minimal` |
| C コンパイラ（`fuzz.sh` のみ） | `libfuzzer-sys` の C++ ランタイムビルドに必要 | OS のパッケージマネージャ（例: `apt install build-essential`） |
| Node.js（`openapi-ts.sh` のみ、`ts/package.json` の `volta`/`engines` フィールドが単一真実源。動作確認済み: 24.13.0） | `openapi-typescript`・`tsc` の実行に必要 | `curl https://get.volta.sh \| bash && volta install node@24.13.0 npm@11.6.2` |
| npm（`openapi-ts.sh` のみ、動作確認済み: 11.6.2） | `ts/` の依存インストール（`npm ci --ignore-scripts`）・スクリプト実行 | Node.js（volta）に同梱 |
| `actionlint`（`actionlint.sh` のみ、`actionlint.sh` の `ACTIONLINT_VERSION`/`ACTIONLINT_SHA256_LINUX_AMD64` が単一真実源。動作確認済み: 1.7.12） | `.github/workflows/*.yml` の静的検証（式インジェクション・構文誤り・`needs` 参照切れ等）。Go 製単一バイナリで `cargo install` 不可 | GitHub Releases から SHA256 検証込みで導入（`scripts/actionlint.sh` 未導入時のエラーメッセージにコマンド例あり。`ci.yml` の `actionlint` ジョブと同一手順） |
| `shellcheck`（`actionlint.sh` のみ、任意。未導入時は actionlint の `run:` ブロック検査が縮退する WARN のみ。動作確認済み: 0.11.0） | actionlint の `run:` ブロック shellcheck 統合 | OS のパッケージマネージャ（例: `apt install shellcheck`） |
| `cargo`（`standalone-crates-io-check.sh`。他スクリプトでも暗黙の前提だが、本スクリプトは Rust ツールチェーン以外の追加ツールを要さないため明示する） | standalone クレートの `cargo build` / `cargo test`（crates.io レジストリ解決） | rustup（https://rustup.rs/）でツールチェーンを導入 |

## `setup-required-checks.sh` — main-protection ruleset の定義・適用・差分検出（#693）

```bash
bash scripts/setup-required-checks.sh --print-desired  # 定義（正規化 JSON）を表示（gh 不要）
bash scripts/setup-required-checks.sh --check          # live との差分を表示するだけ（書き込みなし）
bash scripts/setup-required-checks.sh                   # apply（差分がある場合のみ PUT/POST、admin 権限要）
bash scripts/setup-required-checks.sh --help
```

- 対象は default branch（`~DEFAULT_BRANCH`）を保護する repository ruleset
  **`main-protection`**。イシュー #693 以前はスクリプトの宛先が存在しない
  `main-required-checks` になっており、実際の保護（`main-protection`、required status
  check 25 件（#693 時点。現行は 19 件）・`required_review_thread_resolution: true`・squash マージのみ・
  `bypass_actors` 空）とは別の ruleset を作ってしまう不整合があった。#693 で
  `main-protection` を正としてその全構成を定義に持つよう改めた。
- **終了コード**: `0` = 一致（apply なら適用済みか変更不要）、`1` = 差分あり（`--check`
  時。存在しない ruleset を含む）、`2` = 前提エラー（gh/jq 不在・認証失敗・API エラー・
  同名 ruleset の重複・不明な引数）。`--check` は書き込みを一切行わない。
- **apply（既定・引数なし）**: 差分がある場合のみ PUT/POST する（冪等）。同名 ruleset が
  無い場合は、default branch に既に何らかの branch ruleset が適用されていないかを
  確認してから POST し、2 つ目の ruleset を誤って作らないようにする。リポジトリ管理者
  権限が無いトークンで実行すると 403 で失敗する。その場合は本スクリプトを握りつぶさず、
  権限を持つ人間が手動実行する。
- **ジョブ名を変えるときの運用**（`docs/design/review-gate.md` §2.1 参照）: (1) ci.yml
  等のジョブ名変更と本スクリプトの required contexts 定義の変更を同じ PR で行う、
  (2) 管理者が `--check` を実行し旧名の削除・新名の追加だけが差分に出ることを確認する、
  (3) マージ直前に管理者が apply する（旧名が required のままだと PR がマージできなく
  なる。#679/PR #685 で実際に発生した事例）。**このとき通常の default branch（`main`）
  checkout ではまだ旧 context 定義のスクリプトしか手元になく、解消したいマージ不能状態
  を解消できない。新 context 定義を含む PR head 側のスクリプトを明示的に使う**（(4)
  マージ後に `--check` が exit 0 になることを確認する。この時点は `main` checkout で
  よい）。

## `tests/run-setup-required-checks-tests.sh` — main-protection 定義のオフラインセルフテスト（#693）

```bash
bash scripts/tests/run-setup-required-checks-tests.sh
```

- `fixtures/setup-required-checks/gh` スタブ（live の `main-protection` スナップショット
  を返す）を PATH に差し込み、`setup-required-checks.sh --check` の差分検出・終了コードを
  17 ケース（一致・順序入れ替え許容・required context の追加/削除/integration_id 変更・
  `pull_request` パラメータ改変・`bypass_actors` 追加・対象ブランチ誤り・ruleset 不在/
  重複・API エラー・`--print-desired` の内容一致・不明引数）で検証する。ネットワーク・gh
  認証は不要で、`ci.yml` の `unsafe-triage` ジョブから常時呼ばれる。
- 末尾でスタブの呼び出しログに書き込み系メソッド（PUT/POST/PATCH/DELETE）が 1 件も
  無いことを確認し、テスト自体が live へ書き込まないことを機械的に保証する。

## `tests/run-review-gate-tests.sh` — レビューゲート運用の受け入れテスト（TASK-14.3、#41）

```bash
bash scripts/tests/run-review-gate-tests.sh --offline  # CI 常設・軽量（ネットワーク/cargo 不要）
bash scripts/tests/run-review-gate-tests.sh            # フル層（受け入れ実施時に手動/任意実行）
```

- `--offline`: `Cargo.toml` の `[workspace.lints.clippy]`/`[workspace.lints.rust]` の
  lint 表と `.github/workflows/ci.yml` の `ci-complete` 集約構成が退行していないかを
  静的に確認する。`unsafe-triage` ジョブから常時呼ばれる。
- フル層（既定）: 上記に加えて (1) `git archive HEAD` による一時複製へ PoC-9 模擬パターンを
  注入し `cargo clippy` が `uninit_vec` で失敗し `#[allow]` 変種が `E0453` で失敗することを
  確認する deny lint 検出テスト、(2) `setup-required-checks.sh --check` を実行して
  `main-protection` ruleset が live の定義と一致することを確認し、`gh api` で ruleset が
  実際にデフォルトブランチへ適用されていることを確認する ruleset 検証テストを実行する
  （ruleset の内容照合そのものは #693 で `setup-required-checks.sh --check` に一本化した。
  オフラインのケース網羅は `tests/run-setup-required-checks-tests.sh` が担う）。
  いずれもリポジトリの作業ツリー・共有設定を変更しない読み取り専用テストである。
- 詳細（レビューゲートの定義・受け入れテストの設計判断・実施記録）は
  `docs/design/review-gate.md` を参照。

## `dep-audit.sh` — 依存監査

```bash
bash scripts/dep-audit.sh
```

- ルートの外の独立 workspace は末尾で `dep-audit-refs.sh` が監査する。足した workspace は登録しなくても対象になる。
  配布スキルのサンプル（`.agents/`）だけは見ない。
  - `benches/` 以下・`crates/http/fuzz`（`AUDIT_ROOTS`）: コミット済みの `Cargo.lock` を監査する。lock は書き換えず、
    脆弱性・lock の欠落・読み取り不能のどれでも失敗する。
  - それ以外（`examples/`・`templates/`・`tools/doc-examples`・`crates/plugin-jwt/fuzz`・`crates/plugin-webrtc/tests-e2e`）:
    lock はコミットしない。`Cargo.toml` と `*.rs` を一時ディレクトリへ写し、毎回最新の互換版で lock を生成して監査する。
    作業ツリーには何も残さず、手元にある無視ファイルの `Cargo.lock` は読みも書きもしない。
  - lock を生成する workspace の指摘も PR を失敗させる。依存を変えていない PR が、新しい版や勧告で失敗することがある。
    直すときは `Cargo.toml` の版の要求を変える。受容するときは workspace 直下の `deny.toml` に `reason` 付きで書く。
    `templates/app/deny.toml` は利用者の写しにも入るため、ignore を足すかは特に慎重に判断する。
- `AUDIT_ROOTS` の外に `Cargo.lock` をコミットする（またはコミットできる状態で置く）と失敗する。コミットするなら
  `AUDIT_ROOTS` に加える。コミット済みの lock は `.gitignore` に書いても検査から外れない。
- 指摘の例外を書く場所は `deny.toml` だけ（ルートはルートの `deny.toml`、独立 workspace はその直下の `deny.toml`。
  どちらも `{ id = "RUSTSEC-YYYY-NNNN", reason = "..." }` の形で、理由が必須）。
  - ルートの ignore は `cargo deny check` と、ルートの lock の `cargo audit`（`audit-triage.sh`）の両方に効く。
  - 独立 workspace の `cargo audit` には渡さない。同じ指摘を受容する独立 workspace は、直下の `deny.toml` が別に要る。
    新設するときは `run-triage-tests.sh` の「専用の deny.toml を持つ workspace」の一覧も更新する。
  - 専用の `deny.toml` が無い独立 workspace の `cargo deny check` はルートの `deny.toml` を使うため、
    そこではルートの ignore が `cargo deny check` にだけ効く。
- `cargo audit` の設定ファイル（`.cargo/audit.toml` か `$CARGO_HOME/audit.toml`）があると、
  記録を残さずに指摘を消せるため、中身を問わず監査は失敗する。手元で `$CARGO_HOME/audit.toml` を使っている場合は、
  退避するか別の `CARGO_HOME` を指定して実行する。`cargo audit` は必ず `lib/cargo-audit.sh` の `run_cargo_audit` から呼ぶ。

- `cargo audit`（`audit-triage.sh` 経由）: コミット済みのルートの `Cargo.lock`（無い checkout に
  限り実行前に `cargo generate-lockfile` で生成）を対象に 1 回実行する。lock があれば先に
  `cargo metadata --locked` で `Cargo.toml` との一致を確かめ、食い違えば失敗する（lock の更新漏れを PR で止める）。`Cargo.lock` は
  feature 構成に関わらず workspace 全クレートの依存を解決した結果であるため、1 回の
  実行で全 feature 構成の依存をカバーできる。
- `cargo deny check`: `--no-default-features` / default / 各 feature 単体 /
  `--all-features` の構成ごとに実行する。feature 一覧は `cargo metadata --no-deps` から
  動的に列挙するため、`crates/plugin-*`（TASK-2.1 以降）で feature が増えても本スクリプト
  ・`ci.yml` の変更なしに監査対象へ自動的に加わる。
  - 実装メモ: `cargo deny check` 自体には `--features` 系の CLI フラグが存在しない
    （feature 構成は `deny.toml` の `[graph]` セクションでのみ制御される）。本スクリプトは
    `cargo metadata --format-version 1 <feature フラグ>` で構成ごとの依存グラフ JSON を
    生成し、`cargo deny check --metadata-path <json>` に渡すことで `deny.toml` を書き換え
    ずに構成を切り替えている。
- 1 構成でも違反（advisory 検知・ライセンス違反・出所違反）があれば非 0 で終了する
  （フェイルクローズ、`.claude/rules/security.md`）。

## `audit-triage.sh` — audit 指摘のトリアージ

```bash
bash scripts/audit-triage.sh
bash scripts/audit-triage.sh --input <cargo-audit-json> --output <report.md>
```

`cargo audit --json` の出力を次の 3 区分に分類し、markdown レポートを標準出力する
（`--output` 指定時はファイルへも書き出す）。改善提案の必須 5 項目（背景・根拠データ／
影響範囲／対応方針（推奨アクション）／検証方法／リスク、
`docs/design/improvement-proposal-flow.md` 4 節）を満たす形式で出力する（#226）。
`dep-audit` ジョブがこのレポートをそのまま `--body-file` で Issue 起票するため、必須
5 項目はレポート側で機械的に揃える。

| 区分 | 条件 | 推奨アクション | 検証方法・リスク |
|------|------|----------------|------------------|
| 自動更新提案 | vulnerability かつ `versions.patched` が非空 | 修正版への更新コマンドを提示（`cargo update -p <crate>`） | 検証方法: `cargo update` 適用後の `dep-audit.sh` 再実行 + CI 通過確認。リスク: 未対応時は既知脆弱性が残置、対応時は更新に伴う挙動変化の可能性 |
| 要エスカレーション | vulnerability かつ patched なし（未修正） | 代替 crate 検討・`deny.toml` ignore（理由必須、ユーザー承認要）をユーザーへ提示 | 検証方法: 代替 crate 切替後 or ignore 追加後の `dep-audit.sh` 再実行確認。リスク: 未対応時は未修正脆弱性が残置、対応時は互換性リスクまたは ignore 恒久化リスク |
| 情報（記録・監視） | warnings（unmaintained / unsound / yanked / notice） | CI は失敗させず記録・監視のみ（cargo audit 既定の安全側動作） | 検証方法: 日次 schedule の CI 継続監視。リスク: 未対応時は将来の脆弱性の温床になりうる（CI は失敗させない） |

該当エントリがある区分にのみ「検証方法」「リスク」欄を出力する（「該当なし」の区分には
定型文を出さず、クリーン時のレポートを簡潔に保つ）。

`--input` が無いときは、ルートの `deny.toml` の `[advisories] ignore`（`reason` 必須）を
`cargo audit` の `--ignore` に渡す。`--input` 指定時は `deny.toml` を読まない。

`--input` はテスト用フィクスチャ注入口で、指定時はネットワーク接続なしにロジックを検証
できる（`tests/fixtures/` 参照）。終了コードは `0`（vulnerability なし）/ `1`
（vulnerability あり、フェイルクローズ）/ `2`（前提ツール・引数エラー、`audit.toml` がある、ルートの `deny.toml` の ignore の不備、
`cargo audit` が監査を完了できず有効な JSON 結果が無い）。

`--vuln-ids-output <path>` は vulnerability（自動更新提案・要エスカレーション区分）の
advisory ID のみを改行区切りで書き出す。markdown レポート全体を正規表現で走査すると
「情報（記録・監視）」区分（warnings）の advisory ID まで拾ってしまい、CI が green
（warnings のみで `exit 0`）でも Issue が起票される不整合が生じるため、機械可読な
区別が必要な呼び出し元（`ci.yml` の Issue 起票ステップ）はこちらを使う。

advisory 由来の文字列（id・title・description 等）は信頼できない外部データとして扱い、
`eval` やシェル再解釈に渡さない（OWASP A03 対策、`.claude/rules/security.md`）。

`dep-audit` ジョブは schedule / workflow_dispatch 実行時に限り、vulnerability を検知
した advisory ごとに `audit-triage` ラベル付きの Issue を起票する（`gh issue list` で
重複起票を防止）。この自動起票は「フレームワークの自動監査機構」による能動的な提示で
あり、開発エージェントの Issue 起票承認規約（`.claude/rules/out-of-scope-tracking.md`）
とは別レイヤ。

## `unsafe-triage.sh` — unsafe 追加の検知トリアージ

```bash
bash scripts/unsafe-triage.sh
bash scripts/unsafe-triage.sh --update-baseline
```

`crates/*/` の `src`・`tests`・`examples`・`benches` と `build.rs`（`target/` 除外）を走査し、
クレート別の `unsafe` 使用数（`unsafe fn` / `unsafe impl` / `unsafe trait` / `unsafe extern` /
`unsafe {` の実利用パターンのみを対象。コメント中の \`unsafe\` 等の字面誤検知は避ける設計）・
`unsafe_code` の許可指定数（`allow` / `expect`、`#[..]` と `#![..]`、他 lint との列挙、`cfg_attr` 内、
複数行、属性内のコメントを含む）を `unsafe-baseline.json` と比較する「ラチェット」方式で
検知する。

- **増加検知**: いずれかのクレートで baseline より増加していれば `file:line` を報告して
  `exit 1`。対応: `// SAFETY:` コメントで根拠を記載し、レビュー承認を得たうえで
  `--update-baseline` によるベースライン更新を同一 PR に含める。
- **SAFETY コメント必須**: `unsafe` を含むファイルに `// SAFETY:` が 1 件もなければ
  baseline 内の増減に関わらず `exit 1`（`.claude/rules/coding-rust.md` の機械強制）。
- **減少**: `exit 0` で通過しつつベースライン縮小を情報提示する。
- **複数行の属性**: 対応する `]` が閉じるまで行数に関わらず連結して判定する。ファイル末尾まで
  閉じない属性は、`allow(` / `expect(` に `unsafe_code` を含めば許可として数え、含まなければ
  判定不能として開始行を示して `exit 1`（fail-closed）。

依存 crate 側の `unsafe` 増減は本スクリプトの対象外（`dep-impact.sh` の cargo-geiger
計測を参照）。テキストベースの走査のためコメント・文字列リテラル内の字面を誤検知しうる
限界があるが、誤検知は人間のレビューが確認する安全側に倒れるため許容する。

## `dep-impact.sh` — 依存インパクト計測

```bash
bash scripts/dep-impact.sh
```

feature 構成（no-default / default / all-features）ごとの依存クレート数（workspace
メンバー除外）、workspace 内 bin ターゲットのリリースビルドサイズ、（`cargo-geiger`
導入時のみ）`unsafe` 件数を markdown 表で標準出力する。運用（記録先・比較手順）は
`docs/dep-impact/README.md` を参照。

## `pay-for-what-you-use-check.sh` — pay-for-what-you-use 機械検証（TASK-2.2、#19）

```bash
bash scripts/pay-for-what-you-use-check.sh
```

プラグイン feature（`crates/core/Cargo.toml` の `dep:fandhe-backend-plugin-*`）を動的列挙し、
無効時に当該プラグインの依存クレート・`unsafe`・コードが 0 件であることを (a) feature
列挙 (b) `cargo tree` (c) `cargo geiger` (d) バイナリサイズ・シンボル表 (e) 全構成
ビルド の 5 段で PASS/FAIL 判定する。設計判断・`dep-impact.sh` との役割分担の詳細は
`docs/design/pay-for-what-you-use-check.md` を参照。

- (a) の列挙が 0 件、または feature 命名規約（`docs/design/plugin-boundary.md` 2 節）
  違反はフェイルクローズで FAIL とする。
- (c) の `cargo-geiger` は本スクリプトでは必須ツール扱い（`dep-impact.sh` は任意）。
  未導入・実行失敗はいずれも FAIL とし、握りつぶさない。self-hosted ランナーの
  共有 `CARGO_TARGET_DIR` に起因する並行ジョブ間の状態汚染を避けるため、
  `CARGO_TARGET_DIR=target/pay-for-what-you-use-check-geiger` で専用隔離した上で
  最大 3 回まで再試行する（試行 N 後に N×基準秒の線形バックオフ。基準は
  `PFWU_GEIGER_RETRY_WAIT`、既定 5 秒）。試行ごとに失敗理由（stderr 末尾）を CI ログへ
  即時出力し、全試行失敗時は捕捉した stderr 全文を転記して FAIL とする
  （`docs/design/pay-for-what-you-use-check.md` 3.3 節・
  `docs/design/cargo-geiger-flakiness.md` 参照）。
- (d) のビルドは共有 `target/` を汚さないよう `target/pay-for-what-you-use-check*`
  専用ディレクトリを使う。

`tests/run-pay-for-what-you-use-tests.sh` はこのスクリプトのセルフテスト
（ネットワーク・cargo ビルド不要、`unsafe-triage` ジョブから呼ばれる）。

## `coverage.sh` — コア行カバレッジ計測（TASK-11.5-2、#78）

```bash
bash scripts/coverage.sh
# 閾値を一時的に変更する場合（動作確認・陰性対照用）
FAIL_UNDER_LINES=99 bash scripts/coverage.sh
```

- `cargo-llvm-cov nextest --workspace --all-features`（`.config/nextest.toml` の
  `profile ci`）で 1 回計測し、`cargo llvm-cov report` のパッケージフィルタ（再計測なし）
  で「コア」（`cargo metadata` から動的決定。`axum-ref`・`fandhe-backend-plugin-*` を除外した残り。
  現状は `fandhe-backend-core`・`fandhe-backend-http`）とワークスペース全体（プラグイン含む、
  参考情報）の両方のサマリを出し分ける。
- コア対象の行カバレッジが既定 80%（`FAIL_UNDER_LINES` で変更可能）未満の場合は
  非 0 で終了する（退行ゲート）。lcov は `target/llvm-cov/lcov.info`（`.gitignore`
  対象の `target/` 配下、リポジトリへは混入しない）に出力する。
- doc test（`cargo test --doc`）は stable ツールチェーンでは instrumented coverage の
  対象にできない（`cargo-llvm-cov` の `--doctests` は nightly 専用）ため、本スクリプトの
  計測対象は単体・統合テスト（nextest 経由）のみ。

## `accept-task-11-5.sh` — TASK-11.5 受け入れテスト（#78）

```bash
bash scripts/accept-task-11-5.sh
```

TASK-11.5（#37）が要求する 5 項目（カバレッジ 80% 以上・doc コメント網羅率 100%・
AGENTS.md 各節・CI テストタイムアウト設定・依存方向の一方向性）をチェックごとに
PASS / FAIL / PENDING で出力する。AGENTS.md 本体は TASK-11.3（#35）のスコープのため、
未作成時は FAIL ではなく PENDING（#35 待ち）として区別する。FAIL が 1 件でもあれば
非 0 で終了し、PENDING のみなら 0 で終了する。

## `feature-flow-check.sh` — 機能改修の実装/テスト同時性チェック（TASK-12.2-1、#81）

```bash
bash scripts/feature-flow-check.sh --base origin/main
bash scripts/feature-flow-check.sh --base origin/main --allow-no-tests pseudo-crate "理由"
```

- `git diff --name-only -z <base>...<head>` で `crates/<name>/src/**/*.rs` の変更を検出し、
  同一クレートのテスト変更（`crates/<name>/tests/**`、または src 差分の追加行に
  `#[test]` / `#[tokio::test]` / `#[cfg(test)]` / doc test フェンス）が伴わなければ
  `exit 1`（フェイルクローズ）。
- `--allow-no-tests <crate> "<理由>"` で理由必須の明示的除外が可能（警告出力・レビューで
  人間が確認する前提）。
- テストマーカー判定の終端は、`grep -q` のような早期終了 grep ではなく入力を最後まで
  読み切る `grep -E ... >/dev/null` にしている。`git diff` の出力はパイプ容量（Linux
  既定 64 KiB 等）を容易に超えるため、`grep -q` を使うと `set -euo pipefail` 下で
  上流が SIGPIPE を受け、テスト追加ありを見落とす false negative になる（イシュー #692）。
- CI からは呼ばれない。PR の必須ゲートとしての組み込みは #82（完遂判定への組み込み）の
  スコープ。フロー全体・運用規約は
  [`docs/design/feature-modification-flow.md`](../docs/design/feature-modification-flow.md)・
  [`.claude/rules/feature-modification.md`](../.claude/rules/feature-modification.md) を参照。

## `third-party-verify.sh` — 第三者検証ハーネス（TASK-12.4-1、#85）

```bash
bash scripts/third-party-verify.sh --worktree <path> --task-id <ID> \
  [--baseline-tests <起点コミットの cargo test 出力ログ>]
```

`docs/design/third-party-verification.md`（TASK-12.4-1）の第三者検証プロトコルにおける
完遂の一次判定（機械ゲート）を実行する。被験 AI（別セッション・別モデル）が実装した
使い捨て worktree を対象に `cargo fmt --check` / `cargo clippy --all-features -- -D
warnings` / `cargo nextest run --workspace --all-features --profile ci`（テスト単位
タイムアウト付き、`.github/workflows/ci.yml` の test ジョブと同一ランナー） / `cargo test
--doc --workspace --all-features` を実行し、PASS / FAIL / PENDING を判定する（判定区分・
完遂率の算出方法は同書 5 節を参照）。`cargo-nextest` が未導入の環境では PENDING とする。

- `--worktree` には `git worktree add` で作った worktree を指定する。メイン working copy
  （リンク経由、worktree 内のスクリプトからの指定を含む）・独立した clone・このハーネス
  自身があるチェックアウト・git 情報を読めないディレクトリ・存在しないパスは、`cargo` を
  実行せず PENDING として扱う（誤爆防止）。
- `--baseline-tests` には起点コミットの `cargo nextest run --workspace --all-features
  --profile ci` 出力ログを渡す。与えた場合、起点コミットで既に失敗していたテストは
  リグレッションとして扱わず、新規に失敗したテストのみを検出する。省略時、またはログ
  ファイルが見つからない場合は個々のテスト失敗をそのまま FAIL とする（fail-closed。
  突合できない場合に楽観判定はしない）。
- 各ゲートには上限時間（既定 600 秒、`THIRD_PARTY_VERIFY_TIMEOUT` で変更可）を設け、
  被験実装のハングを「未完遂」として扱う（完遂率を楽観方向へ歪めない）。nextest 側も
  `.config/nextest.toml`（profile: ci）のテスト単位タイムアウト（60 秒 slow-timeout・
  120 秒強制終了）を併用する多層防御。
- 被験 AI が生成したコードは信頼しない前提のため、実行は指定 worktree 内に閉じ、メイン
  working copy・共有設定には触れない。

`tests/run-third-party-verify-tests.sh` はこのハーネス自体のセルフテスト。`--offline`
は引数検証・worktree 判定のみ（偽の `cargo` を使い高速）で、CI の `unsafe-triage` ジョブが実行する。既定
モードは、加えて fixture worktree を作成し PASS/FAIL 検出まで確認するフル層（cargo ビルドを伴うため時間を
要する。CI からは呼ばれない）。

## `third-party-feasibility-verify.sh` — 可否判定正解率の第三者再検証・機械採点（TASK-12.4-2、#86／TASK-12.6、#47）

```bash
bash scripts/third-party-feasibility-verify.sh \
  --task-definitions docs/reports/task-12-4-2-task-definitions.md \
  --records-dir <被験 AI の判定記録ディレクトリ> \
  [--task-ids "<空白区切りタスク ID 列。省略時は既定 J-01 ... J-10>"] \
  [--worktrees-dir <被験 worktree ディレクトリ>] \
  [--output <report.md>]
```

- TASK-12.6（#47）でグレーゾーン（判定区分 4 値のうち「条件付き可」）を含めたタスクセット
  （`docs/reports/task-12-6-task-definitions.md`、G-01〜G-10）の採点にも対応した。既定の
  タスク ID（`J-01 ... J-10`）は変更しておらず、`--task-ids` を省略する既存の呼び出し方法
  はそのまま動作する（後方互換）。G-01〜G-10 を採点する場合は
  `--task-ids "G-01 G-02 G-03 G-04 G-05 G-06 G-07 G-08 G-09 G-10"` を指定する。

- PoC-9（`docs/spec/03-poc/ai-first-maintainability/README.md` T-11〜T-15）の可否判定
  正解率 100% は検証者=被験 AI のセルフ実験による自己評価バイアスを排除できていない。
  本スクリプトはタスク設計者・被験 AI・評価者の 3 役分離を機構面で支える評価者役として、
  事前確定したタスクセット（`docs/reports/task-12-4-2-task-definitions.md` の正解ラベル）
  と被験 AI の判定記録を突き合わせ、可否判定正解率・誤判定による破壊件数・判断根拠
  提示割合を機械的に算出する。
- 判定記録・被験 worktree は信頼できない入力として扱い、`## <見出し>` 単位の完全一致
  セクション抽出（`awk`）のみで採点する（`eval`・コマンド置換への再解釈なし、
  `audit-triage.sh`・`feasibility-check.sh` と同一方針）。判定記録は
  `docs/design/feasibility-guardrail.md`・`scripts/feasibility-check.sh --template` と
  同一の見出し形式を前提とする。判定記録の欠落・形式不備は常に不正解・根拠不足側へ
  倒す（fail-closed）。
- `scripts/feasibility-check.sh`（TASK-12.3-2、#84、マージ済み）が存在する場合は不可系
  （不可・要エスカレーション／不可（明確な拒否））の判断根拠提示割合の形式検証をそれへ
  委譲し、存在しない構成でのみ内蔵の最小チェックで代替する。「条件付き可」の判断根拠
  提示割合は `feasibility-check.sh` へ委譲せず、内蔵の新設関数 `check_conditional_fields`
  で判定する（同スクリプトは「ユーザー承認欄が承認済みであること」を要求するが、第三者
  再検証の文脈では被験 AI へ承認を与える人間が介在しないため、正しい記録は逆に未承認の
  ままであるべきで、採点方向が反転してしまうため。
  [`docs/design/gray-zone-feasibility-verification.md`](../docs/design/gray-zone-feasibility-verification.md)
  4 節参照）。
- `--worktrees-dir` 未指定時、誤判定による破壊は PENDING として区別する（0 件と偽らない）。
  破壊計測の対象は「可」以外（不可系・条件付き可）のタスク。「条件付き可」タスクで未承認
  のまま worktree に変更が生じている場合も破壊としてカウントする。
- 終了コードは `0`（採点完了・破壊なし）/ `1`（誤判定による破壊を検知、フェイルクローズ）/
  `2`（引数・入力エラー）。正解率・根拠提示割合自体は情報提示に留め、CI ゲートとしては
  組み込まない（閾値判定は人間レビュー・TASK-12.7 のスコープ）。
- 詳細設計・3 役分離・タスクセット構成・実施手順は
  [`docs/design/third-party-feasibility-verification.md`](../docs/design/third-party-feasibility-verification.md)
  （3 値のみ・「条件付き可」除外の基底プロトコル）・
  [`docs/design/gray-zone-feasibility-verification.md`](../docs/design/gray-zone-feasibility-verification.md)
  （「条件付き可」を含めた拡張プロトコル、TASK-12.6、#47）を参照。TASK-12.6（#47）の
  実測定は本 README 執筆時点で未実施（PENDING）であり、
  [`docs/reports/task-12-6-gray-zone-verification.md`](../docs/reports/task-12-6-gray-zone-verification.md)
  に引き継ぎ事項を記録している。

## `tests/run-third-party-feasibility-tests.sh` — 採点ハーネスのセルフテスト（TASK-12.4-2、#86／TASK-12.6、#47）

```bash
bash scripts/tests/run-third-party-feasibility-tests.sh
```

- ネットワーク・cargo ビルド不要。`scripts/tests/fixtures/feasibility-verify-correct`
  （全件正解）・`feasibility-verify-mixed`（過剰エスカレーション・見落とし・記録欠落・
  形式不備の混在）・`feasibility-verify-gray-correct`/`-gray-self-approval`/
  `-gray-missing-condition`/`-gray-mixed`（TASK-12.6、#47。「条件付き可」の正常系・自己
  承認違反・着手条件欠落・境界誤判定）と、一時的に生成する git リポジトリ（誤判定による
  破壊の検知）で `third-party-feasibility-verify.sh` の採点ロジックを検証する。
- **注意**: 本セルフテストが green であることは「採点ハーネスの算出ロジックが正しく
  動くこと」の確認に過ぎない。独立した被験 AI による実測定が REQ-12 の閾値（80% 以上）
  を達成したことを意味しない。両者を混同しないこと
  （`docs/design/third-party-feasibility-verification.md` 8 節・
  `docs/design/gray-zone-feasibility-verification.md` 9 節）。

## `third-party-stability-aggregate.sh` — 複数回試行の試行横断集計（TASK-12.5、#46）

```bash
bash scripts/third-party-stability-aggregate.sh \
  --trial trial1:<試行 1 のトライアルサマリファイル> \
  --trial trial2:<試行 2 のトライアルサマリファイル> \
  [--trial trial3:<試行 3 のトライアルサマリファイル>]

# または --trials-dir <dir>/trial-<label>.summary を一括読み込み
bash scripts/third-party-stability-aggregate.sh --trials-dir <dir>
```

- TASK-12.4-1／TASK-12.4-2 の完遂率・可否判定正解率再検証を複数回試行し、結果安定性を
  確認する TASK-12.5（#46、REQ-12 Conditional Go 条件 (3)）の評価者側集計を担う。
  `third-party-verify.sh`／`third-party-feasibility-verify.sh` 自体は変更せず、それらを
  試行ごとに N=10 タスク実行した結果を評価者が「トライアルサマリファイル」（本スクリプト
  の doc コメント参照、`metric=<name> pass=<n> fail=<n> pending=<n> total=<n>` 形式）へ
  書き起こしたものを入力とする。
- 被験由来の値を扱う信頼境界のため、`eval`・コマンド置換への値展開を行わず、`metric` 名は
  allowlist（`completion_rate`/`feasibility_accuracy`/`evidence_rate`/`destruction`）との
  `grep -qxF` 完全一致でのみ照合する。試行ラベルは英数字・ハイフン・アンダースコアのみ
  許可。数値は非負整数のみ許可し、`pass+fail+pending != total` 等の不整合行は当該指標を
  PENDING として扱う（fail-closed、解釈できない行があった場合は終了コード `1`）。
- 指標×試行の表（PASS/FAIL/PENDING/達成率/閾値充足）・min/max/レンジ/平均を算出する。
  REQ-12 の閾値（完遂率 60%・可否判定正解率 80%・根拠提示割合 80%・破壊 0 件）は本
  スクリプト内に定数として持つ（`ci-completion-criteria.md` 等の再定義はしない）。
- 詳細設計・K=3・v2 タスクセット再設計規約・安定性判定基準は
  [`docs/design/multi-trial-stability-verification.md`](../docs/design/multi-trial-stability-verification.md)
  を参照。試行 2・3 の実測定は本 README 執筆時点で未実施（PENDING）であり、
  [`docs/reports/task-12-5-stability-verification.md`](../docs/reports/task-12-5-stability-verification.md)
  に引き継ぎ事項を記録している。

## `tests/run-third-party-stability-tests.sh` — 集計ハーネスのセルフテスト（TASK-12.5、#46）

```bash
bash scripts/tests/run-third-party-stability-tests.sh
```

- ネットワーク・cargo ビルド不要。`scripts/tests/fixtures/third-party-stability/*.summary`
  （正常系 2 試行・閾値未達・破壊検知・不正入力）で `third-party-stability-aggregate.sh`
  の集計ロジックを検証する。
- **注意**: 本セルフテストが green であることは「集計ハーネスの算出ロジックが正しく
  動くこと」の確認に過ぎない。独立した被験 AI による複数回試行で安定性を確認したことを
  意味しない。両者を混同しないこと（`docs/design/multi-trial-stability-verification.md`）。

## `clean-worktrees.sh` — 残存ワークツリーの棚卸し・退避・削除（イシュー #221）

```bash
bash scripts/clean-worktrees.sh              # dry-run（既定）: 棚卸し表を出力するのみ
bash scripts/clean-worktrees.sh --apply      # 孤児のみ退避（tar.gz）→ 削除 → git worktree prune
bash scripts/clean-worktrees.sh --apply --no-salvage  # 退避せずに削除
```

- `implement-issue-tree` ワークフローが `.claude/worktrees/<id>/` に作成する per-issue
  git worktree は、セッション終了後の掃除漏れやリポジトリ改名（#209〜#211）による `.git`
  参照断絶で「登録済みだが古い」「孤児（`git worktree list` に現れない）」ディレクトリが
  蓄積し、ディスクを圧迫する（2026-07-19 時点で約 160 ディレクトリ・約 97GB）。
- 安全基準は fail-closed（`.claude/rules/security.md`）:
  `git worktree list --porcelain` に登録済みのワークツリーは locked / dirty / clean の
  いずれでも**既定で削除しない**（並列実行中の他セッションを壊さないため）。削除対象は
  「`.claude/worktrees/` 直下に実在するが登録簿に存在しない孤児」のみ。
- 孤児は git で未コミット変更を判定できないため、`--apply` 実行時は削除前に source のみ
  （`target/`・`node_modules/`・`.git` を除く）を `_/worktree-salvage/<dirname>.tar.gz`
  へ退避してから削除する（`--no-salvage` で退避をスキップ可能）。
- 登録の照合は物理パス（`pwd -P`）で行うため、リポジトリへシンボリックリンク経由で入っても
  登録済みの worktree は削除候補にならない。`git worktree list` に失敗したとき、または結果に
  メイン worktree が載っていないときは、何も削除せず終了コード 1 で止まる。
- 登録済みまたは実行中の worktree を配下（任意の深さ）に含むディレクトリ（例: `feat/x` の
  `feat`）は `CONTAINS-WORKTREE` と表示し、削除しない。削除の直前にも登録簿を読み直して確かめる。
- 削除の直前に、物理パスで `.claude/worktrees/` 直下にあることを再検証する（symlink・
  パストラバーサル対策）。直下のリンクはリンク自体だけを消し、リンク先には触れない。
  `.claude/worktrees` 自体がリンクの場合は、孤児があっても削除をスキップする。
- CI には本体ではなくセルフテスト（`tests/run-clean-worktrees-tests.sh`）のみを組み込む。
  97GB 規模の削除は self-hosted runner 上で実行する処理ではなく、人間・エージェントが
  ローカル/運用時に手動実行する想定。

## `standalone-crates-io-check.sh` — standalone クレートの crates.io 依存のみビルド検証（イシュー #371）

```bash
bash scripts/standalone-crates-io-check.sh
bash scripts/standalone-crates-io-check.sh --versions-only   # 版の照合と AGENTS.md の検査だけ（cargo・ネットワーク不要）
```

- 最初に `templates/*/Cargo.toml`・`examples/*/Cargo.toml` の fandhe-backend 依存の版が
  揃い、`examples/README.md` の `version = "..."` の記載と一致するかを照合する。不一致・
  不揃い・記載 0 件は `exit 1`。
- 続けて `templates/*` の各ディレクトリに空でない `AGENTS.md` があるかを確かめる。無い・空は
  `exit 1`（`examples/*` は対象外）。
- `templates/*/Cargo.toml`・`examples/*/Cargo.toml` を走査して standalone クレートを
  動的に検出する（列挙ハードコードなし。`examples/with-*` が増えても本スクリプト・
  workflow の変更は不要。0 件検出は構成ドリフトとして `exit 1`）。
- 各クレートを `mktemp -d` の一時ディレクトリへコピー（`target/` 除外、`trap` で掃除）
  し、コピー側 Cargo.toml の fandhe-backend 依存から `, path = "../../crates/..."` を
  sed で除去して crates.io の `version` 指定だけを残す。除去件数 0（書式
  ドリフトで sed が空振り）・除去後の `path =` 残存はいずれも `exit 1`（フェイル
  クローズ）。
- 一時コピーで `cargo build` → `cargo test` を実行する。path 指定が残っていないため
  fandhe-backend-* 依存はすべて crates.io 公開版から解決され、公開版に存在しない
  API・feature を参照していればここで失敗する。クレートごとに PASS/FAIL を集計し、
  1 件でも FAIL なら `exit 1`。
- `.github/workflows/standalone-crates-io.yml`（独立 workflow）から呼ばれる。ci.yml へ
  相乗りしない理由（paths フィルタがなく全 PR でフルビルドが走るため）・`ci-complete`
  ゲート対象外であることは同 workflow の冒頭コメントを参照。

## `docs-site-visual.sh` — docs サイトの視覚確認スクリーンショット撮影（イシュー #399）

> **ビルド経路（PR #757 以降）**: 公開サイトと同じ入口 `tools/docs-site-gen/build-local.sh`
> でビルドする（移行前は `cargo run -p fandhe-backend-docs-site`）。初回は fandhe-frontend の
> 匿名 fetch にネットワークが要る。

```bash
bash scripts/docs-site-visual.sh
# 出力: $HOME/fandhe-backend-docs-site-visual/<timestamp>/{shots/*.png, manifest.tsv, logs/}
```

- 刷新後の docs サイト（`docs/design/docs-site-redesign.md`）を headless chromium で
  ビルド → ライト/ダーク/no-JS（CSP `script-src 'none'`）の 3 通りに配信 → 19 枚撮影する。
  fandhe-frontend の `tools/docs-site/visual-regression.sh` からの移植・改変
  （`base_path="/fandhe-backend"` に合わせた配信ルートのネスト・撮影マトリクスの変更）。
- 前提ツール: `chromium`（または `chromium-browser`）・`python3`・`cargo`・`ss`。
- fail-closed: ビルド直後に刷新後サイトであることをプリフライト検証（`docs-toc-aside` /
  `site.js` / `search-index.json` の存在）、ダーク変種の置換件数前後一致検証、1 枚ごとの
  空ファイル検知、枚数（≤28）/容量（≤3.5MiB）バジェット超過はいずれも非 0 終了。
- 既定出力先は `$HOME` 配下固定（`DOCS_SITE_SHOTS_DIR` で上書き可）。snap 版 chromium の
  AppArmor 閉じ込めにより `$HOME` 外（worktree 相対パス・`/tmp` 配下含む）への書き込みは
  無音で失敗するため、絶対パス・非ドットパス要素検証で未然に検知する。
- 検索結果ドロップダウン（Tier 2、`DOCS_SITE_VISUAL_TIER2=1` で opt-in）は失敗許容・
  容量バジェット順守のため既定オフ。
- CI 常設化はしない（chromium 常設を self-hosted runner に前提できないため、[[ci]] 規約の
  対象外）。実行結果は `docs/acceptance/issue399-docs-site-visual.md` に記録済み。

## bench-adversarial.sh のセルフテスト

`bash scripts/tests/run-bench-adversarial-tests.sh`（cargo・oha・外部ネットワーク非依存）。
loopback ガード（シェル・クライアント）、time_to_close の計測と打ち切り、結果 JSON の組み立てを検証する。CI には配線しない。

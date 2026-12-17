# 公開前監査の記録（イシュー #1142）

計測ハーネス・IaC・結果 JSON・生データを公開できる状態かの監査。リポジトリは既に公開されているため、検出があれば履歴に残る。値は書かず、区分・パス・判定のみ記す。

## 実施

- 対象: `fc65708e`（main、#1239 時点）に本変更を足したもの
- `bash benches/publish-audit.sh --tracked`（`benches/` の追跡ファイル全件。`*.gz` は展開して走査）: ヒットなし
- 同じ走査を空の許可リストで実行し、ヒットが下表の 10 組（パス×区分）だけであることを突き合わせた
- 同じ走査に `--extra-pattern-file`（リポジトリ外の一時ファイル。監査後に削除）で実施者の環境固有の値を渡した: ヒットなし。渡した値は GCP プロジェクト ID・請求アカウント ID・gcloud のアカウント・git のメール・ユーザー名・ホスト名の 6 種。self-hosted runner の名前も、同じくリポジトリ外のファイルで渡して走査し、ヒットなし（runner の命名規則はリポジトリに置かないため、監査スクリプトの既定パターンには持たない）
- 本変更のコミット（未 push 分）の追加行・コミットメッセージ・作者と委託者のメールを同じ値で照合: 作者欄の GitHub の noreply アドレス（公開のハンドル）以外に該当なし
- 計測の生データ（リポジトリ外の保管分）から run-id・VM 名・内部 IP・内部ホスト名・ホームのパス・メールを抽出し、追跡ファイル全件（`*.gz` の展開を含む）と照合: 該当なし
- リポジトリ外の生データと内容が一致する追跡ファイルは、`reports/data/compare-gcp/`・`reports/data/issue1101-l1-breakdown/`・`reports/data/issue1071-probe-perf/` と空ファイルのみ（いずれも既存）。#1091 の生データとの一致は 0 件
- 目視確認: `reports/data/compare-gcp/*/` の設定・環境・結果 JSON（マシン種別・カーネル・CPU 型番・ビルド成果物の相対パスのみ）、`reports/data/issue1101-l1-breakdown/` の JSON のキーと folded スタックのパス（パスなし）。他の `reports/*.md` と生データ全件の通読は未実施で、スクリプト走査の結果だけを根拠とする

## ヒットと判定（パス×区分で 10 組。すべて許可リストに理由付きで登録）

| パス | 区分 | 判定 |
|------|------|------|
| `lib/aa_remote.py`・`lib/baseline_2host.py` | internal-ip | 許可ネットワークの CIDR 定数 |
| `reject/src/lib.rs` | internal-ip | loopback 判定の否定テスト用リテラル |
| `lib/baseline_2host.py`・`loadgen-ceiling.sh`・`spikes/accept-ab/accept-ab.sh`・`spikes/zero-tax/s3/diag/m5-reconnect-diag.sh`・`spikes/zero-tax/s3/m5-smoke.sh` | internal-host | GCE のメタデータサーバ名（公開仕様） |
| `lib/env-manifest.sh` | pci-addr | コメント内の書式例 |
| `reports/issue480-target-dir-investigation.md` | home-path | GitHub Actions ランナーの標準パス・一般的な説明 |

秘密・鍵・実 IP・個人情報・GCP の識別子は検出されなかった。

## 是正したもの

- `reports/issue480-target-dir-investigation.md` に self-hosted runner の実在の識別名（接続先・IP・認証情報は伴わない）があった。本変更で「self-hosted runner A / B」に置き換え、許可リストから外した。過去のコミットには残る（履歴の書き換えは人間判断）

## その他の確認

- `PACKAGE_CONTENTS_ALLOW_DIRTY=1 bash scripts/package-contents-check.sh`: 公開 15 クレートへの `benches/` 混入なし
- 結果 JSON の版: `fandhe-bench-result` 1.0 の全件を `validate-result.sh`（`jsonschema==4.26.0`）で検証し妥当。その他の形式の一覧は `benches/README.md`「再現手順と公開物」節
- `benches/infra/run.sh --dry-run run -- ...` が gcloud を呼ばずに通ること、`run-bench-infra-tests.sh`・`run-bench-baseline-tests.sh`・`run-bench-publish-audit-tests.sh` の通過

## 限界

- GCP 実機での第三者による通しの再計測は未検証
- パターンは既知の形式のみ。未知の形式の秘密や、`--extra-pattern-file` に渡していない環境固有の値は検出できない
- 監査の対象は `benches/` の追跡ファイル。他のディレクトリは対象外
- 結果 JSON スキーマ v1 の `run.id`（`<UTC 時刻>-<commit 先頭 12 桁>-<label>`）は検出対象にしない。公開の commit と時刻と手で付けたラベルだけからなり、GCP の VM 名・資源名には使われない（VM 名に使う `benches/infra` の run-id は `run-id` 区分で検出する）。既存の値のラベルは `baseline-1091`・`example`・`s3-*` のみで、環境の識別子を含まないことを確認した
- 大きな生データの外部保管先は未確定（要人間判断。#1171）

## 再監査（2026-12-17、`3171c271`）

初回以後に追加・変更された `benches/` の 48 ファイル（`reports/data/regress-dedicated/`・`issue1237/`・`issue1238/`・`issue1130-eval/`、`lib/changepoint.py`、`spikes/skew-client/` ほか）を含めて再実施した。

- `bash benches/publish-audit.sh --tracked`: ヒットなし。許可リストは初回から変更していない
- 空の許可リスト（`PUBLISH_AUDIT_ALLOWLIST`、突き合わせのためだけに差し替え）での同じ走査: 13 件のヒットで、パス×区分は初回と同じ 10 組。新しい組はない
- `--extra-pattern-file`（リポジトリ外の一時ファイル。監査後に削除）で git のメール・ユーザー名・ホスト名・gcloud のプロジェクト ID とアカウントを渡した: ヒットなし。請求アカウント ID・self-hosted runner の名前は今回は渡しておらず未実施
- パス名: 監査はファイルの中身だけを走査する。`git ls-files benches` のパス名を `benches/infra` の run-id の形式と上記の環境固有の値で照合し、該当 0 件。新しい回帰検知の記録のディレクトリ名は `<UTC 日時>-<commit 先頭 12 桁>` で、run-id の形式ではない
- 目視: `reports/data/regress-dedicated/` の `env-manifest.json`・`job-config.json`・`meta.json`（1 run 分を通読。ホスト種別・カーネル・CPU 型番・起動 ID のハッシュのみ）。他の 2 run、`issue1237/`・`issue1238/`・`issue1130-eval/` の通読は未実施で、スクリプト走査の結果だけを根拠とする
- `PACKAGE_CONTENTS_ALLOW_DIRTY=1 bash scripts/package-contents-check.sh`: 公開 15 クレートへの `benches/` 混入なし
- 結果 JSON の版: `reports/` の 111 件を集計し README の表を全件に合わせた。`fandhe-bench-result` 15 件は `validate-result.sh` で全件妥当
- 限界は初回と同じ。GCP 実機での第三者による通しの再計測は未実施（受け入れ条件 1 は未充足）

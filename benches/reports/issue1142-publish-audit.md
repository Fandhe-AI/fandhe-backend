# 公開前監査の記録（イシュー #1142）

計測ハーネス・IaC・結果 JSON・生データを公開できる状態かの監査。リポジトリは既に公開されているため、検出があれば履歴に残る。値は書かず、区分・パス・行・判定のみ記す。

## 実施

- 対象 commit: `280ee48e`（main、#1236 時点）に本変更を足したもの。main 取り込み後に `--tracked` を再実行し、結果（ヒットなし）が変わらないことを確認した
- `bash benches/publish-audit.sh --tracked`（`benches/` の追跡ファイル 358 件。`*.gz` は展開して走査）
- 目視確認: 一部実施。`reports/data/compare-gcp/*/` の `env-manifest.json`・`run-config.json`・`job-config.json` を読み、プロジェクト ID・アカウント・内部アドレスが無いこと（マシン種別・カーネル・CPU 型番のみ）と、`infra/` と `reports/data/` を project-id・サービスアカウント・メール・プライベート IP の語で grep して該当が無い（`infra/run.sh` の git URL 変換のみ）ことを確認した。他の `reports/*.md` と生データ全件の通読は未実施で、スクリプト走査の結果だけを根拠とする

## ヒットと判定（15 行。区分・パス単位では 13 組。内部ホスト名 1 件は実在の識別名で、理由付きで許可）

| パス:行 | 区分 | 判定 |
|---------|------|------|
| `lib/aa_remote.py:45`・`lib/baseline_2host.py:60` | internal-ip | 許可ネットワークの CIDR 定数 |
| `reject/src/lib.rs:402` | internal-ip | loopback 判定の否定テスト用リテラル |
| `lib/baseline_2host.py:112`・`loadgen-ceiling.sh:51`・`spikes/accept-ab/accept-ab.sh:87`・`spikes/zero-tax/s3/diag/m5-reconnect-diag.sh:45`・`spikes/zero-tax/s3/m5-smoke.sh:118` | internal-host | GCE のメタデータサーバ名（公開仕様） |
| `lib/env-manifest.sh:196` | pci-addr | コメント内の書式例 |
| `reports/issue480-target-dir-investigation.md:12,36,60` | home-path | GitHub Actions ランナーの標準パス・一般的な説明 |
| `reports/issue480-target-dir-investigation.md:8,35,62` | internal-host | self-hosted runner の実在の識別名（接続先・IP・認証情報は含まない）。当初パターンの漏れで検出できず、再監査で追加し、既に履歴に公開済みの値として許可 |

秘密・鍵・実 IP・個人情報の漏えいは検出されなかった。実ホスト名は上表のとおり runner の識別名 1 件（既存の露出）があり、接続情報を伴わないため許可した。

## その他の確認

- `PACKAGE_CONTENTS_ALLOW_DIRTY=1 bash scripts/package-contents-check.sh`: 公開 15 クレートへの `benches/` 混入なし
- 結果 JSON の版: `fandhe-bench-result` 1.0 の 15 件すべてを `validate-result.sh`（`jsonschema==4.26.0`）で検証し妥当。その他の形式の一覧は `benches/README.md`「再現手順と公開物」節
- `benches/infra/run.sh --dry-run run -- ...` が gcloud を呼ばずに通ること、`run-bench-infra-tests.sh`（181 件）・`run-bench-baseline-tests.sh` の通過

## 限界

- GCP 実機での第三者による通しの再計測は未検証
- パターンは既知の形式のみ。未知の形式の秘密は検出できない
- 大きな生データの外部保管先は未確定（要人間判断。#1171）

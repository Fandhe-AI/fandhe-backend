# #1203 accept ループ worker 化のローカル A/B

- 対象: `crates/core/examples/core-bench`（`GET /health`）。変更前は origin/main、変更後は本ブランチ。
- 負荷: `benches/reject` の `reject-load`（`--path healthy`、64 接続、6 秒、ウォームアップ 2 秒）。
  `TOKIO_WORKER_THREADS` は 1 と 4、各 4 回の交互実行。
- 環境: darwin、サーバと負荷生成が同一機。CPU 固定・`/proc` なし。

## 結果（rps、中央値の目安）

| 構成 | 変更前 | 変更後 |
|---|---|---|
| keep_alive, workers=1 | 約 19 万（初回は 7 万の外れ値） | 約 18 万（15.6〜20.8 万） |
| keep_alive, workers=4 | 約 16.5 万 | 約 16.8 万 |
| reconnect_each | 判定不能 | 判定不能 |

keep_alive は両者のノイズ幅内で、退行は見られない。

## 限界

- `reconnect_each` は darwin の ephemeral port 枯渇（`conn_errors` が約 2 万）で rps が 50〜26,000 に
  散り、比較に使えない。改善幅の判定はできていない。
- GCP c3-standard-8（1 物理コア）での再確認は**未実施**（ユーザー承認済みで、本 PR のマージ前に実施する予定）。手順は
  `benches/spikes/zero-tax/s3/diag/m5-reconnect-diag.sh` の流れに従う。
- A を入れた core を使う M5 の腕のバイナリは sha256 が変わる（`harness.commit` で区別する）。

## 受け入れ条件の状況

「接続を毎回張り直す負荷で、変更前より RPS が下がらない（改善幅を記録する）」は**未達**
（`reconnect_each` が判定不能、GCP は未実施）。Linux 実機（GCP）での RPS A/B はユーザー承認済みで、
本 PR のマージ前に実施する予定（未実施）。結果を確認してからマージする。

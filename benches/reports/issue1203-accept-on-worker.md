# #1203 accept ループ worker 化の A/B

結論: Linux 実機（GCP）で、接続を毎回張り直す負荷の RPS は変更後が **+4.32%**（10 ラウンドの対ごとの
中央値、範囲 +3.88〜+5.19%、全ラウンドで正）。エラーは 0。受け入れ条件「接続を毎回張り直す負荷で、
変更前より RPS が下がらない（改善幅を記録する）」を**満たす**。

## 1. Linux 実機（GCP）の A/B

### 1.1 条件

- 対象: `crates/core/examples/core-bench`（`#[tokio::main]` で `bound.run().await` するだけ。`GET /health`）。
  A = origin/main `8f899ba0`（本ブランチの merge-base）、B = 本ブランチ `70f94d8c`。各 commit の worktree で
  `cargo build --release --locked` し、バイナリの sha256 は別物（A `7f924961…`、B `3dfa3c07…`）。
- `benches/reject` の `reject-server` は両 commit とも自前で accept を worker へ載せる（`run_on_worker`）ため、
  差が出ない。使わない。
- 負荷: `benches/reject` の `reject-load --path healthy`、接続 256、計測 15 秒（前にウォームアップ 5 秒）。
  B の木から 1 回だけビルドし、A・B で同じバイナリ（sha256 `a4bd786a…`）。
  `reconnect_each`（1 リクエストごとに `Connection: close` で張り直す）が主条件、`keep_alive` は参考。
- 配置: サーバ VM（c3-standard-8）1 台。サーバは cpu 0,4（1 物理コア。`lscpu -p` で同じコアと確認）、
  負荷生成は cpu 1-3,5-7、ループバック。`#1107` の M5 診断と同じ配分で、tokio の worker は既定（2 本）。
- 順序: 10 ラウンド。ラウンドごとに A→B / B→A を入れ替え、サーバはセッションごとに起動し直す。
- 環境: Ubuntu 24.04.5 LTS、カーネル 7.0.0-1021-gcp、Intel Xeon Platinum 8481C、SMT on、
  rustc 1.100.1、tokio 1.54.1（A・B 同じ）、`tcp_tw_reuse=2`、`ip_local_port_range` 32768–60999。
- 判定規則（計測前に固定）: `reconnect_each` の各ラウンドの B/A−1 の中央値が 0 以上、かつ全条件
  （`keep_alive` を含む）の全セッションで `conn_errors`・`unexpected_status` が 0 なら充足。集計スクリプトは
  当初エラーを `reconnect_each` だけで数えていたため全条件を数えるよう直し、A・B の対が欠けたラウンドも
  不合格にした。生データを再集計しても判定は変わらない（エラー 0、対の欠け 0）。
- 手順: `benches/spikes/accept-ab/accept-ab.sh`（VM 上）→ `accept-ab-summarize.py`。正本は
  `benches/reports/issue1203-accept-on-worker.json`（生データの tar はコミットしない）。

### 1.2 結果

| 条件 | A（変更前）rps 中央値 [最小–最大] | B（変更後）rps 中央値 [最小–最大] | B/A−1（対ごと）中央値 [最小–最大] | エラー |
|---|---|---|---|---|
| reconnect_each | 91,297 [90,549–91,715] | 95,225 [94,795–95,796] | **+4.32%** [+3.88–+5.19%] | 0 |
| keep_alive（参考） | 283,752 [283,314–284,900] | 283,403 [281,910–283,943] | −0.14% [−0.67–+0.19%] | 0 |

エラーは `conn_errors`・`unexpected_status` の合計（A・B とも全セッションで 0）。ポートの枯渇は起きていない。

| 条件 | サーバ CPU の busy（中央値）A / B | main スレッドの割合（中央値）A / B |
|---|---|---|
| reconnect_each | 94.8% / 99.0% | 23.9% / 0.0% |
| keep_alive | 99.8% / 99.8% | 0.13% / 0.0% |

- **accept の実行スレッド**: core-bench はスレッド名を出さないため、`/proc/<pid>/task/*` の CPU 時間から推定した。
  A は reconnect_each で main スレッド（`block_on` のスレッド）がサーバの CPU の 23.9% を使い、accept が main で回っている。
  B は main が 0.0% で、CPU は `tokio-rt-worker` の 2 本だけが使う（accept は worker で回る）。
- **改善の中身**: A はサーバの 1 物理コアに 5.2% の空きが残り、B はほぼ飽和する（99.0%）。`#1107` の診断
  （main と worker の受け渡しで空きが出る）と一致する。
- **keep_alive**: −0.14% で、10 ラウンド中 8 ラウンドが負。差は 0.7% 未満で、本計測では変更による退行か
  ばらつきかを分けられない。accept はほぼ起きず、main の割合も 0.13% で、差の出る経路は見当たらない。
- **listen キューのあふれ**: reconnect_each の `ListenOverflows` は 15 秒あたり A 2,216・B 2,639（中央値）。
  接続 256 は backlog 128 を超えるため、#1107 と同じく SYN の再送を含む。再送は要求のタイムアウト（2 秒）内に
  収まり、エラーは出ていない。B の方が多いのは受け付けが速く、キューに届く SYN が増えるためと見られる（未検証）。

## 2. ローカル（darwin）の A/B

- 対象は同じ `core-bench`、負荷は `reject-load --path healthy`（64 接続、6 秒、ウォームアップ 2 秒）。
  `TOKIO_WORKER_THREADS` は 1 と 4、各 4 回の交互実行。サーバと負荷生成が同一機、CPU 固定・`/proc` なし。

| 構成 | 変更前 | 変更後 |
|---|---|---|
| keep_alive, workers=1 | 約 19 万（初回は 7 万の外れ値） | 約 18 万（15.6〜20.8 万） |
| keep_alive, workers=4 | 約 16.5 万 | 約 16.8 万 |
| reconnect_each | 判定不能 | 判定不能 |

`reconnect_each` は darwin の ephemeral port 枯渇（`conn_errors` が約 2 万）で rps が 50〜26,000 に散り、
比較に使えない。判定は 1 節の Linux 実機の結果で行う。

## 3. 限界

- サーバ 1 物理コア・ループバックの 1 構成だけ。コア数が多い構成や実 NIC 越しの改善幅は測っていない。
- 本変更を入れた core を使う M5 の腕のバイナリは sha256 が変わる（`harness.commit` で区別する）。

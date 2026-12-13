# S3 項目ごとの計測（#1107）— GCP smoke（3 ラウンド、参考値）

> 本ファイルは `s3-measure.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

> **3 ラウンド（M1/M3・M5 とも）の smoke。下の Go / No-Go 表と比はすべて参考値で、項目の判定ではない。本番の実行可否を決める材料として出す。**

## 0. smoke の結論

- M5 は飽和しなかった（0 / 90 の経路×セッションで「飽和」かつ「分母飽和」が 0 件）。S3_SERVER_CPUS=0-3・S3_LOADGEN_CPUS=4-7 の 1 台構成では、どの経路でも負荷生成側の CPU が 93〜95% に張り付き（条件は 70% 未満）、サーバ CPU も 95% に届かない（413・400 は約 66%）。
- この VM（c3-standard-8）では cpu N と cpu N+4 が同じ物理コアの SMT の兄弟で、0-3 と 4-7 の分け方はサーバの 4 vCPU と負荷生成の 4 vCPU が 4 つの物理コアをすべて共有する配置になる（下表）。
- このまま本番（30 / 10 ラウンド）を回しても M5 はすべて未飽和になり、README の規則どおり非退行を評価できず、全項目が判定不能（保留）になる見込みが高い。本番の前に M5 の構成（CPU の割り当て、または 2 台構成での M5）を決め直す必要がある。
- M1/M3 は 3 ラウンドで実行内 A/A の MDE_run が主指標（w1c256 の CPU/req）で 3.02%、T_run は 9.50%。3 項目とも改善幅が T_used 未満で判定不能（保留）。ラウンド数を増やせば MDE は下がる見込みだが、本番の値は未確認。
- 構成: 計測は 1 台（サーバ VM、c3-standard-8、asia-northeast1-b、外部 IP なし・Cloud NAT 経由）で行った。benches/infra/run.sh は常に 2 台作るため、作成直後に未使用の負荷生成 VM を削除した。計測本体は VM 上で切り離して実行し、結果を手元へ回収して sha256 とファイル数を照合してから VM を削除した。
- 静穏待ち: BLOCKED は 0 件。腕のビルドと検査（AC18・設定ダンプ）は全腕で通過した。
- 再ビルドの再現性: 計測後に同じ VM・同じパスで base を再ビルドし、core-bench と reject-server の sha256 が一致した（core_bench same=true reject_server same=true）。別の VM での一致は未確認。

**M5 の飽和条件の実測範囲（接続 256、全腕・全セッション）**

| 経路 | サーバ CPU %（条件 >= 95） | 負荷生成 CPU %（条件 < 70） | RPS の伸び %（128→256、条件 < 2） |
|---|---|---|---|
| gate_401 | 93.81〜94.81 | 93.49〜94.39 | 3.49〜4.55 |
| gate_403 | 93.55〜94.26 | 94.16〜94.67 | 3.13〜4.63 |
| gate_429 | 93.69〜94.71 | 92.97〜94.49 | 2.71〜4.55 |
| malformed_400 | 65.36〜66.58 | 93.63〜94.18 | 0.50〜1.58 |
| not_found_404 | 93.78〜94.57 | 93.49〜94.67 | 3.18〜4.46 |
| payload_too_large_413 | 66.07〜67.61 | 93.41〜94.10 | 0.21〜1.54 |

**CPU トポロジ（thread_siblings_list）**

| cpu | 兄弟 | 割り当て |
|---|---|---|
| cpu0 | 0,4 | サーバ |
| cpu1 | 1,5 | サーバ |
| cpu2 | 2,6 | サーバ |
| cpu3 | 3,7 | サーバ |
| cpu4 | 0,4 | 負荷生成 |
| cpu5 | 1,5 | 負荷生成 |
| cpu6 | 2,6 | 負荷生成 |
| cpu7 | 3,7 | 負荷生成 |

**各系統の主要な値（中央値、参考値。M1/M3 は w1c256、M5 は接続 256・未飽和）**

| 腕 | CPU/req (us) | 比（対 base） | RPS | p99 (ms) | RSS hwm (KiB) | M5 gate_401 RPS / CPU/req (us) | M5 413 RPS / CPU/req (us) |
|---|---|---|---|---|---|---|---|
| base | 5.801 | 1.0000 | 172659 | 1.974 | 5436 | 491960 / 7.65 | 99335 / 26.83 |
| base-aa | 5.711 | 0.9845 | 175549 | 1.878 | 5524 | 493081 / 7.64 | 98709 / 26.91 |
| derived-flags | 5.835 | 1.0058 | 171660 | 2.036 | 5452 | 492482 / 7.64 | 99145 / 26.91 |
| sync-direct | 5.746 | 0.9905 | 174467 | 1.949 | 5512 | 493197 / 7.63 | 99262 / 26.84 |
| s3-time | 5.907 | 1.0183 | 169552 | 1.978 | 5456 | 493229 / 7.60 | 99382 / 26.93 |

## 0.1 本番の判断材料（3 回に分ける案）

- 実測の 1 セッションあたりの実時間（静穏待ちを含む）: M1/M3 86.7 秒、M5 325.0 秒。README の見積り（静穏待ちを除く）より長い。
- 本番（--rounds 30 --m5-rounds 10）は M1/M3 150 件・M5 50 件で、計測だけで約 8.1 時間。1 回で回すと max-run-duration が 9 時間前後になり、道具の費用見積り（2 台 x 単価 x 時間）が 1 回の上限 10 USD を超えるため run.sh が作成を拒否する。
- 3 回に分けると 1 回あたり計測約 2.7 時間 + 準備・ビルド・回収約 14 分で約 2.9 時間。max-run-duration は 4h を推奨（道具の見積りは 2 台ぶんで約 5.3 USD、上限内）。
- 費用（概算、道具の安全側単価 0.08 USD/vCPU-時、未使用 VM を即削除して 1 台ぶん）: 1 回あたり約 2.00 USD + Cloud NAT（時間料とデータ処理、数十セント以下の見込み・単価は未確認）、3 回で約 6.00 USD。実際の単価はこれより低い見込み。
- --max-sessions は腕の数（5）の倍数にし、ラウンドの途中で分割しない。予定表は M1/M3 を先に全件、続いて M5 を回すため、件数で切ると下表の内訳になる。M1/M3 は 1・2 回目、M5 は 2・3 回目の別々の VM にまたがる（M5 の比較が 2 台の VM の差を含む）。
- 静穏待ちの割合（推定）: M5 の最後のセッション（後ろに静穏待ちが無い）は 209 秒で、平均 325.0 秒との差の約 116 秒（約 36%）が直前の静穏待ち（loadavg が 1.0 に下がるまで）と見られる。M1/M3 は README の式で約 30 秒に対し実測 86.7 秒で、差はサーバの起動と静穏待ち。静穏待ちは measure.log に個別に記録されないため推定値で、本番の所要時間の最大の変動要因になる。

**3 回に分けたときの件数の内訳（実測の 1 セッションあたり時間で計算）**

| 回 | M1/M3 件数 | M5 件数 | 計測時間 (h) |
|---|---|---|---|
| 1 | 115 | 0 | 2.77 |
| 2 | 35 | 20 | 2.65 |
| 3 | 0 | 30 | 2.71 |

**実行をまたいで再開するのに足りない引き継ぎ処理**

| 不足 | 内容 |
|---|---|
| バイナリの持ち越し | resume は run-dir/bin の sha256 が manifest と一致することを要求する。smoke の回収物は bin を除いており、次の VM へ run-dir/bin（または arms-dir）を戻す手順がない。同じパスでの再ビルドは同じ VM では一致したが、別 VM では未確認 |
| 実行の区別 | sessions.jsonl・m5.jsonl に、どの実行（VM）で測ったかの欄がない。meta.json の environment はセッションごとに上書きされ、env_manifest は run 時の 1 回だけ |
| 同一 VM の前提 | 実行ごとに別の VM・物理ホストになり、「同じ VM での相対比較」の前提が崩れる。実行間の差は MDE に混ざり、検出できない |
| 切り離し実行と監視 | run.sh measure はクライアントのコマンドを 1 本の ssh で同期実行する。数時間の実行では認証切れ・切断で計測ごと失われうる。VM 上で切り離して走らせ、短い ssh で状態を見る手段は道具にない。今回は手元の使い捨てスクリプトで行ったが、起動を `mkdir <dir> && setsid nohup <cmd> &` と書いたため `&&` のリスト全体が背景化されて ssh の出力を握り、ssh が計測の終了まで戻らなかった（run.sh の BENCH_SERVER_CMD の注記と同じ落とし穴）。区切りを `;` にして背景化するのは nohup だけにする。今回効いた保険は、VM 側ドライバの自己期限（timeout）と max-run-duration による VM の自動削除 |
| 回収と照合 | run-dir の回収・sha256 とファイル数の照合・次の実行への展開は道具にない |

## 0.2 実際にかかった時間と費用（概算）

- 全体（Cloud Router 作成から後始末の確認まで）: 約 119 分。うち VM 作成から VM 上のドライバ開始まで 4.7 分（SSH 受付待ち 90 秒と bootstrap を含む）、oha 1.15.0 の導入 1.6 分、4 腕のビルドと検査 4.3 分、計測 104.5 分（M1/M3 21.7 分、M5 81.2 分）、再ビルドの確認 0.7 分。
- 費用（概算）: 計測 VM 約 1.97 時間で約 1.34 USD（安全側単価）、作成直後に削除した負荷生成 VM は数分で約 0.05 USD 以下、Cloud NAT は数十セント以下の見込み。合計 2 USD 未満と見込む。請求の確定値は未確認。
- 後始末: VM、Cloud NAT、Cloud Router の順で削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて 0 件（各一覧の終了コード 0・エラー出力なし）であることを確認した。
- 手順からの逸脱: 計測中の 10 分ごとの認証確認を約 1 時間 50 分実施できなかった。原因は上表「切り離し実行と監視」のとおり、起動の ssh が切り離しに失敗して計測の終了まで戻らなかったこと。認証は計測後も有効で、回収・後始末は成功した。

## 1. 結論

| 項目 | イシュー | 判定 | 改善幅 | T_used | 根拠 |
|---|---|---|---:|---:|---|
| 導出フラグ分岐 | #1103 | 判定不能（保留） | -0.58% | 9.50% | 改善幅 -0.58% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 同期ハンドラの直接呼び出し | #1104 | 判定不能（保留） | 0.95% | 9.50% | 改善幅 0.95% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 時刻取得の削減 | #1105 | 判定不能（保留） | -1.83% | 9.50% | 改善幅 -1.83% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 応答の事前直列化 | #1106 | 実施せず | | | 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）（serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）） |

## 2. 手順

- 腕: base, base-aa, derived-flags, sync-direct, s3-time。base-aa は base と同一バイナリ（sha256 一致を確認済み）で、実行内の A/A 対照として MDE を求める。
- 1 ラウンドで全腕を 1 回ずつシード付き無作為順に測る。毎セッションでサーバを再起動し、直前に静穏確認を通す。
- M1/M3: 3 ラウンド、点 ワーカ x 接続の固定 2 点（判定は w1c256 のみ。他は参考）。M5: 3 ラウンド。
- 閾値: T_run = ceil_0.5%(3 x MDE_run)（最小 1 刻み）、T_used = max(T_run, T_ref)。T_ref は #1073 の同点・同指標の T（使用可のものだけ）。
- go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。
- 区間（95%）は記録するが判定に使わない。A/A で区間判定の偽陽性が高かったため。

- T_ref: #1073 の同点・同指標の T（使用可のもの）を下限として使う

## 3. 閾値（実行内 A/A）

| 指標 | m(base) | m(A/A) | MDE_run | T_run | T_ref | T_used | 使用可 |
|---|---:|---:|---:|---:|---:|---:|---|
| m13:w1c256:machine_cpu_us_per_req | 3 | 3 | 6.43% | 19.50% | 4.50% | 19.50% | はい |
| m13:w1c256:p99_ms | 3 | 3 | 32.79% | 98.50% | 11.50% | 98.50% | はい |
| m13:w1c256:rps | 3 | 3 | 3.05% | 9.50% | 5.50% | 9.50% | はい |
| m13:w1c256:rss_hwm_kib | 3 | 3 | 3.87% | 12.00% | なし | 12.00% | はい |
| m13:w1c256:server_cpu_us_per_req | 3 | 3 | 3.02% | 9.50% | 5.00% | 9.50% | はい |
| m5:gate_401:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:gate_401:rps | 3 | 3 | 0.60% | 2.00% | なし | 2.00% | はい |
| m5:gate_403:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:gate_403:rps | 3 | 3 | 0.53% | 2.00% | なし | 2.00% | はい |
| m5:gate_429:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:gate_429:rps | 3 | 3 | 0.80% | 2.50% | なし | 2.50% | はい |
| m5:malformed_400:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:malformed_400:rps | 3 | 3 | 0.28% | 1.00% | なし | 1.00% | はい |
| m5:not_found_404:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:not_found_404:rps | 3 | 3 | 0.70% | 2.50% | なし | 2.50% | はい |
| m5:payload_too_large_413:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:payload_too_large_413:rps | 3 | 3 | 0.81% | 2.50% | なし | 2.50% | はい |

## 4. 指標ごとの比（腕 / base）

| 腕 | 指標 | n | 比 | 95% 区間 |
|---|---|---:|---:|---|
| base-aa | m13:w1c256:machine_cpu_us_per_req | 3 | 1.0061 | [0.9486, 1.0274] |
| base-aa | m13:w1c256:p99_ms | 3 | 0.9517 | [0.9170, 1.2598] |
| base-aa | m13:w1c256:rps | 3 | 1.0167 | [0.9933, 1.0319] |
| base-aa | m13:w1c256:rss_hwm_kib | 3 | 1.0162 | [0.9913, 1.0456] |
| base-aa | m13:w1c256:server_cpu_us_per_req | 3 | 0.9845 | [0.9700, 1.0068] |
| base-aa | m13:w2c256:p99_ms | 不足 | | |
| base-aa | m13:w2c256:rps | 不足 | | |
| base-aa | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| base-aa | m5:gate_401:cpu_per_request_us | 不足 | | |
| base-aa | m5:gate_401:rps | 3 | 1.0023 | [0.9990, 1.0072] |
| base-aa | m5:gate_403:cpu_per_request_us | 不足 | | |
| base-aa | m5:gate_403:rps | 3 | 1.0029 | [1.0009, 1.0074] |
| base-aa | m5:gate_429:cpu_per_request_us | 不足 | | |
| base-aa | m5:gate_429:rps | 3 | 1.0023 | [0.9959, 1.0053] |
| base-aa | m5:malformed_400:cpu_per_request_us | 不足 | | |
| base-aa | m5:malformed_400:rps | 3 | 0.9978 | [0.9949, 0.9985] |
| base-aa | m5:not_found_404:cpu_per_request_us | 不足 | | |
| base-aa | m5:not_found_404:rps | 3 | 1.0014 | [0.9963, 1.0055] |
| base-aa | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| base-aa | m5:payload_too_large_413:rps | 3 | 0.9937 | [0.9920, 1.0000] |
| derived-flags | m13:w1c256:machine_cpu_us_per_req | 3 | 1.0036 | [0.9691, 1.0102] |
| derived-flags | m13:w1c256:p99_ms | 3 | 1.0317 | [0.8108, 1.2714] |
| derived-flags | m13:w1c256:rps | 3 | 0.9942 | [0.9517, 1.0219] |
| derived-flags | m13:w1c256:rss_hwm_kib | 3 | 1.0029 | [0.9666, 1.0284] |
| derived-flags | m13:w1c256:server_cpu_us_per_req | 3 | 1.0058 | [0.9796, 1.0507] |
| derived-flags | m13:w2c256:p99_ms | 不足 | | |
| derived-flags | m13:w2c256:rps | 不足 | | |
| derived-flags | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| derived-flags | m5:gate_401:cpu_per_request_us | 不足 | | |
| derived-flags | m5:gate_401:rps | 3 | 1.0011 | [0.9992, 1.0058] |
| derived-flags | m5:gate_403:cpu_per_request_us | 不足 | | |
| derived-flags | m5:gate_403:rps | 3 | 1.0025 | [0.9984, 1.0066] |
| derived-flags | m5:gate_429:cpu_per_request_us | 不足 | | |
| derived-flags | m5:gate_429:rps | 3 | 0.9999 | [0.9821, 1.0068] |
| derived-flags | m5:malformed_400:cpu_per_request_us | 不足 | | |
| derived-flags | m5:malformed_400:rps | 3 | 0.9957 | [0.9939, 1.0012] |
| derived-flags | m5:not_found_404:cpu_per_request_us | 不足 | | |
| derived-flags | m5:not_found_404:rps | 3 | 1.0052 | [0.9987, 1.0082] |
| derived-flags | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| derived-flags | m5:payload_too_large_413:rps | 3 | 0.9981 | [0.9946, 0.9995] |
| sync-direct | m13:w1c256:machine_cpu_us_per_req | 3 | 0.9955 | [0.9551, 1.0021] |
| sync-direct | m13:w1c256:p99_ms | 3 | 0.9875 | [0.9487, 1.2313] |
| sync-direct | m13:w1c256:rps | 3 | 1.0105 | [0.9828, 1.0309] |
| sync-direct | m13:w1c256:rss_hwm_kib | 3 | 1.0140 | [0.9884, 1.0553] |
| sync-direct | m13:w1c256:server_cpu_us_per_req | 3 | 0.9905 | [0.9700, 1.0177] |
| sync-direct | m13:w2c256:p99_ms | 不足 | | |
| sync-direct | m13:w2c256:rps | 不足 | | |
| sync-direct | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| sync-direct | m5:gate_401:cpu_per_request_us | 不足 | | |
| sync-direct | m5:gate_401:rps | 3 | 1.0025 | [0.9994, 1.0103] |
| sync-direct | m5:gate_403:cpu_per_request_us | 不足 | | |
| sync-direct | m5:gate_403:rps | 3 | 0.9986 | [0.9965, 1.0054] |
| sync-direct | m5:gate_429:cpu_per_request_us | 不足 | | |
| sync-direct | m5:gate_429:rps | 3 | 0.9979 | [0.9967, 1.0023] |
| sync-direct | m5:malformed_400:cpu_per_request_us | 不足 | | |
| sync-direct | m5:malformed_400:rps | 3 | 0.9982 | [0.9933, 1.0048] |
| sync-direct | m5:not_found_404:cpu_per_request_us | 不足 | | |
| sync-direct | m5:not_found_404:rps | 3 | 1.0000 | [0.9935, 1.0093] |
| sync-direct | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| sync-direct | m5:payload_too_large_413:rps | 3 | 0.9993 | [0.9956, 1.0020] |
| s3-time | m13:w1c256:machine_cpu_us_per_req | 3 | 0.9943 | [0.9549, 1.0280] |
| s3-time | m13:w1c256:p99_ms | 3 | 1.0023 | [0.9678, 1.2681] |
| s3-time | m13:w1c256:rps | 3 | 0.9820 | [0.9519, 0.9965] |
| s3-time | m13:w1c256:rss_hwm_kib | 3 | 1.0037 | [0.9680, 1.0524] |
| s3-time | m13:w1c256:server_cpu_us_per_req | 3 | 1.0183 | [1.0044, 1.0517] |
| s3-time | m13:w2c256:p99_ms | 不足 | | |
| s3-time | m13:w2c256:rps | 不足 | | |
| s3-time | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| s3-time | m5:gate_401:cpu_per_request_us | 不足 | | |
| s3-time | m5:gate_401:rps | 3 | 1.0026 | [1.0004, 1.0103] |
| s3-time | m5:gate_403:cpu_per_request_us | 不足 | | |
| s3-time | m5:gate_403:rps | 3 | 1.0040 | [1.0025, 1.0105] |
| s3-time | m5:gate_429:cpu_per_request_us | 不足 | | |
| s3-time | m5:gate_429:rps | 3 | 0.9981 | [0.9963, 1.0007] |
| s3-time | m5:malformed_400:cpu_per_request_us | 不足 | | |
| s3-time | m5:malformed_400:rps | 3 | 1.0030 | [0.9962, 1.0049] |
| s3-time | m5:not_found_404:cpu_per_request_us | 不足 | | |
| s3-time | m5:not_found_404:rps | 3 | 1.0002 | [0.9949, 1.0078] |
| s3-time | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| s3-time | m5:payload_too_large_413:rps | 3 | 1.0005 | [0.9994, 1.0103] |

## 5. 非退行の検査


## 6. M1 の飽和の評価

M1 は 4 条件（サーバ全コア >= 95%、接続数増での RPS 伸び < 2%、負荷生成 < 70%、エラー 0）をすべて満たさなければ「未飽和」とし、数値（result）を出さない。本ハーネスは同一機・単一点（#1073 と同じ手順）のため、RPS の伸びの比較点がなく M1 は常に未飽和になる。判定は主指標（CPU/req、worker_util >= 0.9 のセッションのみ）で行い、worker_util は飽和の代理指標にすぎない。

- base: unsaturated（server_cpu, rps_growth）
- base-aa: unsaturated（server_cpu, rps_growth）
- derived-flags: unsaturated（server_cpu, rps_growth）
- s3-time: unsaturated（server_cpu, rps_growth）
- sync-direct: unsaturated（server_cpu, rps_growth）

### M5 の飽和（経路 x 腕、セッション数）

主張に使えるのは「飽和」かつ「分母飽和」（正常経路も飽和）のセッションだけ。未達の条件は bench-reject の飽和条件の名前。

| 経路 | 腕 | n | 飽和 | 分母飽和 | 主張に使える | 未達の条件（件数） |
|---|---|---:|---:|---:|---:|---|
| gate_401 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_401 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_401 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_401 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_401 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_403 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_403 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_403 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_403 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_403 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_429 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_429 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_429 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_429 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| gate_429 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| malformed_400 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| malformed_400 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| malformed_400 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| malformed_400 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| malformed_400 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| not_found_404 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| not_found_404 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| not_found_404 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| not_found_404 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| not_found_404 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, rps_growth=3, server_cpu=3 |
| payload_too_large_413 | base | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| payload_too_large_413 | base-aa | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| payload_too_large_413 | derived-flags | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| payload_too_large_413 | s3-time | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |
| payload_too_large_413 | sync-direct | 3 | 0 | 0 | 0 | loadgen_cpu=3, server_cpu=3 |

## 7. 設定ダンプと AC18

| 腕 | 設定ダンプ | AC18 | パッチ |
|---|---|---|---|
| base | matched | pass | なし |
| base-aa | matched | pass | なし |
| derived-flags | matched | pass | derived-flags.patch |
| s3-time | matched | pass | 00-baseline-instrument.patch, 01-share-now.patch |
| sync-direct | matched | pass | 1104-sync-direct.patch |

## 8. 実施しなかった項目

- 応答の事前直列化（#1106）: 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）。出典: `benches/reports/issue1106-s3-preserialize-decision.md`。serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）

## 9. 限界

- 同一機・同一物理ノードの計測で、負荷生成とサーバが CPU を奪い合う。同居する他 VM の負荷は loadavg に現れない。
- T_ref は別環境（GCP）の値で、下限として使うのは安全側だが、この環境の MDE ではない。実行内 A/A の T_run が主である。
- 腕ごとのビルドはコード配置が異なる。A/A（同一バイナリ）はこの差を含まないため、差が大きく出る側に偏りうる。
- 上限を緩めた構成の数値は根拠に使っていない（設定ダンプが golden と一致しない腕は Go にならない）。


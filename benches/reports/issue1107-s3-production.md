# S3 項目ごとの計測（#1107）— GCP 本番（30 ラウンド・M5 10 ラウンド、3 回の VM 実行）

> 本ファイルは `s3-measure.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

> **本番の計測。--rounds 30 --m5-rounds 10 --seed 1 を 3 台の VM（実行 1〜3、セッション 115 / 55 / 30）に分けて回し、run-dir を持ち越して 1 つの結果にまとめた。**

## 0. 本番の結論

- 3 項目（導出フラグ・同期ハンドラの直接呼び出し・時刻取得の削減）は **すべて No-Go**。主指標（M1/M3 w1c256 のサーバ CPU/req）の改善幅は -0.44%・0.12%・0.36% で、T_used 5.00% に届かない。T_run が 5.00%（目標 5% 以下）のため、判定不能ではなく No-Go で確定する（s3_measure の規則どおり）。
- 主指標の実行内 A/A: MDE_run 1.54%、T_run 5.00%（= ceil_0.5%(3 x MDE_run)）、T_ref 5.00%（#1073）、T_used 5.00%。m は全腕 30 / 予定 30。
- 再 smoke で参照していた「必要改善 9.50%」は 3 ラウンドの T_used で、本番（30 ラウンド）の T_used は 5.00% に下がった。それでも 3 項目とも改善幅は 0.4% 以下で、差は 1 桁ある。
- M5 は判定に入らない: s3_measure は主指標の改善幅が T_used 以上のときだけ非退行（M3 の p99・RSS、M5 各経路の CPU/req）を検査する。今回は 3 項目とも手前で No-Go となり、M5 の値は判定を左右していない（参考として比と区間を 0.2 に載せる）。
- M5 の飽和: 判定に使える（飽和かつ分母飽和）経路×セッションは **300 / 300**。案 1 で除外したセッションは **0 件**（負荷生成 CPU の最大は 400 の 69.84%、70% まで 0.16 ポイント）。判定不能になった M5 の項目はない。全経路・全腕で A/A の有効 m は 10 / 予定 10。
- 全 50 の M5 セッションで、サーバの起動時の出力が `accept loop thread: tokio-rt-worker` だった（回収した server.log を全件確認。実行 2 の最初の M5 セッションは計測中にも確認）。腕の reject-server は全腕で reject_src がハーネスの commit と一致し、base と base-aa は同一 sha256。
- 設定ダンプは全腕で golden と一致、AC18 は全腕 pass。応答の事前直列化（#1106）は実施せず（判断基準を満たさない）。
- 道具の不具合は見つからず、ハーネスは変更していない（3 回とも同じ commit）。
- #1107 の受け入れ条件との対応: Go / No-Go と根拠（閾値と実測値）・設定ダンプの golden 一致・実施しなかった項目の記録は満たす。M3（w1c256 の CPU/req・p99・RSS）と M5（6 経路の RPS・CPU/req）は区間付きで出ている。M1 は本ハーネスが単一点計測のため飽和 4 条件のうち RPS の伸びを評価できず常に「未飽和」（result は null、6 節）で、参考点 w2c256 は worker_util の条件を満たすセッションが不足して比が出ていない（4 節）。この 2 点を受け入れ条件の充足とみなすかは人の判断に残す。

## 0.1 M5 の飽和の実測（接続 256、全腕・全セッション）

- 条件はサーバ CPU >= 95%・負荷生成 CPU < 70%・RPS の伸び（128→256）< 2%・エラー 0（閾値は変えていない）。
- 除外セッション一覧（案 1、負荷生成 CPU 70% 以上 または他の未飽和・分母未飽和）: なし。

**経路ごとの飽和**

| 経路 | n | 判定に使える | サーバ CPU % | 負荷生成 CPU % | RPS の伸び % | 除外 |
|---|---|---|---|---|---|---|
| gate_401 | 50 | 50 | 99.60〜99.80 | 48.56〜50.04 | -0.17〜1.30 | 0 |
| gate_403 | 50 | 50 | 99.45〜99.80 | 49.36〜51.28 | -0.47〜0.89 | 0 |
| gate_429 | 50 | 50 | 99.60〜99.80 | 48.69〜50.36 | -0.58〜0.56 | 0 |
| not_found_404 | 50 | 50 | 99.60〜99.80 | 48.35〜50.39 | -0.44〜0.86 | 0 |
| payload_too_large_413 | 50 | 50 | 98.65〜98.95 | 67.67〜68.82 | -0.57〜0.37 | 0 |
| malformed_400 | 50 | 50 | 98.65〜98.95 | 68.69〜69.84 | -0.89〜0.71 | 0 |

## 0.2 M5 の CPU/req の比（対 base、10 ラウンドの中央値の比と 95% 区間、参考）

- 判定には使っていない（0 節のとおり、主指標で No-Go が先に確定する）。T_used は gate 系 1.5%・404/413 2.0%・400 2.5%（実行内 A/A）。
- s3-time は全経路で 0.5〜1.2% 下がった（区間も 1 未満）が、主指標（M1/M3）では 0.36% で T_used 5% に届かない。

| 腕 | gate_401 | gate_403 | gate_429 | not_found_404 | payload_too_large_413 | malformed_400 |
|---|---|---|---|---|---|---|
| derived-flags | 1.0014 [0.9979, 1.0049] | 1.0007 [0.9971, 1.0029] | 1.0000 [0.9972, 1.0028] | 0.9957 [0.9936, 0.9993] | 0.9983 [0.9937, 1.0036] | 0.9990 [0.9936, 1.0027] |
| sync-direct | 1.0049 [1.0007, 1.0077] | 1.0022 [0.9986, 1.0036] | 1.0021 [0.9986, 1.0056] | 1.0021 [0.9993, 1.0057] | 0.9988 [0.9954, 1.0019] | 0.9980 [0.9938, 1.0005] |
| s3-time | 0.9923 [0.9895, 0.9951] | 0.9884 [0.9863, 0.9906] | 0.9902 [0.9887, 0.9915] | 0.9886 [0.9872, 0.9922] | 0.9947 [0.9913, 0.9976] | 0.9938 [0.9894, 0.9980] |
| base-aa | 1.0014 [0.9986, 1.0042] | 0.9986 [0.9971, 1.0029] | 1.0000 [0.9979, 1.0035] | 0.9972 [0.9950, 1.0028] | 0.9966 [0.9925, 1.0002] | 0.9958 [0.9912, 1.0015] |

## 0.3 実行（VM）ごとの記録

- BENCH_GIT_REF は 3 回とも同じ 40 桁 SHA（ハーネス commit 09005c60dab2bc71c3b0bbf205099787d4defd92、dirty: false）。各回は Cloud Router・Cloud NAT の作成 → VM 作成（未使用の負荷生成 VM は直後に削除）→ prepare → トポロジ確認 → detach → 回収・照合 → 削除 の順。
- 持ち越し（実行 1→2→3）は push・VM 上の照合・next の展開前後の照合・--next-run の commit と boot の検査、analyze の実行番号の検査がすべて通った。BLOCKED（静穏未達）・期限切れは 0 件。
- 各回の後片付け: VM → Cloud NAT → Cloud Router の順で削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて 0 件（各一覧の終了コード 0・エラー出力なし）であることを 3 回とも確認した。ネットワーク・サブネット・ファイアウォールは残した。
- 認証: 10 分ごとの `gcloud auth print-access-token` は 1 回だけ失敗した（実行 1 の計測中、19:32 UTC）。利用者の再ログインで 1 分以内に復旧し、切り離したジョブは止まらず、データの欠落はない。その間に新しい資源は作っていない。
- 手元の作業ディレクトリが計測中に外部要因で消えた（実行 1 の終盤）。回収前だったため失われたデータはなく、同じ commit で作り直し、以後の回収物は作業ディレクトリの外に置いた。

| 実行 | M1/M3 件数 | M5 件数 | 資源の稼働 (UTC) | サーバ VM (h) | 計測 (UTC) |
|---|---|---|---|---|---|
| 1 | 115 | 0 | 18:07〜21:06 | 約 2.97 | 18:17:39〜21:02:41 |
| 2 | 35 | 20 | 21:06〜23:53 | 約 2.78 | 21:12:08〜23:51:50 |
| 3 | 0 | 30 | 23:54〜02:51 | 約 2.95 | 23:59:47〜02:44:18 |

## 0.4 時間と費用（概算）

- 全体（最初の Cloud Router の作成から最後の 5 種 0 件の確認まで）: 2026-12-13 18:07 〜 2026-12-14 02:51 UTC の約 8.7 時間。見積もり（約 8.1 時間 + 準備・回収）どおり。
- VM: サーバ VM 計約 8.70 時間（8 vCPU）、未使用の負荷生成 VM 計約 8 分。安全側単価 0.08 USD/vCPU-時で約 5.65 USD。Cloud NAT 約 8.7 時間で 0.5 USD 未満の見込み。合計 **約 6.1 USD**（事前の見込み約 5.5 USD、上限 10 USD 以内）。請求の確定値は未確認。
- max-run-duration は実行 1・2・3 で 225m・210m・215m（BENCH_RUN_TIMEOUT は 210m・195m・200m）。いずれもジョブは期限の前に終わり、自動削除は使わずに済んだ。

## 1. 結論

| 項目 | イシュー | 判定 | 改善幅 | T_used | 根拠 |
|---|---|---|---:|---:|---|
| 導出フラグ分岐 | #1103 | No-Go | -0.44% | 5.00% | 改善幅 -0.44% が T_used 5.00% 未満 |
| 同期ハンドラの直接呼び出し | #1104 | No-Go | 0.12% | 5.00% | 改善幅 0.12% が T_used 5.00% 未満 |
| 時刻取得の削減 | #1105 | No-Go | 0.36% | 5.00% | 改善幅 0.36% が T_used 5.00% 未満 |
| 応答の事前直列化 | #1106 | 実施せず | | | 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）（serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）） |

## 2. 手順

- 腕: base, base-aa, derived-flags, sync-direct, s3-time。base-aa は base と同一バイナリ（sha256 一致を確認済み）で、実行内の A/A 対照として MDE を求める。
- 1 ラウンドで全腕を 1 回ずつシード付き無作為順に測る。毎セッションでサーバを再起動し、直前に静穏確認を通す。
- M1/M3: 30 ラウンド、点 ワーカ x 接続の固定 2 点（判定は w1c256 のみ。他は参考）。M5: 10 ラウンド。
- 閾値: T_run = ceil_0.5%(3 x MDE_run)（最小 1 刻み）、T_used = max(T_run, T_ref)。T_ref は #1073 の同点・同指標の T（使用可のものだけ）。
- go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。
- 区間（95%）は記録するが判定に使わない。A/A で区間判定の偽陽性が高かったため。

- 実行（VM）: 3 回に分けて測った。件数（M1/M3・M5）: 実行 1 = 115・0、実行 2 = 35・20、実行 3 = 0・30。実行番号は匿名の連番で、実行ごとの環境は meta.json にある。

- T_ref: #1073 の同点・同指標の T（使用可のもの）を下限として使う

## 3. 閾値（実行内 A/A）

| 指標 | m(base) | m(A/A) | MDE_run | T_run | T_ref | T_used | 使用可 |
|---|---:|---:|---:|---:|---:|---:|---|
| m13:w1c256:machine_cpu_us_per_req | 30 | 30 | 1.45% | 4.50% | 4.50% | 4.50% | はい |
| m13:w1c256:p99_ms | 30 | 30 | 6.80% | 20.50% | 11.50% | 20.50% | はい |
| m13:w1c256:rps | 30 | 30 | 1.49% | 4.50% | 5.50% | 5.50% | はい |
| m13:w1c256:rss_hwm_kib | 30 | 30 | 2.29% | 7.00% | なし | 7.00% | はい |
| m13:w1c256:server_cpu_us_per_req | 30 | 30 | 1.54% | 5.00% | 5.00% | 5.00% | はい |
| m5:gate_401:cpu_per_request_us | 10 | 10 | 0.44% | 1.50% | なし | 1.50% | はい |
| m5:gate_401:rps | 10 | 10 | 0.43% | 1.50% | なし | 1.50% | はい |
| m5:gate_403:cpu_per_request_us | 10 | 10 | 0.50% | 1.50% | なし | 1.50% | はい |
| m5:gate_403:rps | 10 | 10 | 0.46% | 1.50% | なし | 1.50% | はい |
| m5:gate_429:cpu_per_request_us | 10 | 10 | 0.37% | 1.50% | なし | 1.50% | はい |
| m5:gate_429:rps | 10 | 10 | 0.38% | 1.50% | なし | 1.50% | はい |
| m5:malformed_400:cpu_per_request_us | 10 | 10 | 0.74% | 2.50% | なし | 2.50% | はい |
| m5:malformed_400:rps | 10 | 10 | 0.80% | 2.50% | なし | 2.50% | はい |
| m5:not_found_404:cpu_per_request_us | 10 | 10 | 0.58% | 2.00% | なし | 2.00% | はい |
| m5:not_found_404:rps | 10 | 10 | 0.61% | 2.00% | なし | 2.00% | はい |
| m5:payload_too_large_413:cpu_per_request_us | 10 | 10 | 0.59% | 2.00% | なし | 2.00% | はい |
| m5:payload_too_large_413:rps | 10 | 10 | 0.59% | 2.00% | なし | 2.00% | はい |

## 4. 指標ごとの比（腕 / base）

| 腕 | 指標 | n | 比 | 95% 区間 |
|---|---|---:|---:|---|
| base-aa | m13:w1c256:machine_cpu_us_per_req | 30 | 1.0034 | [0.9924, 1.0123] |
| base-aa | m13:w1c256:p99_ms | 30 | 0.9890 | [0.9504, 1.0477] |
| base-aa | m13:w1c256:rps | 30 | 1.0013 | [0.9913, 1.0123] |
| base-aa | m13:w1c256:rss_hwm_kib | 30 | 0.9967 | [0.9895, 1.0199] |
| base-aa | m13:w1c256:server_cpu_us_per_req | 30 | 0.9992 | [0.9876, 1.0087] |
| base-aa | m13:w2c256:p99_ms | 不足 | | |
| base-aa | m13:w2c256:rps | 不足 | | |
| base-aa | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| base-aa | m5:gate_401:cpu_per_request_us | 10 | 1.0014 | [0.9986, 1.0042] |
| base-aa | m5:gate_401:rps | 10 | 0.9986 | [0.9959, 1.0017] |
| base-aa | m5:gate_403:cpu_per_request_us | 10 | 0.9986 | [0.9971, 1.0029] |
| base-aa | m5:gate_403:rps | 10 | 1.0014 | [0.9969, 1.0028] |
| base-aa | m5:gate_429:cpu_per_request_us | 10 | 1.0000 | [0.9979, 1.0035] |
| base-aa | m5:gate_429:rps | 10 | 1.0000 | [0.9967, 1.0019] |
| base-aa | m5:malformed_400:cpu_per_request_us | 10 | 0.9958 | [0.9912, 1.0015] |
| base-aa | m5:malformed_400:rps | 10 | 1.0040 | [0.9981, 1.0090] |
| base-aa | m5:not_found_404:cpu_per_request_us | 10 | 0.9972 | [0.9950, 1.0028] |
| base-aa | m5:not_found_404:rps | 10 | 1.0030 | [0.9967, 1.0048] |
| base-aa | m5:payload_too_large_413:cpu_per_request_us | 10 | 0.9966 | [0.9925, 1.0002] |
| base-aa | m5:payload_too_large_413:rps | 10 | 1.0041 | [0.9995, 1.0079] |
| derived-flags | m13:w1c256:machine_cpu_us_per_req | 30 | 1.0057 | [0.9994, 1.0160] |
| derived-flags | m13:w1c256:p99_ms | 30 | 0.9970 | [0.9638, 1.0545] |
| derived-flags | m13:w1c256:rps | 30 | 0.9960 | [0.9866, 1.0070] |
| derived-flags | m13:w1c256:rss_hwm_kib | 30 | 0.9920 | [0.9829, 1.0051] |
| derived-flags | m13:w1c256:server_cpu_us_per_req | 30 | 1.0044 | [0.9930, 1.0141] |
| derived-flags | m13:w2c256:p99_ms | 不足 | | |
| derived-flags | m13:w2c256:rps | 不足 | | |
| derived-flags | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| derived-flags | m5:gate_401:cpu_per_request_us | 10 | 1.0014 | [0.9979, 1.0049] |
| derived-flags | m5:gate_401:rps | 10 | 0.9991 | [0.9955, 1.0021] |
| derived-flags | m5:gate_403:cpu_per_request_us | 10 | 1.0007 | [0.9971, 1.0029] |
| derived-flags | m5:gate_403:rps | 10 | 1.0001 | [0.9976, 1.0038] |
| derived-flags | m5:gate_429:cpu_per_request_us | 10 | 1.0000 | [0.9972, 1.0028] |
| derived-flags | m5:gate_429:rps | 10 | 0.9997 | [0.9972, 1.0035] |
| derived-flags | m5:malformed_400:cpu_per_request_us | 10 | 0.9990 | [0.9936, 1.0027] |
| derived-flags | m5:malformed_400:rps | 10 | 1.0006 | [0.9966, 1.0068] |
| derived-flags | m5:not_found_404:cpu_per_request_us | 10 | 0.9957 | [0.9936, 0.9993] |
| derived-flags | m5:not_found_404:rps | 10 | 1.0042 | [1.0013, 1.0070] |
| derived-flags | m5:payload_too_large_413:cpu_per_request_us | 10 | 0.9983 | [0.9937, 1.0036] |
| derived-flags | m5:payload_too_large_413:rps | 10 | 1.0018 | [0.9959, 1.0061] |
| sync-direct | m13:w1c256:machine_cpu_us_per_req | 30 | 1.0064 | [0.9921, 1.0161] |
| sync-direct | m13:w1c256:p99_ms | 30 | 0.9931 | [0.9576, 1.0549] |
| sync-direct | m13:w1c256:rps | 30 | 1.0013 | [0.9869, 1.0140] |
| sync-direct | m13:w1c256:rss_hwm_kib | 30 | 0.9949 | [0.9902, 1.0096] |
| sync-direct | m13:w1c256:server_cpu_us_per_req | 30 | 0.9988 | [0.9858, 1.0127] |
| sync-direct | m13:w2c256:p99_ms | 不足 | | |
| sync-direct | m13:w2c256:rps | 不足 | | |
| sync-direct | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| sync-direct | m5:gate_401:cpu_per_request_us | 10 | 1.0049 | [1.0007, 1.0077] |
| sync-direct | m5:gate_401:rps | 10 | 0.9965 | [0.9929, 0.9994] |
| sync-direct | m5:gate_403:cpu_per_request_us | 10 | 1.0022 | [0.9986, 1.0036] |
| sync-direct | m5:gate_403:rps | 10 | 0.9984 | [0.9967, 1.0015] |
| sync-direct | m5:gate_429:cpu_per_request_us | 10 | 1.0021 | [0.9986, 1.0056] |
| sync-direct | m5:gate_429:rps | 10 | 0.9976 | [0.9949, 1.0016] |
| sync-direct | m5:malformed_400:cpu_per_request_us | 10 | 0.9980 | [0.9938, 1.0005] |
| sync-direct | m5:malformed_400:rps | 10 | 1.0015 | [0.9992, 1.0062] |
| sync-direct | m5:not_found_404:cpu_per_request_us | 10 | 1.0021 | [0.9993, 1.0057] |
| sync-direct | m5:not_found_404:rps | 10 | 0.9975 | [0.9950, 1.0004] |
| sync-direct | m5:payload_too_large_413:cpu_per_request_us | 10 | 0.9988 | [0.9954, 1.0019] |
| sync-direct | m5:payload_too_large_413:rps | 10 | 1.0009 | [0.9975, 1.0047] |
| s3-time | m13:w1c256:machine_cpu_us_per_req | 30 | 0.9951 | [0.9882, 1.0034] |
| s3-time | m13:w1c256:p99_ms | 30 | 0.9936 | [0.9665, 1.0540] |
| s3-time | m13:w1c256:rps | 30 | 1.0037 | [0.9909, 1.0148] |
| s3-time | m13:w1c256:rss_hwm_kib | 30 | 0.9822 | [0.9769, 0.9963] |
| s3-time | m13:w1c256:server_cpu_us_per_req | 30 | 0.9964 | [0.9849, 1.0088] |
| s3-time | m13:w2c256:p99_ms | 不足 | | |
| s3-time | m13:w2c256:rps | 不足 | | |
| s3-time | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| s3-time | m5:gate_401:cpu_per_request_us | 10 | 0.9923 | [0.9895, 0.9951] |
| s3-time | m5:gate_401:rps | 10 | 1.0080 | [1.0051, 1.0107] |
| s3-time | m5:gate_403:cpu_per_request_us | 10 | 0.9884 | [0.9863, 0.9906] |
| s3-time | m5:gate_403:rps | 10 | 1.0112 | [1.0097, 1.0145] |
| s3-time | m5:gate_429:cpu_per_request_us | 10 | 0.9902 | [0.9887, 0.9915] |
| s3-time | m5:gate_429:rps | 10 | 1.0095 | [1.0078, 1.0115] |
| s3-time | m5:malformed_400:cpu_per_request_us | 10 | 0.9938 | [0.9894, 0.9980] |
| s3-time | m5:malformed_400:rps | 10 | 1.0056 | [1.0008, 1.0103] |
| s3-time | m5:not_found_404:cpu_per_request_us | 10 | 0.9886 | [0.9872, 0.9922] |
| s3-time | m5:not_found_404:rps | 10 | 1.0115 | [1.0084, 1.0135] |
| s3-time | m5:payload_too_large_413:cpu_per_request_us | 10 | 0.9947 | [0.9913, 0.9976] |
| s3-time | m5:payload_too_large_413:rps | 10 | 1.0050 | [1.0010, 1.0090] |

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
| gate_401 | base | 10 | 10 | 10 | 10 | なし |
| gate_401 | base-aa | 10 | 10 | 10 | 10 | なし |
| gate_401 | derived-flags | 10 | 10 | 10 | 10 | なし |
| gate_401 | s3-time | 10 | 10 | 10 | 10 | なし |
| gate_401 | sync-direct | 10 | 10 | 10 | 10 | なし |
| gate_403 | base | 10 | 10 | 10 | 10 | なし |
| gate_403 | base-aa | 10 | 10 | 10 | 10 | なし |
| gate_403 | derived-flags | 10 | 10 | 10 | 10 | なし |
| gate_403 | s3-time | 10 | 10 | 10 | 10 | なし |
| gate_403 | sync-direct | 10 | 10 | 10 | 10 | なし |
| gate_429 | base | 10 | 10 | 10 | 10 | なし |
| gate_429 | base-aa | 10 | 10 | 10 | 10 | なし |
| gate_429 | derived-flags | 10 | 10 | 10 | 10 | なし |
| gate_429 | s3-time | 10 | 10 | 10 | 10 | なし |
| gate_429 | sync-direct | 10 | 10 | 10 | 10 | なし |
| malformed_400 | base | 10 | 10 | 10 | 10 | なし |
| malformed_400 | base-aa | 10 | 10 | 10 | 10 | なし |
| malformed_400 | derived-flags | 10 | 10 | 10 | 10 | なし |
| malformed_400 | s3-time | 10 | 10 | 10 | 10 | なし |
| malformed_400 | sync-direct | 10 | 10 | 10 | 10 | なし |
| not_found_404 | base | 10 | 10 | 10 | 10 | なし |
| not_found_404 | base-aa | 10 | 10 | 10 | 10 | なし |
| not_found_404 | derived-flags | 10 | 10 | 10 | 10 | なし |
| not_found_404 | s3-time | 10 | 10 | 10 | 10 | なし |
| not_found_404 | sync-direct | 10 | 10 | 10 | 10 | なし |
| payload_too_large_413 | base | 10 | 10 | 10 | 10 | なし |
| payload_too_large_413 | base-aa | 10 | 10 | 10 | 10 | なし |
| payload_too_large_413 | derived-flags | 10 | 10 | 10 | 10 | なし |
| payload_too_large_413 | s3-time | 10 | 10 | 10 | 10 | なし |
| payload_too_large_413 | sync-direct | 10 | 10 | 10 | 10 | なし |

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
- 複数の実行（VM）にまたがる。実行ごとに別の VM・物理ホストになり、「同じ VM での相対比較」の前提が崩れる。実行間の差は MDE_run に混ざり、検出できない。ラウンド（全腕 1 回ずつ）は 1 つの実行の中に収める（実行をまたぐのは M1/M3 と M5 の境のみ）。


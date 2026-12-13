# S3 項目ごとの計測（#1107）— GCP 再 smoke（物理コア単位の割り当て・2 回の VM 実行、3 ラウンド、参考値）

> 本ファイルは `s3-measure.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

> **3 ラウンド（M1/M3・M5 とも）の再 smoke。2 台の VM（実行 1・実行 2）に分けて回した。Go / No-Go 表と比はすべて参考値で、項目の判定ではない。本番に進むかを決める材料として出す。**

## 0. 再 smoke の結論

- M5 は一部の経路で飽和した。判定に使える（飽和かつ分母飽和）経路×セッションは 60 / 90 件。gate 3 経路（401/403/429）と 404 は全 15 セッションで飽和し、413 と 400 は飽和しなかった（413 は 15 件中 1 件だけ飽和したが、分母飽和を満たさず判定には使えない）。
- 飽和した 4 経路ではサーバ CPU 99.6〜99.8%（条件 95% 以上）、負荷生成 CPU 48.5〜50.8%（条件 70% 未満）、RPS の伸び 1% 未満（条件 2% 未満）。前回（4 vCPU ずつ・SMT 共有）は 0 / 90 件だったので、#1195 の物理コア単位の割り当て（サーバ 1 物理コア = cpu 0,4、負荷生成 3 物理コア = 1-3,5-7）は gate・404 には効いた。
- 413 と 400 はサーバ CPU が 93.9〜95.0% で止まり、95% に届かない。負荷生成 CPU は 64.6〜66.3% で条件（70% 未満）を満たし、接続を 128 から 256 に増やしても RPS はほぼ伸びない（-1.0〜0.6%）。つまり負荷生成の能力不足ではなく、残り約 5% のサーバ側の空きの原因は未特定（bench-reject.sh ではこの 2 経路だけが 1 リクエストごとに接続し直す reconnect_each で測られ、分母も healthy.reconnect_each になる。接続の確立と切断の待ちが効いている可能性があるが、確かめていない）。
- このまま本番を回すと、413 と 400 の CPU/req は非退行の評価に使えない（A/A の有効値 0）。s3_measure の規則では非退行は主指標の改善幅が T_used 以上のときだけ評価するので、出せなくなるのは Go だけ。改善幅が T_used 未満なら、T_run が 5% 以下で No-Go、超えれば判定不能（保留）は従来どおり出る。今回の改善幅は -0.06〜1.22% で、本番で T_run が 5% 以下になれば 3 項目とも No-Go で確定しうる。Go の余地を残すなら、本番の前に 413・400 の扱いを決める必要がある。
- M1/M3 は 3 ラウンドで、主指標（w1c256 の CPU/req）の MDE_run 3.05%、T_run 9.50%。前回（3.02%・9.50%）とほぼ同じ。3 項目とも改善幅が T_used 未満で判定不能（参考）。
- VM をまたぐ再開は実機で 1 回通った。実行 1 の VM で prepare → first（腕のビルドと oha）→ detach → status → collect → 削除、実行 2 の別の VM で prepare → push → next（照合・展開・--next-run の resume）→ collect → 照合 → analyze まで、すべて成功した。別の VM で腕のバイナリ（core-bench・reject-server・reject-load）がそのまま動いた。
- 道具の不具合を 1 件見つけて直した: s3-measure.sh の boot_id の読み取りが `[ -s ]` で判定しており、/proc のファイルは stat の大きさが 0 のため、実機では run が必ず「boot_id を読めない」で止まった（オフラインのテストは通常のファイルを fixture にしていたため検出できなかった）。中身を読んで空でないことで判定するよう直し、回帰テストを付けた。修正は実行 1 の記録の前だったため、同じ VM で修正後の commit に切り替え、腕のビルドからやり直した（実行 1・2 とも同じ修正後の commit）。

## 0.1 M5 の飽和の実測（接続 256、全腕・全セッション）

**経路ごとの飽和**

| 経路 | n | 判定に使える | サーバ CPU %（条件 >= 95） | 負荷生成 CPU %（条件 < 70） | RPS の伸び %（128→256、条件 < 2） | 未達の条件（件数） |
|---|---|---|---|---|---|---|
| gate_401 | 15 | 15 | 99.60〜99.80 | 48.54〜49.81 | -0.09〜0.65 | なし |
| gate_403 | 15 | 15 | 99.60〜99.75 | 49.73〜50.81 | -0.01〜0.69 | なし |
| gate_429 | 15 | 15 | 99.60〜99.75 | 48.81〜49.94 | -0.15〜0.72 | なし |
| not_found_404 | 15 | 15 | 99.60〜99.75 | 48.54〜50.51 | 0.09〜0.79 | なし |
| payload_too_large_413 | 15 | 0 | 93.90〜95.04 | 64.59〜65.36 | -1.00〜0.37 | server_cpu=14 |
| malformed_400 | 15 | 0 | 93.95〜94.89 | 65.17〜66.29 | -0.78〜0.59 | server_cpu=15 |

**各系統の主な値（中央値、参考値。M1/M3 は w1c256、M5 は接続 256。413 は未飽和）**

| 腕 | CPU/req (us) | 比（対 base） | RPS | p99 (ms) | RSS hwm (KiB) | M5 gate_401 RPS / CPU/req (us) | M5 404 RPS / CPU/req (us) | M5 413 RPS / CPU/req (us) |
|---|---|---|---|---|---|---|---|---|
| base | 5.743 | 1.0000 | 174413 | 1.956 | 5404 | 277844 / 7.18 | 282534 / 7.06 | 90136 / 20.81 |
| base-aa | 5.781 | 1.0067 | 173426 | 2.006 | 5376 | 277400 / 7.20 | 282746 / 7.05 | 90388 / 20.75 |
| derived-flags | 5.747 | 1.0006 | 174465 | 1.947 | 5444 | 278470 / 7.17 | 283616 / 7.04 | 90557 / 20.71 |
| sync-direct | 5.724 | 0.9968 | 174806 | 1.904 | 5400 | 278246 / 7.18 | 282245 / 7.07 | 90824 / 20.69 |
| s3-time | 5.673 | 0.9878 | 176396 | 1.939 | 5592 | 280861 / 7.11 | 285522 / 6.99 | 90803 / 20.68 |

## 0.2 413・400 をどうするか（README の次の手順の評価）

- 結論: README の 3 つ（vCPU 比の見直し・C・B）はどれも推さない。根拠は次のとおり。
- 分母も同じ: 413・400 の分母の healthy.reconnect_each（拒否しない正常応答を 1 リクエストごとに接続し直して測る）もサーバ CPU 93.64〜95.04%・負荷生成 64.64〜65.77%・RPS の伸び -1.21〜0.63% で、15 件中 1 件しか飽和しなかった。keep-alive の分母（healthy.keep_alive）は 15 件すべて飽和（サーバ 99.65〜99.80%）。拒否経路ではなく、reconnect_each という測り方そのものが 95% に届かない。
- 必要な容量比の計算し直し（README の式 L / S > 0.95 x 比 / 0.70、比 = 負荷生成の使用 vCPU / サーバの使用 vCPU）: gate・404 は サーバ約 1.99 vCPU・負荷生成約 2.97 vCPU で比約 1.49、必要な L / S は約 2.0。413・400 は サーバ約 1.89 vCPU・負荷生成約 3.9 vCPU で比約 2.06、必要な L / S は約 2.8。現行は L / S = 3 で、どちらも満たしている（README の表の 1.4・1.9 は SMT 共有下の値から出した過小な見積りだった）。サーバが 95% に達しても 413 の負荷生成は約 65% で条件内に収まる見込みで、容量比は律速ではない。
- README の次善の順は「vCPU 比の見直し → C（大きい VM）→ B（負荷生成を別 VM）」で、いずれも負荷生成の能力不足（負荷生成 CPU が 70% 以上）を前提にした対処。今回の 413・400 は負荷生成 CPU が 65% 前後で条件を満たし、上の計算でも容量比は足りており、前提に当たらない。
- vCPU 比の見直し: 8 vCPU では物理コア単位の割り当てはサーバ 1・2・3 物理コアしかなく、サーバ 1 物理コアが最小。サーバを 2 物理コアにすると、gate 系は負荷生成 3 物理コア（6 vCPU）で約 49% を使っている（約 2.9 vCPU）ので、RPS が 2 倍になれば負荷生成 2 物理コア（4 vCPU）では足りず、今飽和している 4 経路が未飽和に戻る見込み。推さない。
- C（大きい VM）: 余るのは負荷生成側で、413・400 の律速（サーバ側の約 5% の空き）には効かない見込み。さらに benches/infra/run.sh はサーバ 8 vCPU 固定（#1076 の承認範囲）で、型を変えるには承認範囲の変更が要る。推さない。
- B（負荷生成を別 VM）: ループバックの代わりに実ネットワークを通すため、接続ごとの往復が増え、接続し直す経路（reconnect_each）ではサーバ CPU がさらに上がりにくくなる見込み。道具の改修も大きい。推さない。
- 推奨: Go の余地を残すなら、3 つのどれにも進まず、先に reconnect_each での約 5% の空きの原因を確かめる短い診断を入れる（1 台・この 2 経路だけを bench-reject.sh で数回、サーバ CPU の内訳（user/system/softirq/idle）と accept・close の待ちを見る。30 分・1 USD 未満の見込み）。原因が接続の確立・切断の待ちなら、M5 の 413・400 の扱い（接続数・計測条件、または非退行の評価方法）の見直しをユーザーが判断する。飽和の閾値（95% / 70%）は README のとおり変えていない。

## 0.3 VM をまたぐ再開の実機確認

- 区切り: --run-sessions 10（実行 1: M1/M3 2 ラウンド）→ 20（実行 2: M1/M3 の残り 1 ラウンド + M5 3 ラウンド）。腕の数 5 の倍数・ラウンドの途中で切らない、を守り、実行 2 は本番の実行 2 と同じ「M1/M3 の残り → M5」の形にした。
- tar の実サイズ: 実行 1 は 10,936,320 バイト（117 ファイル）、実行 2 は 12,185,600 バイト（482 ファイル）。
- IAP 越しの転送: collect（状態確認・VM での梱包・tar と記録の 2 回の get・照合）は実行 1 が約 10 秒、実行 2 が約 11 秒。push（手元の照合・2 回の put・VM 上の照合）は約 10 秒。README の回収の余裕（900 秒）に対して十分小さい。
- 照合: collect の VM 報告との照合（sha256・一覧・件数）、push の手元と VM 上の照合、next の展開前後の照合、--next-run での commit と boot の検査、analyze の実行番号の検査（連番・重複・順序）がすべて通った。結果 JSON の runs は 実行 1 = M1/M3 10・M5 0、実行 2 = M1/M3 5・M5 15。
- max-run-duration の余裕: 実行 1（2h）はジョブ終了時点で VM の残り寿命 81 分、実行 2（3h）は 85 分。detach の timeout（残り寿命から 900 秒引いた値と BENCH_RUN_TIMEOUT の小さい方）に対してジョブは実行 1 で 19 分、実行 2 で 91 分で終わった。
- 実機の `s3-vm.sh first`: 腕 4 本のビルドと検査は 259 秒（約 4.3 分）。oha 1.15.0 の導入は実行 2 で導入・展開・検査を合わせて約 131 秒（実行 1 は最初の試行で導入済みのため、やり直しでは導入されていない）。
- README との差: create の直後に未使用の負荷生成 VM の削除に約 2 分かかり、その間に SSH が使えるようになったため、`sleep 90` を置かずに prepare が 1 回で通った。

## 0.4 本番（3 回に分ける）の見積りの更新

- 1 セッションあたりの実時間（静穏待ちを含む）: M1/M3 86.7 秒、M5 324.9 秒。前回の smoke（86.7 秒・325.0 秒）と同じで、物理コア単位の割り当てで M5 の所要時間は変わらなかった。
- 本番（--rounds 30 --m5-rounds 10、M1/M3 150 件・M5 50 件）の計測は約 8.12 時間。README の 3 分割（115 / 55 / 30）はそのまま使える。
- 準備・回収の上乗せ（実測から）: 実行 1 が約 13 分（作成と未使用 VM の削除 2.5 分・prepare 1 分・oha 2 分・腕のビルド 4.3 分・回収と削除 1.5 分ほか）、実行 2・3 が約 8 分。max-run-duration 4h・BENCH_RUN_TIMEOUT 225m のとき、detach の期限は VM の作成から detach まで約 4 分として約 221 分（残り寿命から回収の余裕 900 秒を引いた値）。ジョブの見込みは実行 1 が約 173 分（oha 約 2 分・腕のビルド約 4.3 分・計測 2.77 時間）、実行 2 が約 161 分、実行 3 が約 165 分で、余裕は約 48・60・56 分（ジョブの 17〜23%）。静穏待ちが今回より長引くと縮むが、BLOCKED・期限切れは README の again で同じ VM で続けられる。道具の見積りは 1 回 5.28 USD で上限内。
- 費用（安全側単価 0.08 USD/vCPU-時、未使用 VM を即削除して 1 台ぶん）: 3 回で約 5.51 USD + Cloud NAT。ただし上のとおり 413・400 が未飽和のままでは Go を出せないため、Go の余地を残すなら本番の前に 0.2 の診断を推す。No-Go で確定させるだけでよいなら、このまま本番に進める。

**3 回に分けたときの所要時間（実測の 1 セッションあたり時間で計算）**

| 回 | M1/M3 件数 | M5 件数 | 計測 (h) | 上乗せ込み (h) | 費用の概算 (USD) |
|---|---|---|---|---|---|
| 1 | 115 | 0 | 2.77 | 2.99 | 1.91 |
| 2 | 35 | 20 | 2.65 | 2.78 | 1.78 |
| 3 | 0 | 30 | 2.71 | 2.84 | 1.82 |

## 0.5 実際にかかった時間と費用（概算）

- 全体（Cloud Router の作成から後始末の確認まで）: 約 138 分。うち boot_id の不具合の発見・修正・やり直しで約 16 分。
- VM の稼働: 実行 1 のサーバ VM 約 41.5 分、実行 2 のサーバ VM 約 96 分、未使用の負荷生成 VM は各約 2.3 分。Cloud NAT は約 2.3 時間。
- 費用（概算）: VM は安全側単価で約 1.52 USD、Cloud NAT は数十セント以下の見込みで、合計 2 USD 未満と見込む（事前の見積りは道具の安全側で 2 回合計 6.60 USD、上限 10 USD 以内）。請求の確定値は未確認。
- 後始末: 実行 1 の VM は回収・照合の後に削除し、その後に実行 2 の VM を作った（2 台を同時に動かしていない）。最後に VM、Cloud NAT、Cloud Router の順で削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて 0 件（各一覧の終了コード 0・エラー出力なし）であることを確認した。ネットワーク・サブネット・ファイアウォールは残した。
- 認証の確認: 計測中は手元の確認ループ（ssh で計測を握らない）で 10 分ごとに `gcloud auth print-access-token` を実行し、15 回すべて成功した。detach は毎回すぐ戻った（前回の、起動の ssh が計測の終了まで戻らない問題は再発していない）。

## 1. 結論

| 項目 | イシュー | 判定 | 改善幅 | T_used | 根拠 |
|---|---|---|---:|---:|---|
| 導出フラグ分岐 | #1103 | 判定不能（保留） | -0.06% | 9.50% | 改善幅 -0.06% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 同期ハンドラの直接呼び出し | #1104 | 判定不能（保留） | 0.32% | 9.50% | 改善幅 0.32% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 時刻取得の削減 | #1105 | 判定不能（保留） | 1.22% | 9.50% | 改善幅 1.22% が T_used 9.50% 未満で、T_run 9.50% が目標 5% を超えるため判定不能（保留） |
| 応答の事前直列化 | #1106 | 実施せず | | | 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）（serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）） |

## 2. 手順

- 腕: base, base-aa, derived-flags, sync-direct, s3-time。base-aa は base と同一バイナリ（sha256 一致を確認済み）で、実行内の A/A 対照として MDE を求める。
- 1 ラウンドで全腕を 1 回ずつシード付き無作為順に測る。毎セッションでサーバを再起動し、直前に静穏確認を通す。
- M1/M3: 3 ラウンド、点 ワーカ x 接続の固定 2 点（判定は w1c256 のみ。他は参考）。M5: 3 ラウンド。
- 閾値: T_run = ceil_0.5%(3 x MDE_run)（最小 1 刻み）、T_used = max(T_run, T_ref)。T_ref は #1073 の同点・同指標の T（使用可のものだけ）。
- go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。
- 区間（95%）は記録するが判定に使わない。A/A で区間判定の偽陽性が高かったため。

- 実行（VM）: 2 回に分けて測った。件数（M1/M3・M5）: 実行 1 = 10・0、実行 2 = 5・15。実行番号は匿名の連番で、実行ごとの環境は meta.json にある。

- T_ref: #1073 の同点・同指標の T（使用可のもの）を下限として使う

## 3. 閾値（実行内 A/A）

| 指標 | m(base) | m(A/A) | MDE_run | T_run | T_ref | T_used | 使用可 |
|---|---:|---:|---:|---:|---:|---:|---|
| m13:w1c256:machine_cpu_us_per_req | 3 | 3 | 5.41% | 16.50% | 4.50% | 16.50% | はい |
| m13:w1c256:p99_ms | 3 | 3 | 6.54% | 20.00% | 11.50% | 20.00% | はい |
| m13:w1c256:rps | 3 | 3 | 3.20% | 10.00% | 5.50% | 10.00% | はい |
| m13:w1c256:rss_hwm_kib | 3 | 3 | 4.05% | 12.50% | なし | 12.50% | はい |
| m13:w1c256:server_cpu_us_per_req | 3 | 3 | 3.05% | 9.50% | 5.00% | 9.50% | はい |
| m5:gate_401:cpu_per_request_us | 3 | 3 | 0.74% | 2.50% | なし | 2.50% | はい |
| m5:gate_401:rps | 3 | 3 | 0.76% | 2.50% | なし | 2.50% | はい |
| m5:gate_403:cpu_per_request_us | 3 | 3 | 0.70% | 2.50% | なし | 2.50% | はい |
| m5:gate_403:rps | 3 | 3 | 0.68% | 2.50% | なし | 2.50% | はい |
| m5:gate_429:cpu_per_request_us | 3 | 3 | 0.28% | 1.00% | なし | 1.00% | はい |
| m5:gate_429:rps | 3 | 3 | 0.33% | 1.00% | なし | 1.00% | はい |
| m5:malformed_400:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:malformed_400:rps | 3 | 3 | 0.93% | 3.00% | なし | 3.00% | はい |
| m5:not_found_404:cpu_per_request_us | 3 | 3 | 0.63% | 2.00% | なし | 2.00% | はい |
| m5:not_found_404:rps | 3 | 3 | 0.70% | 2.50% | なし | 2.50% | はい |
| m5:payload_too_large_413:cpu_per_request_us | 0 | 0 | - | - | - | - | いいえ（A/A の有効値が 3 未満） |
| m5:payload_too_large_413:rps | 3 | 3 | 1.35% | 4.50% | なし | 4.50% | はい |

## 4. 指標ごとの比（腕 / base）

| 腕 | 指標 | n | 比 | 95% 区間 |
|---|---|---:|---:|---|
| base-aa | m13:w1c256:machine_cpu_us_per_req | 3 | 0.9924 | [0.9581, 1.0175] |
| base-aa | m13:w1c256:p99_ms | 3 | 1.0258 | [1.0052, 1.0754] |
| base-aa | m13:w1c256:rps | 3 | 0.9943 | [0.9779, 1.0191] |
| base-aa | m13:w1c256:rss_hwm_kib | 3 | 0.9948 | [0.9717, 1.0216] |
| base-aa | m13:w1c256:server_cpu_us_per_req | 3 | 1.0067 | [0.9823, 1.0216] |
| base-aa | m13:w2c256:p99_ms | 不足 | | |
| base-aa | m13:w2c256:rps | 不足 | | |
| base-aa | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| base-aa | m5:gate_401:cpu_per_request_us | 3 | 1.0028 | [0.9958, 1.0056] |
| base-aa | m5:gate_401:rps | 3 | 0.9984 | [0.9951, 1.0053] |
| base-aa | m5:gate_403:cpu_per_request_us | 3 | 0.9971 | [0.9957, 1.0043] |
| base-aa | m5:gate_403:rps | 3 | 1.0021 | [0.9960, 1.0052] |
| base-aa | m5:gate_429:cpu_per_request_us | 3 | 1.0014 | [1.0000, 1.0028] |
| base-aa | m5:gate_429:rps | 3 | 0.9987 | [0.9969, 1.0010] |
| base-aa | m5:malformed_400:cpu_per_request_us | 不足 | | |
| base-aa | m5:malformed_400:rps | 3 | 1.0034 | [0.9943, 1.0063] |
| base-aa | m5:not_found_404:cpu_per_request_us | 3 | 0.9986 | [0.9943, 1.0014] |
| base-aa | m5:not_found_404:rps | 3 | 1.0007 | [0.9988, 1.0063] |
| base-aa | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| base-aa | m5:payload_too_large_413:rps | 3 | 1.0028 | [0.9928, 1.0068] |
| derived-flags | m13:w1c256:machine_cpu_us_per_req | 3 | 0.9962 | [0.9663, 1.0296] |
| derived-flags | m13:w1c256:p99_ms | 3 | 0.9955 | [0.9589, 1.0233] |
| derived-flags | m13:w1c256:rps | 3 | 1.0003 | [0.9810, 1.0184] |
| derived-flags | m13:w1c256:rss_hwm_kib | 3 | 1.0074 | [0.9623, 1.0216] |
| derived-flags | m13:w1c256:server_cpu_us_per_req | 3 | 1.0006 | [0.9820, 1.0184] |
| derived-flags | m13:w2c256:p99_ms | 不足 | | |
| derived-flags | m13:w2c256:rps | 不足 | | |
| derived-flags | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| derived-flags | m5:gate_401:cpu_per_request_us | 3 | 0.9986 | [0.9931, 1.0028] |
| derived-flags | m5:gate_401:rps | 3 | 1.0023 | [0.9978, 1.0070] |
| derived-flags | m5:gate_403:cpu_per_request_us | 3 | 0.9971 | [0.9971, 1.0029] |
| derived-flags | m5:gate_403:rps | 3 | 1.0024 | [0.9975, 1.0041] |
| derived-flags | m5:gate_429:cpu_per_request_us | 3 | 0.9986 | [0.9944, 1.0000] |
| derived-flags | m5:gate_429:rps | 3 | 1.0025 | [0.9996, 1.0053] |
| derived-flags | m5:malformed_400:cpu_per_request_us | 不足 | | |
| derived-flags | m5:malformed_400:rps | 3 | 1.0039 | [0.9963, 1.0079] |
| derived-flags | m5:not_found_404:cpu_per_request_us | 3 | 0.9972 | [0.9958, 1.0000] |
| derived-flags | m5:not_found_404:rps | 3 | 1.0038 | [1.0010, 1.0060] |
| derived-flags | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| derived-flags | m5:payload_too_large_413:rps | 3 | 1.0047 | [0.9930, 1.0089] |
| sync-direct | m13:w1c256:machine_cpu_us_per_req | 3 | 1.0078 | [0.9778, 1.0431] |
| sync-direct | m13:w1c256:p99_ms | 3 | 0.9735 | [0.9532, 0.9896] |
| sync-direct | m13:w1c256:rps | 3 | 1.0023 | [0.9940, 1.0467] |
| sync-direct | m13:w1c256:rss_hwm_kib | 3 | 0.9993 | [0.9507, 1.0112] |
| sync-direct | m13:w1c256:server_cpu_us_per_req | 3 | 0.9968 | [0.9563, 1.0051] |
| sync-direct | m13:w2c256:p99_ms | 不足 | | |
| sync-direct | m13:w2c256:rps | 不足 | | |
| sync-direct | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| sync-direct | m5:gate_401:cpu_per_request_us | 3 | 1.0000 | [0.9958, 1.0042] |
| sync-direct | m5:gate_401:rps | 3 | 1.0014 | [0.9956, 1.0046] |
| sync-direct | m5:gate_403:cpu_per_request_us | 3 | 1.0000 | [1.0000, 1.0058] |
| sync-direct | m5:gate_403:rps | 3 | 0.9994 | [0.9947, 1.0012] |
| sync-direct | m5:gate_429:cpu_per_request_us | 3 | 1.0000 | [0.9986, 1.0056] |
| sync-direct | m5:gate_429:rps | 3 | 1.0004 | [0.9951, 1.0011] |
| sync-direct | m5:malformed_400:cpu_per_request_us | 不足 | | |
| sync-direct | m5:malformed_400:rps | 3 | 1.0058 | [0.9958, 1.0091] |
| sync-direct | m5:not_found_404:cpu_per_request_us | 3 | 1.0014 | [1.0000, 1.0028] |
| sync-direct | m5:not_found_404:rps | 3 | 0.9990 | [0.9970, 0.9996] |
| sync-direct | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| sync-direct | m5:payload_too_large_413:rps | 3 | 1.0076 | [0.9850, 1.0133] |
| s3-time | m13:w1c256:machine_cpu_us_per_req | 3 | 1.0041 | [0.9476, 1.0361] |
| s3-time | m13:w1c256:p99_ms | 3 | 0.9915 | [0.9436, 0.9969] |
| s3-time | m13:w1c256:rps | 3 | 1.0114 | [0.9643, 1.0244] |
| s3-time | m13:w1c256:rss_hwm_kib | 3 | 1.0348 | [0.9935, 1.0528] |
| s3-time | m13:w1c256:server_cpu_us_per_req | 3 | 0.9878 | [0.9762, 1.0361] |
| s3-time | m13:w2c256:p99_ms | 不足 | | |
| s3-time | m13:w2c256:rps | 不足 | | |
| s3-time | m13:w2c256:server_cpu_us_per_req | 不足 | | |
| s3-time | m5:gate_401:cpu_per_request_us | 3 | 0.9903 | [0.9847, 0.9930] |
| s3-time | m5:gate_401:rps | 3 | 1.0109 | [1.0064, 1.0158] |
| s3-time | m5:gate_403:cpu_per_request_us | 3 | 0.9899 | [0.9870, 0.9971] |
| s3-time | m5:gate_403:rps | 3 | 1.0106 | [1.0034, 1.0131] |
| s3-time | m5:gate_429:cpu_per_request_us | 3 | 0.9930 | [0.9860, 0.9944] |
| s3-time | m5:gate_429:rps | 3 | 1.0078 | [1.0056, 1.0135] |
| s3-time | m5:malformed_400:cpu_per_request_us | 不足 | | |
| s3-time | m5:malformed_400:rps | 3 | 1.0063 | [0.9963, 1.0104] |
| s3-time | m5:not_found_404:cpu_per_request_us | 3 | 0.9901 | [0.9844, 0.9915] |
| s3-time | m5:not_found_404:rps | 3 | 1.0106 | [1.0091, 1.0167] |
| s3-time | m5:payload_too_large_413:cpu_per_request_us | 不足 | | |
| s3-time | m5:payload_too_large_413:rps | 3 | 1.0074 | [0.9965, 1.0126] |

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
| gate_401 | base | 3 | 3 | 3 | 3 | なし |
| gate_401 | base-aa | 3 | 3 | 3 | 3 | なし |
| gate_401 | derived-flags | 3 | 3 | 3 | 3 | なし |
| gate_401 | s3-time | 3 | 3 | 3 | 3 | なし |
| gate_401 | sync-direct | 3 | 3 | 3 | 3 | なし |
| gate_403 | base | 3 | 3 | 3 | 3 | なし |
| gate_403 | base-aa | 3 | 3 | 3 | 3 | なし |
| gate_403 | derived-flags | 3 | 3 | 3 | 3 | なし |
| gate_403 | s3-time | 3 | 3 | 3 | 3 | なし |
| gate_403 | sync-direct | 3 | 3 | 3 | 3 | なし |
| gate_429 | base | 3 | 3 | 3 | 3 | なし |
| gate_429 | base-aa | 3 | 3 | 3 | 3 | なし |
| gate_429 | derived-flags | 3 | 3 | 3 | 3 | なし |
| gate_429 | s3-time | 3 | 3 | 3 | 3 | なし |
| gate_429 | sync-direct | 3 | 3 | 3 | 3 | なし |
| malformed_400 | base | 3 | 0 | 1 | 0 | server_cpu=3 |
| malformed_400 | base-aa | 3 | 0 | 0 | 0 | server_cpu=3 |
| malformed_400 | derived-flags | 3 | 0 | 0 | 0 | server_cpu=3 |
| malformed_400 | s3-time | 3 | 0 | 0 | 0 | server_cpu=3 |
| malformed_400 | sync-direct | 3 | 0 | 0 | 0 | server_cpu=3 |
| not_found_404 | base | 3 | 3 | 3 | 3 | なし |
| not_found_404 | base-aa | 3 | 3 | 3 | 3 | なし |
| not_found_404 | derived-flags | 3 | 3 | 3 | 3 | なし |
| not_found_404 | s3-time | 3 | 3 | 3 | 3 | なし |
| not_found_404 | sync-direct | 3 | 3 | 3 | 3 | なし |
| payload_too_large_413 | base | 3 | 0 | 1 | 0 | server_cpu=3 |
| payload_too_large_413 | base-aa | 3 | 1 | 0 | 0 | server_cpu=2 |
| payload_too_large_413 | derived-flags | 3 | 0 | 0 | 0 | server_cpu=3 |
| payload_too_large_413 | s3-time | 3 | 0 | 0 | 0 | server_cpu=3 |
| payload_too_large_413 | sync-direct | 3 | 0 | 0 | 0 | server_cpu=3 |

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


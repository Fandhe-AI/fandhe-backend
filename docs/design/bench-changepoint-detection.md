# 履歴からの変化点検知（層 3、イシュー #1145）

層 3 の 1 回ごとの判定は、T 未満の悪化を何回も積み重ねても見逃す。累積予算（Phase 基準比 2.5%）は 1 run の点推定で、
T より細かいノイズを扱えない。複数 run の履歴をまとめて見る検知を足し、変化点をチケットにする。人は呼ばない。
親の設計は [`bench-regression-detection.md`](./bench-regression-detection.md)（12 章）。評価の記録は
`benches/reports/issue1130-regression-detection-eval.md` 6 節。

## 1. 位置づけ（判定とは別の信号）

- 層 3 の合否（`verdict.json`）・run の終了コードは変えない。変化点は BUDGET と同じく、判定とは独立の記録と起票。
- 手動専用。schedule・定期実行は使わない（`.claude/rules/ci.md`、#1171）。`regress-dedicated.sh run` の後段と、
  `regress-dedicated.sh changepoint`（履歴だけ。GCP に触れない）で走る。
- 結果は履歴に保存しない。履歴から決定的に再計算できるので、`verdict.json` の許可リストも履歴の形式も変えない。

## 2. 系列の作り方（同じ run 内の比だけ）

GCP の使い捨て VM は run ごとに組が変わるので、run をまたいで絶対値（rps・CPU/req）を比べない（設計 12.2）。
系列は `verdict.json` の `ratio_vs_base`（同じ run の A に対する B の比）から作る。

- 起点: 最新の `phase_base: true` のエントリ。基準 SHA はその `commits.cur`。起点自身は点に入れない。Phase 基準が変わったら別の系列。
- 点にする条件（すべて）: PASS／`commits.base` が基準 SHA／`cur` が基準と別／対象セル（既定 `1:256`）の両指標が PASS で値が正常／
  `job-config.json` の `points` が起点と同じ。
- 除外（理由を `excluded[]` に記録）: `fail`・`blocked`・`inconclusive`・`other_base`・`same_as_base`・`cell_invalid`・
  `points_mismatch`・`job_config_unreadable`・`off_main`。FAIL は個別に起票済みで、基準へ繰り入れない（12.2）ので点にしない。
- `off_main`: `regress-dedicated.sh` が `git merge-base --is-ancestor <cur> origin/main` で main の祖先と確かめた cur だけを渡す
  （`--allowed-commits`）。git が失敗したら全件を含めず中止（exit 2）。手元に無い commit は main 外として除く。評価専用ブランチの run が系列に混ざらない。
- 点の値: `x = 悪化を正にそろえた ln(ratio_vs_base)`（CPU/req はそのまま、RPS は符号反転）。ノイズ `σ = max(0.002, ln(1+mde)/Z)`。
  `Z = 1.959964 + 0.841621` は `aa_mde.mde_from_se` の `mde = exp(Z·se) - 1` の逆算で、σ は run の比の標準誤差に当たる。

## 3. 規則と閾値

どちらか一方が悪化側で成立すれば FAIL（指標ごとに評価）。点が `N_min = 4` 未満なら評価しない（BLOCKED）。

| 規則 | 内容 | 値 |
|---|---|---|
| S（段差） | `D = median(直近 w 点) - median(その前の w 点) > c_s × median(σ)`。2w 点（6 点）から | w=3、c_s=3.5 |
| C（ドリフト） | 片側 CUSUM `S_i = max(0, S_{i-1} + x_i/σ_i - k)`、`S_n ≥ h_c`。基準は Phase 基準（x=0） | k=0.5、h_c=4 |

- 累積予算との違い: 複数 run をまとめるので、1 run の T より小さい持続的な悪化（段差 MDE・T/2、緩やかなランプ）を拾える。
  T 以上は 1 run の判定で足りる（評価 6 節）。
- 改善側の変化点は `improvements[]` に記録だけして FAIL にしない。
- 値は `changepoint.py` の `PARAMS`。A/A の擬似履歴（長さ 10・1000 本）で 1 系列あたりの偽陽性率 5% 以下になるよう較正した（1.8%）。値を変えたら再評価する。
- 限界: CUSUM は Phase 基準比なので、先に大きな改善があるとその後の退行が隠れうる（S は相対）。σ は MDE 由来で run 間の分散を小さく見る。

## 4. BLOCKED と出力（fail-closed）

出力は `fandhe-bench-changepoint`（版 1）。`verdict` は PASS／FAIL／BLOCKED だけで、`exit_code` は 0／1／2。許可リスト検証
（`validate_changepoint`）は、未知のキー・列挙外・exit_code の不整合・点数不足の PASS/FAIL・識別子らしき文字列を拒否する。

| 状況 | 結果 |
|---|---|
| 履歴の最新が BLOCKED | その理由（`unavailable` 等）で BLOCKED。専有機が使えないときは合否を出さない |
| Phase 基準なし、点が `N_min` 未満、履歴なし | BLOCKED（`insufficient_history`） |
| 履歴が壊れている・入力不正 | 異常終了（2）。握りつぶさない |

最新が INCONCLUSIVE のときは、その前で判断する（点にはしない）。現在の履歴は Phase 基準の後に FAIL 1 件だけで、BLOCKED になるのが正しい。

## 5. 警報

FAIL のとき `bench-alarm-issue.sh --layer 3 --verdict CHANGEPOINT --changepoint-file <json>` を呼ぶ。タイトルは
`[層3/CHANGEPOINT] M1 small keep-alive c256`、ラベル `bench-regression`、完全一致で重複を抑止し open の同名があればコメント追記。
本文は jq で型・形・列挙を検証した値（SHA 12 桁・数値・規則名・指標名・履歴名）と固定の文面だけで組み立て、自由文は受けない。
実起票は `--alarm`（既定は表示のみ）。メンション・assignee・外部通知は付けない。自動では止めず、人が確認する。

## 6. 評価と限界

評価は `changepoint.py eval`（seed 固定で決定的）。結果と再現コマンドは `benches/reports/issue1130-regression-detection-eval.md` 6 節
と同 JSON の `changepoint`。VM の組が 3 つ分のデータ上の評価で、**実機の系列での偽陽性率・検出率は未評価**（点が `N_min` 以上たまってから。GCP の費用承認が要る）。

## 7. セキュリティ（OWASP）

- インジェクション: 起票本文は検証済みの値と固定の文面だけ。gh へは配列の引数で渡す。組み立て後に識別子の検査（多層防御）。
- データの完全性: 履歴は `load_history`・`validate_verdict` で検証して読む（symlink 拒否・サイズ上限）。`python3 -I` で起動。祖先判定の失敗は中止。
- 情報露出: 出力 JSON と本文に `HOSTLIKE` と識別子パターンの検査をかける。新しい資格情報・環境変数は使わない。
- 費用・DoS: 新しい定期実行・ワークフロー・GCP の計測は足さない。

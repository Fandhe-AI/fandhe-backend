# 退行検知 4 層の検知力の評価（イシュー #1130）

`docs/design/bench-regression-detection.md` 6 章の評価。数値の正本は `issue1130-regression-detection-eval.json`
（層 3 の 2 データ分。生成コマンドは末尾）。層 1・2 は 2026-12-15 に手元で確認した値。

## 1. 要約

| 層 | 偽陽性率 | 既知の退行の検出率 | 状態 |
|---|---|---|---|
| 1 | 構造上 0（決定的な比較。しきい値ゼロのラチェット） | 注入 1 件（`get_health` の alloc を 1 回分）を検出。盲点あり（4 節） | 実測（手元の模擬注入） |
| 2 | 未評価 | 未評価 | 標本不足（2 節） |
| 3 | 0/200（B を別ビルドとして扱った null）。ルール・オブ・スリーの上限は約 1.5% | シミュレーションのみ（3 節）。実機での注入は未評価（実機未実施） | 部分 |

## 2. 層 2

- `bench-schedule.yml` の直近 40 run（schedule 25、`workflow_dispatch` 15）は schedule 2 件が failure、残りは success。
  failure 2 件が退行か計測不能（BLOCKED）かは、本評価では run のログを分類していないため区別していない。
- 既知の退行の標本は #476 の 1 件と issue593 の境界 FAIL のみで、設計 6 章の規定数に満たない。
  「未評価」とし、合格扱いにしない。

## 3. 層 3

方法。#1090 の 3 系統データ（A・A2・B、B は配置 shuffle の別ビルド）を使い、採用可能なセッションを系統ごとに復元抽出して
200 回繰り返した。T は A:A2 から出し（B を含めない）、B を判定する。
- null: B をそのまま判定する。FAIL 数 ÷ 判定数が偽陽性率。B は別ビルドなので配置差を含み、実際の同一ビルドより厳しい条件になる。
- 注入: B の CPU/req を x(1+δ)、RPS を x(1-δ) に合成して判定する（データ上のシミュレーション。コードへの注入ではない）。
  δ は null 側の MDE の 1・2・3 倍、T、20%。設定は seed `eval1130`、boot 300、fp 100、最小セッション 20。

| データ | セル | null の FAIL | BLOCKED | δ=MDE | 2xMDE | 3xMDE | δ=T | 20% |
|---|---|---|---|---|---|---|---|---|
| pin01（系統あたり 30 予定、採用 20〜23） | w2c256 | 0/200 | 0 | 0/200 | 0/200 | 13/200 | 41/200 | 200/200 |
| run1（60 件） | w1c256 | 0/200 | 0 | 0/200 | 9/200 | 75/200 | 119/200 | 199/200 |
| run1（60 件） | w2c256 | 0/200 | 0 | 0/200 | 0/200 | 75/200 | 80/200 | 9/200 |

読み方。
- T = 3 x MDE なので、MDE の 1〜2 倍の退行は設計上検出しない。T ちょうどの注入は中央値が閾値付近になり、検出率は 20〜60% 程度に留まる。
- 20% の退行は T が 20% 未満のセルで 99% 以上検出する。run1 の w2c256 は T が 36% と大きく（ノイズが大きい VM 組）、20% は検出できない。
  この場合は判定が成立しても粗い検知にとどまり、T の大きさ自体を結果に併記する（`verdict.json` の `t`）。
- 偽陽性率の目標（5% 以下、案）は 0/200 で満たす。ただし標本は #1090 の 2 つの VM 組だけで、VM 組が変わる実機の run では未確認。

未評価（実機未実施）。実機で退行を注入して測る評価（6 章 (b)）と、過去の改善コミット（#583・#584・#586・#591）を逆向きに当てる評価（同 (a)）。
どちらも専有機 2 台と費用承認（#1076）が要る。1 回の見積もりは `benches/infra/README.md` の費用の見方（約 5〜6 USD）。

## 4. 層 1

- 注入: `benches/microbench/baseline.json` の `get_health` の `allocations` を 5 から 4 に一時的に下げ（現在値が 1 回多い状態を模擬）、
  `bash benches/microbench.sh --check` が `ratchet violation` で非 0 になることを確認し、ベースラインは元に戻した（コミットしていない）。
  公開クレートへの注入はしていない。
- 盲点（再掲）: alloc を伴わない CPU 退行、`crates/core` の非同期経路、realloc の計上漏れ（#619）。
  この盲点を層 3 の M1 判定が補う。命令数は導入しない（設計 12.5）。

## 5. 再現

```bash
python3 -I benches/lib/regression_judge.py eval-inject --input benches/reports/issue1090-aa-mde-2host-w2-pin01.json --reps 200 --seed eval1130
python3 -I benches/lib/regression_judge.py eval-inject --input benches/reports/issue1090-aa-mde-2host-run1.json --reps 200 --seed eval1130
```

各コマンドの出力（`{reps, null, inject}`）は、`issue1130-regression-detection-eval.json` の `sources.<入力ファイル名>` と一致する
（2026-12-15 に再実行して一致を確認）。同 JSON の `schema`・`params` は、この 2 つを束ねるときに付けた説明用の外枠で、コマンドは出さない。

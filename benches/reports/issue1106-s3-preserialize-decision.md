# #1106 S3 応答の事前直列化: 実施判断の記録

## 1. 結論

**実施しない。** スパイク・実装は残していない（`crates/`・`benches/spikes/` に変更なし）。
取り分の上限が CPU/req の 1% 未満で、判断基準を満たさないため。

## 2. 判断基準

- イシューの基準: 見込みの取り分が MDE の 3 倍を超えること。
- MDE は未実測（[issue1073-aa-mde-procedure.md](issue1073-aa-mde-procedure.md) は実測未了のまま）。
- 代わりに [issue1101-l1-breakdown.md](issue1101-l1-breakdown.md) の暫定基準を使う。
  `serialize` が user 時間の 5% 以上、かつ取り分が CPU/req の 3% 以上（3% は同一機ノイズ ±2% 前後が根拠）。

## 3. 根拠の数値

出典: [summary.json](data/issue1101-l1-breakdown/summary.json)（`cells[]`）、
[l1-buckets.tsv](../spikes/probe-null/l1-buckets.tsv)。fandhe のみ。

| 項目 | ワーカ 1 | ワーカ 2 |
|---|---|---|
| `serialize` の user サンプル比率 | 2.01% | 2.40% |
| `serialize` の µs/req（取り分の上限） | 0.0240 | 0.0302 |
| CPU/req（user + sys） | 3.59 µs | 3.41 µs |
| 取り分の上限 ÷ CPU/req | 0.67% | 0.89% |

どの項目も暫定基準（5% / 3%）を大きく下回る。

## 4. MDE に対する頑健性

取り分の上限 0.67〜0.89% が MDE の 3 倍を超えるのは、MDE が約 0.22〜0.30% 以下の場合だけ。
同一機ノイズが ±2% 前後なので、その水準の MDE は見込めず、MDE が実測されても結論は変わらない。

実際の取り分は上限よりさらに小さい。事前直列化しても Date 行の毎秒更新・Content-Length の書き込み・
固定バイト列のコピーは残り、`serialize` バケットには Response / SendBuffer の解放（free）も含まれる。

## 5. 計測とコードの一致

計測コミット `04f9722f` から main までに `crates/` の変更はない（`git diff --stat` が空）。

## 6. AC18 の扱い

実装しないため対象外。再検討時は、全組合せのハーネス
`crates/core/tests/extension_matrix.rs` で全組合せの応答一致を確認することを前提とする。

## 7. 限界

- arm64 の Docker VM での暫定計測で、µs の絶対値は参考値。
- 集計は分類規則の修正前の値。ただし `serialize` バケットは修正の影響を受けない
  （[issue1101-l1-breakdown.md](issue1101-l1-breakdown.md) 9 章）。
- x86_64 での再採取・再集計は #1178 で追跡している。

## 8. 再検討の条件

#1178 の再採取・再集計で、`serialize` が user 時間の 5% 以上、かつ取り分がその時点で
実測済みの MDE の 3 倍以上になった場合に、新しいイシューで再検討する。

再検討時の前提:

- `Interceptor` または `finalize_response`（CORS・圧縮）が登録された構成ではキャッシュを使わない。導出フラグで判定する。
- Date の秒の切り替わり、Connection（keep-alive / close）や HTTP/1.0 による応答ヘッダの違い、
  HEAD 等のメソッドの違いでキャッシュを無効にする。無効化の漏れは誤応答に直結する。

## 9. 後続との関係

#1107（S3 の項目ごとの計測）は本項目を「実施せず」として扱う。#1108 が `world-fastest-spikes` に転記する。

# #1278: ADR-1 の 4 セル同一条件の判定（keep-alive 2 セルの測り直しと rc 2 セルの再測定）

ADR-1（`docs/design/world-fastest-benchmark-definition.md`）の 8.1 節の判定手順を、backlog 1024 のビルドで **4 セル（small-ka・large-ka・small-rc・large-rc）すべて**、同一ビルド・同一 VM 組で回した結果です。
`issue1278-adr1-rc-remeasure.md`（rc 2 セル）の続きで、未測定だった keep-alive 2 セルを測り、あわせて rc 2 セルも同じ VM 組で測り直した。
**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- 4 セルとも **PASS**。ADR-1 の全体は **PASS**（理由コードなし、終了コード 0）。4 セル同一ビルド・同一 VM 組で揃ったので、継ぎ足しは無い。
- サーバの `ListenOverflows` は全 384 窓（セッション 4 セル x 72 窓、スイープ 96 窓）のうち NET がある 379 窓すべてで 0。接続エラー・非 2xx も全窓で 0。NET が無い 5 窓は actix の各ログの最後の窓（1 秒区間が閉じない）で、0 とは書かず欠測として数えた。
- keep-alive は backlog の影響が小さい見込みどおり、RPS 比・CPU/req 比とも #1237（backlog 128）と同水準。
- 気になる点（5 節）: **large-rc の T（RPS）が 9.0%**。#1237 は 3.5%、#1278 の組は 7.0% で、10 章の再検討条件（T が 5% を超える）に当たる。判定の結果は変えていない。

| セル | T（RPS / CPU/req） | 判定 | RPS 比（fandhe/actix） | CPU/req 比 | 飽和点の最大値同士の比（参考） |
|---|---|---|---:|---:|---:|
| small-ka | 2.0% / 2.0% | PASS | 1.0145 | 0.9904 | 1.0138 |
| large-ka | 4.0% / 4.5% | PASS | 0.9897 | 1.0180 | 0.9528 |
| small-rc | 2.0% / 2.5% | PASS | 1.0012 | 0.9812 | 1.0032 |
| large-rc | 9.0% / 6.5% | PASS | 0.9918 | 0.9930 | 0.9808 |

判定は案 A（RPS 比 ≥ 1 − T かつ CPU/req 比 ≤ 1 + T、c=256）。区間（95%）は参考で、JSON の `ratios` にある。large-ka の CPU/req 比 1.0180 は閾値 1.045 の内側で、区間（1.009〜1.023）は 1 を含まない（判定には使わない。8.1 節 手順 6）。

## 2. 過去の値との比較

| 計測 | backlog | small-ka | large-ka | small-rc | large-rc |
|---|---:|---|---|---|---|
| #1237（2026-12-16） | 128 | PASS 1.0131 / 0.9892（RPS 比 / CPU/req 比。ADR-1 8.4 節、`docs/design/world-fastest-benchmark-results.md`） | PASS 0.9867 / 1.0193 | BLOCKED（`unsaturated`） | PASS 0.9890 / 1.0002 |
| #1278 の VM 組（2026-12-18、rc のみ） | 1024 | 未測定 | 未測定 | PASS 1.0009 / 0.9833 | PASS 0.9903 / 0.9954 |
| **今回（2026-12-18、4 セル同一）** | 1024 | **PASS 1.0145 / 0.9904** | **PASS 0.9897 / 1.0180** | **PASS 1.0012 / 0.9812** | **PASS 0.9918 / 0.9930** |

- #1237 の欄の値は ADR-1 8.4 節（`docs/design/world-fastest-benchmark-results.md`）の記録から転記した（別ビルド・別 VM 組。backlog 以外の差も含む）。ka 2 セルの比は backlog 128 → 1024 でほぼ変わらず、keep-alive は接続を張り直さないため backlog の影響が小さい、という見込みと整合する（推定。1 組の観測）。
- rc 2 セルは #1278 の別 VM 組と 0.001〜0.002 以内で一致した。2 つの VM 組・同じ commit の内容で再現している。
- サーバの実行ファイルの sha256（先頭 12 桁）は fandhe・番兵 `a26a2ffb8d6e`、actix `80f8db68769a` で、#1278 と同一。今回の commit は #1278 の `d7b03d93` の後で、差分は文書とデータだけ（コードは同一）。

## 3. サーバの `ListenOverflows`

窓ごとの値は `benches/lib/net_diag_summary.py`（サーバの `BL-NET` を 1 秒区間で差分）で出した。集計は `benches/reports/data/issue1278-ka/listen-overflows.json`。

| 対象 | 窓数 | NET あり | `ListenOverflows` の最大 | 接続エラー合計 |
|---|---:|---:|---:|---:|
| セッション（4 セル x fandhe・番兵・actix 各 24） | 288 | 284 | 0 | 0 |
| スイープ（4 セル x 2 実装 x c=64〜512 x 3 窓） | 96 | 95 | 0 | 0 |

- fandhe の c=256 の p99.9（セッション中央値）は small-ka 約 1.7 ms、large-ka 約 2.5 ms、small-rc 約 4.5 ms、large-rc 約 5.1 ms。

## 4. 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-18（UTC） |
| 構成 | #1278 と同じ 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし）。サーバは CPU 1,2 固定・ワーカ 2。1 組だけ（4 セルすべてこの VM 組） |
| 計測した commit | `242157542e8762c60cd1d722a273c3f194c47923`（main。VM が clone、dirty なし） |
| backlog | 全サーバ 1024（`core-bench` は既定 1024、上書きなし。axum-ref・actix-ref は 1024） |
| 負荷 | oha 1.15.0、c=256、1 窓 10 秒（warmup 2 秒）、1 セッション 1 窓。系統あたり 24 セッション、毎回サーバを再起動、順序は回転・反転 |
| スイープ | fandhe・actix x 4 セル x c=64・128・256・512 x 3 窓（中央値）。この VM 組で 1 回。飽和 4 条件はすべて満たした（除外なし） |
| 実行 | 段階実行: `adr1-judge.sh run <run-id> --out-dir <dir> --cells "small-ka large-ka"`（終了コード 2 = 未測定セルありの BLOCKED。`adr1-judge-ka-only.json`）の後、同じ `--out-dir` で `--resume --cells "small-ka large-ka small-rc large-rc"`（スイープ・ビルド・回収済みの ka は再利用。終了コード 0） |
| 時間 | create から destroy 完了まで約 92 分 |

手順（再現）は `issue1278-adr1-rc-remeasure.md` 4 節と同じ。変わるのは `--cells` と、2 回目の `--resume` だけ。

## 5. 注意点・未解明

### 5.1 large-rc の T が 9.0%（RPS）・6.5%（CPU/req）

- A/A（fandhe と番兵。同一バイナリ）の MDE は RPS 2.98%・CPU/req 2.16%。T はこの回の実測で決まる（8.1 節 手順 3）ため PASS（RPS 比の閾値 0.91、実測 0.9918）。`t_exceeds_5pct` が立つ。
- large-rc の T は 3.5%（#1237）→ 7.0%（#1278）→ 9.0%（今回）と、回ごとに広がった。同じバイナリの対の RPS 中央値は 61.08k と 61.02k で、ずれは約 0.1% のため、A/A の MDE の広がりは中央値のずれでなく、セッション間のばらつきの大きさに由来する。原因は未確認。
- T が広いほど PASS しやすい規則のため、large-rc の PASS は他の 3 セルより弱い根拠である。再検討するか、T を測り直すかは #1094 側の判断で、本計測では閾値を変えていない。

### 5.2 large-rc のスイープの fandhe は約 61k（前回の約 54k は再現しなかった）

- #1278 の 2 つの VM 組では、large-rc のスイープで fandhe が約 54k RPS と低かった（actix は約 60〜62k）。今回の VM 組では fandhe が c=64〜512 で約 60.6〜61.1k、actix が約 60.4〜62.3k で、飽和点の最大値同士の比は 0.9808。#1237 の水準（約 60.8k）に戻った。
- 同じビルド（実行ファイルの sha256 が一致）でも出たり出なかったりしたため、実行ファイル・backlog ではなく、VM 組や回ごとの状態に依存する可能性がある。原因は未確認。1 組・1 日の観測のため、これ以上は言えない。

### 5.3 その他

- 4 セル同一ビルド・同一 VM 組で、継ぎ足しは無い。ただし 1 組・1 日の観測で、日差・VM 組差は評価していない（rc 2 セルは #1278 の組と 0.002 以内で一致）。
- large-ka の fandhe の RPS（約 171.6k）は actix（約 173.4k）よりやや低く、CPU/req 比は 1.018（fandhe が約 2% 多い）。T の範囲内（RPS 4.0%・CPU/req 4.5%）で PASS だが、4 セルの中では余裕が小さい側。
- ADR-1 の PASS は 8.3 節の目標（案 A）に対する判定で、「世界最速」の主張そのものではない。

## 6. 費用と後始末

- VM 稼働は約 92 分。24 vCPU x 0.08 USD/vCPU・時（安全側単価）で約 2.9 USD（ディスク・NAT は別で小額）。承認の上限 5 USD の範囲内。
- 後始末: VM → NAT → Router の順に削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて rc=0・0 件・stderr 0 バイトであることを確認した。VPC・サブネット・ファイアウォールは残した。

## 7. 成果物と生データ

- `benches/reports/data/issue1278-ka/adr1-judge.json`: 4 セルの結果 JSON（正本、`adr1-judge/v1`）。`bash benches/adr1-judge.sh render --input <JSON>` で表を作り直せる。
- `benches/reports/data/issue1278-ka/adr1-judge-ka-only.json`: 段階実行の 1 回目（ka 2 セルだけ。全体は BLOCKED・`cells_not_measured`）。ka の値は上の正本と同一。
- `benches/reports/data/issue1278-ka/listen-overflows.json`: 窓ごとの `ListenOverflows`・接続エラー・p99.9 の集計。
- 生ログは git に入れず、リポジトリの外に保管（sha256）:

| 対象 | client | server |
|---|---|---|
| スイープ | `74b27be709386db5030d78633ad68ffdd07e7d6efd0974cd112e962a58a81567` | `2f3166e7bbe08a56b84983db662bec04a453ea06e520beb5140243dc54119dc3` |
| small-ka | `8057b4176990f1d44b9757dd29b78ed7f5cf63b38b1aae5aab8dd5b14f20e504` | `a13d844583178760a5e554e2ee0feb613e752672ccb46d6b207ec39b5c8db74c` |
| large-ka | `2e0708e8f3b7e6a0439eee03f87d0f1c012b4d4d4112c0ee6b34881213327784` | `16ce46ec7f7f787acbc48e2b1909cee48028dc64fc2146070c54095c6757a936` |
| small-rc | `c4d12dd2ede83b7394e182c93f6a7ac0324b5e59c6bcd5447b2a3b78c91cbf2a` | `a73e1abda032428cb052f9f07ef4d99a61e63ce4fe7553fd51ed1258651733e7` |
| large-rc | `72efd48fe037bdd1c6a2ccc0768c827cc7e383bef3960cd2a08162f45c9edc65` | `3439d57dcc00bc32f550a6951166309ae25e1ba956670fe1b7125132ac146096` |

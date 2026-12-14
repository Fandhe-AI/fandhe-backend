# L1 内訳プロファイル: fandhe と tokio 版の差を perf で分け、S3 の候補を順位付けする

> 状態: **x86_64 で再採取・修正後の分類規則で再集計済み**（イシュー #1178。GCP c4-standard-8、PMU 有効の `cycles:u`）。
> 以前の版（arm64 の Docker VM、分類規則の修正前）の数値は 9 章に比較として残す。
> 関連: [世界最速計画 15 章](../../docs/design/world-fastest-plan.md)（Phase P の速報）、
> [上限プローブ確定版](issue1072-probe-ceiling.md)、[上限プローブ README](../spikes/probe-null/README.md)、
> 集計データ [`data/issue1101-l1-breakdown/summary.json`](data/issue1101-l1-breakdown/summary.json)（`04f9722f`）と
> [`head-f7b2b0a/summary.json`](data/issue1101-l1-breakdown/head-f7b2b0a/summary.json)（参考、10 章）。

## 1. 結論

fandhe（`core-bench` の `GET /health`）が固定応答の tokio 版（`probe-tokio`）より多く使う user 時間
（ワーカ 1: +0.87 µs/req、ワーカ 2: +1.00 µs/req）のうち、S3 の 4 候補が触れるのは小さい。

| 順位 | 候補 | 見込みの取り分（µs/req） | fandhe の CPU/req に対して | 差に対して（ワーカ 1 / 2。分母は user+sys の合計差 +1.27 / +0.95） | 判定 |
|---|---|---|---|---|---|
| 1 | #1105 時刻取得の削減 | 0.115 / 0.117 | 2.6% / 2.5% | 9% / 12% | **3% の基準を下回る**（arm64 の 3.2〜3.7% から下がった。6 章） |
| 2 | #1106 事前直列化 | 上限 0.031 / 0.066 | 上限 0.7% / 1.4% | 上限 2% / 7% | **試さない**（`serialize` は user の 2.7〜4.4% で 5% 未満。7 章） |
| 3 | #1104 同期ハンドラの直接呼び出し | 0.006 / 0.007 | 0.1% / 0.2% | 0.5% / 0.7% | 見送り推奨 |
| 4 | #1103 導出フラグ | 0.1% 未満（ext のサンプルが 0 件） | 0.1% 未満 | 0.1% 未満 | 見送り推奨 |

- **順位は arm64 の版から変わらない**。#1105 だけが判定の基準（CPU/req の 3%）をまたいで下側に移った。
  x86_64 では sys が大きく（3.1〜3.3 µs/req）、同じ `time` の量でも CPU/req に対する割合が小さくなるため。
  S3 の本番（#1107、[world-fastest-spikes](world-fastest-spikes.md)）は #1105 を測り、改善幅 0.36% で No-Go だった。本書の上限 2.5〜2.6% と矛盾しない。
- 最大の差は S3 の外にある。パース（`parse_route`）は fandhe の user 時間の 35%（ワーカ 1、0.40 µs/req）で、tokio 版（0.016）との差
  0.39 µs/req が user 差の 44% を占める（ワーカ 2 は 0.36 µs/req・36%）。これは #1217 で削減済みで、HEAD では 0.28〜0.30 µs/req に下がった（10 章）。

## 2. 判定基準（arm64 の版で数値を読む前に固定したもの。本書でも同じ基準を使う）

- 順位は「見込みの取り分（µs/req）」の大きい順。取り分は fandhe のリクエストあたり CPU（user + sys）に対する割合でも示す。
- 事前直列化（#1106）を試す条件: `serialize` が fandhe の user 時間の 5% 以上、**かつ**見込みの取り分が MDE の 3 倍以上。
  当初は MDE が無く「fandhe の CPU/req の 3% 以上」を代わりに使った。その後求まった Go 閾値 T（同一機 #1073 で 5.0%、2 台構成 #1090 の w1c256 で 4%）は 3% より大きく、判定はより厳しくなる方向。
- 見込みの取り分の式:
  - #1103: `ext` 項目の全量。
  - #1104: `handler_box` 項目の全量。
  - #1105: `time` 項目 ×（タイマ部分は全量 + 時刻読み取り部分の (k−1)/k）。k = 5。
  - #1106: `serialize` 項目の全量を上限とする。

## 3. 出典と環境

- 計測コミット: `04f9722f`（arm64 の版と同じ commit。追跡ファイルの変更なし）。参考に HEAD の `f7b2b0a`（#1211・#1217 を含む）も同じ手順で採った（10 章）。
- 取得: [`profile-l1.sh`](../spikes/probe-null/profile-l1.sh)（perf record、5 秒、4999 Hz、`cycles:u`）。dwarf と fp（`-C force-frame-pointers=yes` の別ビルド）の両方を採り、
  **分類は fp の folded で行った**（`PROFILE_FP_CLASSIFY=1`、理由は 4 章）。tokio 版は fp 版を作らないため dwarf のまま。
  分類規則は [`l1-buckets.tsv`](../spikes/probe-null/l1-buckets.tsv) と [`classify-l1.sh`](../spikes/probe-null/classify-l1.sh)（PR #1176 の修正と、本書で直した x86_64 の vDSO の扱い。`summary.json` の `classification.rules_sha256`）。
- 環境（`summary.json` の `environment`）: GCP c4-standard-8（Intel Xeon Platinum 8581C、論理 8、SMT 有効）、PMU `standard`、kernel 7.0.0-1021-gcp、x86_64、
  perf 7.0.14、`perf_event_paranoid=1`、clocksource tsc、oha 1.15.0、rustc 1.100.1。
  サーバは `taskset` で CPU 0（ワーカ 2 は 0-1）、oha は CPU 2,3,6,7（サーバの SMT の兄弟 4・5 は空けた）、接続 256、各 3 run（有効 3/3）。
- ビルド: release（`lto = true`）+ `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`。sha256: `core-bench`（`04f9722f`）`46831f51eaf19bd73f65558c0c4f8167b62b5b9110071dee5a08cf88e163a401`、
  fp 版 `0bb13ba5fd7603dc4ebb948340f328400dcab287e76789d96fb576a4665c8eca`、`probe-tokio` `3c84c72238a04b2b666ccd450571f7275118fedafab3f57e6f848cc389335481`（`f7b2b0a` の probe-null でビルド）。
- 生データ: [`data/issue1101-l1-breakdown/raw/`](data/issue1101-l1-breakdown/raw/)（run ごとの JSON・`environment.json`・folded の gzip）。
  folded は同じスタックの period を合計して畳んだもの（`fold-agg.sh`。分類は period の合計しか使わないため結果は変わらない。畳む前の VM 上の集計と、畳んだ後の再集計の `cells` が一致することを確かめた）。
  再採取なしで `PROFILE_FP_CLASSIFY=1 PROFILE_RECLASSIFY=1 OUT_DIR=benches/reports/data/issue1101-l1-breakdown bash benches/spikes/probe-null/profile-l1.sh` で再集計できる。
- `04f9722f` の 1 回目の採取は、回収作業（VM 上での大きな tar の作成と転送）と時間が重なったため破棄し、同じ VM で取り直した。本書の値は取り直した方。

## 4. dwarf を分類に使わなかった理由（x86_64 で分かったこと）

- dwarf の採取が run によってサンプルを取りこぼした。period の合計は、fp（ワーカ 1 で約 4.7e9、ワーカ 2 で約 1.15e10）に対し、
  dwarf は `04f9722f` の 6 run 中 3 run が 1.7〜1.8e9（約 3 割）、HEAD は全 6 run が約 3 割だった。取りこぼしは偏っていて、
  取りこぼした run では vDSO の葉の比率が 28〜60% に膨らんだ（取りこぼしの無い run では 9〜12% で、fp の 9〜13% と一致）。
  原因は確かめていない（perf の LOST の記録を採っていない。dwarf はサンプルごとに 16 KiB のスタックを写すため、リングバッファの溢れが疑わしい）。
- x86_64 の perf は vDSO のシンボルを解決できず `[unknown]|[vdso][<off>]` と出した。修正前の規則はこれを vDSO と認識せず、dwarf では呼び出し元も巻き戻せないため `unclassified` に入っていた（ワーカ 2 で最大 72%）。
- fp の folded は全 run で period の合計が揃い、項目の比率の run 間の差は 1.5 pt 以内、`unclassified` は 0% だった。

## 5. user / sys の分割と項目別の内訳

CPU 時間は `/proc/<pid>/stat` の utime・stime の差分 ÷ 完了数（perf 採取なしの 10 秒区間、3 run の中央値）。

| | ワーカ | user µs/req | sys µs/req | 合計 |
|---|---|---|---|---|
| fandhe | 1 | 1.15 | 3.29 | 4.43 |
| tokio | 1 | 0.27 | 2.89 | 3.16 |
| 差 | 1 | +0.87 | +0.40 | +1.27 |
| fandhe | 2 | 1.48 | 3.14 | 4.62 |
| tokio | 2 | 0.48 | 3.19 | 3.67 |
| 差 | 2 | +1.00 | −0.05 | +0.95 |

項目別（user サンプルの比率 × user µs/req。fandhe は fp、tokio は dwarf の分類）:

| 項目 | fandhe w1 比率 | fandhe w1 µs/req | tokio w1 µs/req | 差 w1 | fandhe w2 比率 | 差 w2 | arm64 の版（w1 比率） |
|---|---|---|---|---|---|---|---|
| parse_route | 35.3% | 0.404 | 0.016 | +0.388 | 28.3% | +0.357 | 42.5% |
| runtime_io | 32.1% | 0.368 | 0.250 | +0.118 | 35.1% | +0.111 | 41.2% |
| conn_loop | 14.8% | 0.170 | 0 | +0.170 | 20.1% | +0.298 | 0.1% |
| time | 12.4% | 0.143 | 0.004 | +0.139 | 9.9% | +0.138 | 11.6% |
| serialize | 2.7% | 0.031 | 0 | +0.031 | 4.4% | +0.066 | 2.0% |
| date | 2.3% | 0.026 | 0 | +0.026 | 1.8% | +0.027 | 2.3% |
| handler_box | 0.5% | 0.006 | 0 | +0.006 | 0.5% | +0.007 | 0.3% |
| ext | 0（サンプルなし） | 0 | 0 | 0 | 0 | 0 | 0 |

- **修正後の規則で予想どおりの向きに動いた**: `runtime_io` は 41.2% → 32.1% に減り、`conn_loop` は 0.1% → 14.8% に増えた（9 章 (a)。接続ループのフレームが型引数のため `runtime_io` に入っていた分）。
  `handler_box` は 0.3% → 0.5% で、上限という読みは変わらない（(b) の I/O readiness は `runtime_io` に移った）。
- `time` + `date` の合計は 14.7%（ワーカ 1）で、arm64 の 13.9% と近い。date は time の約 1/6 で、1 リクエストあたりの時刻取得 6 回のうち 1 回が Date という arm64 での数え方と整合する。
  ただし fp でも vDSO の葉の 7〜10%（`vdso_unresolved_share`）は呼び出し元が分からず、ほぼ全量を time に入れている（date の按分率は 0.4〜0.6% と小さく出た）。date は下限、time は上限寄り。
- ワーカ 2 では `conn_loop` が 20% に増え、`parse_route` は 28% に下がる。候補の順位は変わらない。

## 6. 候補ごとの見込みの取り分

| 候補 | 式 | ワーカ 1 | ワーカ 2 |
|---|---|---|---|
| #1103 | `ext` の全量 | 0（サンプル 0 件。0.1% 未満） | 同 |
| #1104 | `handler_box` の全量 | 0.006 µs（0.1%） | 0.007 µs（0.2%） |
| #1105 | time ×（タイマ部 + 読み取り部 × 0.8）。タイマ部は time の約 2%（fp の folded から `sleep.rs`・`entry.rs`・`runtime::time::` を通るサンプルを分類して求めた） | 0.143 × (0.02 + 0.98 × 0.8) = 0.115 µs（2.6%） | 0.146 × (0.02 + 0.98 × 0.8) = 0.117 µs（2.5%） |
| #1106 | `serialize` の全量（上限） | 0.031 µs（0.7%） | 0.066 µs（1.4%） |

- 割合は fandhe の CPU/req（user + sys）に対する値。
- k = 5 は arm64 の版で uprobe で数えた値（`04f9722f`）。x86_64 では数え直していない。
- time は上限寄り（5 章）なので、#1105 の取り分も上限寄り。

## 7. 事前直列化（#1106）を試すかの判定

**試さない（判定は変わらない）。** `serialize` は fandhe の user 時間の 2.7%（ワーカ 2 で 4.4%）で、基準（5% 以上）を下回る。
取り分の上限は CPU/req の 0.7〜1.4%。なお [#1106 の判断記録](issue1106-s3-preserialize-decision.md)と world-fastest-spikes は根拠を「取り分の上限が CPU/req の 1% 未満」と書いているが、
x86_64 のワーカ 2 では 1.4% だった。基準（user の 5% 以上、かつ 3% 以上）にはどちらも届かないため結論は同じ。

## 8. 順位に付ける但し書き

- #1105 は x86_64 で 3% を下回った。基準を MDE の 3 倍（T = 4〜5%）に差し替えると、さらに下回る。
- #1105 の取り分は、Instant 系の読み取りを 5 回から 1 回に減らせる前提の上限。
- 順位 3・4 は、この構成では測定限界以下という意味。拡張点を多数登録した実運用構成では別の結果になりうる。

## 9. 読むときの限界と、arm64 の版との違い

- 同一機計測（サーバと oha が同居、CPU は固定）。µs は GCP の VM での値で、別の機械では変わる。
- fp の分類は `-C force-frame-pointers=yes` の別ビルド（同じ commit）のサンプルによる。user µs/req は通常ビルドで測っている。fp 化で生成コードが少し変わる影響は測っていない。
- **arm64 の版（`summary-arm64.json`）**: OrbStack の privileged コンテナ（aarch64、perf 6.1、`perf_event_paranoid=2`、clocksource `arch_sys_counter`）で、PR #1176 の分類規則の修正前に dwarf で集計した値。
  当時の注記どおり、(a) 接続ループのフレームが `runtime_io` に入り（41.2%、修正後の x86_64 では 32.1%）、`conn_loop` が過小（0.1%、同 14.8%）、
  (b) `handler_box` は上限、(c) `top` の表示が潰れていた。S3 の順位に使う `time` / `serialize` / `ext` は (a)(b) に触れず、x86_64 でも順位は同じだった。
  arm64 の版の folded は残っておらず、規則を直して再集計することはできない。
- 規則の修正（本書）: x86_64 の `[unknown]|[vdso][<off>]` を vDSO の葉として扱う。vDSO の葉では直近 6 フレーム以内の date を優先する。
  `profile-l1.sh` に `PROFILE_FP_CLASSIFY` と folded の畳み込み保存を追加した（自己テスト `scripts/tests/run-bench-l1-profile-tests.sh`）。
- dwarf の取りこぼしの原因（4 章）は確かめていない。dwarf で分類したい場合は、`-m` を大きくするか `PERF_FREQ` を下げ、period の合計が fp と揃うことを確かめてから使う。

## 10. HEAD（`f7b2b0a`）での参考値

#1211（accept ループを tokio の worker で回す）と #1217（`parse_route` の探索器構築・UTF-8 検証の重複削減）を含む commit で、同じ手順・同じ VM で採った
（[`head-f7b2b0a/summary.json`](data/issue1101-l1-breakdown/head-f7b2b0a/summary.json)、生データは同じ場所の `raw/`。`core-bench` の sha256 `cfe5fde0745dcbc3647a68094637c07d903ee083c9660cf4928aa6382fa279a6`、fp 版 `f004c0bfdb421cc11a69e923951b0eee22a1f88796b1342c7d116fad98edf856`）。

| | ワーカ | user µs/req | sys µs/req | parse_route µs/req | runtime_io | conn_loop | time | serialize | date |
|---|---|---|---|---|---|---|---|---|---|
| `04f9722f` | 1 | 1.15 | 3.29 | 0.404 | 0.368 | 0.170 | 0.143 | 0.031 | 0.026 |
| `f7b2b0a` | 1 | 0.97 | 2.98 | 0.283 | 0.327 | 0.162 | 0.132 | 0.032 | 0.024 |
| `04f9722f` | 2 | 1.48 | 3.14 | 0.419 | 0.519 | 0.298 | 0.146 | 0.066 | 0.027 |
| `f7b2b0a` | 2 | 1.28 | 2.97 | 0.297 | 0.483 | 0.271 | 0.142 | 0.060 | 0.026 |

- `parse_route` は 0.12 µs/req（約 30%）減った。user 全体は 0.18〜0.20 µs/req 減り、sys も 0.17〜0.30 µs/req 減った（sys の減少は #1211 の寄与と推測するが、切り分けていない）。
- 2 つの commit は同じ VM で続けて採ったが、順序は固定（HEAD が先）で交互にはしていない。差の大きさは A/A の MDE で確かめていない。

## 11. 切り出し候補（本イシューでは実装しない）

- dwarf の取りこぼし（4 章）の原因調査と、取りこぼしの検知（period の合計の fp 比、`perf report --stats` の LOST）を `profile-l1.sh` に入れること。
- 時刻取得の回数（k）の x86_64・HEAD での数え直し。
- `probe-null` の `RESPONSE` と `run-probe.sh --check-bytes` を、Date 付き応答に合わせる（#1072 に関係）。

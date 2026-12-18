# #1294: T の上限 5% と N = 40 での ADR-1 の 4 セルの測り直し

ADR-1（`docs/design/world-fastest-benchmark-definition.md`）の 10.1 節の決定（系統あたり N = 40、判定に使う T が 5% を超えたセルは BLOCKED〔`t_too_wide`〕）の後、
4 セル（small-ka・large-ka・small-rc・large-rc）を同一ビルド・同一 VM 組で測り直し、新しい judge で判定した結果です。
**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- 4 セルとも **PASS**。ADR-1 の全体は **PASS**（理由コードなし、終了コード 0）。4 セル同一ビルド・同一 VM 組で、継ぎ足しは無い。
- 判定に使った T は 4 セルとも 5% 以下で、`t_too_wide` は出なかった。large-rc の T は **4.0%（RPS）/ 4.0%（CPU/req）** で、#1278 の続き（N = 24）の 9.0% / 6.5% から下がった。ただし T は 4 セルの中で最も大きく、上限までの余裕は 1 ポイントで最も小さい。
- 3 系統 x 40 セッション x 4 セルで除外 0。サーバの `ListenOverflows` は NET がある全 571 窓で 0、接続エラー・非 2xx も全窓で 0。
- 遅いセッション（系統内の中央値より 3% 以上低い RPS。判定条件ではない）は large-rc で fandhe 系 9/80、actix 3/40。これまで actix では出ていなかった（0/72）。
  今回の large-rc では、遅いセッションの多くが 3 系統ともセッション番号 20〜23 に集まった（5.1 節）。

| セル | T（RPS / CPU/req） | 判定 | RPS 比（fandhe/actix） | CPU/req 比 | 飽和点の最大値同士の比（参考） |
|---|---|---|---:|---:|---:|
| small-ka | 2.5% / 3.0% | PASS | 1.0142 | 0.9897 | 0.9853 |
| large-ka | 3.0% / 3.0% | PASS | 0.9871 | 1.0182 | 0.9610 |
| small-rc | 2.0% / 2.5% | PASS | 1.0040 | 0.9797 | 1.0134 |
| large-rc | 4.0% / 4.0% | PASS | 0.9995 | 0.9875 | 0.9365 |

判定は案 A（RPS 比 ≥ 1 − T かつ CPU/req 比 ≤ 1 + T、c=256。T は 2 指標の大きい方）。T は 4 セルとも評価段 N = 40 で求めた（除外 0 のため）。
区間（95%）は参考で、JSON の `ratios` にある。large-ka の CPU/req 比 1.0182 は閾値 1.03 の内側で、区間（1.012〜1.022）は 1 を含まない（判定には使わない。8.1 節 手順 6）。

## 2. 過去の値との比較

| 計測 | N | small-ka | large-ka | small-rc | large-rc |
|---|---:|---|---|---|---|
| #1278 の続き（2026-12-18、ADR-1 8.7 節） | 24 | PASS 1.0145 / 0.9904（T 2.0%） | PASS 0.9897 / 1.0180（T 4.5%） | PASS 1.0012 / 0.9812（T 2.5%） | PASS 0.9918 / 0.9930（**T 9.0%**） |
| **今回（2026-12-18）** | 40 | **PASS 1.0142 / 0.9897（T 3.0%）** | **PASS 0.9871 / 1.0182（T 3.0%）** | **PASS 1.0040 / 0.9797（T 2.5%）** | **PASS 0.9995 / 0.9875（T 4.0%）** |

- 値は RPS 比 / CPU/req 比、括弧内は判定に使った T（2 指標の大きい方）。前回の欄は ADR-1 8.7 節（`docs/design/world-fastest-benchmark-results.md`）の記録から転記した（別の VM 組。ビルドは同一）。
- 比は 4 セルとも前回と 0.01 以内で一致した。large-rc の RPS 比は 0.9918 → 0.9995 で、4 セルで最も動いた。
- 前回の判定を新しい規則で判定し直すと、large-rc は BLOCKED（`t_too_wide`）、全体は BLOCKED になる（10.1 節。`docs/design/world-fastest-benchmark-results.md` の 8.7 節の記録は書き換えない）。
- サーバの実行ファイルの sha256（先頭 12 桁）は fandhe・番兵 `a26a2ffb8d6e`、actix `80f8db68769a` で、#1278 と同一。今回の commit の差分は judge・ハーネスの既定値・文書だけ（サーバのコードは同一）。

## 3. サーバの `ListenOverflows`

窓ごとの値は `benches/lib/net_diag_summary.py`（サーバの `BL-NET` を 1 秒区間で差分）で出した。集計は `benches/reports/data/issue1294/listen-overflows.json`。

| 対象 | 窓数 | NET あり | `ListenOverflows` の最大 | 接続エラー合計 |
|---|---:|---:|---:|---:|
| セッション（4 セル x fandhe・番兵・actix 各 40） | 480 | 476 | 0 | 0 |
| スイープ（4 セル x 2 実装 x c=64〜512 x 3 窓） | 96 | 95 | 0 | 0 |

- NET が無い 5 窓は、各ログの最後の窓（1 秒区間が閉じない。セッションは 4 セルとも最後のセッション 39 の fandhe、スイープは actix の large-rc の c=512。`net_diag_summary.py` の行で確かめた）。0 とは書かず欠測として数えた。
- fandhe の c=256 の p99.9（セッション中央値）は small-ka 約 1.7 ms、large-ka 約 2.6 ms、small-rc 約 4.6 ms、large-rc 約 5.2 ms（前回と同水準）。

## 4. 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-18（UTC） |
| 構成 | #1278 と同じ 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし）。サーバは CPU 1,2 固定・ワーカ 2。1 組だけ（4 セルすべてこの VM 組） |
| 計測した commit | `0986172c06c644625657eb933bd5f935982ec52b`（#1294 のブランチ。judge の T の上限と `ADR1_SESSIONS` の既定 40 を、VM を作る前に固定した。VM が clone、dirty なし） |
| backlog | 全サーバ 1024（#1278 と同じ） |
| 負荷 | oha 1.15.0、c=256、1 窓 10 秒（warmup 2 秒）、1 セッション 1 窓。**系統あたり 40 セッション**、毎回サーバを再起動、順序は回転・反転 |
| スイープ | fandhe・actix x 4 セル x c=64・128・256・512 x 3 窓（中央値）。この VM 組で 1 回。飽和 4 条件はすべて満たした（除外なし） |
| 実行 | `adr1-judge.sh run <run-id> --out-dir <dir>`（`--cells` 省略 = 4 セル。1 回で完了、終了コード 0） |
| 時間 | create から後始末の確認まで約 133 分（ビルドとスイープ約 32 分、1 セル約 24 分）。#1278 の続き（N = 24）は約 92 分で、増分は約 41 分 |

### 手順（再現）

`issue1278-adr1-rc-remeasure.md` 4 節と同じ。違うのは次の 3 点だけ。

- `--cells` を省く（既定の 4 セル）。セッション数は既定の 40（`ADR1_SESSIONS` を設定しない）。
- 計測が長くなるため `BENCH_GCP_MAX_RUN_DURATION=210m`（VM の上限寿命）と `BENCH_GCP_RUN_BUDGET_USD=7`（`run.sh` の費用見積もりの上限）。`BENCH_RUN_TIMEOUT=105m` は同じ（1 回の measure の上限。1 セル約 24 分）。
- 遅いセッションの数は、結果 JSON の `sessions` から「系統・セルごとの RPS の中央値 x 0.97 未満」を数える（判定には使わない）。

## 5. 注意点・未解明

### 5.1 遅いセッション（判定条件ではない。10.1 節）

| セル | fandhe | 番兵 | actix |
|---|---:|---:|---:|
| small-ka | 0/40 | 0/40 | 0/40 |
| large-ka | 0/40 | 1/40 | 0/40 |
| small-rc | 0/40 | 0/40 | 0/40 |
| large-rc | 4/40 | 5/40 | 3/40 |

- large-rc の fandhe 系は 9/80（約 11%）。既存 3 回の 19/144（約 13%）と同程度。
- **actix にも 3/40 出た**（既存 3 回は 0/72）。遅いセッションの番号は fandhe 21・22・23・32、番兵 7・20・21・22・27、actix 21・22・27 で、
  セッション 20〜23 に 3 系統とも集まった。各セッションは 3 系統を続けて測るため、この時間帯に VM 組・ネットワーク側で何かが起きた可能性がある（推定。確かめていない）。
  既存 3 回では遅いセッションは fandhe 系だけで、番号も散らばっていた。fandhe 固有の現象か、環境側の現象か（または両方か）は、この 1 回では切り分けられない。
- 遅いセッションを除いた系統内の変動係数は large-rc で 0.8〜1.0% と、既存 3 回（0.4〜0.6%）より大きかった。他の 3 セルは 0.6〜0.9%。
- 10.1 節の根拠（`docs/design/world-fastest-benchmark-definition-rationale.md`）の見込み（N = 40 で T の中央値 2.5%・p90 3.5%）に対し、large-rc の T は 4.0% で p90 を上回った。actix も含め遅いセッションが出たこの回の
  ばらつきは、見込みの前提（既存 3 回のデータ）より大きい。1 回の観測のため、見込みが楽観的かどうかは言えない。

### 5.2 large-rc のスイープの fandhe が約 57.0k（#1292）

- 事前のスイープで、large-rc の fandhe の飽和点の最大値は約 57.0k、actix は約 60.8k（比 0.9365）。セッションの c=256 の中央値は fandhe 約 60.0k・actix 約 60.0k で、セッションでは差が出ていない。
- backlog 1024 で測った 4 つの VM 組のうち 3 つで出た（#1278 の 2 組は約 54k、前回の組では出なかった）。原因は未確認で、#1292 で扱う。判定には使わない参考値。
- large-ka の飽和点の最大値同士の比も 0.9610 と低い（セッションの比は 0.9871）。単発値で区間が無い。

### 5.3 その他

- 4 セル同一ビルド・同一 VM 組で、継ぎ足しは無い。ただし 1 組・1 日の観測で、日差・VM 組差は評価していない。
- large-ka の CPU/req 比は 1.0182（fandhe が約 2% 多い）で、前回（1.0180）と同じ水準。T の範囲内（3.0%）で PASS だが、余裕は 4 セルで最も小さい側。
- ADR-1 の PASS は 8.3 節の目標（案 A）に対する判定で、「世界最速」の主張そのものではない。

## 6. 費用と後始末

- VM 稼働は約 130 分。24 vCPU x 0.08 USD/vCPU・時（安全側単価）で約 4.2 USD、ディスク・NAT を含め約 4.4 USD。上限 7 USD の範囲内。
- 後始末: VM → NAT → Router の順に削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて rc=0・0 件・stderr 0 バイトであることを確認した。VPC・サブネット・ファイアウォールは残した。

## 7. 成果物と生データ

- `benches/reports/data/issue1294/adr1-judge.json`: 4 セルの結果 JSON（正本、`adr1-judge/v1`）。`bash benches/adr1-judge.sh render --input <JSON>` で表を作り直せる。
- `benches/reports/data/issue1294/listen-overflows.json`: 窓ごとの `ListenOverflows`・接続エラー・p99.9 の集計。
- 生ログは git に入れず、リポジトリの外に保管（sha256）:

| 対象 | client | server |
|---|---|---|
| スイープ | `03aa2ec895586714f1ed7c9ce60ff81b27a0f9b8127202a17e02a7a611f929b8` | `615da7cd868dca45ff41d0234070bb8c7d3d63161958340b74195468bf083790` |
| small-ka | `603328473955cf7c9bdab8f428acb0470de3dfd9839fea4462145def13fb3a6f` | `fcf7fb747f54e787563c06383f369b38ae6d340f78c571dfd0e8ba5a2ee3ceb6` |
| large-ka | `c79c57f0b7e3aa2f40445c0c1e34f878ecd81fc9e4e4c6b3fcb04cfcd0d0baad` | `547bedc126805b895908102258c8dd891d3297341da8de0794c57aa4b4ac7b76` |
| small-rc | `ed87141a78ff08767a5844e0cd4b24a82c25b9d39841eefb3eab0c18b2138511` | `af411fe828f23e535447c3e0a5eb67a967d167f5df42d08b9aceca913e64a401` |
| large-rc | `caa45e636321e422341a06db788488b3a3ddad4afb96c991fe98943d777fc05c` | `54c0c8b975ce05b76fb22bc1bbaf1dbe7e293224adb4edf410bff8e45b0b0c12` |

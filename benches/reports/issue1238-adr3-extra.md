# #1238 ADR-3 追加計測レポート

ADR-3（[`per-core-runtime-v2.md`](../../docs/design/per-core-runtime-v2.md)）10 章の 8 項目を、S1 のスパイク（`benches/spikes/per-core`）で測り直した結果。
**単発の計測が多く、環境差による揺れがある。結果は下の条件つきの値として読み、一般化しない。**
数値の正本は [`data/issue1238/adr3-extra.json`](./data/issue1238/adr3-extra.json)（環境マニフェスト付き。ホスト名・IP・VM 名・実行 ID・プロジェクトは伏せてある）。
マニフェストは 2 組分で、`G1-*` が G1〜G3（同一 VM 組）を代表し、`G4-*` が G4 の分。
全表は [`data/issue1238/adr3-extra-tables.md`](./data/issue1238/adr3-extra-tables.md)。

## 1. 条件

| 項目 | 内容 |
|---|---|
| 構成 | 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16）。同一ゾーン・内部 IP 経由。外部 IP なし |
| OS・ツール | Ubuntu 24.04、カーネル 7.0.0-1021-gcp、oha 1.15.0、コミット `cd003942` |
| サーバ CPU | 既定は CPU 1,2 の 2 コア固定（S1 と同じ）。W=3 は 1,2,3、W=6 は物理 3 コアの両スレッド（SMT を含む） |
| VM 組 | **2 組**。G1・G2・G3（aa・ctrl・ws・blk・mc・scale*）は同じ 1 組、G4（thr・skew）は別の 1 組。**組をまたぐ比較はしない** |
| 反復 | aa は 3 ラウンド x 3 回、thr の閉ループは 4 ラウンド x 3 回、他の閉ループは 1 ラウンド（2〜4 回）。A/A は同一 VM 組内で同じ実装を 2 本立てて比べる（aa・ctrl・ws は tokio・arm-a・arm-b の 3 実装、blk・thr は tokio のみ、mc・scale\* は無し） |
| 負荷生成機 CPU | 最大 50%（scale6 の接続張り直し）。他は 36% 以下。負荷生成機が律速になった証拠はない |
| 費用 | 約 5.8〜11.5 USD の見積もり（0.08 USD/vCPU 時、24 vCPU で積算）。G1〜G3 の VM 組は 19:30 から少なくとも 2 時間（削除時刻は不明、上限寿命 5 時間）で 3.8〜9.6 USD、G4 の VM 組は約 1 時間で約 1.9 USD。請求コンソールでは未確認 |

実装名: `tokio` = 既定の multi-thread（基準）、`arm-a` = SO_REUSEPORT 方式、`arm-b` = acceptor からの引き渡し方式、`-aa` = 同条件の 2 本目。
`small-ka` = keep-alive の小応答、`small-rc` = 接続を毎回張り直す小応答、`compress-ka` = 128 KiB の gzip。

## 2. 項目ごとの結果

### 2.1 同一 VM 組内の A/A（10 章の最後の項目）

G1（c=128、3 ラウンド）の「2 本目 / 1 本目 - 1」。ラウンド別の絶対値の最大も添える。

| 組 | RPS（4 セル） | p99（4 セル） | p99 のラウンド別の絶対値の最大 |
|---|---|---|---|
| tokio | -0.9〜+0.9% | -0.4〜+1.0% | 1.2% |
| arm-a | -0.5〜+1.0% | +0.8〜+12.8% | 13.6% |
| arm-b | -0.5〜0.0% | -1.1〜+2.9% | 3.8% |

- RPS は全実装で 1.0% 以内。S1 の T = 2.50%（別の VM 組）より小さい。
- **arm-a の p99 は揺れが大きい**（同符号に偏るセルがある。順序・配置の効果の疑いがあるが、原因は未確認）。
  arm-a の p99 の差は 10〜15% 程度までは判定できない。ctrl の c=256 でも +15.5%、ws の c=128 で -7.5% が出た。
- **ctrl・ws・blk・mc・scale\* は 1 ラウンド**で、A/A があるのは ctrl・ws・blk の tokio（と ctrl・ws の arm-a・arm-b）だけ。mc・scale\* に A/A はない。

### 2.2 AC13 の圧縮 p99 悪化の切り分け（blk、c=256、compress-ka、1 ラウンド）

| 実装 | p99 | 備考 |
|---|---|---|
| tokio（既定） | 93.8 ms | A/A は +1.2%（1 組のみ） |
| arm-a / arm-b（固定あり・既定の blocking プール） | 352 ms / 347 ms | `/baff`: blocking スレッドの許可 CPU は 1 つ（固定が継承される） |
| a-nopin / b-nopin（固定なし） | 238 ms / 236 ms | blocking スレッドは CPU 1-2 を使える |
| a-bt2 / b-bt2 / tokio-bt2（blocking スレッドを 2 本に制限） | 38.4 / 41.6 / 41.3 ms | 3 者がそろう。RPS は 6.5〜6.8k（既定は 6.0〜6.1k）。**代償: 腕の p50 は 27.6 -> 37.4 ms（+35%）** |

- 悪化の主因は **blocking プールの大きさ**（固定なしでも 236〜238 ms 残り、2 本にすると 38〜42 ms へ -84%）。固定の継承は追加の要因（352 -> 238 ms）。
- blocking を 2 本にすると tokio 自身も 94 -> 41 ms になるため、「腕だけの問題」ではない。プールの構成が p99 を支配している。
- 限界: 1 ラウンド、`bt2` は 2 コアに合わせた値のみ。他の値（4・8 等）は未測定。

### 2.3 c=16384 の受け付け（mc、small-ka、2 回）

| 実装（上限） | RPS | エラー | p99 | p99.9 |
|---|---|---|---|---|
| tokio（既定 1 万） | 220.9k | 3,747 | 263 ms | 3.35 s |
| tokio-mc（4 万） | 221.1k | 7,173（接続エラー） | 281 ms | 3.57 s |
| arm-a（既定 1 万） | 197.8k | 8,353 | 55.8 ms | 347 ms |
| a-mc（4 万） | 189.5k | **0** | 90.2 ms | 1.14 s |
| arm-b（既定 1 万） | 198.9k | 8,406 | 54.9 ms | 282 ms |
| b-mc（4 万） | 188.6k | **0** | 89.7 ms | 2.65 s |

- 上限を外した腕 (a)・(b) はエラー 0 で、飽和 4 条件のうち「エラー 0」を満たす。**基準の tokio は上限を外してもエラーが残る**（原因は未確認。上限以外の要因）。
- 上限を外すとエラーは消えるが、RPS は -4%、p99 は +60% 悪化する（1 万に切られた状態は実質 1 万接続のため）。
- 限界: 基準側が「エラー 0」を満たさないため、基準との RPS 比は参考にとどめる。

### 2.4 ワーカ 3 以上でのスケール（scale1・scale3・scale6、1 ラウンド）

基準（tokio）比。p99 の x は倍率。

| W | 条件 | arm-a RPS | arm-b RPS | arm-a p99 | arm-b p99 |
|---|---|---|---|---|---|
| 1 | ka c=128 | +0.3% | +1.2% | -1.3% | +0.3% |
| 1 | rc c=128 | +0.2% | -15.8% | -2.7% | +65% |
| 3 | ka c=256 / 512 | +5.7% / +4.9% | +5.8% / +4.5% | +3.3% / -33.0% | -34.9% / -51.3% |
| 3 | rc c=256 / 512 | +18.6% / +18.5% | -6.4% / -6.4% | x3.8 / x7.7 | x3.2 / x5.0 |
| 6 | ka c=512 / 1024 | +6.3% / +7.2% | +4.7% / +6.9% | -0.4% / -25.7% | -41.8% / -48.2% |
| 6 | rc c=512 / 1024 | **+76.6% / +79.7%** | -5.2% / -3.3% | x8.0 / x11.7 | x3.9 / x7.4 |

- keep-alive: ワーカを増やしても (a)・(b) とも基準より +5〜7%。(b) の p99 は W=3 以上で基準より常に良い（-35〜-51%）。
- 接続の張り直し: **基準と腕 (b) は W=3 で約 8 万/秒に頭打ち**（W=3 と W=6 で同じ）。腕 (a) はワーカ数とともに伸びる（W=1 約 4.9 万 -> W=2 約 7.7 万 -> W=3 約 9.9 万 -> W=6 約 14.8 万。W=6 は SMT を含み、比例はしない）。
  acceptor が 1 本の方式（基準・(b)）の上限に当たったと読めるが、確認していない。
- **腕 (b) も張り直しでは基準を下回る**（-3〜-16%、p99 は W=1 で +65%、W≥3 で基準の 3〜7 倍）。S1 の「(b) は張り直しでも基準並み」が成り立つのは W=2 だけで（本計測の aa でも RPS +2.6%、p99 +24%）、scale 系（1 ラウンド・A/A なし）では再現しなかった。
- 腕 (a) の張り直しの p99 は基準の 4〜12 倍（基準 1.9 ms に対し 7〜23 ms）。基準は p99.9 が 1.0〜1.7 秒（SYN の再送らしい 1 秒級の停止。原因は未確認）で、腕は 7〜28 ms。
- 限界: 12 コア（#579）は未測定。W=6 は SMT を含む。A/A なし。

### 2.5 CPU limit 下の p99 と同条件の A/A（thr、G4、cgroup v2 の `cpu.max` = 2 コア分）

W=3 のワーカを 2 コア分に絞った（スロットリングが効く）条件。**`cpu.stat` で確認した: 4 実装とも `nr_periods` 約 4,600〜5,000 のうち約 1,100 期間（約 22〜24%）で throttled、throttled 時間は基準 89〜91 秒・腕 104〜106 秒。**
W=2 の対照は同じ上限でも throttled は 91〜751 期間（2% 未満〜16%）で、ほぼ絞られない。

閉ループ（c=128、4 ラウンド）:

| 実装 | RPS | p99 | p99.9 |
|---|---|---|---|
| tokio-w3 | 223.8k | 843 µs | 31.8 ms |
| tokio-w3-aa | 224.1k（+0.1%） | 836 µs（**-0.8%**、ラウンド別 -2.2 / -2.2 / -2.4 / +0.2） | 31.8 ms（-0.1%） |
| arm-a-w3 | 237.8k（+6.3%） | 739 µs（-12.3%） | 34.8 ms（+9.4%） |
| arm-b-w3 | 240.8k（+7.6%） | 549 µs（-34.9%） | 35.0 ms（+10.0%） |

開ループ（到着率 = 各実装の基準 RPS 比。8 回の中央値、A/A は tokio-w3 の 2 本）:

| 到着率/基準 | tokio-w3 | tokio-w3-aa | A/A の差 | arm-a-w3 | arm-b-w3 |
|---|---|---|---|---|---|
| 0.5 | 2.91 ms | 2.93 ms | +0.8% | 2.04 ms | 1.95 ms |
| 0.7 | 13.0 ms | 16.6 ms | **+27.4%** | 6.98 ms | 7.86 ms |
| 0.9 | 27.3 ms | 30.4 ms | **+11.5%** | 24.5 ms | 25.8 ms |

- **A/A の T(p99) は条件で大きく変わる**。スロットリング下の閉ループは約 2.4% 以内、開ループは 0.5 で 0.8%、0.7 で 27%、0.9 で 12%。各回の p99 の幅が 8 回の間で 2〜5 倍に散る。
- 閉ループの p99（0.5〜0.8 ms）は、スロットリングの停止が現れる帯（p99.9 の 32〜35 ms）より下にあり、**p99 の A/A（-0.8%）は絞られた裾を測っていない**。
  効く指標は p99.9（腕は基準比 +9〜10%、A/A は 0.1%）と throttled 時間（腕 104〜106 秒、基準 89〜91 秒、+16%）。p99 では腕は基準より悪くない（-12%・-35%）。開ループの 0.9 は A/A（11.5%）と区別できない。
- W=2（ほぼ絞られない）の閉ループ p99 は arm-a が +16.0%、arm-b が -29.1%（2.1 の arm-a の揺れの範囲）。
- 限界: cpuset のみを変える計測は行っていない（既定の CPU 固定が cpuset と同じ機構）。quota は 200% の 1 値のみ。

### 2.6 特定ワーカへ寄せた負荷（skew、`AC-L3-2`、2 回の中央値、A/A なし）

接続を全部ワーカ 0 へ寄せる（skew）と、均等に散らす（spread）を比べた。skew は腕 (a)・(b) だけで測れる（基準はワーカ名が揃わず寄せられない）。

| 条件 | arm-a skew / spread | arm-b skew / spread | tokio spread |
|---|---|---|---|
| 飽和（c=64）RPS | 163.7k / 269.3k（-39%） | 164.4k / 277.0k（-41%） | 245.4k |
| 飽和 p99 | 451 / 441 µs | 446 / 292 µs | 388 µs |
| 8 万/秒（開ループ）p99 | 1530 / 1426 µs（+7%） | 1516 / 1414 µs（+7%） | 1422 µs |
| gzip（c=16）RPS | 3.2k / 6.1k（-47%） | 3.3k / 6.2k（-48%） | 5.8k |
| gzip p99 | 27.2 / 6.6 ms | 29.7 / 4.7 ms | 6.9 ms |

- 開ループ（4 万・8 万/秒）の RPS は「予定された到着数 / 秒」で、完了数ではない（`skew-client` の仕様。窓内の完了数を出す `done_rps` は PR 後に追加したため、この計測値には無い）。余裕があることは busy%（8 万で 52% 前後）と p99 で確かめた。40 件の結果はすべて、要求した接続数を確保でき、エラー 0 だった。
- 寄せたときのコア別の busy は片方が 100%（もう片方は 2% 以下）。**ワーカ間で仕事が移らないため、飽和すると基準比 -33%、gzip では -45% 程度**になる。
- 低〜中負荷（4 万・8 万/秒）では、1 ワーカで足りるため p99 の悪化は +7% 以内（4 万では逆に良い）。
- 7 章（ワーカ単位の接続上限）の「既定では設けない」は、接続数の偏りには効くが、ワーカの CPU の偏りは均せない。

### 2.7 ハンドラ内の `tokio::spawn`（aa の spawn-ka・spawn4-ka、c=128、3 ラウンド）

| 実装 | small-ka | spawn-ka（1 本） | spawn4-ka（4 本） |
|---|---|---|---|
| tokio RPS | 242.2k | 225.2k（-7.0%） | 178.4k（-26.3%） |
| arm-a RPS（基準比） | 260.8k（+7.7%） | 238.9k（+6.1%） | 210.0k（**+17.7%**） |
| arm-b RPS（基準比） | 263.6k（+8.8%） | 243.6k（+8.2%） | 211.7k（**+18.6%**） |
| p99（tokio / a / b） | 766 / 812 / 574 µs | 825 / 870 / 624 µs | 1114 / 1037 / 728 µs |

- 腕は `current_thread` なので spawn したタスクも同じワーカで動く。spawn が増えるほど基準との差が開く（+8% -> +18%）。spawn で壊れる点は見つからなかった。
- p99 は arm-a が基準並み（A/A の揺れの範囲）、arm-b は -24〜-35%。

### 2.8 腕 (a) の WebSocket の p99 の追試（ws、2000 本保持、c=128 / 256、4 回）

S1 の指標（保持中の p99 / 保持なしの p99）と同じ比。

| 実装 | c=128 | c=256 |
|---|---|---|
| arm-a | x1.06（897 / 845 µs） | **x1.03**（1587 / 1534 µs） |
| arm-b | x1.01 | x1.03 |
| tokio | x1.01 | x1.02 |

- S1 の x1.205（c=256）は**再現しなかった**（x1.03）。保持は 2000 本全部成功（失敗 0）。
- ただし arm-a の p99 は A/A で ±7〜15% 揺れるため、x1.03〜x1.06 と x1.205 の差は「S1 が揺れの一部だった」と読めるにとどまる。

## 3. 測れなかったこと

- 12 コア（#579）、blocking スレッド数の他の値、quota の他の値、cpuset のみの変更。
- 腕 (a) の p99 の揺れの原因（順序・配置・ウォームアップのいずれか。未確認）。
- 基準の tokio が c=16384 で上限を外しても接続エラーが残る原因、張り直しで p99.9 が 1 秒級になる原因。

### 3.1 判定への反映（2026-12-16）

本レポートを根拠に、#1111 で ADR-3 を再判定した（正本は ADR-3 の 1 章・10.2・11 章）。
前回の「(A) 保留」を置き換え、腕 (b) を採って選択肢 (B)（実験実装）へ進む。次の 4 点を既知の制約として受け入れた。

1. 負荷が特定のワーカに偏ったまま飽和すると基準比 -33%（両腕に共通。2.6）。
2. blocking プールの上限を既定で設けないと AC13 の圧縮 p99 が悪化する。このため上限は既定で設ける（2.2）。
3. c=16384 で接続数の上限を外すと p99 が悪化する（2.3）。
4. 腕 (b) も、接続を張り直す負荷では基準比 -3〜-16%（2.4）。

障害の契約とワーカ単位の接続上限は前回の記録から変えない。`AC-L3-3` の許容差は p99.9 で判定し、
単一の値にせず条件ごとに測った A/A の揺れを基準にする（暫定値 4.00% は廃止。2.5）。

## 4. 再現手順

前提: GCP 上に、外部 IP なしで使える VPC・サブネットと、IAP からの SSH・サブネット内通信のファイアウォールがあること。
計測する commit は push 済みであること（VM が clone する）。**手動専用**（CI には配線しない）。

```bash
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_EXTERNAL_IP=none \
  BENCH_GCP_NETWORK=<network> BENCH_GCP_SUBNET=<subnet> \
  BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 \
  BENCH_GCP_MAX_RUN_DURATION=2h BENCH_RUN_TIMEOUT=100m \
  BENCH_GIT_REF=<40 桁の SHA> BENCH_INFRA_OUT_BASE=<絶対パス> BENCH_RUN_ID=<run-id> \
  BENCH_SERVER_PORT=<先頭スライスの制御ポート。`adr3-extra.sh slices` と slice_ctl_port を参照>
export BENCH_SERVER_CMD='bash benches/adr3-extra.sh build && bash benches/adr3-extra.sh serve <スライス...>'
# Cloud Router と NAT を作る（VM の外向き通信用。後で VM -> NAT -> Router の順に消す）
gcloud compute routers create bench-router --network <network> --region <region>
gcloud compute routers nats create bench-nat --router bench-router --region <region> \
  --auto-allocate-nat-external-ips --nat-all-subnet-ip-ranges
bash benches/infra/run.sh create && sleep 90
bash benches/infra/run.sh measure "$BENCH_RUN_ID" -- bash benches/adr3-extra.sh drive --install-oha <スライス...>
bash benches/infra/run.sh destroy "$BENCH_RUN_ID"
gcloud compute routers nats delete bench-nat --router bench-router --region <region> --quiet
gcloud compute routers delete bench-router --region <region> --quiet
```

- スライス: `aa ctrl ws blk mc scale1 scale3 scale6 thr skew`。今回は G1 = aa、G2 = ctrl ws blk、G3 = mc scale1 scale3 scale6、G4 = thr skew の 4 回に分けた（G1〜G3 は同じ VM 組）。
- 所要: thr 約 44 分、skew 約 8 分。VM 寿命の上限は 2 時間以上を指定する。
- 集計: `python3 -I benches/lib/adr3_summary.py --run G1=<client.out>:<server.log> ... --manifest G1-server=<env-manifest-server.json> ... --out adr3-extra.json --md adr3-extra-tables.md`。
  環境マニフェストはホスト名・IP・ホームのパス・VM 名・実行 ID・プロジェクトを伏せてから埋め込む。
- 後始末: instances・disks・addresses・resource-policies・routers の 5 種が 0 件であることを確かめる（`list` の失敗は「残っている」として扱う）。
- セルフテスト: `python3 -I scripts/tests/test_adr3_extra.py`（`scripts/tests/run-bench-baseline-tests.sh` からも呼ばれる）。

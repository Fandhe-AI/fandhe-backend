# #1278: listen backlog 修正後の ADR-1 rc 2 セル（small-rc・large-rc）の測り直し

ADR-1（`docs/design/world-fastest-benchmark-definition.md`）の 8.1 節の判定手順を、backlog 1024 のビルドで small-rc・large-rc の 2 セルだけ回した結果です。
**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- 2 セルとも **PASS**。ADR-1 の全体は **BLOCKED（理由コード `cells_not_measured`、終了コード 2）**。未測定は small-ka・large-ka で、今回の対象外（#1237 の値を継ぎ足して PASS にはしていない。別ビルド・別 VM 組のため）。
- サーバの `ListenOverflows` は、fandhe 系（fandhe・番兵）の全窓（セッション 48 窓/セル、スイープ 12 窓/セル。組 2 の値）で 0。actix を含む全実装の窓（セッション 72 窓/セル、スイープ 24 窓/セル）でも、NET がある窓（actix の末尾 1 窓だけ欠測。3 節）はすべて 0。接続エラー・非 2xx も全窓で 0。
- large-rc は #1237 とほぼ同じ RPS 比（0.990、#1237 は 0.989）。#1237 で約 1.02 秒だった c=256 の p99.9 は約 5〜6 ms になった。
- 気になる点が 2 つある（5 節）。(a) large-rc の T（RPS）が 7.0% と、10 章の再検討条件（T が 5% を超える）に当たった。(b) large-rc のスイープで fandhe が約 54k RPS と、#1237（約 60.8k）・同じ回のセッション（約 61.1k）より低い。判定の結果は変えていない。

| セル | T（RPS / CPU/req） | 判定 | RPS 比（fandhe/actix） | CPU/req 比 |
|---|---|---|---:|---:|
| small-rc | 2.5% / 2.5% | PASS | 1.0009 | 0.9833 |
| large-rc | 7.0% / 4.5% | PASS | 0.9903 | 0.9954 |

判定は案 A（RPS 比 ≥ 1 − T かつ CPU/req 比 ≤ 1 + T、c=256）。区間（95%）は参考で、JSON の `ratios` にある。

## 2. 過去の値（backlog 128）との比較

| 計測 | backlog | small-rc の RPS 比 / CPU/req 比 | large-rc の RPS 比 / CPU/req 比 | c=256 の p99.9（fandhe） |
|---|---:|---|---|---|
| #1237（2026-12-16） | 128 | BLOCKED（`unsaturated`）。参考 0.996 / 0.985 | PASS 0.9890 / 1.0002 | large-rc 約 1.02 秒（#1260 の記録） |
| #1260（2026-12-17） | 1024 | PASS 1.0062 / 0.9797 | 測っていない | small-rc 約 8〜17 ms（c=512） |
| 今回の VM 組 1（2026-12-18） | 1024 | PASS 1.0034 / 0.9796（small-rc のみ。5.3 節） | 測れず（SSH 切断。4 節） | small-rc 約 4.5 ms |
| **今回の VM 組 2（正本、2026-12-18）** | 1024 | **PASS 1.0009 / 0.9833** | **PASS 0.9903 / 0.9954** | small-rc 約 4.5 ms、large-rc 約 5.7 ms（スイープ c=256） |

- **変わったもの**: (1) small-rc の BLOCKED が解けた。#1237 の原因は c=512 の接続エラーで、今回は全窓で 0 件。(2) 尾部遅延。backlog 128 では c=256 以上で SYN 捨てが出て p99.9 が約 1 秒だったが、今回は fandhe の c=64〜512 の全点で p99.9 が 2〜11 ms（actix は 3〜21 ms）。`ListenOverflows` も 0。
- **変わらなかったもの**: RPS 比・CPU/req 比。small-rc の参考値 0.996 → 1.001、large-rc の 0.989 → 0.990 と、どれも T の範囲内の動き。
- 理由の読み方（推定を含む）: 判定の窓は c=256 で、SYN 捨ては 1 秒単位の待ちとして p99.9 以降に出る。RPS の中央値や CPU/req には 1% 未満しか効かないため、backlog を直しても比はほとんど動かない、という説明と整合する。比が変わらなかったことは、尾部の改善と独立に読む。
- #1237 には kernel カウンタ（`BL-NET`）が無く、当時の SYN 捨ては p99.9 からの推定である（#1260 は small-rc の c=512 で `ListenOverflows` を直接観測した）。large-rc の `ListenOverflows` を backlog 128 で直接測った値は無い。
- VM 組・日が違うため、#1237 との差が backlog だけによるとは言えない。

## 3. サーバの `ListenOverflows`（受け入れ基準 2）

窓ごとの値は `benches/lib/net_diag_summary.py`（サーバの `BL-NET` を 1 秒区間で差分）で出した。区間は窓の前後最大 1 秒広い。

| 対象 | 窓数 | NET あり | `ListenOverflows` の最大 | 接続エラー合計 |
|---|---:|---:|---:|---:|
| 組 2 small-rc セッション（fandhe・番兵・actix 各 24） | 72 | 71 | 0 | 0 |
| 組 2 large-rc セッション | 72 | 71 | 0 | 0 |
| 組 2 スイープ（4 セル x 2 実装 x c=64〜512 x 3 窓） | 96 | 95 | 0 | 0 |
| 組 1 small-rc セッション | 72 | 71 | 0 | 0 |
| 組 1 スイープ | 96 | 95 | 0 | 0 |

- NET が無い窓は各ログで 1 窓だけで、いずれも **actix の最後の窓**（ログ末尾で 1 秒区間が閉じない）。0 とは書かず「欠測」として数えた。fandhe・番兵の窓はすべて NET がある。
- 全窓の集計は `benches/reports/data/issue1278/listen-overflows.json`。

## 4. 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-18（UTC） |
| 構成 | #1237 と同じ 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし）。サーバは CPU 1,2 固定・ワーカ 2 |
| 計測した commit | `d7b03d938763b4cc36ee3c716cfa4a468ae1ffef`（main。VM が clone、dirty なし。#1282 の axum-ref の backlog 1024 と #1284 のライブラリ既定 1024 を含む） |
| backlog | 全サーバ 1024（`core-bench` は #1260 から既定 1024、`BENCH_LISTEN_BACKLOG` の上書きなし。actix-ref は 1024） |
| 負荷 | oha 1.15.0、c=256、1 窓 10 秒（warmup 2 秒）、1 セッション 1 窓。系統あたり 24 セッション、毎回サーバを再起動、順序は回転・反転 |
| スイープ | fandhe・actix x 4 セル x c=64・128・256・512 x 3 窓（中央値）。VM 組ごとに 1 回だけ。エラーが無かったため撮り直しなし（8.5 節） |
| 実行 | `benches/adr1-judge.sh run <run-id> --out-dir <dir> --cells "large-rc small-rc"` |
| ビルド | 実行ファイルの sha256（先頭 12 桁）fandhe と番兵 `a26a2ffb8d6e`、actix `80f8db68769a`（組 1・2 とも同一） |

- **組 1**: 全体を回したが、large-rc の 4 セッション目で IAP 経由の SSH が切断され（`closed by remote host`）、`run` が終了コード 255 で止まった。small-rc は完了して判定できた（5.3 節）。large-rc は未完了のため判定に使っていない。VM は後始末で削除した。
- **組 2**: 新しい VM 組で、ビルドからやり直して 2 セルとも完了した（スイープも同じ VM 組で測り直し、8.1 節 手順 1 のとおり）。これを正本とする。

### 手順（再現）

```bash
# 前提: 作成済みの VPC・サブネット・IAP のファイアウォール。計測する commit は push 済み
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_EXTERNAL_IP=none \
  BENCH_GCP_NETWORK=<network> BENCH_GCP_SUBNET=<subnet> BENCH_SERVER_CPUS=1,2 \
  BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 \
  BENCH_GCP_MAX_RUN_DURATION=2h BENCH_RUN_TIMEOUT=105m \
  BENCH_GIT_REF=<40 桁の SHA> BENCH_INFRA_OUT_BASE=<絶対パス> BENCH_RUN_ID=<run-id>
gcloud compute routers create bench-router --network <network> --region <region>
gcloud compute routers nats create bench-nat --router bench-router --region <region> \
  --auto-allocate-nat-external-ips --nat-all-subnet-ip-ranges
bash benches/infra/run.sh create && sleep 90
bash benches/adr1-judge.sh run "$BENCH_RUN_ID" --out-dir <空か未作成の絶対パス> --cells "large-rc small-rc"   # 終了コード 2 は BLOCKED
bash benches/infra/run.sh destroy "$BENCH_RUN_ID"
gcloud compute routers nats delete bench-nat --router bench-router --region <region> --quiet
gcloud compute routers delete bench-router --region <region> --quiet
# 後始末の確認: instances・disks・addresses・resource-policies・routers が rc=0・0 件・stderr 0 バイト
# 窓ごとの ListenOverflows
python3 -I benches/lib/net_diag_summary.py --client <out>/sessions/client-large-rc.out --server <out>/sessions/server-large-rc.log
```

## 5. 注意点・未解明

### 5.1 large-rc の T（RPS）が 7.0%

- #1237 の large-rc は 3.5%。今回は A/A（fandhe と番兵）の MDE が RPS 2.27%・CPU/req 1.48% で、T は RPS 7.0%・CPU/req 4.5%。判定は T を測った値で行う規則のため PASS（閾値 0.93）だが、`t_exceeds_5pct` が立ち、ADR-1 10 章の再検討トリガ（T が 5% を超えた場合）に当たる。
- 比（0.990）は #1237 と同水準で、T だけが広がっている。同じバイナリの対（fandhe と番兵）の RPS の中央値は 61.14k と 61.03k で、ずれは 0.2%。原因は未確認（セッション間のばらつき、VM 組・日の差など）。再検討をするか、T を測り直すかは #1094 側の判断で、本計測では閾値を変えていない。
- 比較先の actix は条件 1（固定 CPU の最小コア busy ≥ 95%）で 2 セッションが除外された（94.7%・94.0%）。採用 22。fandhe・番兵は除外なし。

### 5.2 large-rc のスイープの fandhe が低い

- 事前のスイープで fandhe の large-rc は c=64〜512 とも約 54k RPS（actix は約 60〜62k）。飽和点の最大値同士の比は 0.877。#1237 のスイープでは fandhe が約 60.5〜60.8k で比 0.985 だった。
- 同じ回の c=256 のセッション（毎回サーバを再起動）では fandhe が 61.1k RPS で、スイープの値より約 12% 高い。**組 1 のスイープでも約 54k で再現した**（2 つの VM 組で一致）。
- c=64 でも低いため backlog（128 を超える接続数で効く）では説明できない。スイープは 1 つのサーバプロセスで窓を連続して測る方式で、判定には比の参考値としてしか使われない（8.1 節 手順 7）。**原因は未確認**。候補は、連続窓による状態の累積・ハーネスの変更（#1260 で入れた NET の採取など）で、どちらも本計測では切り分けていない。スイープの飽和条件 4 つは満たしている（判定は BLOCKED にならない）。
- 今後の確認候補: セッション方式とスイープ方式で large-rc の fandhe を同一 VM 組で比べる。本イシューの範囲外のため、起票は人の承認を待つ（out-of-scope-tracking）。

### 5.3 組 1 の small-rc

- 組 1 で完了した small-rc のセッション 24 x 3 系統と、組 1 のスイープから判定した結果（`benches/reports/data/issue1278/adr1-judge-small-rc-pair1.json`）: PASS、RPS 比 1.0034、CPU/req 比 0.9796、T 2.5%。除外なし。判定時点で 3 セルが未測定のため、この JSON の全体は BLOCKED（`cells_not_measured`）。
- 組 2 の small-rc（1.0009 / 0.9833）と同じ向きで、2 つの VM 組で再現した。#1260 の 1.0062 / 0.9797 とも同水準。

### 5.4 その他

- ADR-1 の 4 セル同一ビルドの判定は、small-ka・large-ka の測り直しが残るため成立していない。keep-alive は接続を張り直さず、backlog の影響は小さい見込みだが未確認（#1260 の記録のまま）。
- 1 組・1 日の観測で、組 1 と組 2 は同じ日・同じ commit。日差は評価していない。

## 6. 費用と後始末

- VM 稼働（create 開始から削除完了まで）: 組 1 約 47 分、組 2 約 59 分、合計約 106 分。24 vCPU x 0.08 USD/vCPU・時（安全側単価）で約 3.4 USD（ディスク・NAT は別で小額）。承認の上限 5 USD の範囲内。
- 組 1 の失敗（SSH 切断）で約 47 分のうち large-rc 分は使えなかった。
- 後始末: 各組とも VM → NAT → Router の順に削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて rc=0・0 件・stderr 0 バイトであることを確認した。VPC・サブネット・ファイアウォールは残した。

## 7. 成果物と生データ

- `benches/reports/data/issue1278/adr1-judge.json`: 組 2 の結果 JSON（正本、`adr1-judge/v1`）。`bash benches/adr1-judge.sh render --input <JSON>` で表を作り直せる。
- `benches/reports/data/issue1278/adr1-judge-small-rc-pair1.json`: 組 1 の small-rc の判定。
- `benches/reports/data/issue1278/listen-overflows.json`: 窓ごとの `ListenOverflows`・接続エラー・p99.9 の集計。
- 生ログは git に入れず、リポジトリの外に保管（sha256）:

| 対象 | client | server |
|---|---|---|
| 組 2 スイープ | `5d6f0558924e7b71aabdeeced5c11dee7b6e1cc769ca9918dc42679d70889639` | `fb13401f699b9b7c94e55b591c841aab4e44ddbb75423d0b18308028cfa91093` |
| 組 2 small-rc | `b692e12b89331f1e3577ebb2dc4c79a702db44c297bdbc4b70aa1c7b090ff726` | `17dd7213de25846ff4ea845bbb836bdc312d43b7a5a43038f89f6261f74f6c5f` |
| 組 2 large-rc | `680f1e2bee9bbebadd4e26426ae491eca15e1a499846214504f3557ce7d71f5c` | `a4eceaf50a6b4963806026335427491dfaad98f4a953c6a56dc60dda47035749` |
| 組 1 スイープ | `fc45606a70f214271223935ba6a7bb28f47e088a98dbd6fb2e1def916da84d9a` | `02423901ec6e8d705cd453fc5549193fec20a1f02c768a0db944096521caea71` |
| 組 1 small-rc | `052aa63abd766b1923b055a8ff0db00acde619b1ecfc90fede4229935f0019b5` | `bfa17f92d57409fdc2fe076980d8394c13f40fe1bcdd61d19ffdd2d9dcd5c16a` |

# S3（#1107）M5 の 413・400 が飽和しない原因の診断（GCP 実機、1 台）

> 正本は `benches/reports/issue1107-s3-m5-reconnect-diag.json`（実験ごとの要約値）。本ファイルの数値はそこから写した。
> 生データ（/proc の差分・perf の出力など）はホスト名やホームのパスを含むためコミットしていない。
> 本番の計測ではない。診断のための単発の実験で、各実験は 15 秒・1 回（基準と有望な介入は 3〜5 回）。

## 0. 結論

- **原因**: `reject-server` は `#[tokio::main]` の中で `bound.run().await` を呼ぶため、accept ループが tokio の worker ではなく main スレッド（`block_on` のスレッド）で回る。
  reconnect_each では 1 リクエストごとに accept が要り、main スレッドがサーバの CPU の約 23% を使う。サーバの 2 vCPU（1 物理コア）の上で 3 本のスレッド（main + worker 2 本）が
  起床と休止を繰り返して仕事を受け渡すため、両方の vCPU が一瞬ずつ空く。この空きが残りの約 5% で、perf では `pv_native_safe_halt`（ゲストの HLT）が 5.0% だった。
  keep-alive の経路では accept がほぼ起きず（main スレッドの割合 0.1%）、空きは 0.2〜0.3%。
- **確かめ方**: accept ループを worker に載せる変種（`tokio::spawn(async move { bound.run().await })` を await するだけ。他は同一）で、413・400・分母（healthy の reconnect_each）とも
  サーバ CPU が 94.5〜95.0% → 98.9% になり、実ハーネス（`bench-reject.sh`、接続 128・256、3 回の中央値）で 3 経路とも「飽和」かつ「分母飽和」になった。
  CPU/req はほぼ変わらない（413 で 20.61 → 20.87 us、+1.3%）。逆に worker を 1 本にすると（main + worker 1 本）空きは 31% に増えた。
- **候補ごとの判定**: 依頼の 5 候補のうち原因は「サーバの accept ループの構造」。accept 待ちの idle はその結果として現れる。ハンドシェイク・TIME_WAIT、負荷生成の発行の間欠、IRQ・RPS の割り当ては原因ではなかった。
  steal・ゲストの haltpoll・負荷生成の容量も違った（3.1 節の表）。
- **直し方の推奨**: M5 の測り方として、`benches/reject` の `reject-server` で accept ループを worker に載せる（1 行の変更）。閾値（95% / 70%）は変えない。
  変更は全腕に同じに効き、判定を甘くしない（4 節）。ただし負荷生成 CPU が 67.8〜69.7% になり、条件（70% 未満）との余裕は最も狭い 400 で 0.3 ポイントしかない。
  道具の変更なので本 PR には含めず、別 issue の候補として 5 節に書いた。
- **Go の見込み**: 上の変更を入れたうえで、M5 だけの smoke で 400 と分母（healthy の reconnect_each）の負荷生成 CPU が全セッションで 70% 未満に収まると確かめられれば、
  413・400 の CPU/req は非退行の評価に使えるようになり、Go を出せない構造上の理由は無くなる。smoke で 70% を超えるセッションが出れば、この変更だけでは足りない。
  また Go には主指標の改善幅が T_used 以上であることも要り、
  再 smoke の改善幅は -0.06〜1.22%（T_used 9.50%）だった。M5 を直しても、3 項目が Go になる見込みは低い（No-Go か判定不能になる見込みが高い）。

## 1. 何をしたか

- 環境: GCP c3-standard-8 を 1 台（asia-northeast1-b、外部 IP なし・Cloud NAT 経由。型とゾーンは VM 作成時の指定で、生データには記録がないため正本 JSON の `environment.machine` は「不明」）。cpu N と N+4 が SMT 兄弟。再 smoke と同じ割り当て（サーバ cpu 0,4 = 1 物理コア、
  負荷生成 cpu 1-3,5-7 = 3 物理コア）。カーネル 7.0.0-1021-gcp（`env.txt`）、tokio 1.54.2（1 回目の `build.log`）、commit e545f3713f6b（ハーネスの `result.json` の `run.commit_sha`、dirty なし）。
  これらと sysctl・cpuidle などの値の出典は、正本 JSON の `environment.sources` に書いてある。
- 道具: `reject-server` / `reject-load` を `bench-reject.sh` と同じ release ビルドで使い、1 実験ごとにサーバを起動し直した（ウォームアップ 5 秒 + 計測 15 秒）。
  計測窓の前後で `/proc/stat`（CPU ごと）・`/proc/softirqs`・`/proc/interrupts`・`/proc/net/netstat`・`/proc/schedstat`・サーバのスレッドごとの CPU を取り、差分を見た。
  `mpstat`・`ss -s`・perf（`perf record -C 0,4` と `perf stat`）も使った。観測のプロセスは負荷生成側の cpu 7 に固定し、サーバのコアに載せていない。
- 2 回に分けた: 1 回目は現行バイナリ（base）で候補を 1 つずつ確かめた（25 実験）。2 回目は accept ループを worker に載せた変種（spawn）を同じ診断と実ハーネスで測り、base と比べた。
- 診断のスクリプトは `benches/spikes/zero-tax/s3/diag/` に置いた（7 節）。

## 2. 結果

### 2.1 主な実験（接続 256、サーバ cpu 0,4）

サーバ CPU = サーバのコアの /proc/stat の busy（user+nice+system+irq+softirq、`bench-reject.sh` の server_cpu_pct と同じ定義）。負荷生成（コア）は負荷生成のコアの busy、
負荷生成（proc）は `reject-load` の utime+stime /(経過秒 x 負荷生成の CPU 数。この実験では 6)（ハーネスの loadgen_cpu_pct とほぼ同じ定義）。main の割合はサーバの CPU のうち main スレッドの分。正本 JSON の `server_threads` は総スレッド数（`/proc/<pid>/status` の Threads。main + worker 2 本 = 3、`TOKIO_WORKER_THREADS` や spawn でも CPU を使わない main を含む）。
負荷生成の CPU 数・集計対象は、各実験の `LG_CPUS` の記録（`lg_cpus.txt`、古い生データは出力ディレクトリの `env.txt` の `lg_cpus=`）から取り、記録がなければ集計は失敗する。

| 実験 | 回数 | RPS | サーバ CPU % | うち softirq | idle % | 負荷生成（コア）% | 負荷生成（proc）% | CPU/req (us) | main の割合 % |
|---|---:|---:|---|---:|---|---|---|---|---:|
| gate_401（keep-alive） | 1 | 277699 | 99.80 | 28.29 | 0.20 | 51.66 | 49.4 | 7.20 | 0.1 |
| healthy（keep-alive） | 1 | 282602 | 99.73 | 29.00 | 0.27 | 52.29 | 50.0 | 7.07 | 0.1 |
| 413（base） | 5 | 89599〜90720 | 94.60〜94.94 | 21.7〜22.8 | 5.06〜5.40 | 65.6〜66.0 | 64.9〜65.5 | 20.73〜21.03 | 23.2〜24.1 |
| 400（base） | 1 | 92659 | 94.78 | 22.79 | 5.22 | 66.99 | 66.2 | 20.29 | 24.0 |
| healthy reconnect_each（base） | 1 | 89855 | 94.47 | 22.11 | 5.53 | 65.12 | 64.9 | 20.86 | 24.1 |
| **413（spawn）** | 3 | 93398〜94016 | **98.86〜98.93** | 23.8〜24.4 | 1.07〜1.14 | 69.3〜69.8 | 67.8〜68.4 | 20.87〜20.98 | 0.0 |
| **400（spawn）** | 1 | 96681 | **98.96** | 24.72 | 1.04 | 71.17 | 69.7 | 20.29 | 0.0 |
| **healthy reconnect_each（spawn）** | 1 | 95066 | **98.93** | 24.56 | 1.07 | 70.47 | 68.9 | 20.63 | 0.0 |
| gate_401（spawn、keep-alive） | 1 | 276994 | 99.80 | 28.10 | 0.20 | 50.94 | 48.9 | 7.22 | 0.0 |

- steal はすべての実験で 0.00%、irq（ハード割り込み）も 0.00%。
- サーバの 2 vCPU の idle はほぼ均等（413 base で cpu 0 が 5.29%、cpu 4 が 5.51%）。片方のコアだけが遊んでいるのではない。

### 2.2 候補ごとの実験（413、reconnect_each、base。特記なければ接続 256・1 回）

| 実験 | 変えたもの | RPS | サーバ CPU % | 負荷生成（proc）% | CPU/req (us) | 読み取り |
|---|---|---:|---:|---:|---:|---|
| 接続 128 | 接続数 | 90570 | 94.83 | 65.3 | 20.77 | 接続数を変えても RPS・CPU とも動かない |
| 接続 512 | 接続数 | 90648 | 94.67 | 65.7 | 20.73 | 同上 |
| 接続 1024 | 接続数 | 90856 | 94.76 | 65.9 | 20.69 | 同上 |
| 接続 2048 | 接続数 | 90321 | 94.54 | 65.9 | 20.78 | 同上 |
| 負荷生成 12 スレッド | `--threads 12`（6 CPU のまま） | 87895 | 91.36 | 56.0 | 20.63 | 悪化。負荷生成の並列度は律速ではない |
| サーバ cpu 0 だけ | サーバを 1 vCPU に（cpu 4 は空ける） | 67496 | 99.87 | 50.7 | 14.71 | 1 vCPU なら飽和する（2 本のスレッドが 1 つの CPU を取り合い、空きができない） |
| worker 1 本 | `TOKIO_WORKER_THREADS=1` | 74633 | 69.03 | 55.0 | 18.34 | 空きが 31% に増える（main と worker 1 本の受け渡しで、片方ずつしか動かない） |
| worker 3 本 | `TOKIO_WORKER_THREADS=3` | 89618 | 95.91 | 64.7 | 21.24 | 空きは減るが、CPU/req が増え RPS は減る |
| worker 4 本 | `TOKIO_WORKER_THREADS=4`（3 回） | 88583〜88903 | 95.91〜96.09 | 63.7〜64.0 | 21.40〜21.52 | 同上（CPU/req +3%） |
| lo の RPS をサーバへ | `rps_cpus=11` | 49142 | 97.62 | 20.4 | 38.92 | 負荷生成側の受信処理がサーバに付け替わる。測っているものが変わる |
| lo の RPS を負荷生成へ | `rps_cpus=ee` | 100016 | 92.72 | 91.1 | 18.20 | サーバの softirq が 22% → 2.9% に減り、負荷生成が 91% で律速になる |
| TIME_WAIT・ポート | `tcp_tw_reuse=1`、ポート 1024-65535 | 90808 | 95.10 | 65.5 | 20.77 | 基準の幅（94.60〜94.94）の端。1 回では差と言えない |
| haltpoll なし | `guest_halt_poll_ns=0` | 90169 | 94.59 | 65.3 | 20.81 | 変化なし（cpuidle のドライバは none で、もともと効いていない） |

### 2.3 perf（サーバのコア cpu 0,4、8 秒）

| | worker | main（reject-server） | swapper（idle） | HLT（`pv_native_safe_halt`） | sched_switch / 2 秒 | sched_wakeup / 2 秒 | call_function_single / 2 秒 |
|---|---:|---:|---:|---:|---:|---:|---:|
| gate_401（keep-alive） | 99.83% | 0.14% | - | - | 606 | 449 | 2 |
| 413（reconnect_each） | 71.75% | 21.99% | 5.48% | 5.04% | 12588 | 7521 | 3514 |

413 では main スレッドの上位に `BoundServer::run_until`（accept ループ）が出る。スレッドの切り替えと起床が keep-alive の約 20 倍で、ゲストの HLT が 5.0% を占める。

### 2.4 実ハーネス（`bench-reject.sh`、接続 128・256、3 回の中央値、接続 256 の点）

| 経路 | base: サーバ CPU / 負荷生成 / 伸び → 判定 | spawn: サーバ CPU / 負荷生成 / 伸び → 判定 | CPU/req (us) base → spawn |
|---|---|---|---|
| healthy keep_alive（分母） | 99.73 / 49.67 / 0.74 → 飽和 | 99.77 / 49.04 / 0.38 → 飽和 | 7.05 → 7.10 |
| healthy reconnect_each（分母） | 94.71 / 65.81 / 0.19 → **未飽和**（server_cpu） | 98.93 / 68.31 / -0.09 → **飽和** | 20.43 → 20.65 |
| gate_401 | 99.77 / 49.25 / 0.36 → 飽和 | 99.80 / 48.65 / 0.58 → 飽和 | 7.18 → 7.20 |
| payload_too_large_413 | 94.96 / 65.79 / 0.22 → **未飽和**（server_cpu） | 98.92 / 67.99 / 0.01 → **飽和**（分母飽和） | 20.61 → 20.87 |
| malformed_400 | 94.73 / 66.54 / 0.00 → **未飽和**（server_cpu） | 98.92 / 69.05 / -0.11 → **飽和**（分母飽和） | 20.08 → 20.32 |

エラーはすべて 0。条件は既定のまま（サーバ CPU 95% 以上・負荷生成 70% 未満・伸び 2% 未満・エラー 0）。

### 2.5 その他の観測

- **負荷生成の容量（再 smoke の 0.2 節の結論の確認）**: 負荷生成のコアを softirq 込みで見ても 413 base で 65.6〜66.0% busy・34% idle で、プロセスの値（約 65%）とほぼ同じ。
  負荷生成はコア単位でも余っており、容量不足ではない（`CONFIG_IRQ_TIME_ACCOUNTING` は /boot の config から読めず未確認。プロセスの値とコアの値が近いので、softirq はプロセスの時間に入っていると見られる）。
- **listen キューのあふれ**: reconnect_each では `ListenOverflows` が出る（接続 128 で 0、256 で約 2,200、1024 で 18,606、2048 で 42,520 / 15 秒）。接続 128 でもあふれ 0 のまま空きは 5.17% なので、
  空きの原因ではない。spawn でも同程度に出て、接続 1024 では conn_errors が 133 件出た（SYN の再送待ちと見られる）。接続数は現行の 256 を超えて上げない方がよい。
- **IRQ の割り当て**: gVNIC・NVMe のハード割り込みは cpu 0,4 を含む割り当てだが、計測窓の差分では server・負荷生成とも 1 リクエストあたり 0.001 件未満で、ループバックの経路には関わらない。
  ループバックの受信処理（NET_RX softirq）は送信側の CPU で走る（サーバのコアで 2.04 回/req、負荷生成のコアで 4.07 回/req）。
- **listen の backlog は 128**: `ss -ltn` の Send-Q が 128（somaxconn 4096 ではなく、listener 側の指定）。接続 256 は backlog を超えるので、ハーネスの 256 の点はすでに SYN の取りこぼしを含んで回っている。
  エラー 0 で済んでいるのは、再送が負荷生成の要求タイムアウト（2 秒）に収まっているためで、本番でも接続数を上げると conn_errors が出うる（飽和条件のエラー 0 を満たさなくなる）。
- **softirq の扱い**: サーバプロセスの utime+stime から求めた CPU（CPU/req x RPS）は、コアの busy（softirq 込み）とほぼ一致する（413 base で 93.9% と 94.6%、keep-alive で 100.0% と 99.8%）。
  このカーネルでは softirq の時間がそのとき動いていたプロセスの時間に入っている。`bench-reject.sh` の CPU_METHOD の注記「softirq は含まない」はこの環境では当たらない（5 節の候補 3）。
- **TIME_WAIT**: 計測の途中で約 2 万。`tcp_tw_reuse=2`（ループバックで再利用可）の既定で conn_errors は 0。ポートの枯渇は起きていない。

## 3. 原因の説明

- `bench-reject.sh` の 413・400 と分母の healthy.reconnect_each は、1 リクエストごとに接続を張り直す。サーバ側ではリクエストごとに accept が 1 回起きる。
- `reject-server` は `#[tokio::main]` の `main` で `bound.run().await` を呼ぶ。tokio のマルチスレッドランタイムでは、`block_on` に渡した future（ここでは accept ループ）は worker ではなく
  main スレッドがポーリングする。サーバの vCPU は 2 で、worker は既定で 2 本なので、サーバのコアの上には main + worker 2 本の 3 本のスレッドがある。
- reconnect_each では、listen ソケットの準備完了を worker の I/O ドライバが受け、main スレッドを起こし、main が accept して接続のタスクを作り、worker を起こす、という受け渡しが
  リクエストごとに起きる。受け渡しの起床と休止のたびに、どちらかの vCPU が短く HLT に入る。これが積み上がって約 5% の空きになる（perf の HLT 5.0%、sched_switch が keep-alive の約 20 倍）。
- 裏付け:
  - accept ループを worker に載せると（spawn）、main スレッドは何もしなくなり、空きは約 1% に下がる（2.1・2.4）。
  - worker を 1 本にすると、main と worker の受け渡しで片方ずつしか動かず、空きが 31% に増える（2.2）。
  - サーバを 1 vCPU にすると、受け渡しの相手が同じ CPU の実行待ちに並ぶだけになり、空きは 0.13%（2.2）。
  - 接続数・負荷生成の並列度・TIME_WAIT の設定・haltpoll は空きを変えない。lo の RPS は空きを変えるが、測っているもの（どの CPU が受信処理を払うか）が変わる（2.2）。
- keep-alive の経路は accept がほぼ起きず（main の割合 0.1%）、2 本の worker が休まず動くので、gate・404 は 99.7% まで飽和する。

### 3.1 依頼の候補ごとの判定

| 候補 | 判定 | 根拠 |
|---|---|---|
| accept 待ちの idle | 結果として現れる（根本は下の accept ループの構造） | 空きは HLT（perf 5.0%）。accept ループを worker に載せると 1% に減る |
| TCP のハンドシェイク・TIME_WAIT の処理（softirq の CPU） | 原因ではない | softirq は送信側の CPU で走り、サーバのコアの softirq は 22% で keep-alive（28%）より少ない。`tcp_tw_reuse=1`・ポート拡大で変化なし |
| 再接続による負荷生成の発行の間欠 | 原因ではない | 接続 128〜2048 で RPS・空きとも変わらない。接続 128 は listen のあふれも 0 で、空きは同じ 5.17%。負荷生成のコアは 34% 空いている |
| ゲストの IRQ・RPS の割り当て | 原因ではない | ハード割り込みは 1 リクエストあたり 0.001 件未満、irq 0%。lo の RPS は既定（無効）。RPS を変えると空きは動くが、受信処理を払う CPU が変わり別のものを測る |
| サーバの accept ループの構造 | **原因** | accept ループが main（`block_on`）スレッドで回り、worker との受け渡しで空きが出る。spawn・worker 1 本・1 vCPU の 3 つの対照で一貫 |
| （そのほか）steal・haltpoll・負荷生成の容量 | 原因ではない | steal 0%。cpuidle のドライバは none で `guest_halt_poll_ns=0` も変化なし。負荷生成はコア単位でも 66% |

## 4. 直し方の案と妥当性

| 案 | 内容 | 413・400 の飽和の見込み | 判定を甘くするか | 推奨 |
|---|---|---|---|---|
| **A: accept ループを worker に載せる** | `benches/reject/src/bin/reject-server.rs` の 1 行、`bound.run().await` を `tokio::spawn(async move { bound.run().await }).await.map_err(std::io::Error::other)?` に変える | 実ハーネスで 3 経路とも飽和（サーバ 98.9%） | 甘くしない。閾値は不変。全腕が同じ `reject-server` の main を使うため比は保たれ、A/A も同じ条件で取り直す。CPU/req は +1.1〜1.3%（gate・keep-alive は +0.8% 以内） | **推す** |
| B: worker を増やす | `TOKIO_WORKER_THREADS=3` か `4` | 95.9〜96.1% で閾値はぎりぎり越える | 閾値は不変だが、CPU 数より多いスレッドで CPU/req が +3% 増え、RPS は減る。余裕が 1 ポイントしかない | 推さない |
| C: reconnect_each だけ閾値を下げる | 例: サーバ CPU 94% 以上 | 現状の値で通る | **甘くする**。原因がサーバ側の構造的な空きと分かった以上、閾値で吸収する理由がない | 推さない |
| D: lo の RPS・IRQ の割り当てを変える | `rps_cpus` をサーバか負荷生成へ | サーバへ寄せると 97.6% だが RPS が半分 | 受信処理を払う CPU が変わり、CPU/req が 18.2 か 38.9 us になる。別のものを測ることになる | 推さない |
| E: 接続数・負荷生成の並列度を上げる | 接続 512〜2048、`--threads 12` | 変わらないか悪化 | - | 推さない |

- **A の注意点（負荷生成の余裕）**: サーバが速くなる分、負荷生成も同じだけ働く。負荷生成の値はハーネスで 67.99〜69.05%、診断で 67.8〜69.7%（400 が 69.7%）で、条件（70% 未満）は
  すべて満たしたが、余裕は 0.3〜2 ポイントしかない。本番（M5 は 50 セッション）の前に、A を入れた M5 だけの smoke（例: `--m5-rounds 3`）で、特に 400 と分母の負荷生成の値の幅を確かめることが必要。
  そこで 70% を超えるセッションが出るなら、閾値は変えずに、負荷生成のコアを増やす方向（8 vCPU の制約上はサーバ 1 物理コアが最小なので、VM 型の変更の承認が要る）を次に考える。
- **A の注意点（他との違い）**: 利用者の典型の書き方（`#[tokio::main]` で `run().await`）や M1/M3 の `core-bench` とは accept ループの置き場所が変わる。M5 は「拒否経路のコストを項目間で比べる」計測で、
  accept ループの置き場所はハーネスの都合であり比べる対象ではないので、計測の目的には反しない。ただし A の前後の M5 の数値（再 smoke まで）は混ぜて使わない。
- **Go の見込み**: A で 413・400 の CPU/req が「飽和かつ分母飽和」になり、非退行の評価に使えるようになる見込み。Go を出せない構造上の理由は無くなる。
  ただし Go には主指標（M1/M3 の CPU/req）の改善幅が T_used 以上であることも要る。再 smoke では改善幅 -0.06〜1.22% に対して T_used 9.50% で、3 項目とも届いていない。
  M5 を直しても、3 項目は No-Go か判定不能（保留）になる見込みが高い。

## 5. 別 issue の候補（本 PR には含めない）

1. **`reject-server` で accept ループを worker に載せる（案 A）**: `benches/reject/src/bin/reject-server.rs` の 1 行の変更。受け入れ条件の案: (1) main スレッドの CPU がサーバの CPU の 1% 未満になることを
   確かめるテスト（例: 起動して reconnect の負荷を数秒かけ、`/proc/<pid>/task/*/comm` ごとの CPU を比べる。Linux のみ）、(2) GCP で M5 だけの smoke を回し、413・400・分母が全セッションで飽和し、
   負荷生成の値に余裕があること、(3) `s3/README.md` の M5 の節と再 smoke のレポートに「A の前後の M5 は混ぜない」を書く。測り方の変更で全腕の M5 の値が変わるため、この PR とは分けて判断してほしい。
2. **フレームワーク側の観測（`crates/core`）**: `BoundServer::run()` を `#[tokio::main]` の中でそのまま await すると accept ループが `block_on` のスレッドで回る。1 物理コアで接続を張り直す負荷では、
   worker に載せた場合より RPS が約 3〜4% 低く、約 5% の CPU が空く。doc で「`tokio::spawn` して await する」書き方を勧めるか、`run()` の中で worker に載せるかの検討。公開 API・挙動の話なので別途判断が要る。
3. **`bench-reject.sh` の CPU の注記**: CPU_METHOD の「CPU/req は softirq を含まない」は、このカーネル（`IRQ_TIME_ACCOUNTING` が効いていないと見られる）では当たらない（2.5 節）。注記を直すか、カーネルの設定を env に記録する。 対応は #1204（注記を条件付きの記述に直し、`environment.irq_time_accounting` を記録）。

### 5.1 案 A の実施（#1202）と変更前の M5 の扱い

案 A は #1202（PR #1205）で実施した（`reject_bench::run_on_worker`。起動時に `accept loop thread: <名前>` を出力し、テストで worker 上での実行を検証する）。閾値（95% / 70%）は変えていない。
**この変更より前の M5（再 smoke `issue1107-s3-resmoke.md` まで、および本レポートの base の値）と、変更後の M5 は混ぜない。** 全腕の M5 の絶対値と CPU/req が変わるため、
プール・比の算出・T_ref の下限への流用・run-dir の持ち越し（`resume`）を変更前後でまたがない。本レポートの JSON（生成スクリプトの出力）の値は変更前のバイナリの診断結果で、そのまま変えない。

区別の付け方（変更後の M5 は次のいずれでも変更前と見分けられる）:

- `s3-measure.sh run` が `meta.json` の `harness.commit` に記録するハーネスの commit。#1205 の merge commit 以降なら変更後で、`resume` は commit の不一致を拒否する。
- 腕のバイナリ（`arms/*.json` の `reject-server` の sha256）。変更前後でバイナリが変わる。
- `reject-server` の起動時の出力 `accept loop thread: tokio-rt-worker`（変更前のバイナリには無い）。

M5 だけの smoke（負荷生成 CPU が全セッションで 70% 未満か）は `issue1202-m5-smoke.md` で実施した。15 セッションの全経路と分母が飽和し、負荷生成 CPU の最大は 400 の 69.71%（余裕 0.29 ポイント）だった。

## 6. 限界

- 1 台・1 回の VM の実験で、各実験は 15 秒。基準（413 base）は 5 回、spawn の 413 と worker 4 本は 3 回、ほかは 1 回。1 ポイント未満の差は 1 回の実験では区別できない（TIME_WAIT の設定の 95.10% など）。
- 実ハーネスは base と spawn を 1 回ずつ（各点 3 回の中央値）。本番の判定は M5 のセッションを多数回すので、A を入れたときの飽和の割合と負荷生成の余裕は smoke で確かめる必要がある。
- perf は計測窓の一部（8 秒）を、perf 自身の負荷を含めて取った。HLT の割合は idle の内訳の目安で、受け渡しの経路をスレッドの起床単位で追ったものではない（起床の連鎖は、tokio の `block_on` の
  仕組みと、worker 1 本・1 vCPU・spawn の 3 つの対照実験から推した）。
- c3-standard-8・サーバ 1 物理コアの条件での結果。サーバのコアを増やすと受け渡しの空きの出方は変わりうる。
- **コミットしたスクリプトは、この形では実行していない**。VM を消した後に次を直した（計測の手順・実験の内容は同じ）: 環境の記録の前にスクリプトを cpu 7 に固定していたため `nproc` が 1 と記録された
  （記録の後に固定するよう変更）、出力の tar の置き場所、spawn のスクリプトから診断スクリプトを呼ぶ経路、spawn のスクリプトで書き換えた source をビルド失敗時にも戻す trap、まとめの tar から
  診断ごとの tar を除くこと。環境の版・設定（kernel・OS・VM の型・zone・tokio・commit・dirty・vCPU 数）も `env.txt` へ記録するようにし、正本 JSON は記録のない項目を固定値で埋めず「不明」とする（今回の生データで記録のなかった OS・VM の型は「不明」、tokio・commit・rustc・CPU 型は既存の `build.log`・`result.json` から出典付きで取った）。ハーネスの `SERVER_CPUS`・`LOADGEN_CPUS` も `harness-<base|spawn>.args` に記録する（今回の生データには無く「不明」）。さらに、実験ごとに `lg_cpus.txt`（実際の `LG_CPUS`）を記録するようにした（今回の生データには無く、各出力の `env.txt` の `lg_cpus=1-3,5-7` を使った）。同様に、実験ごとの負荷生成スレッド数（`lg_threads.txt`）と `OBS_CPU`（`env.txt` の `obs_cpu=`）も記録するようにし、RPS を寄せる `rps_srv`・`rps_lg` のマスクは `SRV_CPUS`・`LG_CPUS` から導く（既定で 11・ee と一致、32 以上の CPU は拒否）。今回の生データにはスレッド数は `diag.log`、`OBS_CPU` の記録は無く、後者はスクリプトの既定値 7 と仮定した（正本 JSON の `observer_cpu` にその旨を記載）。shellcheck は通している。集計（`m5-reconnect-analyze.py`）と JSON の組み立て（`m5-reconnect-report-json.py`）は、手元の生データで正本 JSON と同じ出力になることを確かめた。

## 7. 再現の手順

```sh
# GCP の VM（benches/infra/run.sh で create・prepare 済み、~/fandhe-backend に main を checkout）で:
bash benches/spikes/zero-tax/s3/diag/m5-reconnect-diag.sh ~/m5diag     # 1 回目（base、約 12 分。sysstat・perf を apt で入れる）
bash benches/spikes/zero-tax/s3/diag/m5-reconnect-spawn.sh             # 2 回目（spawn の変種と実ハーネス、約 23 分）
# 手元で（生データは手元に置くだけでコミットしない）:
python3 -I benches/spikes/zero-tax/s3/diag/m5-reconnect-analyze.py <展開した m5diag> <要約 json>       # 表を見る
python3 -I benches/spikes/zero-tax/s3/diag/m5-reconnect-report-json.py <m5diag> <m5diag2> benches/reports/issue1107-s3-m5-reconnect-diag.json  # 正本 JSON
```

## 8. 時間・費用・後始末

- 時間: Cloud Router の作成から後始末の確認まで約 40 分（13:42〜14:22 UTC）。サーバ VM の稼働は約 39 分、未使用の負荷生成 VM は作成直後に削除（約 2.5 分）。Cloud NAT は約 40 分。
- 費用（概算）: 道具の安全側の見積り（8 vCPU x 0.08 USD/vCPU-時 x 0.7 時間 ≈ 0.45 USD）に未使用 VM・NAT を足して 0.5 USD 前後。事前の見積りは安全側で 1.98 USD（`max-run-duration` 90m、上限 10 USD）。請求の確定値は未確認。
- 後始末: VM、Cloud NAT、Cloud Router の順に削除し、instances・disks・addresses・resource-policies・routers の 5 種がすべて 0 件（各一覧の終了コード 0・エラー出力なし）であることを確かめた。
  ネットワーク・サブネット・ファイアウォールは残した。
- 認証: 手元のループで 10 分ごとに `gcloud auth print-access-token` を確かめ、5 回すべて成功した。

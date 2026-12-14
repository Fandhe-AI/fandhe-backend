# イシュー #1072 上限プローブ（Phase P）結果レポート: 確定版

## 状態・出典

- 確定版（イシュー #1191）。perf 込みの本計測（#1071 の手順）を GCP の使い捨て VM 1 台で行い、分岐表 6 行の判定を確定した。
- 生データ（正本）: [`data/issue1071-probe-perf/result.json`](data/issue1071-probe-perf/result.json)（`run-probe.sh --sanitize` 済み）。
  表: [`data/issue1071-probe-perf/result.md`](data/issue1071-probe-perf/result.md)（`run-probe.sh --render` で生成）。本書の数値はこの 2 ファイルから引く。
- `raw/`（oha の JSON・サーバログ）は commit しない（README の取り決めどおり）。run ごとの値は `result.json` の `points` にある。
- 暫定版（PR #1174）は計画 15 章の速報（10 vCPU の VM、perf なし）から判定していた。本書はその速報の perf 内訳ではなく、**別の機械・別の commit での再計測**である（差は 3 節）。

## 1. 結論（計画 6 章 Phase P の分岐表 6 行）

判定に使うのはワーカ 1・2 の点（`JUDGE_WORKERS`）。ただし 2 節のとおり、ワーカ 2 は同一機の負荷生成が先に詰まり
サーバが飽和しない（worker_util 0.81〜0.87）。そのため **RPS の比はワーカ 1 だけで読み、ワーカ 2 は CPU/req だけで読む**。

| 分岐表の結果 | 判定 | 根拠（中央値。CPU は server の utime+stime ÷ 完了数） |
|---|---|---|
| fandhe が tokio 版に近く、tokio 版が epoll 版に近い | **当たらない** | 後半（tokio≒epoll）は成り立つが、前半が成り立たない。fandhe は tokio 版より CPU/req が 20〜28% 多い |
| fandhe と tokio 版の差が大きい | **当たる（L1 を優先）** | CPU/req: w1 4.81 対 3.82（+26%）・4.69 対 3.71（+26%）、w2 4.86 対 3.79（+28%）・4.94 対 4.12（+20%）。RPS（w1）は tokio 版が 1.26 倍。差の **66〜136% が user 時間**（Δuser +0.77〜+1.08 µs/req、Δkernel −0.25〜+0.22。`result.md` の L1 の差の内訳）で、フレームワークのコード側にある（2 節） |
| tokio 版と epoll 版の差が大きい | **当たらない** | tokio 版から見た epoll 版の CPU/req の差は −1.1〜+0.8%、RPS の比は 0.99〜1.01（w1）。基準の MDE（1.6%）未満で、3 run の幅（0.8〜5%）の内。user・kernel とも差は 0.1 µs/req 以下。ただし低ワーカ数（1・2）での結論で、高コア数での L3 の効果は測れていない（2 台構成が要る） |
| io_uring 版が epoll 版より大きく速い | **当たる（ワーカ 1 に限る）** | w1: CPU/req −22%（3.00 対 3.85）・−25%（2.81 対 3.74）、RPS 1.29 倍・1.33 倍。T（5.0〜5.5%）の 4 倍以上で、3 run の幅とも重ならない。差は kernel（−0.75・−0.76 µs/req）と softirq（−0.79・−0.86）にある。w2 では CPU/req −5%・−6%、kernel の差は ±1% 以内に縮む（2 節）。計画の行動は「Phase 2 で L5 の昇格を議論する」で、議論の入力にはワーカ 2 以上を 2 台構成で測り直すことを条件にする |
| io_uring 版と epoll 版の差が小さい | **当たらない** | ワーカ 1 の差（CPU/req −22〜25%）は大きい。ワーカ 2（−5〜6%）は 3 run の幅（epoll の c1024 で 23%）が大きく、この行の判定には使わない |
| ワーカ数の曲線が早く寝る | **当たらない（ワーカ 1→2 の範囲）／ワーカ 4 以上は判定不能** | w1→w2 で fandhe の RPS は 1.98 倍（c256）・1.89 倍（c1024）、CPU/req は +1%（c256）・+5%（c1024。3 run の幅 13% の内）で、共有状態の競合の兆候は無い。ワーカ 4 以上は負荷生成と同じ機械で CPU を奪い合い（ワーカ 4 でマシン全体の busy 78〜82%）、サーバの worker_util がワーカ 4 で 0.6〜0.73、ワーカ 8 で 0.22〜0.33 に落ちるため、サーバ側の頭打ちとして読めない |

### 大きい・小さいの基準

- 本計測の数値を見たあとに、既存の A/A の値から決めた（事前登録ではない）。
- 「大きい」: 差が同一機 A/A（#1073、`issue1073-aa-mde-procedure.md`、GCP c3 の同一機 w1c256）の Go 閾値 T（CPU/req 5.0%、RPS 5.5%）以上で、かつ 2 系統の 3 run の範囲が重ならない。
- 「小さい」: 差が同じ A/A の MDE（1.63%）未満。
- 間は「中程度」。T・MDE は別の VM（c3）での値で、本書の VM（c4）では求め直していない（3 節）。そのため境界付近の差は判定に使わず、上表はすべて境界から 2 倍以上離れた差で判定した。

### 天井

固定応答サーバの最速（io_uring 版）は、ワーカ 1 で fandhe の RPS 1.60 倍（c256）・1.66 倍（c1024）、CPU/req も 1.60・1.67 倍。
速報の「約 1.6〜1.7 倍」と一致する。非 pipelining・この負荷では、全層を足しても 2 倍弱が上限で、10 倍は無い。
ワーカ 2 の RPS 比（1.34・1.27 倍）は負荷生成が律速のため天井の根拠にしない。

## 2. perf の user / kernel 内訳

マシン全体の softirq は oha 側も含み、プロセスに帰属できない（参考値）。perf は PMU の `cycles:u` / `cycles:k`（`result.json` の `perf.mode=pmu`）。

| 点 | fandhe | tokio | epoll | uring |
|---|---|---|---|---|
| w1 c256（user / kernel / softirq、µs/req） | 1.13 / 3.68 / 3.07 | 0.30 / 3.50 / 3.00 | 0.34 / 3.52 / 2.98 | 0.22 / 2.77 / 2.19 |
| w1 c1024 | 1.07 / 3.62 / 3.13 | 0.30 / 3.41 / 2.96 | 0.41 / 3.33 / 2.95 | 0.25 / 2.57 / 2.09 |
| w2 c256 | 1.47 / 3.38 / 2.96 | 0.42 / 3.37 / 2.91 | 0.40 / 3.35 / 2.78 | 0.21 / 3.38 / 2.73 |
| w2 c1024 | 1.49 / 3.45 / 2.96 | 0.41 / 3.70 / 3.00 | 0.47 / 3.67 / 2.95 | 0.27 / 3.62 / 2.61 |
| perf `cycles:u / cycles:k`（w1 / w2、c256） | 0.29 / 0.40 | 0.07 / 0.10 | 0.08 / 0.10 | 0.08 / 0.08 |

- **perf と utime/stime の突き合わせ**: utime/stime の比（fandhe w1 c256 で 0.31、tokio 0.08）と perf の `cycles:u/k`（0.29、0.07）は全点で同じ順序・近い値になった。
  perf の比が全点で少し小さく出る理由は確かめていない（サーバの CPU 上で処理された softirq を perf が kernel 側に数えている可能性がある）。
- **fandhe 対 tokio 版**（L1）: 差はほぼ user。w1 の Δuser は +0.84・+0.77、w2 は +1.05・+1.08 µs/req。kernel の差は w1 で +0.18・+0.22、w2 で +0.01・−0.25 と小さく符号も揃わない。
  **速報の「L1 を優先」を確定する**。user の差の内訳（どの処理か）は L1 内訳プロファイル（`issue1101-l1-breakdown.md`）が扱う。
- **tokio 版対 epoll 版**（L3）: user・kernel とも 0.1 µs/req 以内で同じ。**速報の「低ワーカ数の L3 の取り分は小さい」を確定する**。
- **epoll 版対 io_uring 版**（L5）: ワーカ 1 で kernel −0.75・−0.76 µs/req、softirq −0.79・−0.86。速報（CPU 約 20% 減、RPS 1.13〜1.23 倍）より大きく、**速報の「中程度で決め手にならない」を「ワーカ 1 では大きい」に修正する**。
  ワーカ 2 では kernel の差が消え（3.38 対 3.35、3.62 対 3.67）、CPU/req の差は −5〜6% に縮む。ワーカ 2 は両者とも worker_util 0.81〜0.82 で飽和していない。
  io_uring の利点は 1 回の提出でまとめて処理できる量に依存するため、飽和していない点で縮むのは筋が通るが、原因は確かめていない。ワーカ 2 以上での差は 2 台構成で測り直すまで判断しない。
- **天井**: **速報の「最速でも fandhe の約 1.6〜1.7 倍」を確定する**（1 節）。

### run 間のばらつき（3 run の最小〜最大、中央値に対する幅）

| 点 | fandhe | tokio | epoll | uring |
|---|---|---|---|---|
| w1 c256 RPS（千） | 201〜221（9.5%） | 261〜266（2.1%） | 250〜263（4.8%） | 320〜351（9.5%） |
| w1 c1024 RPS | 212〜216（1.7%） | 266〜274（3.0%） | 264〜269（1.9%） | 346〜355（2.7%） |
| w2 c256 CPU/req（µs） | 4.83〜4.88（1.1%） | 3.70〜3.81（2.8%） | 3.72〜3.76（0.8%） | 3.57〜3.62（1.5%） |
| w2 c1024 CPU/req | 4.78〜5.41（12.8%） | 3.81〜4.20（9.5%） | 3.77〜4.74（23.3%） | 3.78〜3.91（3.3%） |

w2 c1024 は 4 系統とも幅が大きい。1 節の判定のうち、この点に依る部分（fandhe 対 tokio の +20%、w1→w2 の CPU/req の増加）は幅の内に収まる範囲で読んだ。

## 3. 計測環境と、速報・#1073 との違い

| 項目 | 本書 | 速報（計画 15 章） | #1073 の A/A |
|---|---|---|---|
| 機械 | GCP c4-standard-8（8 vCPU、Intel Xeon Platinum 8581C、SMT 有効、1 ソケット・1 NUMA）、PMU 有効（`standard`） | 10 vCPU の VM（自前の計測機） | GCP c3-standard-8（Xeon Platinum 8481C） |
| commit | `f7b2b0a`（dirty なし） | 記録なし（PR #1066 時点） | `950bc9d` |
| perf | PMU（`perf_event_paranoid=1`） | SKIP（`perf_event_paranoid=4`） | なし |
| 隣接機の load | 取得していない（0/96 点。GCP では同じ物理ノードの他 VM は見えない） | 記録あり | なし |

- 速報との commit の差には、fandhe の性能に関わる #1211（accept ループを tokio の worker で回す）と #1217（`parse_route` の探索器構築・UTF-8 検証の重複削減）が入っている。fandhe の値は速報と同じものではない。
- 暫定版の「残作業」は、速報と同じ計測機で `NEIGHBOR_REQUIRED=1` を付けて測る手順だった。本書は GCP の 1 台 VM で測ったため隣接機の load は無く、その代わりに外部 CPU 占有率（全点 0〜0.31%、汚染 run 0）と steal（全点 0%）を `result.json` に残した。
- `environment.virtualization` は `bare-metal-or-unknown` と出たが、実際は GCE の VM（判定ツールが VM を検出できなかった）。
- その他の環境: kernel 7.0.0-1021-gcp、x86_64、clocksource tsc、perf 7.0.14、oha 1.15.0、jq 1.7、rustc 1.100.1、tokio 1.54.1、monoio 0.2.4、`ulimit -n` 1048576、somaxconn 4096、io_uring 使用可、専有ロックあり、各点 10 秒（ウォームアップ 2 秒）× 3 run、無効 run なし。
- ビルド（VM 上、`cargo build --release --locked`。`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`、生成コードは変わらない）の sha256:
  - `core-bench`: `cfe5fde0745dcbc3647a68094637c07d903ee083c9660cf4928aa6382fa279a6`
  - `probe-tokio`: `3c84c72238a04b2b666ccd450571f7275118fedafab3f57e6f848cc389335481`
  - `probe-epoll`: `a6d34c8290901b30930025265a40790ea01316ad39a0d8eab5e43e7326a9d8d8`
  - `probe-uring`: `d434a888fbe0cf949f6784e3ff55d8d2cb61f48721c045c089a7b089764c28d3`
- lock の sha256（`git show f7b2b0a:<path> | shasum -a 256`）: `Cargo.lock` `56cfa8a985e675f72ba7876bcf101f60ce7f485aac6f03a10309383553e0f12f`、
  `benches/spikes/probe-null/Cargo.lock` `3bda77af79f55f0391a53f7bd13ea61bfab9dff0658be391cc640aa75dc4bbba`。
- サーバ・oha は CPU 固定なし（`run-probe.sh` の既定）。

## 4. 比較条件

- 応答バイト列: `run-probe.sh --check-bytes` は 4 系統とも FAIL。fandhe は `Date` 付きの 77 バイト、固定応答サーバ 3 本は 40 バイト（Date なし）で、
  fandhe 自身も 1 回目と 2 回目で `Date` の秒が変わったため一致しない。Date の付与（#1162）より後の状態で、`probe-null` の `RESPONSE` は直していない（README の記述とずれている）。
  fandhe だけが 37 バイト多く送り、Date の生成費用を持つ。差は fandhe に不利な側で、L1 の差の上限としての読みは変わらない。
- 有効な上限: `core-bench` は `Server::new().handler(BenchHandler)` で上限を上書きしない。有効値は `crates/core/tests/golden/limits.golden` の既定値
  （`max_requests_per_connection = 1000` で fandhe 側だけ接続の再確立がある、`max_connections = 10000`、`keep_alive = true`、`read_timeout_ms = 30000`、`max_header_bytes = 16384`）。固定応答サーバは `MAX_HEAD` しか持たない。
- feature: `fandhe-backend-core` は `default = []`。core-bench は feature に依存しない。ビルドは root・`benches/spikes/probe-null/` とも `[profile.release] lto = true`。

## 5. 限界

- 同一機計測。負荷生成（oha）とサーバが CPU を共有する。得られるのは相対差の粗い上限で、絶対値は参考にならない。
- ワーカ 2 はサーバが飽和しない（worker_util 0.81〜0.87）。RPS は負荷生成側の上限に引っ張られる。io_uring の差がワーカ 2 で縮む理由も、この未飽和と切り分けていない。
- ワーカ 4 以上は判定に使えない。
- 固定応答サーバは機能を持たず、差は上限側（実際の取り分より大きめ）に偏る。DoS 上限を緩めた構成の数値を「速さ」の根拠にしない。
- 「epoll 版」は素の epoll ではなく monoio の legacy ドライバ。
- 大きい・小さいの基準（T・MDE）は c3 の VM で求めた値で、本書の c4 の VM では求め直していない。

## 6. 再現手順

`benches/infra/README.md` の「HW カウンタ付きの L1 内訳」と同じ VM（`BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=standard`、`create` → `prepare`）で、
perf を導入し `perf_event_paranoid=1` にしてから、`detach` で次を実行した。

```bash
OUT_DIR="$HOME/probe-check" bash benches/spikes/probe-null/run-probe.sh --check-bytes
EXCLUSIVE=1 PERF_REQUIRED=1 PROBE_RUNS=3 WORKERS_LIST='1 2 4 8' CONNS_LIST='256 1024' JUDGE_WORKERS='1 2' \
  OUT_DIR="$HOME/probe-out" bash benches/spikes/probe-null/run-probe.sh
```

回収後、手元で `run-probe.sh --sanitize <result.json> <出力>` → `run-probe.sh --render <出力>` で commit 用の 2 ファイルを作った。
所要時間は本計測で約 22 分。

## 7. 次の動き

- L1 を優先する（S3 #1101〜#1107。確定）。
- L3 は低ワーカ数では取り分が小さい（確定）。高コア数は 2 台構成の計測で扱う。
- L5 はワーカ 1 で差が大きく、Phase 2 の議論の対象に残す。ただしワーカ 2 以上での差を 2 台構成で測るまで、昇格の根拠にしない。

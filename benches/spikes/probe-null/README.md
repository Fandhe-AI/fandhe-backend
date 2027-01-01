# probe-null（Phase P: 上限プローブ）

固定バイト列を返すだけのサーバ 3 本と fandhe を、ワーカ数 × 接続数のスイープで比べ、
層ごとに取れる分の**上限**を見るための計測専用 standalone workspace。
判定・CI ゲートは持たない情報提供用（`benches/refs/` と同じ位置づけ）。公開 15 クレートには
依存せず、root workspace の `exclude` に登録済みのため、公開クレートの依存ツリー・unsafe 計数に現れない。
**依存インパクト計測の対象外。CI の `dep-audit` は専用の `deny.toml` で監査する**（依存の記録・`cargo audit` の受容は
`docs/dep-impact/records-2026-12.md` の 2026-12-12 エントリ。unmaintained 警告 2 件 fxhash・pin-utils を受容、脆弱性 0 件）。
Linux 以外では `probe-uring` は「Linux 専用」と表示して非 0 終了する stub になる。

## 比較対象と、差が意味するもの

| 名前 | 実体 | 差の読み方 |
|---|---|---|
| `fandhe` | `crates/core/examples/core-bench`（`GET /health`、ワーカ数は `TOKIO_WORKER_THREADS`） | 基準 |
| `tokio` | `probe-tokio`: tokio multi-thread、1 か所で accept、接続ごと `spawn`（fandhe と同じ土台） | fandhe との差 = フレームワーク税（L1）の上限 |
| `epoll` | `probe-epoll`: monoio の legacy ドライバ（mio 経由の epoll）、スレッドごとの実行枠 + `SO_REUSEPORT` | tokio との差 = 実行モデル（L3）の目安 |
| `uring` | `probe-uring`: monoio の io_uring ドライバ、構成は `epoll` と同一 | epoll との差 = io_uring（L5）の目安 |

応答は fandhe の `GET /health` 応答（`HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK`、
Date・Server・Content-Type なし）と同一バイト列。`run-probe.sh --check-bytes` が、実サーバへ
keep-alive の 2 リクエストを生ソケットで送って `cmp` する。4 本とも `\r\n\r\n` まで読んで 1 応答を返す
最小処理（`TCP_NODELAY` 有効、read 1 回 + write 1 回、バッファ再利用）。

### クレート選定

monoio（0.2）の 1 本で legacy / io_uring の両ドライバを同じ API・同じ接続処理（`src/per_core.rs`）で
動かせるため、epoll 版と io_uring 版の差を I/O 方式に絞れる。`FusionDriver` は io_uring 不可のとき
黙って legacy に落ちるため使わず、ドライバを型で明示する。io_uring が使えなければ `probe-uring` は
非 0 で終了する。

### unsafe

この spike の自前コードは 3 バイナリ・lib とも `#![forbid(unsafe_code)]`（unsafe なし）。
unsafe は依存側（monoio・io-uring・nix・mio 等）にある。`SO_REUSEPORT` は monoio の
`ListenerOpts::reuse_port` で設定する。

### 読むときの限界

- 「epoll 版」は素の epoll ではなく monoio legacy（mio）。tokio 版との差には、ランタイム実装の差
  （スケジューラ、タスク構造、タイマ）も含まれる。L3 の純粋な効果ではなく目安。
- `SO_REUSEPORT` の振り分けはカーネルのハッシュ。接続数が少ないと偏る（これも per-core の実態として計測に含まれる）。
- 同一機計測。oha とサーバが CPU を共有するので、ワーカ数が論理 CPU の半分を超える点は参考値。
  Docker Desktop / OrbStack の VM・arm64 での結果は絶対値に意味がなく、相対差だけが参考になる。
- 固定応答サーバは「何もしない」下限であり、fandhe の実機能（ルーティング、拡張点、DoS 上限）を持たない。
  差はそのぶん大きく出る側に偏る（= 取れる分の上限）。
- fandhe の既定の上限・タイムアウトはそのまま。tokio 版・per-core 版は上限を持たない（`MAX_HEAD` のみ）。
- `--sanitize` は実行時の設定値（各バイナリ・出力先・target のパス）を値全体で、それ以外は ASCII の絶対パスを置換する。設定値にない、空白や非 ASCII 文字を含むパスの断片が残る場合は置換せず失敗する（設定値として渡して再実行する）。

## 実行（Linux）

```bash
cargo build --release --example core-bench -p fandhe-backend-core
cargo build --release --locked --manifest-path benches/spikes/probe-null/Cargo.toml
oha --version   # 1.15.0 を推奨（CI と同じ）。jq・curl も必要

bash benches/spikes/probe-null/run-probe.sh --check-bytes   # まず応答の一致確認
EXCLUSIVE=1 bash benches/spikes/probe-null/run-probe.sh     # 本計測（専有ロック + 静穏確認）
```

出力は `benches/spikes/probe-null/out/<UTC 時刻>/`（`result.json` が正本、`result.md` はそこから生成、
`raw/` に oha の JSON・perf・サーバログ）。`--render result.json` で Markdown を再生成できる。
schema は `probe-null/v2`（v1 の JSON も `--render` できる。欠けた値は `-`）。
スイープは環境変数で変える（一覧は `run-probe.sh --help`）。既定は workers `1 2 4 8 12`、
conns `64 256 1024`、各点 10 秒 + ウォームアップ 2 秒、1 run。結論を出すなら `PROBE_RUNS=3` 以上。

perf 込みの本計測（user / kernel / softirq の内訳）。`perf_event_paranoid` は 1 以下にしておく
（sysctl はこのスクリプトでは変えない）。`<...>` は運用者が埋める。

```bash
EXCLUSIVE=1 PERF_REQUIRED=1 NEIGHBOR_REQUIRED=1 \
  NEIGHBOR_LOADAVG_CMD='<隣接機の /proc/loadavg を 1 行出すコマンド>' \
  PROBE_RUNS=3 WORKERS_LIST='1 2 4 8' CONNS_LIST='256 1024' JUDGE_WORKERS='1 2' \
  bash benches/spikes/probe-null/run-probe.sh
```

- `PERF_REQUIRED=1`: perf を使えなければ計測せず exit 2（BLOCKED）。
- `NEIGHBOR_LOADAVG_CMD`: 計測窓の前後に 1 回ずつ実行する（窓内では実行しない）。先頭 3 値が数値でなければ
  「未取得」と記録し、別の値で置き換えない。コマンド文字列は記録しない。
- commit する結果は `run-probe.sh --sanitize out/<UTC>/result.json <出力先>/result.json` を通す
  （絶対パスを `<path>` に置換し、ホームパス・IPv4 の形・コマンド値が残れば失敗）。
  commit 先は `benches/reports/data/issue1071-probe-perf/`（`result.json` と `result.md` のみ。`raw/` は commit しない）。

### 記録するもの

- RPS、p50/p99、完了数、非 2xx・接続エラー件数（1 件でもあればその run は `valid=false` で集約から除外）
- サーバの utime・stime（`/proc/<pid>/stat`）の内訳とリクエストあたり CPU（µs/req）、使ったコア数 ÷ ワーカ数（飽和の目安）
- user / kernel / softirq の比。softirq は `/proc/stat` の irq+softirq で**マシン全体**（oha 側を含み、プロセスに帰属できない）
- マシン全体の `/proc/stat` のフィールド別差分（user/system/irq/softirq/steal…）、負荷生成（oha）側の CPU
- perf stat の `cycles:u` / `cycles:k`（`mode=pmu`）。PMU が使えない VM では software イベント
  （task-clock 等、`mode=software`）にフォールバックし、user / kernel は `/proc` の値で出す。
  使えないときは理由コード（`no_perf` / `paranoid` / `other`）付きで SKIP。`perf_event_paranoid` の値も記録する
- 外部 CPU 占有率（`cpu-probe.sh`、`EXT_CPU_MAX_PCT` 超過の窓は汚染として記録のみ。除外・再計測はしない）
- 計測窓の前後の load average（計測機・隣接機）と steal%
- 環境: kernel・CPU・governor・ulimit・各ツールの版・コミット SHA・dirty 有無・サーバの実スレッド数

io_uring が使えない場合（sysctl `kernel.io_uring_disabled`・seccomp 等）は `uring` を BLOCKED として
理由を記録し、他は続行する。Docker では既定 seccomp が io_uring を止めることがあるため、
確認用には `--security-opt seccomp=unconfined` を付ける。

### 結果の読み方

1. ワーカ数 1・2・4 の点で、`worker_util` が 1.0 近い（ワーカが飽和している）行だけを比べる。
   飽和していない点の RPS 差は往復遅延の差であり、上限の比較にならない。
2. 層ごとの上限は、同じ (workers, conns) での `fandhe → tokio → epoll → uring` の µs/req と
   頭打ち時の RPS の差で読む。
3. 8・12 ワーカは負荷生成と CPU を奪い合う参考値（表で `*` 印）。`JUDGE_WORKERS` 以外の点は oha 律速の参考値として `†` を付ける。
   L1 の差の内訳表（fandhe − tokio）は判定ワーカ数の行だけ出す。
4. 曲線が早く寝る場合は共有状態の競合を疑う。
5. `result.md` 末尾の判定表（計画の分岐表）を手で埋める。

## 関数単位のプロファイル（#1101）

fandhe と tokio 版の CPU 差を、perf record のサンプルで項目別（拡張点・ハンドラ Box・時刻・Date・
直列化・パース・ランタイム I/O 等）に分ける。`perf stat` だけの `run-probe.sh` を補う。

```bash
# 計測専用の privileged コンテナ（Linux。macOS は OrbStack 等）で。perf と oha・jq が要る。
RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=<fp 用 target> \
  CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  cargo build --release --example core-bench -p fandhe-backend-core        # vDSO 按分用（任意）
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release --example core-bench -p fandhe-backend-core
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  cargo build --release --locked --manifest-path benches/spikes/probe-null/Cargo.toml --bin probe-tokio
FANDHE_BIN=<core-bench> TOKIO_BIN=<probe-tokio> FANDHE_FP_BIN=<fp 版 core-bench> \
  bash benches/spikes/probe-null/profile-l1.sh      # 結果は out/<UTC>/profile/summary.{json,md}
```

- サーバと oha を `taskset` で別 CPU に固定する。サンプル採取なしの区間で user / sys の µs/req を測り
  （perf の負荷を混ぜない）、同条件で `perf record -g dwarf` を取って `perf-fold.awk` で畳む。
- 分類は `l1-buckets.tsv`（上から最初に一致した規則。ジェネリクス引数を除いた名前と srcfile で照合、
  どれにも当たらない葉は呼び出し元へ辿る）。`classify-l1.sh` が項目別の合計と上位シンボルを JSON にする。
- debuginfo は `line-tables-only` で足りる（生成コードは変わらない）。LTO で拡張点の判定などは
  インライン展開されるため、dwarf のインライン連鎖で分ける。
- dwarf は vDSO の `clock_gettime` の呼び出し元を復元できない環境がある（arm64 で確認）。その分は
  `FANDHE_FP_BIN`（frame pointer 有効）の fp 採取から求めた date の割合で date と time に按分する。
  なければ全て time に入る。
- `cycles:u` が使えない VM では `cpu-clock:u`（user 限定で採れなければ計測を中止する）。arm64 の VM 上の値は項目の相対比だけが参考で、絶対値に意味はない。
- 自己テストは `scripts/tests/run-bench-l1-profile-tests.sh`（CI の `unsafe-triage` ジョブでも実行）。

### 再分類と再採取（#1178）

- `raw/<tag>.folded.txt`（fp は `.folded-fp.txt`。`gzip -n -9` した `.gz` も可）を残しておけば、分類規則を
  直したあとに再採取なしで集計し直せる。perf・Linux は不要（jq と awk だけ）:
  `PROFILE_RECLASSIFY=1 OUT_DIR=<計測済みの出力先> bash benches/spikes/probe-null/profile-l1.sh`
  計測値（user / sys µs/req・環境）は `raw/*.json` と `raw/environment.json` から引き継ぎ、`raw/*.json` は書き換えない。
  有効な run の folded が無ければ中止する（古い buckets では代用しない）。`summary.json` の
  `classification` に使った規則の sha256 と `reclassified` を記録する。`PROFILE_SUMMARIZE_ONLY=1` は従来どおり分類をやり直さない。`classification.fp_classify` は環境変数ではなく保存済み run の `classified_from` から導く（fandhe の run 間で食い違えば中止）。採取は既存の `raw/*-r<N>*` がある OUT_DIR を拒否し、平文と gz の folded が共存する場合の再分類も中止する。
- x86_64 Linux での再採取: 上のビルド手順（`line-tables-only`、fp 版 core-bench）で作り、`PROFILE_COMMIT` に測る commit を固定して実行する。
  採用前に `raw/environment.json` の `arch` が `x86_64`、`perf_event` が `cycles:u` であることを確かめる
  （`cpu-clock:u` に落ちた場合は PMU がないので採用しない）。保存するのは `raw/` の folded（gzip）・`*-r<N>.json`・`environment.json`。
- 計測時の `raw/` の folded は、同じスタックの period を合計して畳んだ `.folded[-fp].txt.gz` で保存する（`fold-agg.sh`。
  分類と date の按分は period の合計しか使わないため結果は変わらない。1 サンプル 1 行のままだと fp で 1 run 数百 MB になり、IAP 越しに回収できなかった）。
- x86_64（GCP c4、PMU 有効）では dwarf の採取がサンプルを取りこぼすことがある（period の合計が fp の約 3 割の run があり、
  vDSO の葉の比率が 9〜60% に振れた）。`PROFILE_FP_CLASSIFY=1` で、fp の folded がある run（fandhe）は fp を分類する
  （run ごとの `classified_from` と `summary.json` の `classification.fp_classify` に記録）。fp 版は `-C force-frame-pointers=yes` の別ビルドで、
  dwarf のインライン連鎖は perf script の `--inline` で同じく復元される。tokio 版は fp 版を作らないため dwarf のまま。
- x86_64 の perf は vDSO のシンボルを解決できず `[unknown]|[vdso][<off>]` と出すことがある。`classify-l1.sh` と date の按分はこれも葉が vDSO として扱う。
  葉が vDSO のときは、直近 6 フレーム以内に date のフレームがあれば date とする（`SystemTime::now` 等の time 側のフレームを挟むため）。
- GCP（#1077 の `benches/infra/run.sh`）で行う場合は、C4 の PMU 指定（`BENCH_GCP_SERVER_PMU`）と `collect-profile` での `raw/` 回収が使える（`benches/infra/README.md`「HW カウンタ付きの L1 内訳」。C3 は PMU 非対応）。

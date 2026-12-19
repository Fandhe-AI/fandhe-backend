# #1313: プロファイル付きで large-rc を測り直す（遅い回と速い回の比較）

#1311・#1312 で入ったセッション別プロファイル（perf と VM の指標）を有効にして、large-rc の 3 系統（fandhe・番兵・actix）を同一ビルド・同一 VM 組で測り、
遅い回と速い回を `profile-compare` で比べた結果です。#1292（fandhe の large-rc の RPS が低く出る原因）の材料にします。
**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- 3 系統 x 80 セッションをすべてプロファイル付きで測った。perf の未取得・畳み込みの欠けは 240 回中 0。
- 遅い回（系統内の RPS 中央値 x 0.975 未満）は fandhe 3/80、番兵 8/80、actix 0/80。係数 0.97 でも同じ回が選ばれた（浅い揺れではなく、約 6〜9% の深い低下）。
- **fandhe 系の遅い回 11 回はすべて、glibc の内部ロック待ち（`__lll_lock_wait_private`）と、サーバの自発的なコンテキストスイッチが速い回の範囲の外にあった**（観測。重なり 0）。
  ロック待ちの割合は全サンプルの 0.81〜1.80%（速い回 149 回の最大は 0.25%）、サーバの自発的 ctxt/s は 7.3k〜12.3k（速い回の最大は 4.2k）。
- ロック待ちの直接の呼び出し元は、遅い回・速い回とも malloc 系だけ（`RawVecInner::finish_grow`〔realloc〕・`cfree`・`posix_memalign`・ハンドラ内の確保）。
  **glibc malloc のアリーナのロック競合が遅い回で増えている**、と読むのが自然（推測。アリーナの割り当てを直接は確かめていない。4 節）。
- steal は全回 0、softirq・NIC 割り込みの固定コア割合は遅い回で増えていない（むしろ少し減る。処理量が減った分と見られる）。VM 側の横取りでは説明できない（観測）。
- 今回の VM 組では、スイープの large-rc の fandhe は約 61.4k で、#1292 の約 54k の低値は出なかった（スイープはプロファイルなし）。
- 判定（ADR-1）は、採取ありの回なので設計どおり **BLOCKED**（`profiled_sessions`。他 3 セルを測っていないため `cells_not_measured` も）。セル単体の値は PASS 相当（RPS 比 0.9935・CPU/req 比 0.9916、T 1.5% / 2.0%）だが、判定には使わない。

## 2. 3 系統の集計（large-rc、c=256、各 80 セッション、全回プロファイル付き）

| 系統 | 採用 | RPS 中央値 | CPU/req 中央値（µs） | 固定コアの CPU/req（µs） | 遅い回（x 0.975 未満） | 速い回の RPS 変動係数 | p99.9 中央値（ms） |
|---|---:|---:|---:|---:|---:|---:|---:|
| fandhe | 80 | 60,830 | 35.55 | 32.22 | 3/80（31・55・61） | 0.44% | 5.1 |
| 番兵（fandhe と byte 同一） | 80 | 60,797 | 35.53 | 32.24 | 8/80（7・15・26・35・49・62・64・68） | 0.43% | 5.1 |
| actix | 79 | 61,226 | 35.85 | 32.32 | 0/80 | 0.70% | 10.1 |

- RPS 比（fandhe/actix）0.9935、CPU/req 比 0.9916。T は RPS 1.5%・CPU/req 2.0%（番兵の A/A、評価段 n = 60）。値は `adr1-judge.sh render` の出力と JSON の `sessions` から求めた。
- actix の除外 1 件（セッション 42、`server_cpu_below_95`、最小コア 93.9%）。fandhe 系の除外は 0。
- 番兵の A/A 比（fandhe-aa/fandhe）は RPS 0.9996・CPU/req 0.9994。
- 遅い回の RPS と CPU/req（中央値）: fandhe 56.0k・37.26 µs、番兵 56.4k・37.05 µs。速い回より RPS が約 8% 低く、CPU/req が約 4〜5% 多い（固定コアの CPU/req は約 6% 多い）。
- 遅い回は fandhe と番兵で同じ番号に重ならない（3 系統とも遅い回 = なし）。#1294 では 3 系統の遅い回がセッション 20〜23 に集まったが、今回はその形は出なかった。
- 接続エラー・非 2xx は全 240 窓で 0。サーバの `ListenOverflows` は全 240 窓で 0（NET 欠測 0。`net_diag_summary.py`）。

### 2.1 事前のスイープ（プロファイルなし、参考）

| 実装 | c=64 | c=128 | c=256 | c=512 | 飽和点の最大 |
|---|---:|---:|---:|---:|---:|
| fandhe | 60,616 | 61,169 | 61,272 | 61,362 | 61,362 |
| actix | 60,378 | 62,084 | 61,645 | 60,149 | 62,084 |

- 飽和点の最大値同士の比は 0.9884（単発値・区間なし）。飽和 4 条件は両実装とも満たした。
- #1278 の 2 組（約 54k）・#1294（約 57.0k）のような fandhe の低値は、この VM 組では出なかった。スイープでは採取していないため、スイープの低値とセッションの遅い回が同じ現象かは、今回のデータでは確かめられない。

### 2.2 過去の値との比較（large-rc）

| 計測 | N | RPS 中央値（fandhe / actix） | 遅い回（fandhe / 番兵 / actix、x 0.975） | スイープの fandhe 最大 |
|---|---:|---|---|---:|
| #1294（2026-12-18、プロファイルなし） | 40 | 59,989 / 60,016 | 4/40 / 6/40 / 5/40 | 約 57.0k |
| **今回（2026-12-19、全回プロファイル付き）** | 80 | **60,830 / 61,226** | **3/80 / 8/80 / 0/80** | **約 61.4k** |

- サーバの実行ファイルは #1294 と同一（sha256 の先頭 12 桁: fandhe・番兵 `a26a2ffb8d6e`、actix `80f8db68769a`）。commit は違うが、サーバのコードの差は無い（差はベンチのハーネス・テスト・fuzz・`cfg(any(test, fuzzing))` のモジュールだけ）。
- #1294 の遅い回の数は、同じ係数 0.975 で数え直した値（#1294 の報告書は 0.97 で数えている）。

## 3. 遅い回と速い回の比較（`profile-compare`、係数 0.975）

値は群の中央値。CPU の割合は窓内の全サンプル（固定 2 コア、`cpu-clock` 499 Hz、fp コールグラフ）に対する割合。全行は `data/issue1313/profile-compare.json`。
actix は遅い回が 0 のため比較できない（`insufficient`）。

### 3.1 クラスと上位関数（self の差が大きいもの）

| 項目 | fandhe 速い（77） | fandhe 遅い（3） | 差 | 番兵 速い（72） | 番兵 遅い（8） | 差 |
|---|---:|---:|---:|---:|---:|---:|
| server（サーバのプロセス） | 94.78 | 92.79 | -1.99 | 94.79 | 92.36 | -2.43 |
| idle | 4.49 | 6.60 | +2.12 | 4.47 | 7.02 | +2.55 |
| server のうち kernel | 65.14 | 61.82 | -3.32 | 65.09 | 61.06 | -4.03 |
| server のうち user | 29.67 | 30.97 | +1.31 | 29.73 | 31.04 | +1.31 |
| `[unknown]`（user、libc 内で fp が辿れない分） | 9.62 | 11.19 | +1.58 | 9.61 | 10.93 | +1.32 |
| `handle_softirqs`（kernel） | 7.75 | 7.26 | -0.49 | 7.63 | 6.95 | -0.68 |
| `malloc`（user） | 1.73 | 2.22 | +0.49 | 1.74 | 1.94 | +0.20 |
| `realloc`（user） | 0.37 | 0.80 | +0.44 | 0.37 | 0.78 | +0.42 |
| `finish_task_switch`（kernel） | 0.24 | 0.50 | +0.27 | 0.22 | 0.46 | +0.25 |
| `futex_wake`（kernel） | 0.04 | 0.30 | +0.26 | 0.04 | 0.22 | +0.18 |
| `__lll_lock_wait_private`（libc） | 0.03 | 0.25 | +0.22 | 0.02 | 0.26 | +0.24 |
| `__lll_lock_wake_private`（libc） | 0.01 | 0.14 | +0.13 | 0.01 | 0.11 | +0.10 |
| `handle_connection_with_permit`（user） | 3.11 | 2.84 | -0.28 | 3.18 | 2.99 | -0.19 |

- 増えたのは malloc・realloc と、ロック待ち・futex・スケジューラ（`finish_task_switch`）の関数。減ったのは softirq・送信・HTTP 処理などの「1 要求の仕事」の関数（処理量が減った分と見られる）。
- この表は self（葉）の割合。下の 3.3 節は、スタックのどこかにその関数を含むサンプルの割合（包含）で、値が大きい。

### 3.2 VM の指標（窓の前後の差分）

| 指標 | fandhe 速い | fandhe 遅い | 番兵 速い | 番兵 遅い | actix（全回） |
|---|---:|---:|---:|---:|---:|
| steal（固定コア、%） | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| softirq（固定コア、%） | 26.17 | 24.24 | 26.26 | 24.30 | 27.18 |
| irq（固定コア、%） | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| ctxt/s（全体） | 9,503 | 23,109 | 9,509 | 23,399 | 34,043 |
| NIC 割り込みの固定コア割合（%） | 41.36 | 41.33 | 41.37 | 41.26 | 40.80 |
| NET_RX（固定コア、/s） | 220,923 | 207,745 | 220,752 | 208,452 | 215,744 |
| サーバの nonvoluntary ctxt/s | 270.3 | 254.4 | 270.3 | 254.4 | 16,419 |

- steal・irq は全 240 回で 0。softirq と NET_RX は遅い回で減り、NIC 割り込みの配置は変わらない。
- 全体の ctxt/s は遅い回で約 2.4 倍。増えたのはサーバの**自発的な**スイッチで、非自発的なスイッチは増えていない（3.3 節）。
- actix は実行モデルが違う（スレッドごとの実行と、非自発的なスイッチが多い）ため、ctxt の絶対値は fandhe と比べない。

### 3.3 回ごとの分離（`data/issue1313/sessions-lock.csv`）

| 指標（回ごと） | fandhe 系 速い（149 回） | fandhe 系 遅い（11 回） | actix（80 回） |
|---|---|---|---|
| `__lll_lock_wait_private` を含むサンプル（%） | 中央値 0.14（0.06〜0.25） | 中央値 1.49（0.81〜1.80） | 0.00（全回） |
| `futex*` を含むサンプル（%） | 中央値 0.67（0.41〜0.95） | 中央値 2.52（1.63〜2.96） | 中央値 0.01（0〜0.04） |
| サーバの自発的 ctxt/s | 中央値 4,021（3,881〜4,189） | 中央値 10,749（7,349〜12,306） | 中央値 16,470 |
| 全体の ctxt/s | 中央値 9,506（9,237〜10,305） | 中央値 23,109（16,428〜26,713） | 中央値 34,043 |

- 3 指標とも、遅い回の最小が速い回の最大より大きい（重なり 0）。全体の ctxt/s が 15,000 を超えた速い回は 0。
- ロック待ちサンプルの直接の呼び出し元（fandhe 系、ロック待ちサンプルに対する割合）:

| 呼び出し元 | 速い回 | 遅い回 |
|---|---:|---:|
| `RawVecInner::finish_grow`（`Vec` の伸長 = realloc） | 17.1% | 37.4% |
| `cfree` | 68.9% | 35.7% |
| `posix_memalign`（tokio の登録・タスクの確保） | 2.7% | 13.8% |
| `BenchHandler::handle`（応答の確保。libc の `malloc` の枠は fp で抜ける） | 10.2% | 10.9% |
| `WorkerSet::spawn` | 1.2% | 2.1% |

- 速い回でもロック待ちは少しある（主に I/O ドライバの `turn` からの `cfree`）。遅い回では、確保（realloc・`posix_memalign`）の側でも待つようになる。
- サンプルの comm は全回 `tokio-rt-worker` だけ（ブロッキング用のスレッドは出ていない）。ワーカ 2 本のどちらで待ったかは、この形式では分けられない。

## 4. #1292 に向けた所見

### 観測（このデータで言えること）

1. fandhe の large-rc の遅い回は、glibc の malloc 系の呼び出しでの内部ロック待ちと futex の待ち・起こしの増加を必ず伴い、速い回とは重ならない（11/11 回）。
2. 遅い回では CPU/req が約 4〜5% 増え、固定コアの idle が約 2 ポイント増える（CPU を使い切れなくなる）。RPS の約 8% の低下は、この 2 つの合計と同じ向き。
3. steal・irq は 0、softirq・NIC 割り込みの配置は変わらない。VM 組・ネットワークの側の揺れとしては説明しにくい。
4. actix は 80 回中 0 回。ロック待ちも全回 0。
5. 遅い回は fandhe と番兵で番号が重ならず、時間帯にも集まっていない。窓（1 回の起動）全体の値で遅く、窓の中の推移は今回は見ていない。

### 推測（確かめていない）

- 機序の候補: **2 本の tokio ワーカが同じ glibc malloc のアリーナを共有した回**（または、別スレッドで確保した領域の解放が増える回）で、アリーナのロック競合が起き、futex で眠る・起こすが増えて CPU/req と idle が増える。
  アリーナはスレッドの最初の確保の時点で決まるため、#1292 の調査で見えた「当たるとしばらく遅いまま」型（プロセスの起動ごとに当たり外れが決まる）と合う。ただし、アリーナの割り当て・共有を直接は観測していない。
- #1292 のスイープの約 54k（#1278 の 2 組）も同じ現象の深い版の可能性があるが、今回のスイープでは低値が出ず、スイープでは採取していないため未確認。
- #1294 で actix も遅い回が出て番号が集まったのは、今回の現象とは別の、環境側の揺れの可能性がある（今回は出なかった）。

### 次の確認（#1292 で判断する。本 PR では実施しない）

- 環境変数 `MALLOC_ARENA_MAX`（1・2・既定）や `GLIBC_TUNABLES` でアリーナの数を変え、遅い回の頻度とロック待ちが変わるかを見る（コード変更なし）。
- #1140 の `benches/refs/alloc-ref`（mimalloc・jemalloc）で large-rc のセッションを測り、遅い回が消えるかを見る。#1140 では大応答の keep-alive で mimalloc・jemalloc が CPU/req を 7〜9% 下げた。
- 採取ありの回が採取なしの回より遅くなる量（採取の負荷）は、今回は全回採取のため測っていない。`--profile ab` で測るときは、採取ありの回だけで遅い回を決める（`profile-compare` が自動で行う）。

## 5. 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-19（UTC） |
| 構成 | #1294 と同じ構成の 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし）。サーバは CPU 1,2 固定・ワーカ 2。新しい VM 組 1 組 |
| 計測した commit | `e3379b79c28f0b358df3a528b4080344dd514f2f`（main、#1315 のマージ。サーバの実行ファイルが #1294 と同一になる commit を選んだ。main の先端は #1316・#1317 でサーバのコードが変わるため使っていない。VM が clone、dirty なし） |
| backlog | 全サーバ 1024（#1294 と同じ） |
| 負荷 | oha 1.15.0、c=256、1 窓 10 秒（warmup 2 秒）、1 セッション 1 窓。**系統あたり 80 セッション**、毎回サーバを再起動、順序は回転・反転 |
| プロファイル | `--profile on`（全セッション）。`perf record -a -C 1,2 -e cpu-clock -F 499 -g`（fp）、perf 自身は固定コアの外。窓は oha の窓より前後に数百 ms 広い（平均約 10.5 秒） |
| スイープ | fandhe・actix x 4 セル x c=64・128・256・512 x 3 窓（中央値）。この VM 組で 1 回。プロファイルなし |
| 実行 | `ADR1_SESSIONS=80 adr1-judge.sh run <run-id> --out-dir <dir> --cells large-rc --profile on`（1 回で完了、終了コード 2 = 設計どおりの BLOCKED） |
| 時間 | ルータの作成から後始末の確認まで約 85 分（ビルドとスイープ約 29 分、セッション約 49 分、畳み込みと回収約 4 分） |

### 手順（再現）

`issue1278-adr1-rc-remeasure.md` 4 節と同じ。違うのは次の点だけ。

- `--cells "large-rc" --profile on`、`ADR1_SESSIONS=80`。`BENCH_GIT_REF` は上の commit（40 桁）。
- `BENCH_GCP_MAX_RUN_DURATION=190m`・`BENCH_GCP_RUN_BUDGET_USD=8`・`BENCH_RUN_TIMEOUT=105m`。手元の駆動スクリプトに 175 分の壁時計の上限と、約 10 分ごとの認証の確認を入れた。
- 集計:

```bash
bash benches/adr1-judge.sh render --input <out>/adr1-judge.json
bash benches/baseline-2host.sh profile-compare --profile-tar <out>/profile/large-rc.tar.gz \
  --judge-json <out>/adr1-judge.json --slow-factor 0.975 --top 20 --out-json <F>.json --out-md <F>.md
python3 -I benches/lib/net_diag_summary.py --client <out>/sessions/client-large-rc.out --server <out>/sessions/server-large-rc.log
```

- 3.3 節の回ごとの指標は、`profile-pack` の tar の `stacks.folded.gz`（スタックに `__lll_lock_wait_private`・`futex*` を含むサンプルの割合）と `profile.json` の `vm.task_ctxt`（窓の長さで割る）から手元で求めた。結果は `sessions-lock.csv`。

## 6. 注意点・未解明

- 1 組・1 日・1 セルの観測。遅い回は fandhe 系で 11 回と少なく、群の中央値の差は標本の少なさで揺れる（`profile-compare` の低標本の注意は出ていない。最小 3 件）。
- 採取の負荷は測っていない。今回の RPS 中央値は #1294（採取なし）より高いが、VM 組が違うため、採取の負荷が小さい根拠にはならない。
- fp コールグラフでは libc の内部の枠が辿れず、`[unknown]` や呼び出し元の抜け（`handle` の直下に `__lll_lock_wait_private`）が出る。self の割合と kernel 側のスタックは使える。
- `profile-compare` の softirq（%）は固定コアの時間に対する割合、CSV の `pinned_*_cpu_s` は窓内の CPU 秒（2 コアの合計）で、単位が違う。
- ADR-1 の判定は BLOCKED（採取ありの回は判定に使わない設計）。2 節の比・T は記録用で、ADR-1 の結果（`docs/design/world-fastest-benchmark-results.md`）は書き換えない。

## 7. 費用と後始末

- VM 稼働は約 84 分（作成〜削除）。24 vCPU x 0.08 USD/vCPU・時（安全側単価）で約 2.7 USD、ディスク・NAT を含め約 2.9 USD。上限 8 USD の範囲内（事前の見積もりは想定 110 分で約 3.8 USD、VM の上限寿命 190 分で約 6.5 USD）。
- 排他の lock は計測の前に取り、後始末の後に消した。認証の確認は約 10 分ごとに 8 回、すべて成功。
- 後始末: VM → NAT → Router の順に削除した。VPC・サブネット・ファイアウォールは残した。後始末の後、手元で次の確認を実行した（5 種とも rc=0・0 件・stderr 0 バイト）。

```
instances rc=0 count=0 stderr_bytes=0
disks rc=0 count=0 stderr_bytes=0
addresses rc=0 count=0 stderr_bytes=0
resource-policies rc=0 count=0 stderr_bytes=0
routers rc=0 count=0 stderr_bytes=0
```

## 8. 成果物と生データ

- `benches/reports/data/issue1313/adr1-judge.json`: 結果 JSON（`adr1-judge/v1`、各セッションに `profiled: true`）。`bash benches/adr1-judge.sh render --input <JSON>` で表を作り直せる。
- `benches/reports/data/issue1313/profile-compare.json`: 速い回と遅い回の比較（`profile-compare/v1`、係数 0.975、上位 20）。係数 0.97 でも遅い回の組は同じ。
- `benches/reports/data/issue1313/profile-summary.json`: 系統ごとの VM 指標の中央値（`session-profile/v1`）。
- `benches/reports/data/issue1313/sessions-lock.csv`: 回ごとの RPS・CPU/req・ロック待ち・futex の割合・ctxt/s（3.3 節）。
- 生ログとプロファイルの tar は git に入れず、リポジトリの外に保管（sha256）:

| 対象 | sha256 |
|---|---|
| セッション client | `bb1064f85d17bc034699ccddbb48d43e51910304da17256f8078807af456d7e2` |
| セッション server | `ec564d80b314c59c25586e30b674fd244f21507be2fdf883081fcad9c27fc99a` |
| スイープ client | `1efe17e855a40544cffd5a3ff9d47518bf99ac05534c773f2a9b64d0531782ad` |
| スイープ server | `416125edb7416c0309770737a18f582f0281229cf1f6781c15fe64434fdab064` |
| プロファイル tar（`profile-pack`、240 回） | `0204fb76b05b5f8540e024455738acc8fc64e48755926df4bbcaaa296ccc08e2` |

# S3 項目ごとの計測（#1107）

S3 の各スパイクを項目ごとに測り、M1・M3・M5 の比と Go / No-Go を出すハーネス。
公開クレート（`crates/`）は変更しない。この置き場のコードは実計測の手段。
本番（30 ラウンド・M5 10 ラウンド、3 回の VM 実行）の実測結果は `benches/reports/issue1107-s3-production.{json,md}`（腕ごとの v1 は `benches/reports/data/issue1107-s3-production/`）。

## 項目

| 項目 | 腕 | 出典 |
|---|---|---|
| 導出フラグ | `derived-flags` | #1103 |
| 同期ハンドラの直接呼び出し | `sync-direct` | #1104 |
| 時刻取得の削減 | `s3-time`（`time/00` + `time/01`） | #1105 |
| 事前直列化 | 実施しない | #1106（`benches/reports/issue1106-s3-preserialize-decision.md`） |

腕の定義は `arms.tsv`。`base` はパッチなし、`base-aa` は `base` と同一バイナリ（実行内の A/A 対照）。

## 方式

- 1 ラウンドで全腕を 1 回ずつ、シード付きの無作為順に測る。毎セッションでサーバを再起動し、直前に静穏確認を通す。
- M1/M3: `run-probe.sh`（`PROBE_RSS=1`）。判定は w1c256 だけ、w2c256 は参考。
- M5: `bench-reject.sh`。6 経路と healthy を 2 接続点で測る。**`S3_SERVER_CPUS` / `S3_LOADGEN_CPUS` を指定しないと飽和条件の CPU が取れず、M5 はすべて未飽和**になる。未飽和・分母（正常経路）の飽和が欠測の M5 の値は非退行の根拠に使わず、非退行を評価できない腕は判定不能（保留）になる（Go を出さない）。未指定で run すると警告を出す。
- 閾値は実行内の A/A から求める。`T_run = ceil_0.5%(3 x MDE_run)`（最小 0.5%）、`T_used = max(T_run, T_ref)`。
  T_ref は #1073（GCP 同一機）の同点・同指標の T で、読めたものだけを下限に使う。
- 判定は「比が T 以上」で行い、区間は記録するが使わない（A/A で区間判定の偽陽性が高かったため）。
- Go の条件はすべて必要: 設定ダンプが golden と一致、AC18 が通る、有効 m が予定数以上、
  主指標（CPU/req）の改善幅 >= T_used、非退行（M3 の p99・RSS、M5 の各経路の CPU/req の悪化が MDE_run 未満）。
  T 未満の改善は、`T_run` が 5% 以下なら No-Go、超えるなら判定不能（保留）。
- M1 は飽和 4 条件を条件ごとに評価する。**本ハーネスは #1073 と同じ単一点計測なので RPS の伸びの比較点がなく、M1 は常に未飽和（result は null）**。
  判定は CPU/req（`worker_util >= 0.9` のセッションのみ）で行い、`worker_util` は飽和の代理指標にすぎない。

## 手順（計測機は Linux x86_64 の専有機。cargo・oha 1.15.0・jq・python3 が要る）

```sh
# 1. 腕のビルドと検査（計測機上。BASE が無ければ git fetch か git bundle で渡す）
OUT=$(mktemp -d)
for a in base derived-flags sync-direct s3-time; do bash benches/spikes/zero-tax/s3/build-arms.sh arm "$a" --out "$OUT"; done
bash benches/spikes/zero-tax/s3/build-arms.sh finalize --out "$OUT"
# 2. 計測（--max-sessions で分割できる。BLOCKED は exit 2 で、resume で続きから再開）
S3=benches/spikes/zero-tax/s3/s3-measure.sh
# CPU の値は c3-standard-8 の例。トポロジから導く（下の「CPU の割り当て」）
S3_SERVER_CPUS=0,4 S3_LOADGEN_CPUS=1-3,5-7 bash $S3 run --run-dir "$RUN" --arms-dir "$OUT" --rounds 30 --m5-rounds 10 --seed 1
bash $S3 resume --run-dir "$RUN"
# 3. 解析と描画
bash $S3 analyze --run-dir "$RUN" --out benches/reports/issue1107-s3-items.json --v1-dir benches/reports/data/issue1107-s3-items \
  --t-ref benches/reports/issue1073-aa-mde.json
bash $S3 render --input benches/reports/issue1107-s3-items.json > benches/reports/issue1107-s3-items.md
```

出力先の `issue1107-s3-items.*` は例の名前で、リポジトリには無い（本番の結果は `benches/reports/issue1107-s3-production.{json,md}`）。
過去の結果を上書きしないよう、測り直すときは新しい名前にする。下の複数 VM の手順の `analyze` も同じ。

`--dry-run --rounds 30 --m5-rounds 10 --seed 1` で予定表・子への環境変数・時間見積りを確認できる（静穏待ちとビルドを除き、M1/M3 約 75 分と M5 の計 3 時間前後）。
GCP の c3-standard-8 での smoke（3 ラウンド）の実測では、静穏待ちを含む 1 セッションが M1/M3 約 87 秒・M5 約 325 秒で、本番の計測は約 8 時間になる。
同じ smoke で `S3_SERVER_CPUS=0-3` / `S3_LOADGEN_CPUS=4-7` では M5 が飽和しなかった（`benches/reports/issue1107-s3-smoke.md`）。原因と対処は次節。
`build-arms.sh` の prepare は BASE の依存を `cargo fetch --locked` で取得するため、ネットワークが要る。

## CPU の割り当て（M5 の飽和、#1195）

### 何が起きたか

c3-standard-8 の smoke（#1107）では cpu N と cpu N+4 が同じ物理コアの SMT 兄弟で、`0-3` / `4-7` の分け方は
サーバの 4 vCPU と負荷生成の 4 vCPU が 4 物理コアをすべて共有した。結果は負荷生成 93〜95%（条件 70% 未満）・サーバ 66〜95%（条件 95% 以上）で、
90 件の経路×セッションに飽和が 0 件だった。

### 必要な容量比（smoke の実測から）

飽和にはサーバ CPU >= 95% かつ負荷生成 CPU < 70% が要る。サーバが S vCPU で 95% 飽和するとき、負荷生成は同じ RPS を出すために
（負荷生成の使用量 / サーバの使用量）の比 x 0.95 x S の vCPU を使う。これを L vCPU の 70% 未満に収めるには L > 0.95 x 比 / 0.70 x S。
smoke の値（4 vCPU ずつ・SMT 共有下）から:

| 経路 | サーバ使用量（vCPU） | 負荷生成使用量（vCPU） | 比 | 必要な L / S |
|---|---|---|---|---|
| 413・400 | 約 2.7（66〜68% x 4） | 約 3.7（93〜94% x 4） | 約 1.4 | 約 1.9 以上 |
| gate 系・404 | 約 3.8（94% x 4） | 約 3.8（93〜95% x 4） | 約 1.0 | 約 1.4 以上 |

つまり同数の vCPU で分ける対称な割り当て（4 : 4）では、物理コアを分けても足りない見込み。8 vCPU では物理コア単位（2 vCPU 刻み）の
S = 2・L = 6（L / S = 3）が条件を満たす唯一の整数解に近く（S = 2・L = 4 は 2 で 413 の下限にぎりぎり）、サーバ 1 物理コアの非対称な割り当てになる。
この比は SMT 共有による劣化を含む値から出した概算で、**実機では未確認**。

### 候補の比較

| | A: 物理コア単位 | B: 負荷生成を別 VM（2 台構成） | C: より大きい VM 型 |
|---|---|---|---|
| M5 の見込み | 上の比から S = 2・L = 6（1 : 3 物理コア）で満たす見込み。SMT の干渉は消えるが実機未確認 | 負荷生成が 1 台ぶんの余裕を使える。ネットワーク往復が入り、実機未確認 | 余裕は増えるが A と同じ比の問題は残る（vCPU 数を増やすだけでは比は自動では満たされない） |
| 費用（1 回 10 USD 以下） | 現行と同じ。smoke の実測で 1 回約 2 USD（安全側単価で約 5.3 USD の見積り、`benches/infra/README.md`） | run.sh は常に 2 台作る前提で、現行の見積りと同じ。ただし道具の改修が要る | run.sh の見積り式は 2 台 x vCPU x 0.08 x 時間。VM 型の許可パターンは `benches/infra/README.md` のとおりで、具体的な型の有無・単価は未確認。vCPU を 2.75 倍（22）にすると 4 時間で 14 USD 超となり上限を超える見込み |
| 道具の改修 | 割り当ての検査のみ（本 PR） | `bench-reject.sh` が同一ホストでの `taskset` と `/proc` 前提で、リモートのサーバを測れない。大きな改修 | なし（型の指定のみ） |
| #1196（VM をまたぐ再開）への影響 | 影響は小さい。再開先でトポロジが変わりうるので、resume でも検査し直す（本 PR で実装） | 再開時に 2 台の復元・疎通・再ビルド一致が要り、#1196 の範囲が広がる | VM 型が変わる再開は MDE に混ざる。型を固定する取り決めが要る |

### 決定

**既定は A**（物理コア単位。サーバ 1 物理コア、残りを負荷生成）。理由は、費用と道具の改修が最小で、smoke が示した直接の原因（SMT 兄弟の共有）を除き、
必要な容量比も満たす見込みがあるため。実機で未確認のため、次の順で次善へ進む。

1. A の実機確認（smoke）で M5 が飽和しなければ、サーバ・負荷生成の vCPU 比を見直す（物理コア単位のまま）。
2. それでも足りなければ C（同系統で vCPU を増やす。費用の上限を再計算してから）。
3. B は `bench-reject.sh` のリモート対応が要るため最後。

**A の実機確認の結果（再 smoke、`benches/reports/issue1107-s3-resmoke.md`）**: gate 3 経路と 404 は全セッションで飽和した（サーバ CPU 約 99.7%・負荷生成約 50%）。413・400（reconnect_each）はサーバ CPU が約 94.5% で止まって未飽和だった。負荷生成 CPU は約 65% で条件を満たしており、上の 1〜3（負荷生成の能力不足への対処）の前提に当たらない。次の一手は同レポートの 0.2 節。

**413・400 の診断（`benches/reports/issue1107-s3-m5-reconnect-diag.md`）**: 原因は `reject-server` の accept ループが `#[tokio::main]` の main スレッド（worker ではない）で回り、接続を張り直すたびの受け渡しでサーバのコアが約 5% 空くこと。負荷生成の容量・IRQ・TIME_WAIT は原因ではなかった。accept ループを worker に載せると 413・400・分母とも飽和した（閾値は不変）。診断のスクリプトは `diag/`。

M5 の飽和判定の閾値（95% / 70%）は変えない。`reject-server` のワーカ数は taskset の CPU 数に追従する（`bench-reject.sh` の `eff_threads` は負荷生成側の CPU 数）。
サーバを 1 物理コア（2 vCPU）に置くと M5 の絶対 RPS は下がるが、M5 は項目間の相対比較であり、基準腕も同じ条件で測るため比は保たれる想定（これも実機未確認）。

### トポロジの導出と検査（道具）

物理コアは `lscpu -p=CPU,CORE,SOCKET` の (SOCKET, CORE) の組で識別する（N+4 の決め打ちはしない）。例（c3-standard-8）:

```sh
lscpu -p=CPU,CORE,SOCKET | grep -v '^#' | sort -t, -k3,3n -k2,2n   # 同じ (SOCKET, CORE) の CPU が SMT の兄弟
S3_SERVER_CPUS=0,4 S3_LOADGEN_CPUS=1-3,5-7   # cpu0 と cpu4 が同じ物理コアのとき
```

`s3-measure.sh` の `run` / `resume` は、`S3_SERVER_CPUS` と `S3_LOADGEN_CPUS` が両方指定されたとき、計測を始める前に次を検査し、1 つでも当てはまれば失敗する
（resume も現在の VM のトポロジで検査し直す）: 集合の重複、(SOCKET, CORE) が両集合にまたがる、トポロジに無い CPU、`lscpu` が無い・出力が空・読めない行がある。
検査の fixture は環境変数 `S3_LSCPU_FILE`（`lscpu -p=CPU,CORE,SOCKET` の出力）で差し替える（テスト用）。

## reject-server の accept ループ変更と M5 の値の扱い（#1202）

413・400（接続を毎回張り直す経路）がサーバ CPU 95% に届かない原因の診断（PR #1201、`benches/reports/issue1107-s3-m5-reconnect-diag.md`）を受け、
`reject-server` の accept ループを main スレッドから tokio の worker へ移した（`reject_bench::run_on_worker`）。終了の扱い（エラー・panic の伝播）は変更前と同じ。
起動時に標準出力へ `accept loop thread: <スレッド名>` を出し、worker 上で回っていることを `benches/reject/tests/paths.rs` の
`accept_loop_runs_on_worker_thread` が検証する。判定の閾値（サーバ 95% / 負荷生成 70%）は変えない。全系統が同じサーバを使うので判定は甘くならない。

### 変更前の M5 の値と混ぜない

**この変更より前の M5（再 smoke `issue1107-s3-resmoke.md` まで）の値と、変更後の M5 は混ぜない。** サーバの accept の経路が変わるため、全系統の M5 の絶対値と CPU/req が変わる。
プール、比の算出、T_ref の下限への流用、run-dir の持ち越し（`resume`・`--next-run`）を、変更前後をまたいで行わない。
区別の手段: 計測の `meta.json` の `harness.commit`（`s3-measure.sh run` が記録するハーネスの commit。`resume` は commit の不一致を拒否する）と、
`arms/*.json` の `reject-server` のバイナリ sha256 と `reject_src`（benches/reject の出どころ）。変更前の run-dir に変更後の腕のバイナリは混ざらず、変更後の M5 は `harness.commit` が本変更以降の run だけを指す。

### 負荷生成 CPU の余裕と M5 だけの smoke

変更後の負荷生成 CPU は 67.8〜69.7% に上がり、条件の 70% との余裕が小さい（400 接続で 0.3 ポイント）。実機で全セッションが 70% 未満に収まるかは未確認で、
収まらなければ M5 の飽和が成立しない（その M5 は非退行の根拠にならず、判定不能になる）。本番の前に M5 だけの smoke で確かめる（`m5-smoke.sh`、#1202）。結果は `benches/reports/issue1202-m5-smoke.{json,md}`。

```sh
# 計測機（手順節と同じ VM の準備）で、腕をビルドしてから M5 だけを全系統で測る（M1/M3 は回さない）
for a in base derived-flags sync-direct s3-time; do bash benches/spikes/zero-tax/s3/build-arms.sh arm "$a" --out ~/s3-arms; done
bash benches/spikes/zero-tax/s3/build-arms.sh finalize --out ~/s3-arms
bash benches/spikes/zero-tax/s3/m5-smoke.sh run --arms-dir ~/s3-arms --out-dir ~/m5smoke --rounds 3 --seed 1 --server-cpus 0,4 --loadgen-cpus 1-3,5-7
# 手元で（回収した out-dir から）
bash benches/spikes/zero-tax/s3/m5-smoke.sh summarize --out-dir <out-dir> --out benches/reports/issue1202-m5-smoke.json [--notes <注記 JSON>]
bash benches/spikes/zero-tax/s3/m5-smoke.sh render --input benches/reports/issue1202-m5-smoke.json > benches/reports/issue1202-m5-smoke.md
```

- `m5-smoke.sh run` は `s3-measure.sh` の予定表の M5 部分と同じ順（シード付き無作為順）で、本番の M5 セッションと同じ子の条件（RUNS=1・接続 128 256・10 秒・ウォームアップ 3 秒・6 経路）で
  `bench-reject.sh` を呼ぶ。毎セッションの直前に静穏確認を通し、記録済みのセッションは飛ばす（同じコマンドで再開できる）。飽和の閾値（`SAT_*`）は子へ渡さない。
- サーバの出力に `accept loop thread: tokio-rt-worker` が無いセッションがあれば止まる（変更前の reject-server を測らない）。
- 以前の手順（`bench-reject.sh` を 1 つの腕で `RUNS=3` で呼ぶ）は、子の条件が本番と違い、CPU が RUNS の中央値にまとめられてセッションごとの値が見えなかったため置き換えた。
- `build-arms.sh` は以前、BASE の木の `benches/reject`（変更前の accept ループ）で腕の reject-server を作っていた。M5 のハーネスはハーネスの commit のものを使うように直し、
  出どころ（commit と tree）を `arms/*.json` の `reject_src` に記録する（finalize は全腕で一致することを検査する）。

確認する点: 413・400・gate 系・404 と分母（healthy の keep_alive・reconnect_each）の全セッションで、サーバ CPU >= 95% かつ負荷生成 CPU < 70%。1 件でも満たさなければ、
割り当て（本 README「CPU の割り当て」の次善）の見直しへ進み、閾値は動かさない。

**実機の結果（`benches/reports/issue1202-m5-smoke.md`）**: 5 系統 x 3 ラウンド（15 セッション）で、判定に使える経路×セッションは 90 / 90。全経路と分母がサーバ CPU 98.74% 以上・負荷生成 CPU 69.71% 以下で条件を満たした。余裕の最小は 400 の 0.29 ポイントで、本番（50 セッション）で 70% を超えるセッションが出た場合の扱いは同レポートの 5 節。

## 本番を 3 回の VM 実行に分ける（#1196）

本番（`--rounds 30 --m5-rounds 10`）は M1/M3 150 件・M5 50 件で、計測だけで約 8.1 時間かかる。1 回で回すと `max-run-duration` が 9 時間前後になり、
`benches/infra/run.sh` の費用見積り（1 回 10 USD 以下）を超えて作成を拒否される。そこで 1 回あたり約 2.9 時間（計測約 2.7 時間 + 準備・ビルド・回収約 14 分）の
3 回の実行（VM）に分け、実行の間は run-dir を持ち越して `resume` で続ける。数値は smoke（`benches/reports/issue1107-s3-smoke.md`）の実測による概算で、
本番の所要時間は静穏待ちで変わる。

### 推奨値と件数の割り振り

| 設定 | 推奨値（1 回） |
|---|---|
| `BENCH_GCP_MAX_RUN_DURATION` | `4h`（道具の見積りは 2 台ぶんで約 5.3 USD、上限内） |
| `BENCH_RUN_TIMEOUT` | `225m`（`4h` より短くする。切り離しジョブの期限は、これと VM の残り寿命から回収の余裕 900 秒を引いた値の小さい方） |
| `BENCH_GIT_REF` | 3 回とも**同じ 40 桁 SHA を明示する**（既定は手元の HEAD で、回の間に動くとハーネスが黙って変わる） |

セッション件数は `--run-sessions`（その実行で記録する件数の合計）で決める。**腕の数（5）の倍数にし、ラウンドの途中で分割しない**。予定表は M1/M3 を全件先に、
続いて M5 を回すので、件数の割り振りは次のとおりになる（smoke の実測時間による）。

| 実行 | `--run-sessions` | M1/M3 件数 | M5 件数 | 計測時間 (h) |
|---|---:|---:|---:|---:|
| 1 | 115 | 115 | 0 | 2.77 |
| 2 | 55 | 35 | 20 | 2.65 |
| 3 | 30 | 0 | 30 | 2.71 |

### 手順（実行 1 と実行 2・3）

`create` は VM を 2 台作るが、S3 は 1 台（サーバ VM）だけで測る（負荷生成は同じ VM の別 CPU 集合）。もう 1 台は使わない（費用の見積りには含まれる）。
外部 IP を付けられないプロジェクトでは `BENCH_GCP_EXTERNAL_IP=none` と Cloud NAT が要る（`benches/infra/README.md`）。

```sh
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_MAX_RUN_DURATION=4h BENCH_RUN_TIMEOUT=225m
export BENCH_GIT_REF=<40 桁の SHA>            # 3 回で同じ値。push 済みであること。--next-run は run 時の commit と違えば拒否する
INFRA=benches/infra/run.sh; S3=benches/spikes/zero-tax/s3; KEEP=benches/out/s3-1107; mkdir -p "$KEEP"

# run-id は自分で決めて固定する（create が標準出力へ出す値を捕まえる運用にしない。gcloud の出力が混ざりうる）。
# VM の SSH は create 直後は受け付けないため待つ（infra README）。create の出力は捨て、失敗は終了コードで見る。
new_vm() { export BENCH_RUN_ID="$1"; bash $INFRA create >/dev/null && sleep 90 && bash $INFRA prepare "$BENCH_RUN_ID"; }
# 切り離したジョブの終了を待つ。status の終了コード: 0=終了（rc 0） / 3=実行中 / 1=rc 非 0・異常・ジョブ無し（ここで止めて原因を見る）
wait_job() { local rc; while :; do bash $S3/s3-handoff.sh status "$BENCH_RUN_ID" "${1:-s3}"; rc=$?; [ "$rc" -eq 3 ] || return "$rc"; sleep 600; done; }

# --- 実行 1（空の VM。腕のビルドから）---
new_vm s3-1107-run1
# CPU の値は c3-standard-8 の例（物理コア単位。上の「CPU の割り当て」でトポロジから導く）
bash $INFRA detach "$BENCH_RUN_ID" s3 -- bash $S3/s3-vm.sh first --install-oha --rounds 30 --m5-rounds 10 --seed 1 \
  --run-sessions 115 --server-cpus 0,4 --loadgen-cpus 1-3,5-7
wait_job
# 回収と照合が通ってから削除する（&&）。collect が失敗したら VM は消さず、同じ collect をやり直せる（VM は max-run-duration で自動削除されるまで残る）
bash $S3/s3-handoff.sh collect "$BENCH_RUN_ID" --out-dir "$KEEP" && bash $INFRA destroy "$BENCH_RUN_ID" && bash $INFRA verify-clean "$BENCH_RUN_ID"

# --- 実行 2（別の VM。持ち越して続きから）---
new_vm s3-1107-run2
bash $S3/s3-handoff.sh push "$BENCH_RUN_ID" --tar "$KEEP/s3-run-1.tar" --manifest "$KEEP/s3-run-1.manifest" --summary "$KEEP/s3-run-1.summary.json"
bash $INFRA detach "$BENCH_RUN_ID" s3 -- bash $S3/s3-vm.sh next --install-oha --tar ../s3-carry/s3-run-1.tar --manifest ../s3-carry/s3-run-1.manifest \
  --expect-tar-sha256 "$(jq -r .tar_sha256 "$KEEP/s3-run-1.summary.json")" --run-sessions 55
wait_job
bash $S3/s3-handoff.sh collect "$BENCH_RUN_ID" --out-dir "$KEEP" && bash $INFRA destroy "$BENCH_RUN_ID" && bash $INFRA verify-clean "$BENCH_RUN_ID"
# oha は bootstrap で入らないため、新しい VM で始める first・next とも --install-oha を付ける（版が違えば入れ直し、無ければ止まる）。
# 実行 3 は run-id を s3-1107-run3 にし、s3-run-2.* を渡して --run-sessions 30。

# --- 全実行の後: 回収物から run-dir を復元して解析 ---
bash $S3/s3-carry.sh unpack --tar "$KEEP/s3-run-3.tar" --manifest "$KEEP/s3-run-3.manifest" \
  --expect-tar-sha256 "$(jq -r .tar_sha256 "$KEEP/s3-run-3.summary.json")" --run-dir "$KEEP/run"
bash $S3/s3-measure.sh analyze --run-dir "$KEEP/run" --out benches/reports/issue1107-s3-items.json --v1-dir benches/reports/data/issue1107-s3-items \
  --t-ref benches/reports/issue1073-aa-mde.json
```

- 計測が BLOCKED（静穏未達、rc 2）や期限（rc 124）で止まったら、**同じ VM で**別名のジョブとして `s3-vm.sh again --run-sessions <同じ値>` を起こす（実行番号は進まない。`wait_job` と `collect` の引数にジョブ名を渡す）。
  止まったとき書きかけのセッションディレクトリが残るが、次の `resume` が消して測り直す。
- 実行が予定の件数に届かなかったまま VM を手放すとき（`collect` は rc 非 0 のジョブも回収する）は、`collect` の要約（累計の M1/M3 件数・M5 件数）から残りを数え直し、
  次の実行の `--run-sessions` を決め直す（腕の数 5 の倍数のまま）。件数が合わないまま `analyze` に進まない（予定数に満たない腕は判定不能になる）。
- 切り離しは `benches/infra/run.sh detach`（`nohup` だけを背景化し、起動確認だけして戻る）で行う。ssh は計測の終了まで握らない。状態は VM の `~/detached/<名前>/` に残る。
- 解析（`analyze`）は、実行番号の連続性（1..N）・セッションの重複なし・予定表の順で実行番号が戻らないことを検査する。結果 JSON に実行ごとの件数（`runs`）が入り、md に複数の VM にまたがる旨の限界が載る。

### 持ち越しの照合（fail-closed）

- 基準は **run-dir の外**の記録（`s3-run-<N>.manifest` と、回収時に別経路（VM の標準出力）で受け取った `tar_sha256`（`s3-run-<N>.summary.json`））。run-dir 内の `manifest.json` だけを基準にすると、
  `bin/` と `manifest.json` を揃えて差し替えられても気づけない。
- `s3-carry.sh unpack` は展開の前に tar の sha256・要素の種別（通常ファイルのみ。symlink・`..`・絶対パスを拒否）・一覧（記録と過不足なし）を照合し、
  展開の後に全ファイルの sha256・件数・`bin/` と `manifest.json` の一致・実行番号の検査を行う。1 つでも不一致・欠落なら run-dir を空に戻して非 0 で終わる。
  VM 上の `s3-vm.sh next` は、これに通らなければ計測を始めない。
- `resume` は `sessions.jsonl` / `m5.jsonl` の欠落（作り直すと測定済みのセッションを重複して測る）、`meta.json` の `runs` の欠落・不連続・重複、バイナリの欠落・不一致を拒否する。
- 実行番号は匿名の連番（1, 2, 3 …）で、`sessions.jsonl` / `m5.jsonl` の各記録の `run` と `meta.json` の `runs` に残る。run-id・ホスト名は成果物に残さない。
  別の VM かどうかは `boot_id` の sha256 先頭 16 桁（`runs[].boot`）で見分ける。別の VM での最初の `resume` には `--next-run` が要り（`s3-vm.sh next` が付ける）、
  同じ VM に付けた場合・付け忘れた場合はどちらも拒否する。`meta.json` の `runs[]` に実行ごとの env-manifest・CPU トポロジの短縮ハッシュ・環境が残る。
- 限界: 実行ごとに別の VM・物理ホストになり、「同じ VM での相対比較」の前提が崩れる。実行間の差は `MDE_run` に混ざって検出できない。ラウンド（全腕 1 回ずつ）を 1 つの実行の中に収めるのはそのためで、
  実行をまたぐのは M1/M3 と M5 の境（実行 2）だけにする。別の VM でのバイナリの動作・IAP 越しの回収時間・自己期限の余裕は、再 smoke（2 回の VM 実行）で確認した（tar は 11〜12 MB、collect は約 10 秒、ジョブ終了時の VM の残り寿命は 80 分以上。`benches/reports/issue1107-s3-resmoke.md` 0.3 節）。
- オフラインのセルフテスト: `bash scripts/tests/run-bench-s3-handoff-tests.sh`（偽の gcloud で 3 つの VM を通す。持ち越し・再開・回収・照合・拒否）

## 検査と限界

- `build-arms.sh` は全腕を同じ絶対パス（`OUT/work`）に作り直し、target も木の中に置く。同一パス・同一入力のビルドの再現性は、初回の `core_bench_sha256`（`arms/base.json`）を控えたうえで `build-arms.sh arm base` を再実行し、上書き後の値と比べて確かめられる（自動検査はせず、確認結果は未記録）。
- ビルド条件は 2 つある。M1/M3 の `core-bench` は木の `[profile.release]`（`lto = true` = fat、codegen-units は既定の 16）、M5 の `reject-server` は `benches/reject` の別 profile（`lto = "fat"`・`codegen-units = 1`）。結果 JSON の `targets[].build` は `core-bench` 側の実条件を `build-arms.sh` が manifest に記録して写す。
- 1104 のパッチは依存を足すため `Cargo.lock` を更新する。オフラインで更新し、追記のみであることを検査してから `--locked` でビルドする。
- 設定ダンプ: `limits_golden` の通過、`core-bench.rs` と `benches/reject/src` に golden と違う値の上限 setter 呼び出しがないこと（判定は `baseline_2host.py setter-check`、基準は検査する木の golden）、`reject-server --print-limits` の 3 値が golden と一致すること。
- 全腕で `reject-load`（負荷生成）は base のものを共有する（腕ごとに変えない）。
- 同一機・同一物理ノードの計測で、他 VM の負荷は loadavg に現れない。T_ref は別環境の値で、主は実行内 A/A の `T_run`。
- 腕ごとの結果 JSON（スキーマ v1）に加え、比較と判定は付随 JSON（`s3-items/v1`）に持つ。v1 スキーマに比較結果の置き場がないため。
- オフラインのセルフテスト: `bash scripts/tests/run-bench-s3-measure-tests.sh`

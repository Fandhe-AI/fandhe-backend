# S3 項目ごとの計測（#1107）

S3 の各スパイクを項目ごとに測り、M1・M3・M5 の比と Go / No-Go を出すハーネス。
公開クレート（`crates/`）は変更しない。**この置き場のコードは実計測の手段で、実測値はまだない**
（実測結果は `benches/reports/issue1107-s3-items.{json,md}` に、実行後に置く）。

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

## 検査と限界

- `build-arms.sh` は全腕を同じ絶対パス（`OUT/work`）に作り直し、target も木の中に置く。同一パス・同一入力のビルドの再現性は、初回の `core_bench_sha256`（`arms/base.json`）を控えたうえで `build-arms.sh arm base` を再実行し、上書き後の値と比べて確かめられる（自動検査はせず、確認結果は未記録）。
- ビルド条件は 2 つある。M1/M3 の `core-bench` は木の `[profile.release]`（`lto = true` = fat、codegen-units は既定の 16）、M5 の `reject-server` は `benches/reject` の別 profile（`lto = "fat"`・`codegen-units = 1`）。結果 JSON の `targets[].build` は `core-bench` 側の実条件を `build-arms.sh` が manifest に記録して写す。
- 1104 のパッチは依存を足すため `Cargo.lock` を更新する。オフラインで更新し、追記のみであることを検査してから `--locked` でビルドする。
- 設定ダンプ: `limits_golden` の通過、`core-bench.rs` と `benches/reject/src` に上限の setter 呼び出しがないこと、`reject-server --print-limits` の 3 値が golden と一致すること。
- 全腕で `reject-load`（負荷生成）は base のものを共有する（腕ごとに変えない）。
- 同一機・同一物理ノードの計測で、他 VM の負荷は loadavg に現れない。T_ref は別環境の値で、主は実行内 A/A の `T_run`。
- 腕ごとの結果 JSON（スキーマ v1）に加え、比較と判定は付随 JSON（`s3-items/v1`）に持つ。v1 スキーマに比較結果の置き場がないため。
- オフラインのセルフテスト: `bash scripts/tests/run-bench-s3-measure-tests.sh`

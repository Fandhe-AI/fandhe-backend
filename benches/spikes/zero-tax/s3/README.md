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
S3_SERVER_CPUS=0-3 S3_LOADGEN_CPUS=4-7 bash $S3 run --run-dir "$RUN" --arms-dir "$OUT" --rounds 30 --m5-rounds 10 --seed 1
bash $S3 resume --run-dir "$RUN"
# 3. 解析と描画
bash $S3 analyze --run-dir "$RUN" --out benches/reports/issue1107-s3-items.json --v1-dir benches/reports/data/issue1107-s3-items \
  --t-ref benches/reports/issue1073-aa-mde.json
bash $S3 render --input benches/reports/issue1107-s3-items.json > benches/reports/issue1107-s3-items.md
```

`--dry-run --rounds 30 --m5-rounds 10 --seed 1` で予定表・子への環境変数・時間見積りを確認できる（静穏待ちとビルドを除き、M1/M3 約 75 分と M5 の計 3 時間前後）。
GCP の c3-standard-8 での smoke（3 ラウンド）の実測では、静穏待ちを含む 1 セッションが M1/M3 約 87 秒・M5 約 325 秒で、本番の計測は約 8 時間になる。
同じ smoke で `S3_SERVER_CPUS=0-3` / `S3_LOADGEN_CPUS=4-7`（SMT の兄弟どうし）では M5 が飽和しなかった（`benches/reports/issue1107-s3-smoke.md`）。
`build-arms.sh` の prepare は BASE の依存を `cargo fetch --locked` で取得するため、ネットワークが要る。

## 検査と限界

- `build-arms.sh` は全腕を同じ絶対パス（`OUT/work`）に作り直し、target も木の中に置く。同一パス・同一入力のビルドの再現性は、初回の `core_bench_sha256`（`arms/base.json`）を控えたうえで `build-arms.sh arm base` を再実行し、上書き後の値と比べて確かめられる（自動検査はせず、確認結果は未記録）。
- ビルド条件は 2 つある。M1/M3 の `core-bench` は木の `[profile.release]`（`lto = true` = fat、codegen-units は既定の 16）、M5 の `reject-server` は `benches/reject` の別 profile（`lto = "fat"`・`codegen-units = 1`）。結果 JSON の `targets[].build` は `core-bench` 側の実条件を `build-arms.sh` が manifest に記録して写す。
- 1104 のパッチは依存を足すため `Cargo.lock` を更新する。オフラインで更新し、追記のみであることを検査してから `--locked` でビルドする。
- 設定ダンプ: `limits_golden` の通過、`core-bench.rs` と `benches/reject/src` に上限の setter 呼び出しがないこと、`reject-server --print-limits` の 3 値が golden と一致すること。
- 全腕で `reject-load`（負荷生成）は base のものを共有する（腕ごとに変えない）。
- 同一機・同一物理ノードの計測で、他 VM の負荷は loadavg に現れない。T_ref は別環境の値で、主は実行内 A/A の `T_run`。
- 腕ごとの結果 JSON（スキーマ v1）に加え、比較と判定は付随 JSON（`s3-items/v1`）に持つ。v1 スキーマに比較結果の置き場がないため。
- オフラインのセルフテスト: `bash scripts/tests/run-bench-s3-measure-tests.sh`

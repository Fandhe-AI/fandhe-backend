# benches/ — 負荷生成・計測ハーネス

`docs/spec/05-tasks.md` TASK-1.2 の成果物。`crates/axum-ref`（および将来のフルスクラッチ
コア、TASK-1.6）を対象に RPS・レイテンシ・RSS・起動時間・バイナリサイズを再現手順付きで
計測するためのスクリプト集。TASK-1.6-1（#71）で `bench-accept.sh`（axum-ref との比較・
閾値判定を行う受け入れテスト）を追加した。

再現手順と公開物の一覧は末尾の「再現手順と公開物（イシュー #1142）」節。

## なぜ複数回計測・中央値評価なのか

`docs/spec/03-poc/fullscratch-performance` の PoC-2 では、`POST /echo` の axum 参照実装で
3 回中 1 回だけ p99 が 13.5ms（他 2 回は 4.3ms・1.0ms）という外れ値が観測された。単発計測
では「たまたま外れ値を引いた回」を実力値として誤判定するリスクがある。また PoC-2 の README
には「負荷時 RSS は各実装 1 回のみの単発計測」という環境制約が明記されており、複数回計測が
できていなかった。

本ハーネスはこれらの申し送りを踏まえ、**RPS/レイテンシ・負荷時 RSS の両方について**
複数回計測（既定 RUNS=5、最低 3）を行い、**平均値ではなく中央値**で評価することを標準の
計測手法とする。中央値は外れ値 1 件の影響を受けにくく、PoC-2 のような単発の環境ノイズが
結果全体を歪めるのを防げる。

## 前提ツール

- [`oha`](https://github.com/hatoo/oha)（HTTP 負荷生成。`cargo install oha` で導入）
- `jq`（JSON パース）
- `curl`（`wait_for_health` によるサーバ起動完了検知に使用。全スクリプト共通の前提）
- Linux（`ps -o rss=` を使用するため。Linux 以外では RSS 計測は動作しない）

スクリプトはこれらの前提ツールを自動ダウンロードしない。冒頭で存在検査を行い、
見つからない場合は導入コマンドを案内して終了する（サプライチェーン考慮、
`.claude/rules/security.md`）。

## ビルド手順

```bash
cargo build --release --bin axum-ref
```

## スクリプト一覧

| スクリプト | 計測内容 |
|-----------|---------|
| `bench-http.sh` | RPS・p50・p95・p99（`GET /health`, `GET /hello/{name}`, `GET /users/{id}`, `POST /echo`） |
| `bench-rss.sh` | 負荷時 RSS（試行内複数サンプル × 複数試行の中央値。PoC-2 の単発計測の是正） |
| `bench-footprint.sh` | 起動時間・アイドル RSS・リリースバイナリサイズ |
| `bench-accept.sh` | 上記 3 スクリプトを axum-ref（baseline）・コア側（対象）の順に実行し、比率・絶対差を算出して REQ-1・NFR-1・NFR-2 の基準で判定する受け入れテスト（TASK-1.6-1、#71）。`INTERLEAVE=1`・`SECTION_QUIESCENCE=1`（いずれも opt-in、イシュー #613）で交互ペア測定・区間ごと静穏再確認に切り替え可能（後述） |
| `bench-pair.sh` | `BIN_A`（pre）・`BIN_B`（cur）2 バイナリを交互ペア測定し、`PAIR_M2` 判定（二次判定、イシュー #613）を行う新設エントリポイント（後述） |
| `bench-ws-load.sh` | 10,000 同時 WebSocket 接続の確立成功率・接続あたり RSS 増分（fullscratch/axum 比）・線形性を計測する負荷試験ハーネス（TASK-4.3、#24） |
| `openapi-nfr6-bench.sh` | `openapi` だけを有効にしたときの `GET /health` の RPS・p95 を、feature 無効の `minimal` と交互に測って比べる（NFR-6、イシュー #1385）。詳細は「openapi-nfr6-bench.sh」節 |
| `compression-blocking-bench.sh` | `plugin-compression` の gzip 圧縮本体（`compress_body`）所要時間（body サイズ別）と `spawn_blocking` ディスパッチ往復コストを比較するマイクロベンチ。`blocking_threshold` しきい値決定・ストリーミング圧縮への適用要否判定の根拠（イシュー #468、`benches/reports/issue468-compression-blocking.md`） |
| `compression-e2e-bench.sh` | compression 有効構成の並行負荷下 E2E 比較（`crates/core/examples/compression_e2e_bench.rs` を使用）。`GET /large`（既定しきい値 64 KiB 以上）への背景負荷と同時に `GET /small`（常にインライン圧縮）を計測し、`spawn_blocking` オフロード（既定）と常時インライン（`BLOCKING_THRESHOLD=max`）の 2 構成で p99 テールレイテンシを比較する（イシュー #473、`benches/reports/issue473-compression-e2e.md`） |
| `compression-e2e-exclusive.sh` | `compression-e2e-bench.sh` の専有計測 wrapper（flock 相互排他・静穏確認・環境スナップショット。`bench-accept-exclusive.sh` と同型。PASS/FAIL 判定は持たない） |
| `microbench.sh` | 決定的マイクロベンチ（`benches/microbench/`、per-request alloc カウンタ）のビルド・実行・ベースライン比較（イシュー #615）。実時間計測（本 README の他スクリプト）とは異なり VM ノイズに依存しない 1 回実行の退行検知。詳細は「microbench.sh — 決定的マイクロベンチ」節参照 |
| `bench-reject.sh` | M5（拒否経路: gate 401/403/429・404・413・不正リクエスト 400）の RPS とリクエストあたり CPU を、正常経路との比つきで計測し、結果 JSON スキーマ v1 で出す（イシュー #1086、「bench-reject.sh — M5 拒否経路」節参照） |
| `bench-linger-probe.sh` | 正常応答の後に閉じるときの探り読み（`linger_timeout` の既定）が、接続を毎回張り直す負荷の req/s・p99 に与える影響を、読み捨て有効・無効・有効（A/A 番兵）の交互計測で判定する（イシュー #1495、「bench-linger-probe.sh」節、`benches/reports/issue1495-linger-probe-short-lived.md`）。手動専用 |
| `adr1-judge.sh` | ADR-1 の 8.1 節の判定手順（事前のスイープ → 交互の独立セッション N >= 20 → 条件 1・4 で除外 → セル・全体の判定）を回し、セルごとの判定・除外理由・T を結果 JSON に残す（イシュー #1237）。手動専用。詳細は「adr1-judge.sh」節 |
| `baseline-2host.sh` | 2 台構成で比較実装（fandhe・axum・hyper・actix）の M1（飽和時の RPS と CPU/req）・M1'（開ループ 50/70/90%）・M5 と perf の内訳を取り、結果 JSON（スキーマ v1）と md を作る（イシュー #1091）。手動専用。詳細は「baseline-2host.sh — 全比較実装のベースライン」節 |
| `publish-audit.sh` | 計測の成果物の公開前監査（秘密・内部 IP・内部ホスト名・ホームのパス・メール・MAC/PCI アドレス・`benches/infra` の run-id・請求アカウント ID・`projects/<id>`。プロジェクト ID 等の自分の値は `--extra-pattern-file` で渡す）。値は出さず `path:line:区分` のみ出す。許可リストは `publish-audit-allowlist.tsv`（理由必須。粒度はパス×区分で、許可済みファイルに後から入った同区分の値は検出されない）。読めないファイルは `unreadable` で失敗する。セルフテスト: `scripts/tests/run-bench-publish-audit-tests.sh`（手動）。「再現手順と公開物」節 |
| `commit-compare.sh` | 2 つの commit の fandhe を同一 VM 組・同一セッション内で actix と交互に測り、RPS 比の食い違いを切り分ける（イシュー #1263）。腕に byte 同一の番兵（A/A）を置く。手動専用。手順は `benches/reports/issue1263-commit-compare.md` |
| `alloc-compare.sh` / `alloc-unsafe.sh` | グローバルアロケータ（システム・mimalloc・jemalloc）の M1・M3 を 2 台構成で前後比較し、依存側の unsafe 増分を数える（イシュー #1140）。計測用バイナリは `benches/refs/alloc-ref`（公開クレートの依存には入れない）。手動専用。詳細は「alloc-compare.sh — アロケータの比較」節 |
| `pgo-bolt.sh` | fandhe の PGO・BOLT の効果（M1 の CPU/req・RPS・M3 の RSS）を 2 台構成でラウンド内ペア比として測り、ビルドの再現性（クリーン再ビルド・プロファイル再採取・再最適化の sha256 比較）を build.json に残す（イシュー #1139）。手動専用。詳細は「pgo-bolt.sh」節 |
| `validate-result.sh` | 結果 JSON（スキーマ v1、イシュー #1079）の検証。詳細は「結果 JSON スキーマ v1」節参照 |
| `bench-compare.sh` | 複数フレームワークの参照実装（axum-ref / core-bench / `benches/refs/` の actix-ref・rocket-ref・hyper-ref・ntex-ref）を `NAME=BIN` の組で受け取り、`bench-http.sh` / `bench-rss.sh` / `bench-footprint.sh` を順に実行して横並びの比較表（Markdown）を出力する。**PASS/FAIL 判定は持たない**情報提供用。詳細は「bench-compare.sh — 他フレームワーク横並び比較」節参照 |
| `webrtc-dc-churn.sh` | 上限超過で拒否されるデータチャネルの大量開閉時に、`crates/plugin-webrtc` の example `datachannel_churn`（server 役）の RSS を長時間採取する（イシュー #887）。PASS/FAIL 判定を持たない情報提供用で CI には組み込まない。詳細は「webrtc-dc-churn.sh — 拒否データチャネルの開閉と RSS」節参照 |
| `lib/world_fastest_spikes.py` | スパイク結果の集約。`build`（S1・S3 の全節。正規の手順）/ `build-s1` / `build-s3` が #1100・#1107 の結果から `reports/world-fastest-spikes.json`（正本）を作り、`render` が md を生成する。S1 は #589 の tier 比較の置き換え表を含む。未飽和の計測は引用せず違反は終了コード 1。セルフテスト: `scripts/tests/run-bench-world-fastest-spikes-tests.sh`（CI の `unsafe-triage` ジョブでも実行、イシュー #1213・#1108） |
| `lib/env-manifest.sh` | 計測環境（CPU 電力管理・割込み・NUMA・上限・NIC・sysctl・rustc・`Cargo.lock` ハッシュ・コミット・ツール版）を JSON で標準出力する（イシュー #1078）。詳細は「ノイズ管理と環境マニフェスト」節 |
| `noise-controls.sh` | ノイズ源の固定設定を dry-run / apply / restore する（既定 dry-run、Linux + root のみ書き込み） |
| `spikes/zero-tax/s3/s3-measure.sh` | S3 の 3 項目（導出フラグ・同期ハンドラ直接呼び出し・時刻取得の削減）を腕ごとの独立セッションで交互に測り、実行内 A/A の閾値で Go / No-Go を判定する（イシュー #1107）。腕のビルドと検査は同ディレクトリの `build-arms.sh`、手順は `spikes/zero-tax/s3/README.md`。`run-probe.sh` の `PROBE_RSS=1`（opt-in）と `bench-reject.sh` の `REJECT_SERVER_BIN`/`REJECT_LOAD_BIN`（`SKIP_BUILD=1` 時のみ）を使う |
| `aa-mde.sh` | 同一機で同一バイナリ 2 系統の独立セッションを交互に測り、中央値比の区間・偽陽性率・MDE・S3 の Go 閾値 T を求める（イシュー #1073）。詳細は「aa-mde.sh — A/A による MDE」節参照 |
| `lib/sha256.sh` | 各スクリプトが source する `sha256_of`（Linux は `sha256sum`、macOS は `shasum`） |
| `infra/run.sh` | gcloud でサーバ + 負荷生成機の 2 台構成を作り・測り・消す。手動実行専用で、trap・VM 自身の上限・残存 0 件確認の多段停止を持つ（イシュー #1077）。詳細は [`infra/README.md`](infra/README.md) |
| `regress-dedicated.sh` | 層 3（専有機 2 台の退行判定）を手元から手動で実行し、判定（`verdict.json`）を履歴へ残す（イシュー #1130）。専有機が使えないときは BLOCKED。判定器は `lib/regression_judge.py`、警報は `scripts/bench-alarm-issue.sh`。履歴からの変化点検知は `changepoint` サブコマンド（検知器は `lib/changepoint.py`、イシュー #1145）。手順は [`infra/README.md`](infra/README.md)、設計は `docs/design/bench-regression-detection.md` 12 章 |
| `per-core-acceptance.sh` | `unstable-per-core` の受入計測のうち専有機が要るもの（偏り・cpuset/quota・1/N 影響・SIGTERM と rolling・切り戻し、イシュー #1128）。手動専用。前提が欠ければ BLOCKED。手順は `docs/acceptance/per-core-l3.md` |
| `loadgen-ceiling.sh` | 2 台構成で負荷生成機の天井を較正する（イシュー #1089）。`server`・`client`・`assemble`・`render` の 4 サブコマンド。手動専用。詳細は「loadgen-ceiling.sh — 負荷生成機の天井較正」節 |
| `bench-open-loop.sh` | M1'（開ループ・到着率一定）の計測雛形（イシュー #1084）。oha の `-q --latency-correction` で p50 / p99 を測る。`MODE=aa`（同一バイナリ A/A）・`MODE=co`（SIGSTOP 注入による CO 検証）。詳細は「開ループ・pipelining 計測」節 |
| `bench-pipeline.sh` | M2（HTTP/1.1 pipelining、深さ 16）の計測雛形（イシュー #1084）。wrk + `lib/pipeline.lua`。wrk が無ければ案内して終了コード 2。事前検査で深さ分の応答が返ることを確認する |

共通関数は `lib/common.sh` に集約している（サーバ起動/停止・前提ツール検査・中央値算出・
`RESULT_JSON` 機械可読出力ヘルパー・数値バリデーション）。

- `bench-adversarial.sh`: M4 敵対的負荷（slowloris・読まない pipelining・巨大ヘッダ・接続保持）の計測。結果 JSON（スキーマ v1）を出力し、**PASS/FAIL 判定は持たない**。詳細は「bench-adversarial.sh — M4 敵対的負荷」節参照

## 実行例

```bash
# 既定パラメータ（RUNS=5 DURATION=15s CONNECTIONS=128）で実行
./benches/bench-http.sh
./benches/bench-rss.sh
./benches/bench-footprint.sh

# 動作確認用に短縮パラメータで素早く回す
RUNS=3 DURATION=3s CONNECTIONS=16 ./benches/bench-http.sh
```

### 計測パラメータ（env で上書き可能）

| 変数 | 既定値 | 意味 |
|------|-------|------|
| `RUNS` | `5` | 計測回数（最低 3。中央値評価の前提を満たすため） |
| `DURATION` | `15s` | oha の負荷印加継続時間 |
| `CONNECTIONS` | `128` | oha の同時接続数 |
| `TARGET_BIN` | `${BENCH_TARGET_DIR}/release/axum-ref` | 計測対象バイナリ（TASK-1.6 でフルスクラッチコアに差し替え可能。`BENCH_TARGET_DIR` は下記「実効 target ディレクトリの導出」参照） |
| `TARGET_HOST` | `127.0.0.1` | バインド先ホスト（既定でループバックのみ、外部公開しない） |
| `TARGET_PORT` | `3001` | バインド先ポート |
| `SAMPLE_INTERVAL_SEC`（bench-rss.sh のみ） | `1` | 負荷印加中の RSS サンプリング間隔（秒） |
| `RESULT_JSON`（bench-http.sh / bench-rss.sh / bench-footprint.sh） | 未指定 | 指定時、計測結果（中央値・raw 値）を機械可読 JSON として当該パスに書き出す（人間可読 stdout は変更なし）。`bench-accept.sh` が比較判定の入力として使う |

### 実効 target ディレクトリの導出（`BENCH_TARGET_DIR`、イシュー #480）

`lib/common.sh` は `cargo build` の実際の出力先を `BENCH_TARGET_DIR` として
導出し、`TARGET_BIN` 等のバイナリパス既定値はすべてこれを基準にする
（`${WORKSPACE_ROOT}/target` 決め打ちは行わない）。導出優先順位:

1. `CARGO_TARGET_DIR` 環境変数が非空ならそのまま使う（相対パスは
   workspace ルート基準で絶対化）。
2. 未設定なら `cargo metadata --no-deps` の `target_directory`
   （`CARGO_TARGET_DIR` env・`.cargo/config.toml` の `build.target-dir` の
   両方を正しく反映する cargo 自身の権威値）を使う。
3. いずれも得られない場合は従来どおり `${WORKSPACE_ROOT}/target`。

self-hosted runner がホスト共有の `CARGO_TARGET_DIR=/cargo-target` を
ジョブへ注入する構成の場合、決め打ちパスにはビルド成果物が生成されず
「ビルド成功直後にバイナリが見つからない」事象が発生する（詳細な調査は
`benches/reports/issue480-target-dir-investigation.md`、対応設計は
`docs/design/bench-scheduled-run.md` 参照）。週次実行
（`.github/workflows/bench-schedule.yml`）はジョブへ
`CARGO_TARGET_DIR: ${{ github.workspace }}/target` を設定し、ホスト共有
target から隔離することでこの問題を回避している。

導出ロジックのオフライン・セルフテストは
`bash scripts/tests/run-bench-target-dir-tests.sh`（cargo/oha/ネットワーク非依存、
優先順位・相対パス絶対化・cargo/jq 不在時のフォールバックを回帰検証）。

## 出力の読み方（実行結果例）

以下は `RUNS=5 DURATION=15s CONNECTIONS=128` で `crates/axum-ref` を対象に実行した結果例
（実行環境依存の絶対値であり、TASK-1.6 の判定にそのまま使う数値ではない）。

### bench-http.sh

```
# bench-http.sh 結果（RUNS=5 DURATION=15s CONNECTIONS=128）

## GET /health
raw RPS: 451788.8 452448.2 440056.4 440047.3 442650.0
raw p50: 0.000235067 0.000235599 0.000240458 0.00024017 0.000239107
raw p95: 0.000629442 0.000624441 0.000643905 0.000646523 0.000641812
raw p99: 0.000944615 0.000933116 0.000978852 0.000981778 0.000968626
median  RPS=442650.0 p50=0.000239107s p95=0.000641812s p99=0.000968626s

## GET /hello/{name}
median  RPS=436616.5 p50=0.000242017s p95=0.000651322s p99=0.000986527s

## GET /users/{id}
median  RPS=423785.5 p50=0.000247237s p95=0.000676375s p99=0.00102822s

## POST /echo
median  RPS=457081.1 p50=0.000229005s p95=0.000605611s p99=0.001177865s
```

raw 値の並びを見て、PoC-2 のような突出した外れ値がないかを目視確認できるようにしている
（外れ値があっても中央値が採用値になるため判定は歪まないが、傾向把握のため raw も残す）。

### bench-rss.sh

```
試行 1: サンプル数=11 中央値=8192KB
試行 2: サンプル数=12 中央値=9634KB
試行 3: サンプル数=12 中央値=11146KB
試行 4: サンプル数=11 中央値=11352KB
試行 5: サンプル数=11 中央値=12016KB

# bench-rss.sh 結果（RUNS=5 DURATION=10s CONNECTIONS=128）
アイドル RSS: 3896KB
試行別中央値: 8192 9634 11146 11352 12016
負荷時 RSS（試行間中央値）: 11146KB
```

**注意（試行間の RSS 増加傾向について）**: `bench-rss.sh` はサーバプロセスを 1 回だけ起動し、
その同一プロセスに対して RUNS 回の負荷印加試行を繰り返す（試行ごとの再起動はしない）。
上記の実行例のように、tokio/hyper のバッファプール拡張やアロケータが解放済みメモリを OS に
即座に返さない挙動により、試行を重ねるごとに RSS が右肩上がりになることがある。これは
プロセス寿命内の実利用パターンに近い自然な挙動であり、明確なメモリリークとは区別する必要が
ある。継続的な増加が数十試行を超えても収束しない場合はリークを疑い、別途 Issue 化する
（`.claude/rules/out-of-scope-tracking.md`）。

### bench-footprint.sh

```
# bench-footprint.sh 結果（RUNS=5）
raw 起動時間(ms): 0 0 0 0 0
raw アイドル RSS(KB): 3984 3928 3948 3888 4000
中央値 起動時間: 0ms
中央値 アイドル RSS: 3948KB
バイナリサイズ: 1359200 bytes（target/release/axum-ref）
```

**注意（起動時間の計測粒度について）**: 起動時間はプロセス起動から `/health` 初回応答成功
までを 5ms 間隔でポーリングして計測する。axum-ref のような軽量バイナリは 5ms 未満で起動
完了することが多く、その場合は `0ms` と記録される。これはポーリング粒度の限界であり、
REQ-1 の起動時間絶対差基準（20ms 未満）に対しては十分な精度で「基準を満たす」と判定できる。
より高精度な計測が必要になった場合はポーリング間隔の短縮を別途検討する。

## 同一ホスト計測時のノイズ注意

- 計測中に他プロセス（ビルド・ブラウザ等）が同一ホストで CPU/メモリを消費していると
  RPS・レイテンシ・RSS の全指標にノイズが乗る。可能であれば計測中は他の重い処理を止める
- 短時間に繰り返し起動する場合、直前のバインドが `TIME_WAIT` から抜けきらず
  `Address already in use` になることがある。数秒待つか `TARGET_PORT` を変えて再実行する
- `bench-footprint.sh` は `RUNS` 回サーバを起動・停止するため、上記のポートの再利用待ちが
  発生しやすい。連続実行で失敗する場合は `TARGET_PORT` を変更する

## bench-accept.sh — 性能受け入れ判定（TASK-1.6-1）

`bench-http.sh` / `bench-rss.sh` / `bench-footprint.sh` を axum-ref（baseline）→
コア側（対象、`CORE_BIN`）の順に実行し、中央値同士の比率・絶対差を算出して
REQ-1・NFR-1・NFR-2 の基準で判定する受け入れテスト。1 件でも基準未達（FAIL）が
あれば非 0 で終了する。

### 判定基準

| 指標 | 基準 | 既定の env 変数 |
|------|------|----------------|
| RPS（4 エンドポイントすべて） | axum 比 90% 以上 | `RPS_RATIO_MIN=0.90` |
| p95・p99 レイテンシ（4 エンドポイントすべて） | axum 比 110% 以内 | `P95_RATIO_MAX=1.10` / `P99_RATIO_MAX=1.10` |
| アイドル時 RSS | axum 比 110% 以内 | `IDLE_RSS_RATIO_MAX=1.10` |
| リリースバイナリサイズ | axum 比 同等以下 | `BIN_SIZE_RATIO_MAX=1.00` |
| 起動時間 | axum との絶対差 20ms 未満 | `STARTUP_DIFF_MAX_MS=20` |

負荷時 RSS（`bench-rss.sh`）は REQ-1 の必須基準ではないため、判定表とは別に
**参考値としてのみ**出力する。

### 使い方

```bash
# ビルド（bench-accept.sh 内部でも実行するが、単体ビルド確認には以下を使う）
cargo build --release
cargo build --release --example core-bench -p fandhe-backend-core

# 既定パラメータ（RUNS=5 DURATION=15s CONNECTIONS=128）で実行
# CORE_BIN 既定値は ${BENCH_TARGET_DIR}/release/examples/core-bench（TASK-1.6-3 / #168、
# BENCH_TARGET_DIR の導出は上記「実効 target ディレクトリの導出」参照）。
# ビルド漏れ等で baseline / CORE_BIN いずれかのバイナリが存在しない場合は
# 判定を実施せず BLOCKED（終了コード 2）で終わる（イシュー #478）
./benches/bench-accept.sh

# コア側バイナリを明示指定して実行（既定値を上書きしたい場合）
CORE_BIN=target/release/examples/core-bench ./benches/bench-accept.sh

# 判定表を markdown レポートにも追記する
REPORT_MD=benches/reports/task-1.6-1-performance.md ./benches/bench-accept.sh

# ハーネス自体の妥当性検証（axum-ref 同士のセルフ比較。全項目 PASS になるはず）
CORE_BIN=target/release/axum-ref CORE_PORT=3102 ./benches/bench-accept.sh
```

### 終了コード

| コード | 意味 |
|--------|------|
| `0` | 全項目 PASS |
| `1` | 1 件以上 FAIL（性能基準未達） |
| `2` | BLOCKED（baseline / `CORE_BIN` いずれかのバイナリが存在せず判定不能。イシュー #478 で baseline 欠如も本コードへ統一し、性能 FAIL（`1`）との混同を解消） |

### 現状（TASK-1.6-3 / #168 実測済み）

`crates/core/examples/core-bench.rs`（TASK-1.6-3、#168）が axum-ref と機能等価な
4 エンドポイントを提供する計測用サーババイナリとして追加され、`BLOCKED` は解消済み。
axum-ref との実測比較の判定結果・環境情報は
[`reports/task-1.6-1-performance.md`](reports/task-1.6-1-performance.md) の
「TASK-1.6-3（#168）実測」節を参照（ハーネス自体の正しさを確認したセルフ比較の
既存記録は同ファイルに履歴として残している）。

`TARGET_BIN` / `TARGET_HOST` / `TARGET_PORT`（`bench-http.sh` 等の単体実行時）や
`BASELINE_*` / `CORE_*`（`bench-accept.sh`）を差し替えることで、`crates/core` 側の
実行可能バイナリが揃った時点で本スクリプトの変更なしにそのまま判定に使える設計にしている。

## 交互測定モード・外部 CPU 占有率プローブ（イシュー #613）

共有ホスト・共有テナンシー環境（ホステッド runner の noisy neighbor を含む）では、
`bench-accept.sh` の一次判定（axum 比）が p95 判定境界付近で不安定になることがある
（`reports/issue593-p1-zero-copy-bench.md` 9 節・9.7 節で実証、
`docs/design/bench-hosted-runner.md`）。以下の 3 機構は**すべて既定 OFF の opt-in**
であり、指定しない限り既存の挙動（一次判定の判定ロジック・出力・終了コード契約）は
一切変わらない。しきい値の既定値のうち `PAIR_M2` は #616 較正ラン（固定 ref・
同一コミット 797245a5 で mode=primary × 5・mode=pair × 2、全ラン success・
総合 PASS）で実測確認のうえ確定した（値の変更なし）。`EXT_CPU_MAX_PCT`・
`WINDOW_REMEASURE_MAX`・`PAIR_MIN_PAIRS` は同較正ランで発火実績がなく実測検証
できていないため、暫定値のまま維持し確定扱いしない（区分・実測根拠・
母集団は `reports/issue616-hosted-runner-calibration.md` 9〜11 節参照）。

### CPU_PROBE=1 — 外部 CPU 占有率プローブ（`bench-http.sh`）

各計測窓（oha 1 回分）の直前直後に `/proc/stat`（総 busy jiffies。`steal` 込み
— ホステッド VM のハイパーバイザ奪取分も「外部占有」として算入する）とサーバ・
oha それぞれの帰属 jiffies を採取し、外部占有率 `= (busy 増分 − 帰属増分) / 総増分`
を算出する。`EXT_CPU_MAX_PCT`（既定 5%）を超える窓は `WINDOW_REMEASURE_MAX`
（既定 2）回を上限に再計測し、上限まで解消しない場合は**値を捏造・破棄せず**
汚染フラグ付きで最後の値を採用する。

```bash
CPU_PROBE=1 ./benches/bench-http.sh
# RESULT_JSON 指定時は endpoints[].cpu_probe.{ext_cpu_pct,contaminated,remeasure_count}
# （既存フィールドは無変更の後方互換な追加）に記録される。
CPU_PROBE=1 RESULT_JSON=/tmp/result.json ./benches/bench-http.sh
```

### INTERLEAVE=1 — 交互ペア測定モード（`bench-accept.sh`）

HTTP 系計測を「baseline 一括 → core 一括」の 2 ブロックから、baseline/core を
`PAIRS`（既定 8）回交互にセッション計測する方式へ切り替える。順序効果・時間帯
ドリフトを排除する。判定ロジック（axum 比のしきい値・判定表・終了コード 0/1/2
契約）は無変更 — 各セッションは既存 `RUNS` で内部中央値を出し、セッション間の
中央値を最終値として採用する。RSS・footprint 計測は従来どおり逐次のまま（対象外）。

```bash
INTERLEAVE=1 PAIRS=8 ./benches/bench-accept.sh
# CPU_PROBE=1 と併用すると、集約した外部占有率分布を判定表の後に追記する。
INTERLEAVE=1 CPU_PROBE=1 REPORT_MD=benches/reports/foo.md ./benches/bench-accept.sh
```

### SECTION_QUIESCENCE=1 — 区間分割・区間ごと静穏再確認（`bench-accept.sh`）

baseline 区間・core 区間それぞれの計測開始前に `lib/exclusive.sh` の静穏確認
（`wait_for_quiescence`）+ 環境スナップショットを実行する（issue593 レポート
7 節申し送りの「2 区間分割と区間ごとの静穏再確認」への対応）。区間用しきい値は
`SECTION_LOAD1_MAX`（未指定時は `LOAD1_MAX` を継承）、待機上限は
`SECTION_QUIESCE_WAIT_SECS`（既定 300 秒、有界）。区間の静穏未達は
**BLOCKED（終了コード 2）でフェイルクローズし、PASS へ丸めない**。

`INTERLEAVE=1` と併用する場合は、区間開始前の 1 回だけでは PAIRS 回（既定 8）に
わたるドリフト・汚染を検出できないため、`benches/lib/interleave.sh` の
`interleave_run_pairs` へ静穏ゲートフックを渡し、**各ペア開始直前**（i = 1..PAIRS
各回に 1 回）に静穏確認を実行する（イシュー #613 レビュー指摘対応）。A/B 各
セッションではなくペア単位にしているのは、`wait_for_quiescence` が見る 1 分間
loadavg が直前に完走した自分自身のセッション負荷の残差を「外部汚染」と誤検知
しうるため（`interleave_run_pairs` doc comment 参照）。未達判定・BLOCKED 化の
ロジックは区間分割時と同一の `run_section_quiescence_gate` をそのまま再利用する。

```bash
SECTION_QUIESCENCE=1 SECTION_QUIESCE_WAIT_SECS=300 ./benches/bench-accept.sh
# INTERLEAVE=1 併用時は各ペア開始直前に静穏確認を実行する
INTERLEAVE=1 SECTION_QUIESCENCE=1 SECTION_QUIESCE_WAIT_SECS=300 ./benches/bench-accept.sh
```

### bench-pair.sh — 交互ペア測定による二次判定（新設エントリポイント）

`bench-accept.sh`（一次判定）とは別経路の新設スクリプト。`BIN_A`（pre）・
`BIN_B`（cur）2 バイナリを交互ペア測定し、エンドポイントごとの p95 cur/pre 比の
**採用ペア中央値**が `PAIR_M2`（既定 0.05）以内かを判定する
（`docs/design/bench-p95-criteria.md` 5.2 節）。一次判定が FAIL・境界接近時の
**退行帰属手段**として使う想定。汚染窓（`CPU_PROBE` の汚染フラグ）を含むペアは
採用から除外し、除外理由・生値を必ず記録する（silent drop 禁止）。

```bash
BIN_A=target/release/axum-ref BIN_B=target/release/examples/core-bench \
    PAIRS=8 PAIR_M2=0.05 PAIR_MIN_PAIRS=6 \
    REPORT_MD=benches/reports/foo-pair.md ./benches/bench-pair.sh

# 差ゼロ既知の自己比較（同一バイナリ、全エンドポイント PASS になるはず）
BIN_A=target/release/examples/core-bench BIN_B=target/release/examples/core-bench \
    ./benches/bench-pair.sh
```

終了コード: `0`=PASS、`1`=FAIL（1 エンドポイント以上で中央値超過）、`2`=BLOCKED
（`BIN_A`/`BIN_B` 未整備等の決定論的失敗）、`3`=**INCONCLUSIVE**（1 エンドポイント
以上で採用ペア数が `PAIR_MIN_PAIRS` 未満。`bench-accept.sh` の既存 0/1/2 契約とは
独立した本スクリプト新設の区分。`nfr6_run_with_majority` の多数決ラッパーは
`bench-pair.sh` を対象にしない。`bench-schedule.yml` からの呼び出しは
「退行帰属のための二次判定」節を参照）。

### セルフテスト

```bash
bash scripts/tests/run-bench-cpu-probe-tests.sh
```

`benches/lib/cpu-probe.sh`（プローブ算出式・汚染判定）・`benches/bench-http.sh`（窓単位再計測の有界性。
偽の oha・curl・サーバで動かす）・`benches/lib/interleave.sh`（二次判定ロジック）をオフラインで検証する。実 `/proc/stat`
を使った busy ループ注入による汚染検出（受け入れ基準）も含む
（`scripts/tests/run-nfr6-exclusive-tests.sh` と同じ手動実行方針、CI 常設組み込みは
行わない）。

## jwt-nfr6-bench.sh / jwt_dpop_bench — plugin-jwt の NFR-6 計測（イシュー #821・#906）

`JwtGate` を登録した最小サーバ（`crates/plugin-jwt/examples/jwt_gate_server.rs`）へ `oha` で負荷をかけ、
baseline（`minimal`）との RPS・p95 の中央値比を出す。全系統に同じ `Authorization: Bearer` を付ける。
`JWT_DPOP=1` で DPoP 系列（`DpopMode::AllowUnboundBearer` + `cnf` なしトークン）を追加する（#906）。
`DpopMode::Required` の proof 経路は `oha` では計測できない（`jti` の再使用検知と両立しない）ため、
プロセス内の `crates/plugin-jwt/examples/jwt_dpop_bench.rs`（`--features dpop`）で計測する。
結果は `benches/reports/issue821-jwt-verify-performance.md` と
`benches/reports/issue906-jwt-dpop-gate-performance.md`。

```bash
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-plugin-jwt --features dpop --example jwt_gate_server
JWT_DPOP=1 bash benches/jwt-nfr6-bench.sh
cargo run --release -p fandhe-backend-plugin-jwt --features dpop --example jwt_dpop_bench
```

## webrtc-nfr6-bench.sh / graphql-nfr6-bench.sh — プラグイン feature の NFR 計測

`webrtc`（TASK-8.4、#29）・`graphql`（TASK-5.2、#53）の各 feature を有効化した際、
無関係パス（`GET /`）への RPS・p95 レイテンシ影響が誤差範囲に収まることを検証する
専用ハーネス。共通パターン: ベースライン（`crates/core/examples/minimal.rs`、対象
feature 無効）と、計測対象 feature を有効化した専用 example（`webrtc_nfr6.rs` /
`graphql_nfr6.rs`）へそれぞれ `oha` で負荷をかけ、RPS・p95 の中央値比（`RUNS` 回、
既定 5 回）を算出する。production 配線自体は変更せず、計測専用の example を叩くのみ。

```bash
# 事前ビルド（各スクリプトとも自動ビルドしない）
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-core --example webrtc_nfr6 --features webrtc
cargo build --release -p fandhe-backend-core --example graphql_nfr6 --features graphql

./benches/webrtc-nfr6-bench.sh
./benches/graphql-nfr6-bench.sh
```

標準出力（stderr）へ実行ログ、標準出力（stdout）へ `rps_ratio_pct=` / `p95_ratio_pct=`
等の machine-readable な結果を出す。`RUNS` / `DURATION` / `CONNECTIONS` を env で
上書き可能（既定 `RUNS=5 DURATION=5s CONNECTIONS=32`）。判定（PASS/WARN/FAIL）は
`scripts/accept/lib/nfr6-ratio.sh`（`evaluate_nfr6_ratio`）を呼ぶ
`scripts/accept/webrtc-accept.sh` / `scripts/accept/graphql-accept.sh` が担う（実務
許容帯 [95%, 105%]・狭義帯 [100.3%, 100.8%]）。実行結果レポートは
`reports/task-8.4-webrtc-nfr6.md` / `reports/task-5.2-graphql-performance.md` を参照。

## hub-nfr6-bench.sh — hub 共通配線プラグインの NFR-6 計測（TASK-9.5、#65）

`fandhe-backend-plugin-hub-wiring`（依存逆転型プラグイン）をリンクした最小サーバが、無関係
パス（`GET /`）への RPS・p95 レイテンシに与える影響を検証する。`webrtc-nfr6-bench.sh` /
`graphql-nfr6-bench.sh` と同型だが、比較対象は feature 有効化ではなく **クレートの
リンク**（`Server::gate` 未登録＝`FANDHE_BACKEND_HUB_GATE=off`）である点が異なる（依存逆転型
プラグインは Cargo feature ではなく利用側の依存追加で着脱するため）。

比較対象には `examples/hub_link_only.rs`（`examples/minimal.rs` と同一の `GET /` の
みを持つ最小 example）を使う。`examples/hub_service_demo.rs`（PoC-6 相当の
マルチテナント `/items` 系ハンドラ・シードストア・`Authenticator` 呼び出しを持つ
受け入れテスト用ダミーサービス）は使わない。アプリケーション層のオーバーヘッドが
リンクコストの計測値へ混入するため（review 4727552092 の指摘1、PR #163）。

```bash
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-plugin-hub-wiring --example hub_link_only

./benches/hub-nfr6-bench.sh
```

`RUNS` / `DURATION` / `CONNECTIONS` を env で上書き可能（既定 `RUNS=5 DURATION=5s
CONNECTIONS=32`）。判定は `scripts/accept/lib/nfr6-ratio.sh`（`evaluate_nfr6_ratio`）を
呼ぶ `scripts/accept/hub-wiring-accept.sh` が担う（実務許容帯 [95%, 105%]・狭義帯
[100.3%, 100.8%]）。実行結果レポートは `reports/task-9.5-hub-wiring-performance.md` を
参照（本環境は専有環境ではなく、実測値が実務許容帯を外れて FAIL 記録されている点・
環境注記を含む）。

## jwt-nfr6-bench.sh — JWT 検証プラグインの NFR-6 計測（イシュー #821）

`fandhe-backend-plugin-jwt` の `JwtGate` を登録した最小サーバ
（`crates/plugin-jwt/examples/jwt_gate_server.rs`）が、無関係パス（`GET /`）への RPS・p95 に
与える影響を計測する。`JwtGate` は経路を問わず全リクエストに介入し、トークンが無ければ 401
を返すため、ヘッダ無しで叩くと baseline の 200 と異なる応答形状を比べてしまう。そこで
サーバが起動時に作る有効トークンを全系統（baseline 含む）に同じ `Authorization: Bearer`
として付ける。系統は baseline・リンクのみ（ゲート未登録）・ゲート有効 ES256（主判定）・
ゲート有効 RS256。計測前に 200／401 の正常性確認を行い、外れれば中止する。
プロセス内のマイクロベンチは `crates/plugin-jwt/examples/jwt_verify_bench.rs`。

```bash
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-plugin-jwt --example jwt_gate_server

./benches/jwt-nfr6-bench.sh            # 直接実行
TARGETS=jwt ./benches/nfr6-exclusive.sh # 専有枠（既定の TARGETS には含めない opt-in）
```

NFR-6 の狭義帯は「一致したときだけ介入する拡張点」向けのため、全パス介入のゲートは実務許容帯
[95%, 105%] で合否を見て、狭義帯外は WARN として記録する。結果は
`reports/issue821-jwt-verify-performance.md` を参照。

## tracing-nfr-bench.sh — サンプリング適用後の可観測性 NFR 再計測

TASK-10.4（#59）: `tracing` feature（TASK-10.1〜10.3 の決定的サンプリング・イベント
統合・高頻度パス除外を適用済み）を有効化した際、高頻度パス想定 `GET /health` への
RPS・p95 レイテンシ影響が REQ-10 の成功基準（RPS 劣化 5% 以内・p95 悪化 110% 以内）に
収まることを検証する。ベースライン（`crates/core/examples/minimal.rs`。TASK-10.4 で
`GET /health` を追加）と、比較対象 `crates/core/examples/tracing_nfr.rs`（`tracing`
feature 有効・`init_tracing` + `Server::tracing` 登録済み）へそれぞれ `oha` で負荷を
かける。`webrtc-nfr6-bench.sh` / `graphql-nfr6-bench.sh` と同型のパターンだが、
以下 2 シナリオを実行する点が異なる:

- **シナリオ A（受け入れ判定対象）**: 全緩和策適用（サンプリング + イベント統合 +
  `/health` を `TracingConfig::exclude_path` で除外）
- **シナリオ B（参考値）**: 除外なし・サンプリングのみ（`EXCLUDE_HEALTH=0`）。
  TASK-10.3 除外機構の追加効果を差分観測するための対照

```bash
# 事前ビルド（自動ビルドしない）
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-core --example tracing_nfr --features tracing

./benches/tracing-nfr-bench.sh
```

標準出力（stderr）へ実行ログ、標準出力（stdout）へ `rps_a_ratio_pct=` /
`p95_a_ratio_pct=`（シナリオ A）・`rps_b_ratio_pct=` / `p95_b_ratio_pct=`（シナリオ
B）等の machine-readable な結果を出す。`RUNS` / `DURATION` / `CONNECTIONS` を env で
上書き可能（既定 `RUNS=5 DURATION=5s CONNECTIONS=32`）。判定（PASS/FAIL）は
`scripts/accept/tracing-accept.sh` が担う（受け入れ帯: RPS 比 ≥95%・p95 比 ≤110%、
REQ-10 の成功基準そのもの。`webrtc`/`graphql` の NFR-6 判定帯とは別の帯）。実行結果
レポートは `reports/task-10.4-tracing-performance.md` を参照。

## bench-ws-load.sh — 10,000 同時 WebSocket 接続負荷試験・RSS 再計測（TASK-4.3、#24）

fullscratch（`crates/core/examples/ws_echo.rs`）と axum-ref（`ws` feature 有効）の
2 実装へ `crates/ws-load-client`（PoC-7 `load-client` の移植・改良）で同一の WebSocket
長時間接続負荷（接続数 1,000/5,000/10,000）を掛け、保持期間中のサーバ RSS を継続
サンプリングして「接続あたり RSS 増分」を算出・比較する。TASK-4.1（#22）・TASK-4.2
（#23）で確立した「委譲後の専用タスク再 spawn + permit 引き継ぎ」最適化の RSS 削減
効果を正式に再計測し、REQ 基準（axum 比 110% 以内・確立成功率 99% 以上・1k→10k の
線形性）を判定する。

TASK-4.4（#25）でメッセージ往復レイテンシ（心拍 RTT）の percentile 計測を追加した。
`crates/ws-load-client` の `RESULT_JSON`（`heartbeat_rtt_us.p50/p95/p99/max`）から
ティア別・試行別に心拍 RTT percentile を抽出し、RUNS 試行の中央値を算出する。加えて
最小ティア→最大ティアの p95 劣化率（%）を impl ごとに算出し、「接続数増による劣化
度合いの定量化」（TASK-4.4 受け入れ基準）の判定材料とする（自動 PASS/FAIL 判定は
行わず、定量化した値を `benches/reports/task-4.4-ws-latency.md` へ転記し目視評価する。
既存フィールド・既存の axum 比 / 確立成功率判定への影響はない、追加のみ）。

`bench-rss.sh`（試行内複数サンプル×複数試行の中央値評価）と同じ計測思想を踏襲するが、
HTTP（oha）ではなく WebSocket 長時間接続（専用クライアント）が対象であるため独立
スクリプトとする。`lib/common.sh` の `median`/`write_result_json`/`validate_integer` の
みを再利用し、`check_dependencies`/`start_server`（oha・単一 TARGET_BIN 前提）は
使わない。

### 一度に接続する本数と測定順（イシュー #1376）

- **一度に接続する本数**（`RAMP_BATCH`）の既定は、OS の受け付け待ちの上限から決める。上限は
  `min(1024, somaxconn)`（1024 はサーバの `listen` の値）で、既定はその 3/4、ただし 200 を
  超えない。macOS の既定（`somaxconn` = 128）では 96、Linux の多くの環境（4096）では 200 になる。
  上限を読み取れない環境では警告を出し、128 とみなす
- **警告**: 明示した `RAMP_BATCH` が上限を超えると警告を出して続行する。製品と関係のない接続失敗
  （主に `connection_reset`）が混じることがある
- **失敗の種類**: 接続失敗の件数を、種類ごとに試行のログと `RESULT_JSON` の `trials` に出す
- **測定順**: 接続数ごとに、試行 1 の fullscratch → axum → 試行 2 の fullscratch → axum … と交互に測る。
  順番はログの「測定順」と `trials[].order` に残る
- **過去の記録との違い**: #1376 より前は、既定が OS によらず 200 本ずつで、実装ごとにまとめて測っていた。
  macOS では接続の速さが変わる（5,000 接続の確立は、待ち時間だけで約 1.3 秒から約 2.6 秒に延びる）。
  過去の記録と比べるときは、記録にある `RAMP_BATCH` と測定順の違いを併記する

### 前提ツール・前提条件

- `jq`・`curl`（`benches/lib/common.sh` と共通）
- Linux または macOS（`ps -o rss=` を使用）。bash 4 以降
- `ulimit -n` が「最大接続数 + 100」以上（クライアント・サーバは別プロセスのため
  プロセス単位の fd 上限は概ね最大接続数分で足りる。不足時はスクリプトが導入手順を
  案内して終了する。自動引き上げはしない）
- クライアント・サーバがループバック対向のため、`/proc/sys/net/ipv4/ip_local_port_range`
  の幅が「最大接続数 + 1000」以上（PoC-7 で確認されたエフェメラルポート枯渇の再発防止。
  Linux 既定範囲（約 28,000）で 10,000 接続は通常充足する）。macOS ではこの検査を省く。既定の
  範囲は約 16,000 と狭く、10,000 接続を続けて流すと使い切って他の通信にも影響するので、
  macOS の既定では 10,000 接続を省く（イシュー #1379）。受け入れ基準の 10,000 接続は Linux で測る

### ビルド手順（自動ビルドしない）

```bash
cargo build --release -p fandhe-backend-core --features websocket --example ws_echo
# axum-ref の ws feature 有効ビルドは既存の target/release/axum-ref（他ベンチの
# baseline）を汚さないよう専用 target-dir へ分離する
cargo build --release -p axum-ref --features ws --target-dir target/ws-bench
cargo build --release -p ws-load-client
```

### 実行例

```bash
# 既定パラメータ（RUNS=3 HOLD_SECS=60 CONNECTION_TIERS="1000 5000 10000"、macOS は 10000 を省く）で実行
bash benches/bench-ws-load.sh

# 動作確認用に縮小パラメータで素早く回す（スモークテスト）
CONNECTION_TIERS="100" HOLD_SECS=5 RUNS=3 bash benches/bench-ws-load.sh

# 機械可読出力
RESULT_JSON=/tmp/ws-load-result.json bash benches/bench-ws-load.sh
```

### 計測パラメータ（env で上書き可能）

| 変数 | 既定値 | 意味 |
|------|-------|------|
| `RUNS` | `3` | 接続数ティアごとの試行回数（最低 3。中央値評価の前提） |
| `HOLD_SECS` | `60` | 接続確立後の維持時間・秒（`crates/core` の `max_connection_lifetime` 既定 300 秒より必ず短くすること。長時間接続は委譲後の専用タスクで生存するため lifetime の影響は受けないが、心拍応答確認のため十分な保持時間を確保する） |
| `CONNECTION_TIERS` | `"1000 5000 10000"`（macOS は `"1000 5000"`） | 計測する接続数（空白区切り） |
| `RAMP_BATCH` | OS の上限から決める（最大 `200`） | 一度に接続する本数（上の節を参照） |
| `RAMP_DELAY_MS` | `50` | 次の `RAMP_BATCH` 本までの待ち時間・ミリ秒 |
| `SOMAXCONN` | OS から読み取る | OS の受け付け待ちの上限。読み取れない環境でだけ指定する |
| `HEARTBEAT_MS` | `2000` | 心拍間隔・ミリ秒 |
| `SAMPLE_INTERVAL_SEC` | `1` | 負荷印加中の RSS サンプリング間隔（秒） |
| `SUCCESS_RATE_MIN_PCT` | `99` | 確立成功率の受け入れ基準（%） |
| `AXUM_RATIO_MAX_PCT` | `110` | 最大接続数時点の接続あたり RSS 増分・axum 比の受け入れ基準（%） |
| `FULLSCRATCH_BIN` / `AXUM_BIN` / `CLIENT_BIN` | `target/release/examples/ws_echo` 等 | 計測対象バイナリの明示指定 |
| `RESULT_JSON` | 未指定 | 指定時、接続数ティア別の接続あたり RSS 増分・成立率・心拍 RTT percentile（TASK-4.4）・p95 劣化率（TASK-4.4）を機械可読 JSON として書き出す。`ramp_batch` / `ramp_delay_ms` / `backlog_limit`（実効の上限）と、測定した順の `trials[]`（`order` / `trial` / `impl` / `connections` / `connected` / `failed` / `connect_failures` / `dropped_during_hold`）も含む |

本体のセルフテストは `bash scripts/tests/run-bench-ws-load-tests.sh`（CI の `unsafe-triage` ジョブでも実行。
計測・ビルドはしない）。

### 判定基準（受け入れ条件、`docs/spec/05-tasks.md` TASK-4.3）

1. 確立成功率 99% 以上（全実装 × 全接続数ティア）
2. 最大接続数（既定 10,000）時点の接続あたり RSS 増分が axum 比 110% 以内
3. 1,000→10,000 の接続あたり RSS 増分の線形性（自動判定はせず、出力表を目視確認する）

実測結果は [`reports/task-4.3-ws-load-rss.md`](reports/task-4.3-ws-load-rss.md) を参照。

## tracing-backpressure-bench.sh — 非同期 writer バックプレッシャー・ログ欠落率計測

TASK-10.6（#90）: `tracing_appender::non_blocking`（既定 lossy=true）の高負荷時
ログ欠落率を負荷段階（イベント総数 × 送出スレッド数）別に計測するハーネス。
`crates/plugin-tracing/examples/backpressure_probe.rs`（既定構成のまま高負荷送出し
`{emitted, written, dropped_lines, drop_rate_pct, events_per_sec}` を JSON 1 行で
出力する計測プローブ）を負荷段階ごとに `RUNS` 回実行し、欠落率・実効イベントレートの
中央値を算出する。

```bash
cargo build --release -p fandhe-backend-plugin-tracing --example backpressure_probe
RUNS=5 bash benches/tracing-backpressure-bench.sh

# 動作確認用に短縮パラメータ・負荷段階で素早く回す
RUNS=3 STAGES="10000:1 10000:4" bash benches/tracing-backpressure-bench.sh
```

負荷段階は `STAGES`（`"イベント総数:送出スレッド数"` の空白区切りリスト）・1 イベント
あたりの目標バイト長は `LINE_BYTES` で上書き可能。標準出力（stdout）へ負荷段階別の
結果を JSON 配列で出す（`RESULT_JSON` 指定時はファイルにも書き出す、
`benches/lib/common.sh` の規約に準拠）。実測結果・許容基準は
`reports/task-10.6-tracing-backpressure.md` を参照。

## ws-nfr6-bench.sh — WebSocket プラグインの NFR-6 計測（TASK-4.4、#25）

`websocket` feature を有効化した際、無関係パス（`GET /health`）への RPS・p95
レイテンシ影響が誤差範囲に収まることを検証する専用ハーネス。`webrtc-nfr6-bench.sh` /
`graphql-nfr6-bench.sh` と同型のパターンだが、比較対象の 2 バイナリはいずれも
`#[tokio::main(flavor = "current_thread")]` に固定する（`crates/core/examples/ws_nfr6.rs`
を新設し、`current_thread` ランタイムをベースライン `examples/minimal.rs` と揃える）。

`examples/ws_echo.rs`（TASK-4.3 の 10,000 同時接続負荷試験専用、`multi_thread`
ランタイム）を NFR-6 比較にそのまま流用しない: ランタイムのスレッド数が揃っていないと、
計測される RPS 差が「`websocket` feature の実処理コスト」ではなく「シングルスレッド
vs マルチスレッド」というランタイム構成の違いに支配されてしまう（`ws_echo` を暫定的に
NFR-6 比較へ流用した際の実測で、無関係パスの RPS 比が baseline 比 約190% という
説明のつかない値になり判明した。詳細は `benches/reports/task-4.4-ws-latency.md` を
参照）。

```bash
# 事前ビルド（自動ビルドしない）
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-core --example ws_nfr6 --features websocket

./benches/ws-nfr6-bench.sh
```

標準出力（stderr）へ実行ログ、標準出力（stdout）へ `rps_ratio_pct=` / `p95_ratio_pct=`
等の machine-readable な結果を出す。`RUNS` / `DURATION` / `CONNECTIONS` を env で
上書き可能（既定 `RUNS=5 DURATION=5s CONNECTIONS=32`）。判定（PASS/WARN/FAIL）は
`scripts/accept/lib/nfr6-ratio.sh`（`evaluate_nfr6_ratio`）を呼ぶ
`scripts/accept/websocket-accept.sh` が担う（実務許容帯 [95%, 105%]・狭義帯
[100.3%, 100.8%]）。実行結果レポートは `reports/task-4.4-ws-latency.md` を参照。

## openapi-nfr6-bench.sh — OpenAPI プラグインの NFR-6 計測（イシュー #1385）

`openapi` feature だけを有効にした `crates/core/examples/openapi_nfr6.rs`（`Server::openapi` 登録済み）と、
feature 無効の `examples/minimal.rs` で、無関係パス（`GET /health`）の RPS・p95 を比べる。
どちらも `current_thread` で、ルートも同じにしてある。

```bash
# 事前ビルド（自動ビルドしない）
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-core --example openapi_nfr6 --no-default-features --features openapi

./benches/openapi-nfr6-bench.sh             # 直接実行
TARGETS=openapi ./benches/nfr6-exclusive.sh # 専有枠（既定の TARGETS には含めない opt-in）
```

- 2 つのサーバを起動したまま 1 回ごとに交互に測り、先に測る側も回ごとに入れ替える。`RUNS` を偶数にすると、
  先に測る回数が両者で揃う
- 計測の前に `GET /openapi.json` が比較対象で 200、ベースラインで 404 を返すことを確かめ、外れれば中止する。
  ポート（3000・3012）が使用中のとき、200 以外の応答や通信失敗があったときも中止する
- 既定は `RUNS=5 DURATION=5s CONNECTIONS=32`（env で上書き可能。`RUNS` は 3 以上）。判定帯は `ws-nfr6-bench.sh` と同じで、
  判定が FAIL でも終了コードは 0
- 計測の記録: `reports/issue1385-openapi-nfr6.md`

## nfr6-exclusive.sh — NFR-6 専有計測手順（#178）

`webrtc-nfr6-bench.sh` / `graphql-nfr6-bench.sh` / `hub-nfr6-bench.sh` は同一マシン上の
他負荷（並列 issue 実装ワークフロー等の host contention）を考慮しない。並列実行下では
RPS 比が大きく振れ、NFR-6 判定が確定できない事例があった
（`benches/reports/task-9.5-hub-wiring-performance.md` の「診断: ポート固有の変動」節、
同一バイナリ・同一マシンでも計測タイミングだけで RPS が約 4.4 倍変動した実例）。

`benches/nfr6-exclusive.sh` は `benches/lib/exclusive.sh` の専有実行枠
（flock によるホストグローバル相互排他・静穏（quiescence）確認・環境スナップショット）を
取得したうえで 3 対象を順次計測し、`scripts/accept/lib/nfr6-ratio.sh` の
`evaluate_nfr6_ratio` で PASS/WARN/FAIL を確定する。設計判断の詳細（専用 runner 案との
比較・ポート動的採番を見送った理由）は `docs/design/nfr6-exclusive-measurement.md` を
参照。

```bash
# 事前ビルド（自動ビルドしない、対象は既定 "webrtc graphql hub"。TARGETS で選択可）
cargo build --release -p fandhe-backend-core --example minimal --no-default-features
cargo build --release -p fandhe-backend-core --example webrtc_nfr6 --features webrtc
cargo build --release -p fandhe-backend-core --example graphql_nfr6 --features graphql
cargo build --release -p fandhe-backend-plugin-hub-wiring --example hub_link_only

bash benches/nfr6-exclusive.sh
```

主な env（すべて省略可、既定値は `benches/lib/exclusive.sh` 参照）:

| env | 既定値 | 意味 |
|-----|--------|------|
| `FANDHE_BACKEND_NFR6_LOCK` | `/tmp/fandhe-backend-nfr6-bench.lock` | 専有ロックファイルパス（symlink は拒否） |
| `LOAD1_MAX` | `1.0` | 静穏とみなす 1 分 loadavg の上限 |
| `QUIESCE_WAIT_SECS` | `1800` | 静穏待機・ロック待機の上限秒数（超過で BLOCKED、終了コード 2） |
| `QUIESCE_POLL_INTERVAL_SECS` | `30` | 静穏ポーリング間隔秒数 |
| `TARGETS` | `webrtc graphql hub` | 計測対象の選択（空白区切り）。`jwt`・`openapi` は指定したときだけ測る |

`RUNS` / `DURATION` / `CONNECTIONS` は各 `*-nfr6-bench.sh` にそのまま透過する。
終了コード 0 は「判定を確定できた」ことを意味し、FAIL が残っても 0 で終わる
（FAIL の是非判断は人間レビューへ委ねる）。BLOCKED（終了コード 2）は静穏未達・
ロック取得不能で計測不能だったことを意味し、PASS へは丸めない（フェイルクローズ）。

セルフテストは `bash scripts/tests/run-nfr6-exclusive-tests.sh`（cargo/oha/
ネットワーク非依存、CI 常設組み込みなし）。

**ポート動的採番は実装していない**: 対象 example（`minimal.rs` 等）は bind アドレスを
Rust コード中にハードコードしており、`crates/**` を変更しない本イシューの方針では
env 経由のポート上書きに対応できないため（詳細は設計ドキュメント参照）。専有性は
flock による直列化と静穏確認で担保する。

## bench-accept-exclusive.sh — REQ-2 基準 5 専有計測手順（#260）

`bench-accept.sh`（axum-ref 比 REQ-1・NFR-1・NFR-2 判定オーケストレータ）も
`nfr6-exclusive.sh` と同じ host contention 問題の影響を受ける。REQ-2 基準 5
（`docs/acceptance/req2-plugin-mechanism.md`「両 feature（webrtc-proxy・graphql）無効時の
コア性能が REQ-1 の性能基準を維持する」）を再計測する際は、`benches/lib/exclusive.sh` の
専有実行枠を薄くラップした `benches/bench-accept-exclusive.sh` を使う。

```bash
REPORT_MD=benches/reports/task-2.4-plugin-accept.md bash benches/bench-accept-exclusive.sh
```

`bench-accept-exclusive.sh` は `nfr6-exclusive.sh` と同様、**専有ロック取得後は
一切ビルドを行わない**設計にしている（`cargo build --release` /
`cargo build --release --example core-bench -p fandhe-backend-core` は本 wrapper が
専有ロック取得前に自動実行する）。専有ロック取得後に cargo/rustc の負荷が発生すると、
静穏（quiescence）確認から計測開始までの間に 1 分間 loadavg が再び上昇し、静穏ゲートの
意味が失われるため（イシュー #260 のレビュー指摘対応。以前は `bench-accept.sh` が
ロック取得後も無条件にビルドしていた）。`bench-accept.sh` は `SKIP_BUILD=1` を付けて
呼び出され、内部の `cargo build` はスキップされる。`bench-accept.sh` を単体で
（`bench-accept-exclusive.sh` を経由せず）実行する場合は従来どおり毎回ビルドする
（`SKIP_BUILD` 未指定時の既定は `0`）。

`fandhe-backend-core` は `default = []` のため、`CORE_BIN`（既定
`target/release/examples/core-bench`）自体が webrtc-proxy・graphql 両 feature 無効構成
そのものであり、基準 5 の計測対象として追加実装なしに使える。

主な env は `nfr6-exclusive.sh` と共通（`benches/lib/exclusive.sh` の既定値を再利用）。
`RUNS` / `DURATION` / `CONNECTIONS` / `REPORT_MD` / `CORE_BIN` 等は `bench-accept.sh` に
そのまま透過する。

終了コードは `bench-accept.sh` の終了コードをそのまま透過する（0 = 全項目 PASS、
1 = 1 件以上 FAIL、2 = baseline / `CORE_BIN` いずれかのバイナリ未整備で BLOCKED、
イシュー #478）。事前ビルド失敗・専有ロック取得
不能・静穏未達で計測に着手できなかった場合も `FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE`
（既定 2）で BLOCKED（PASS へは丸めない）。

`scripts/accept/plugin-mechanism-accept.sh` 基準 5 は `benches/reports/
task-2.4-plugin-accept.md` の「## 結論」セクション内の「総合判定」行を参照して
PASS/FAIL/SKIP を判定する（レポート不在・「## 結論」セクションに総合判定の記録が
ない・BLOCKED 記録のみの場合は SKIP）。`REPORT_MD` 指定時、`bench-accept.sh` は
再計測のたびに「## 結論（自動記録: ...）」セクションと総合判定行を REPORT_MD に
追記するため、レポートを手編集しなくても再計測結果を機械的に受け入れゲートへ
反映できる（他セクションへの過去実測の引用に埋め込まれた総合判定文言は判定対象に
含めない。複数「## 結論」セクションが存在する場合はレポート末尾に近い方＝直近の
再計測結果を採用する。イシュー #260 のレビュー指摘対応）。**BLOCKED（baseline /
`CORE_BIN` 未整備・事前ビルド失敗・専有ロック取得不能・静穏未達のいずれか）で
終了する場合も、
`bench-accept.sh` / `bench-accept-exclusive.sh` は必ず新しい「## 結論」セクションを
（総合判定行なしで）REPORT_MD に追記する。判定ロジック（`lib/
plugin-mechanism-conclusion-verdict.awk`）は「## 結論」セクションが見つかるたびに
判定を無条件で上書きするため、この追記により古い PASS/FAIL がそのまま権威として
残る事態（stale PASS）を防ぎ、正しく SKIP 扱いになる（イシュー #260 のレビュー指摘対応）。**

## 定期実行（bench-schedule.yml、イシュー #285・#614）

REQ-1/NFR-1（`docs/spec/archive/04-requirements.pre-behavior.md`）の判定は `bench-accept.sh` /
`bench-accept-exclusive.sh` として整備済みだったが、手動実行前提で CI に常設されて
おらず、2026-07-18 の再計測 PASS 以降の性能退行を継続検知する体制がなかった
（本節冒頭の申し送り、上記「現状」節参照）。`.github/workflows/bench-schedule.yml` は
これを **週次一次判定（`0 2 * * 0`、日曜 02:00 UTC = 11:00 JST）+ 月次二次判定
（`0 4 1 * *`、毎月 1 日 04:00 UTC）+ workflow_dispatch** で定期実行する
（イシュー #614 で月次ジョブを新設）。

### なぜ週次・別 workflow なのか

- `ci.yml` の日次 schedule は「dep-audit のみを走らせ、ビルドを伴うジョブは除外する」
  という既存方針（`.claude/rules/ci.md`）を持つ。ベンチ計測はビルド + 専有計測を
  伴い重いため、この方針とは衝突させず**別 workflow・週次実行**に切り出す
  （設計比較の詳細は `docs/design/bench-scheduled-run.md` を参照）。
- cron は `update-external.yml`（00:27 UTC 日次）・`ci.yml`（00:30 UTC 日次）と
  重ならない `0 2 * * 0`（一次判定）・`0 4 1 * *`（月次二次判定）を使い、
  ホステッドランナーでも無駄なジョブ実行・Actions キュー消費を抑える
  （`.claude/rules/ci.md`「schedule 系ワークフロー同士は cron をずらす」）。

### 一次判定の 4 値判定・多数決規約（イシュー #614、フェイルクローズ）

`docs/design/bench-p95-criteria.md` の設計に基づき、p95 の判定を PASS/FAIL の
2 値から **PASS/INCONCLUSIVE（判定不能）/FAIL の 3 帯域判定**へ拡張し
（`P95_BAND=1`、`bench-accept.sh`）、一次判定全体を**最大 3 試行の多数決**へ
拡張した（`MAJORITY_TRIALS=3`、`bench-accept-exclusive.sh` → `benches/lib/
exclusive.sh` の `nfr6_run_with_majority`）。再計測の仕組みはこの多数決だけで、
FAIL の後に PASS が出ても PASS へは確定しない。

- **判定 4 値**: PASS（0）/ FAIL（1、退行確定）/ BLOCKED（2、計測不能）/
  INCONCLUSIVE（3、判定不能帯・多数決不成立）
- **多数決**: 初回 PASS は即確定（再試行しない）。初回 BLOCKED は即座に返す
  （再試行しない）。初回が FAIL 候補または INCONCLUSIVE なら、静穏確認をやり直して
  最大 3 試行まで多数決する。3 試行中 2 試行以上が同一判定なら確定、割れる場合は
  INCONCLUSIVE（3）へ丸める（PASS/FAIL へ丸めない、fail-closed）。**ただし FAIL（1）
  がちょうど 1 回だけ現れた場合（例: 1/0/0）は残り 2 試行が一致していても多数決で
  上書き確定せず INCONCLUSIVE（3）を返す**（`docs/design/bench-p95-criteria.md`
  5.1 節「6.1 節の (a) のみ該当試行との関係」の保守的近似。指標比・CPU 占有率の
  試行間比較を本関数へ伝播する機構が未整備なため、分布逸脱の可能性がある FAIL
  単発票を一律非上書きとすることで、断続的な真の退行が多数決で PASS へ救済される
  fail-open を防ぐ。詳細は `nfr6_run_with_majority` の doc comment 参照）
- **p95 の帯域**: `P95_RATIO_MAX`（spec 基準値 1.10、不変）に対し `P95_MARGIN`
  （既定 0.10。#616 較正ラン（固定 ref・同一コミット 797245a5 で mode=primary
  × 5、全ラン PASS）では判定不能帯 1.10〜1.21 への突入が未観測でマージン幅の
  妥当性は実測検証できておらず、暫定値のまま維持・確定扱いしない）を掛けた
  `1.10 × (1 + 0.10) = 1.21` を判定不能上限とする。
  比 `<= 1.10` は PASS、`1.10 < 比 <= 1.21` は INCONCLUSIVE、`比 > 1.21` は FAIL。
  適用対象は p95 のみ（RPS・p99・RSS・バイナリサイズ・起動時間は従来どおり単一
  しきい値の PASS/FAIL 2 値のまま）
- **既定の動作**: `P95_BAND=0`・`MAJORITY_TRIALS=0`（いずれも既定）では 1 回だけ
  計測し、PASS/FAIL の 2 値で判定する（再試行なし）。手動実行
  （`bash benches/bench-accept-exclusive.sh`）では既定のまま使ってよい。FAIL の
  再現を確かめるときは週次と同じ `MAJORITY_TRIALS=3` を付ける
- しきい値のうち実測発火のあった範囲（`PAIRS`・`PAIR_M2`）は
  #616 較正ラン（固定 ref・同一コミット 797245a5 で mode=primary × 5・
  mode=pair × 2、全ラン success・総合 PASS）で確定した（値の変更なし）。
  未発火の `P95_MARGIN`（判定不能帯）・防御パラメータ（`MAJORITY_TRIALS` の
  多数決経路等）は暫定値のまま維持し確定扱いしない（区分は
  `reports/issue616-hosted-runner-calibration.md` 11 節参照）

**`nfr6_run_with_majority` が呼び出し対象コマンドに課す契約**（イシュー #479）: 決定論的な
環境失敗（バイナリ欠如・依存ツール欠如等）は終了コード 1（FAIL）で返してはならず、
`FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE`（既定 2、BLOCKED）で返すこと。終了コード 1
は非決定的な計測 FAIL・終了コード 3 は判定不能帯/多数決不成立専用であり、決定論的
失敗を exit 1 で返すと多数決の投票対象になってしまい、環境障害を性能退行の投票
結果として誤集計する（`bench-accept.sh` はこの契約を遵守済み。BLOCKED 判定
自体は `P95_BAND`/`MAJORITY_TRIALS` の値に関わらず変更していない）。

### 退行帰属のための二次判定（追撃・月次無条件実行、イシュー #613・#614）

一次判定が FAIL（1）または INCONCLUSIVE（3）で確定した場合、`bench-accept` ジョブは
続けて **追撃**（直近の成功 run のコミットを pre として `benches/bench-pair.sh`
による交互ペア測定）を実行し、結果を Issue 本文へ添付する。二次判定の結果は
**一次判定・ジョブの成否を変更しない**（証跡のみ。PASS が一次判定の FAIL を
上書きすることはない）。

直近の成功 run が存在しない、または現在の SHA と同一で比較対象がない場合は追撃を
実行せず、その旨を Issue 本文へ明記する（silent skip 禁止）。

**月次無条件二次判定**（`bench-pair-monthly` ジョブ）は、一次判定（axum 比）の
構造的弱点（baseline・core が同方向に悪化する run を検知できない、
`docs/design/bench-hosted-runner.md` 7 節 (iii)）への暫定対応として、一次判定の
FAIL/INCONCLUSIVE を待たず**無条件**に毎月 1 回、直近の成功 run との交互ペア測定を
実行する。恒久策（run 系列の統計的監視、トリガ (iii)）は引き続き未実装の保留である。
#616 較正ランは mode=primary × 5・mode=pair × 2 の実施をもって完了済み
（`reports/issue616-hosted-runner-calibration.md` 9〜10 節参照）。

### 退行検知時の扱い（フェイルクローズ・Issue 自動起票）

`bench-accept-exclusive.sh`（一次判定）または `bench-pair.sh`（月次二次判定）が
非 0（FAIL・BLOCKED・INCONCLUSIVE のいずれか）で終了した場合、対応するジョブ自体を
失敗（赤）させたうえで、`bench-regression` ラベルの Issue を自動起票する
（`ci.yml` dep-audit ジョブの `audit-triage` 起票と同一パターン。
`.claude/rules/improvement-proposal.md` の「自動レイヤ（承認不要）」に該当する
自動監査機構）。FAIL（退行確定）・INCONCLUSIVE（判定不能）・BLOCKED（計測不能）は
タイトルで区別する。計測不能・判定不能の黙殺も「継続検証体制の喪失」であるため、
握りつぶさず起票する。重複起票は `bench-regression` ラベルの既存 open Issue 有無で
防止する。

### 手動での再実行手順

```bash
# GitHub CLI で workflow_dispatch を起動する（既定 mode=primary、週次一次判定経路）
gh workflow run bench-schedule.yml

# mode=pair で月次二次判定経路を手動検証する
gh workflow run bench-schedule.yml -f mode=pair

# 実行状況の確認
gh run list --workflow bench-schedule.yml --limit 5
```

詳細な方式比較（相乗り案・別 workflow 案・外部起動案）・退行検知時の通知・一次対応
フローは `docs/design/bench-scheduled-run.md` を参照。

性能改善ツリー #579（Phase 1〜3、P1 ヘッダゼロコピー化含む）全適用後の総括
（前後比較・目標達成度・CPU/RSS 非悪化確認・#579 プロトコル再現手順・週次
ベンチ反映要否判断）は
[`reports/issue594-perf-tree-summary.md`](reports/issue594-perf-tree-summary.md)
を参照（イシュー #594）。

## 比較実装のビルド設定（イシュー #1080）

比較対象（`axum-ref`・`core-bench`・`benches/refs/` の各実装）は `bench-compare` プロファイルでビルドし、
最適化条件を固定する。ビルド設定を後から変えると全比較対象のベースラインが同時に動くため、比較条件の一部として先にそろえる。

| キー | 値 | 理由 |
| --- | --- | --- |
| `opt-level` | `3` | release と同じ |
| `lto` | `"fat"` | `lto = true` と同義 |
| `codegen-units` | `1` | 既定 16 から変更。最適化の取りこぼしを減らす |
| `panic` | `"unwind"` | `catch_unwind` による panic 境界（診断シンク・plugin-jwt）の意味を保つ |
| `debug` / `debug-assertions` / `overflow-checks` / `incremental` / `strip` | `false` / `false` / `false` / `false` / `"debuginfo"` | 実効値を明示（バイナリサイズにも効く） |

- 定義は root `Cargo.toml` と `benches/refs/Cargo.toml` の `[profile.bench-compare]`（キー・値を完全一致）。
  `[profile.release]`・公開クレートの `Cargo.toml` は変えない。
- `./benches/build-compare.sh` が一致検査 → ビルド → ダンプ（`<target>/bench-compare/build-profile.json`）まで行う。
  `--check-only` は検査のみ。検査は manifest 間の不一致、未登録 workspace、`CARGO_PROFILE_*`・`RUSTFLAGS`・
  `.cargo/config` による上書きを exit 1 で拒否する。
  CI（`ci.yml` の `unsafe-triage` ジョブ）が `--check-only` とセルフテスト `scripts/tests/run-bench-build-profile-tests.sh` を PR ごとに実行する。
- 計測: `BUILD_PROFILE_JSON=<ダンプ> ./benches/bench-compare.sh NAME=BIN ...`。BIN の sha256 をダンプと照合し、
  比較表に「ビルド設定」節を出す。成果物は `<target>/bench-compare/` 配下になる。
- `bench-accept*.sh`・週次ベンチ（`target/release/` 経路）は据え置き。移行はベースラインの判断を伴う。
- 比較実装を追加するとき: その workspace の manifest へ同じブロックを足し、
  `benches/lib/build-profile-check.py` の `COMPARE`（比較対象外なら理由付きで `EXCLUDED`）と
  `benches/lib/build-profile.sh` の `BP_WORKSPACE_DIRS` に登録する。
- セルフテスト: `bash scripts/tests/run-bench-build-profile-tests.sh`（ローカル再現コマンド。CI でも PR ごとに実行される）。

## bench-adversarial.sh — M4 敵対的負荷

`docs/design/world-fastest-plan.md` 4.1 節の指標 M4 を、`core-bench` に対して計測するハーネス（イシュー #1085）。
上限・タイムアウトの挙動を数字で見るためのもので、**PASS/FAIL は判定しない**。

```bash
QUICK=1 ./benches/bench-adversarial.sh                       # 短縮（RUNS=1・CLOSE_WAIT_MAX_S=15 等）
PATTERNS=huge_headers,connection_hold ./benches/bench-adversarial.sh
```

- 前提: `oha`・`jq`・`curl`・`python3`（標準ライブラリのみ。自動導入はしない）。`ulimit -n` が不足なら実行前に exit 2
- **外部へは向けられない**: `TARGET_HOST` は loopback のリテラル IP（`127.0.0.0/8`・`::1`）のみ。名前・`0.0.0.0` は exit 2。
  クライアントも接続前と接続後（`getpeername`）に再検査する。`TARGET_URL` は指定不可。接続先は自分が起動したサーバのみで、ポート使用中なら中止する
- 出力: `${BENCH_TARGET_DIR}/bench-adversarial/<run-id>/result.json`（`OUT_DIR` で変更可）と `raw/<case-id>/`。
  `benches/validate-result.sh`（#1079）があれば検証し、無ければ SKIP を表示する
- パターン（試行ごとにサーバを再起動）: `slowloris`（不完全ヘッドを `SLOW_INTERVAL_S` ごとに 1 バイト延長）/
  `unread_pipelining`（応答を読まず pipelining を書き続ける）/ `huge_headers`（`HUGE_HEADER_BYTES` のヘッダを張り直しながら送る）/
  `connection_hold`（`HOLD_CONNECTIONS` 本を無送信で保持）
- 値の定義:
  - `rss_max_kib`: Linux は `VmHWM`、それ以外は `ps` の `SAMPLE_INTERVAL_S` 間隔サンプルの最大（`harness.args.rss_method`）。取得できなければ（サーバ終了等）失敗にせず `unavailable` として記録し計測は続行する
  - `time_to_close_ms`: 各攻撃接続の開始からサーバ起因の切断までの最大値。`CLOSE_WAIT_MAX_S`（既定 360 秒）以内に閉じない接続があれば `unavailable`（閉じないこと自体はハーネスの失敗にしない）
  - `victim_p99_us`: 攻撃接続の確立後に `oha` で `GET /health` を `VICTIM_DURATION_S` 秒測った p99。攻撃なしの基準は `raw/*/baseline-*.json`。被害者計測の窓（`victim-N.window.json` の `start_epoch`〜`end_epoch`）の全体が、攻撃接続が 1 本以上開いていた 1 つの区間に収まらない試行は採用せず unavailable にする。区間は攻撃側の `attack-N.json` の `alive_intervals`（`[開始, 終了]` の epoch 秒。接続の確立で +1・close/切断検出で -1 として数え、再接続の空き 0.5 秒以下は連結）と `last_alive_epoch`（最後に接続が開いていた時刻）で、`finished_epoch`（全タスクの完了時刻。`huge_headers` は全接続が切れた後も再接続を試みるため保持を意味しない）は判定に使わない。これらの値が無い・不正な試行も不採用（fail-closed）。`rustflags` は実効値、`SKIP_BUILD`・外部バイナリ指定では `unknown`
  - `documented_worst_case_bytes`: doc に最悪総量の記載があるパターンだけ `DOCUMENTED_WORST_CASE_BYTES_<PATTERN>`（例 `_SLOWLORIS`）で与える。未指定は `unavailable`。上限値は `targets[].limits` に載るので、doc の式と照合できる
- `axes` は `plaintext_small` / `keep_alive` に固定（M4 は応答サイズ・接続寿命を振らないため）。`saturation` は `not_applicable`
- 環境マニフェスト（#1078）・limits golden（#1087）は未導入のため該当項目は `unavailable` / `not_applicable`
- セルフテスト（cargo・oha 非依存）: `bash scripts/tests/run-bench-adversarial-tests.sh`

## bench-compare.sh — 他フレームワーク横並び比較（情報提供用）

`bench-accept.sh` の受け入れ判定は axum-ref のみを baseline とする（REQ-1 / NFR-1 / NFR-2 の
基準が「axum 比」で定義されているため）。一方、対外説明・記事化では actix-web / Rocket / hyper / ntex 等の
他フレームワークとの横並びの数値が求められる。`bench-compare.sh` はそのための
**判定を持たない**比較ハーネスで、既存の 3 スクリプト（`bench-http.sh` / `bench-rss.sh` /
`bench-footprint.sh`）を対象バイナリごとに順に呼び出し、`RESULT_JSON` の機械可読出力から
Markdown の比較表を組み立てる。先頭に指定した対象を比率の基準（=1.00）とする。

### 参照実装（`benches/refs/`）

`benches/refs/` は actix-web（`actix-ref`）・Rocket（`rocket-ref`）・hyper 素実装（`hyper-ref`）・ntex（`ntex-ref`）・
xitca-web（`xitca-ref`）の参照実装を持つ
standalone workspace（`crates/http/fuzz`・`benches/microbench` と同パターン。root
`Cargo.toml` の `[workspace] exclude` に登録済み）。root workspace の `cargo metadata` /
`cargo tree` / `cargo geiger` にこれらの依存は一切現れず、公開対象クレートの依存監査・
pay-for-what-you-use 検証に影響しない。

`benches/refs/Cargo.lock` はコミット対象（`benches/microbench` と同じ例外。比較レポートの
再現性のため依存版を固定する）。依存監査は本 workspace 専用の `benches/refs/deny.toml`
（root `deny.toml` を汚さず、actix-web / Rocket / ntex 由来の推移依存への判断を隔離）で、
`scripts/dep-audit.sh`（CI の `dep-audit` ジョブ）が `scripts/dep-audit-refs.sh` 経由で
`cargo deny check` と `cargo audit` を自動実行する。評価結果と採否根拠は
`docs/dep-impact/records-2026-08_09.md` と `docs/dep-impact/records-2026-12.md` に記録している。

勧告を受容する場合は `benches/refs/deny.toml` の `[advisories] ignore` に `reason` 付きで
書く（`cargo audit` 側の ignore もここから導出される正本で、`reason` が無いと失敗する）。
ref を足すときは、既存 workspace の `members` に登録するか、自分の `[workspace]` を持たせて
`Cargo.lock` を置く。`members` 未登録・`Cargo.lock` 欠落は `dep-audit` が失敗する。

`benches/` 以下のほかの workspace（`linger-probe`・`microbench`・`reject`・`spikes/*`）も同じ仕組みで監査する。
専用の `deny.toml` が無い workspace にはルートの `deny.toml` を使い、受容が要るときだけ専用の `deny.toml` を置く。
専用の設定はルートの設定を丸ごと置き換えるので、ルートの `deny.toml` を複製して必要な行だけを変え、
`scripts/tests/run-triage-tests.sh` の一覧にも足す。

各参照実装は axum-ref と同じ 4 エンドポイント・同じレスポンス body スキーマ・同じ
エラー応答（400）を提供し、`BIND_ADDR=host:port` で起動する（`lib/common.sh` の
`start_server` 契約）。フレームワーク固有の既定構成（worker 数・ランタイム形態）は
変更せず「既定構成どうし」を比較する。既知の構成差（actix-web の worker ごとの
単一スレッドランタイム、Rocket のリクエストログを `Critical` に下げていること等）は
各 `src/main.rs` の doc comment に記録している。

### hyper-ref・ntex-ref の出典・版・揃えた条件

出典は作者以外が確認できる公式例とし、版は `Cargo.toml` で `=` 固定する（`Cargo.lock` もコミット）。
ハンドラだけを 4 エンドポイントへ差し替え、サーバ構成は出典のまま使う（差分は各 `src/main.rs` 冒頭）。

| 実装 | 版 | 出典（commit） | 出典との差分 |
|------|----|----------------|--------------|
| `hyper-ref` | hyper 1.13.1（`http1`・`server` のみ、h2 なし）・hyper-util 0.1.22・http-body-util 0.1.5 | [hyperium/hyper `examples/hello.rs`](https://github.com/hyperium/hyper/blob/16ac4b5f42b0933d95ae9782c635d5d4c7173afc/examples/hello.rs)（tag `v1.13.1`、`16ac4b5f42b0933d95ae9782c635d5d4c7173afc`） | 手書きルーティング、`/echo` の body 収集に 1 MiB 上限 |
| `ntex-ref` | ntex 4.12.4（`tokio` ランタイム、`ws` feature なし） | [ntex-rs/ntex `ntex/examples/basic.rs`](https://github.com/ntex-rs/ntex/blob/973836a5bdcf72951683a3eb182632e613d5261d/ntex/examples/basic.rs)（crates.io の `.cargo_vcs_info.json` の `973836a5bdcf72951683a3eb182632e613d5261d`） | Logger・DefaultHeaders・keep-alive 無効・worker 数 1 を外し既定へ。`HttpResponse` を明示構築 |

TechEmpower Round 23（`TechEmpower/FrameworkBenchmarks` tag `R23`、`523534bb61450e3522d775a749ad060753e26e3a`
の `frameworks/Rust/hyper`・`frameworks/Rust/ntex`）は採用していない。版が古く（hyper 0.14・
ntex 2.8）、`/plaintext`・`/json` で本ハーネスの 4 エンドポイントと一致せず、独自アロケータ・
`native-cpu` に依存してビルド条件の統一（#1080）に反するため。ntex の `compio` / `neon` ランタイム変種は
未計測（`tokio` で I/O ランタイムを fandhe・axum・hyper と揃えた）。

**応答ヘッダ**（実測、`curl -i`。ヘッダ名の集合）:

| エンドポイント | fandhe（core-bench） | hyper-ref / ntex-ref |
|----------------|----------------------|----------------------|
| `GET /health`・`/hello/{name}` | Content-Length | Content-Length、**Date** |
| `GET /users/{id}`・`POST /echo` | Content-Type: application/json、Content-Length | 同左、**Date** |
| 404 / 405 | Content-Length: 0 | Content-Length: 0、**Date** |

差は Date だけ。fandhe は未付与（#1064 で付与予定）で、付与後に一致する。Server は 3 者とも付けず、
Connection は keep-alive 継続中は付かない。なお `actix-ref` の `/health`・`/hello` は
`Content-Type: text/plain; charset=utf-8` を付けており fandhe と一致しない（本変更の対象外）。

**DoS 上限の既定値**（各フレームワークの既定のまま。上限を緩めた構成の数値を根拠にしない）:

| 項目 | fandhe | hyper 1.13.1 | ntex 4.12.4 |
|------|--------|--------------|-------------|
| ヘッダ総量 | 16 KiB | 約 400 KiB（`max_buf_size` 8192 + 4096 × 100） | 開始行 16 KiB・バッファ 64 KiB |
| ヘッダ数 | 100 | 100 | 96 |
| body | 1 MiB（超過 413） | 上限なし（`hyper-ref` は `/echo` に 1 MiB を課す） | 256 KiB（`Bytes` extractor 既定、超過 413） |
| ヘッダ読み取り時限 | 30 s | 既定 30 s だがタイマ未設定のため無効 | 1 s 基準（レート 256 B・最大 +15 s） |
| write timeout | 30 s | なし | 10 s |
| 最大接続数 | 10,000 | なし | ntex 既定（`HttpServer::maxconn`） |
| 接続寿命 | 300 s | なし | keep-alive 5 s |

### xitca-ref の出典と比較条件（イシュー #1082）

性能改善計画 v4（`docs/design/world-fastest-plan.md`「比較対象と公正さ」）が定める比較対象の
うち xitca-web。自作せず、出典を版（コミット）で固定した上流の形を起点に、ハーネス契約の
4 エンドポイントへ最小限だけ適合させている。may-minihttp は下記の理由で比較対象にしない。

| 項目 | xitca-ref |
|------|-----------|
| 採用版（`=` で固定） | `xitca-web` 0.8.3（crates.io、2026-08-29 公開）、`xitca-http` 0.9.8 |
| 出典 | `HFQR/xitca-web`（`web/`）の公式 Quick start 形。crates.io 同版の vcs sha1 `71c0e95c7e8bf150dfd1a9f4e7a3a1ee355a8a2e` |
| 既定ポート | `127.0.0.1:3008` |
| 上流からの逸脱 | `/hello/{name}`・`/users/{id}`・`/echo`・400 応答を追加（`json` / `params` feature の extractor）。サーバ構成は既定 |
| 採らなかった差分 | 独自アロケータ・`io-uring`・ワーカ数調整。feature は既定 `http1` + `json` + `params` のみ（h2 / h3 / TLS なし） |
| ライセンス | Apache-2.0 |

**may-minihttp を比較対象にしない理由**: (1) `may_minihttp` 0.1.11 はリクエストヘッドの
受信バッファに上限が無く、上流 API に上限を設定する口も無い。(2) fork して上限を入れる、
または前段に中継プロキシ（防御層）を足すと、「上流の既定どうし」の比較にならず、中継の
コストが性能値に混ざって比較として成立しない。(3) 上流がヘッド上限を入れた時点で再検討する
（イシュー #1082）。

**保守状況（2026-12-12 時点）**: `xitca-web` は 0.8.3（2026-08-29）、最終コミット
2026-10-22。archived ではなく、RustSec の該当勧告は無い（`cargo audit`）。

**unsafe 量**（`cargo geiger` 0.13.0、2026-12-12、`--output-format Json`、バイナリの
依存ツリー全体。「used」はビルドに到達する分）: 34 パッケージ、unsafe 関数（used）120・
unsafe 式（used）7,408、`#![forbid(unsafe_code)]` のパッケージ 8。内訳は `xitca-web`・
`xitca-http`・`xitca-server`・`xitca-io`・`xitca-router`・`xitca-service` がいずれも forbid で
0、`xitca-unsafe-collection` 2 / 237、`tokio-uring-xitca` 0 / 30（io-uring は有効化せず、
Linux 以外でも依存として解決される）。`tokio`・`memchr`・`bytes`・`socket2`・`httparse` が
大きな割合を占める。参照実装自体は `#![forbid(unsafe_code)]`。

**応答ヘッダの差**（実機の `curl -i` 採取、`GET /health`。名前は各実装の出力のまま）:

| 実装 | ステータス行 | `Date` | `Server` | `Content-Type`（`/health`） | 本文長 |
|------|-------------|--------|----------|----------------------------|--------|
| axum-ref | `200 OK` | あり | なし | `text/plain; charset=utf-8` | `content-length` |
| actix-ref | `200 OK` | あり | なし | 同上 | `content-length` |
| xitca-ref | `200 OK` | あり | なし | 同上 | `content-length` |
| core-bench（fandhe） | `200 OK` | **なし**（#1064 で対応予定） | なし | なし | `Content-Length` |

ヘッダの整合は上流に手を入れず、差をここに記録するにとどめる。fandhe に `Date` が入った後に
この表を更新する。

**DoS 上限の既定値**（変更せず既定のまま比較する。根拠は各版のソース）:

| 項目 | fandhe | xitca-web 0.8.3 |
|------|--------|-----------------|
| 最大ヘッダ数 | 100（`MAX_HEADER_COUNT`） | 64 |
| リクエストヘッド / 読み取りバッファ | 16 KiB（`MAX_HEADER_BYTES`） | 1 MiB（`DEFAULT_READ_BUF_LIMIT`） |
| body 上限 | 1 MiB（`MAX_BODY_BYTES`） | `Json` extractor 1 MiB |
| keep-alive / ヘッド受信タイムアウト | 読み取り 30 秒（`DEFAULT_READ_TIMEOUT`） | 各 5 秒 |
| 接続あたりの最大リクエスト数・最大接続数 | 1,000 / 10,000 | 未確認（設定項目なし） |

xitca-web は既定で fandhe より緩い上限（ヘッド 1 MiB）を持つ。この数値は攻撃入力への耐性を
比較した結果ではなく、既定構成の実測として読む。v4 の方針どおり、上限を緩めた構成の数値を
最速の根拠にはしない。xitca-web は不正リクエストで `connection: close` 付きの 400 を返す。

**実行モデル**: xitca-web は worker スレッドごとの単一スレッドランタイム（論理コア数）。
axum・fandhe の tokio マルチスレッドとは形が異なり、既定のまま比較する。

### 実行手順

```bash
# 対象バイナリを release ビルドする（bench-compare.sh は自動ビルドしない）
cargo build --release -p axum-ref
cargo build --release --example core-bench -p fandhe-backend-core
cargo build --release --locked --manifest-path benches/refs/Cargo.toml

# 既定パラメータ（RUNS=5 DURATION=15s CONNECTIONS=128）で 6 実装を横並び計測する
REPORT_MD=/tmp/compare.md ./benches/bench-compare.sh \
  axum=target/release/axum-ref \
  fandhe-backend=target/release/examples/core-bench \
  actix-web=benches/refs/target/release/actix-ref \
  rocket=benches/refs/target/release/rocket-ref \
  hyper=benches/refs/target/release/hyper-ref \
  ntex=benches/refs/target/release/ntex-ref \
  xitca-web=benches/refs/target/release/xitca-ref
```

### 専用パラメータ（env で上書き可能）

| 変数 | 既定値 | 意味 |
|------|-------|------|
| `REPORT_MD` | 未指定 | 指定時、比較表（Markdown）をこのパスにも書き出す |
| `RESULT_DIR` | `mktemp -d` | 対象ごとの `RESULT_JSON`（`<NAME>-http.json` 等）の保存先 |
| `BASE_PORT` | `3201` | 対象ごとに `BASE_PORT + i` を割り当てる（TIME_WAIT 残留との衝突回避） |
| `SETTLE_SECS` | `5` | 対象・スクリプトの切り替え間の待機秒数 |

### 注意

- 同一ホスト・順次計測のため「同一ホスト計測時のノイズ注意」がそのまま当てはまる。
  絶対値は環境依存であり、比較表の比率も**同一 run 内の相対値**としてのみ読む
- 週次 CI（`bench-schedule.yml`）には組み込まない（判定を持たず、対象が増えるほど
  ジョブ時間が線形に伸びるため）。実測記録は `benches/reports/` に手動で残す
  （初回: `benches/reports/multi-framework-compare-2026-08.md`、macOS / Apple M4 Max）

## compression-e2e-bench.sh / compression-e2e-exclusive.sh — compression E2E p99 比較（イシュー #473）

PR #471（イシュー #468）で `plugin-compression` の gzip 圧縮に `spawn_blocking`
オフロード（既定しきい値 64 KiB）を追加したが、採否判定はマイクロベンチ
（`compress_body` 単体の所要時間 vs ディスパッチ往復コスト）のみに基づいており、
並行負荷下での E2E 検証（巨大応答の圧縮が同居する小応答のテールレイテンシを実際に
保護しているか）は未実施だった。本節のスクリプトはこの E2E 検証を再現手順付きで
提供する。

### 計測対象

`crates/core/examples/compression_e2e_bench.rs`（`compression` feature 必須）が
`/health`・`/large`（既定 256 KiB の `application/json` 応答）・`/small`（4 KiB、
常にインライン圧縮になる固定サイズ）の 3 エンドポイントを提供する。

`compression-e2e-bench.sh` は次の 2 構成を比較する:

- **構成 A（offload、既定）**: `BLOCKING_THRESHOLD` 未指定（既定 64 KiB）。
  `/large` の圧縮は `spawn_blocking` へ切り離される
- **構成 B（inline、比較対象）**: `BLOCKING_THRESHOLD=max`（`usize::MAX`。
  `CompressionConfigBuilder::blocking_threshold` の doc が明記する「常時インライン」
  オプトアウト相当）

各構成で、バックグラウンド `oha` が `GET /large` へ負荷を印加し続けている最中に、
フォアグラウンド `oha` で `GET /small` の RPS・p50・p95・p99 を計測する（加えて
`/large` 自体の RPS・p99 も比較し、オフロード自体のディスパッチコストによる劣化の
有無を確認する）。

### 実行手順

```bash
# 動作確認用の短縮スモーク（配線確認）
RUNS=3 DURATION=3s CONNECTIONS=16 bash benches/compression-e2e-bench.sh

# 本計測（専有実行枠、既定 RUNS=5 DURATION=15s）
bash benches/compression-e2e-exclusive.sh
```

`compression-e2e-exclusive.sh` は `bench-accept-exclusive.sh` と同型の専有実行枠
（flock 相互排他・静穏確認・環境スナップショット）を使う。**専有ロック取得後・
静穏確認前**に `compression_e2e_bench` example をビルドする（イシュー #260 PR #268
レビュー指摘 "Pre-lock build breaks exclusivity" の再発防止、`bench-accept-exclusive.sh`
と同一順序規約）。`FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE`（既定 2）は専有ロック
取得不能・ビルド失敗・静穏未達を表す BLOCKED（PASS へ丸めない）。**本スクリプトは
`bench-accept.sh` と異なり PASS/FAIL の閾値判定を持たない**（比較計測であり
受け入れテストではないため）。実測値の判定（しきい値 64 KiB 維持 or 見直し要）は
`benches/reports/issue473-compression-e2e.md` へ人間可読な形で記録する。

### 専用パラメータ（env で上書き可能）

| 変数 | 既定値 | 意味 |
|------|-------|------|
| `LARGE_CONNECTIONS` | `32` | `/large` へのバックグラウンド負荷の同時接続数（`CONNECTIONS`（`/small` 側、既定 128）とは独立） |
| `LARGE_BODY_SIZE` | 未指定（example 側既定 262144 = 256 KiB） | `/large` の応答サイズ（バイト）。上限 16 MiB（example 側で構築時検証、誤設定による OOM 防止） |
| `BLOCKING_THRESHOLD`（example 直接起動時のみ） | 未指定（既定 64 KiB） | `compression_e2e_bench` example が受け取る `CompressionConfigBuilder::blocking_threshold`。10 進整数または `max`（`usize::MAX`）。`compression-e2e-bench.sh` は内部で構成 A/B を自動的に切り替えるため、通常は利用者が直接指定する必要はない |

### 週次 CI（bench-schedule.yml）への不採用

本計測は週次 CI へ組み込まない。理由:

- `bench-schedule.yml` の worst-case 予算は既に大きく（専有ロック待ち・静穏待機の
  再試行・ビルド・計測を含む）、E2E 圧縮計測（2 構成 × RUNS 回 × 混在負荷）の追加は
  self-hosted runner の負荷抑制方針（`.claude/rules/ci.md`）と衝突する
- compression は opt-in feature であり、しきい値は
  `CompressionConfigBuilder::blocking_threshold` で利用者が調整可能。コア性能
  （REQ-1/NFR-1）のような常時監視対象の要件基準ではない
- 本節の再現手順により、`crates/plugin-compression` / `crates/core` の
  `finalize_response` 経路に変更が入った際は手動再実行で退行確認できる

詳細な実測結果・しきい値判定は `benches/reports/issue473-compression-e2e.md`・
`docs/design/plugin-boundary.md` 5.10.7 節「E2E 検証（イシュー #473）」小節を参照。

## microbench.sh — 決定的マイクロベンチ（イシュー #615）

実時間ベンチ（本 README の他スクリプト）はホステッドランナー上でも VM 個体差・
共有テナンシーのノイズを受け、微小な性能退行（per-request alloc 削減級）は測定
分解能未満になりうる（`docs/design/bench-hosted-runner.md` 参照）。本スクリプトは
`benches/microbench/`（standalone crate、`crates/http/fuzz` と同パターンで root
workspace から exclude 済み）をビルド・実行し、`parse_request_head` →
`Router::dispatch` → `Response::serialize` の同期・決定的パスに対する
per-request のヒープアロケーション回数・バイト数を計測する。ノイズに依存しない
1 回実行・しきい値ゼロのラチェット比較（`scripts/unsafe-triage.sh` と同型）で
退行を fail-closed に検知する。

対象は実時間ベンチと同一の 4 シナリオ（`GET /health`・`GET /hello/{name}`・
`GET /users/{id}`・`POST /echo`）。`crates/core` の接続受理・tokio ランタイム
経由の非同期処理はスケジューリング起因で alloc 数が非決定になりうるため対象外
（既知の限界、`docs/design/deterministic-microbench.md` 参照）。

### 実行方法

```bash
# 計測結果をベースライン（benches/microbench/baseline.json）と比較する（CI と同一挙動）
bash benches/microbench.sh --check

# 計測結果のみを JSON で確認する（比較なし）
bash benches/microbench.sh

# ベースラインを現在の計測値で更新する（レビュー承認前提。増加を許容する場合のみ使う）
bash benches/microbench.sh --update-baseline
```

### ベースライン更新が必要になるケース

- 意図した性能改善で alloc 回数・バイト数が**減少**した場合（ラチェットの
  縮小、`--update-baseline` で明示更新を推奨）
- rustc の stable 更新で std 内部の alloc 特性が変わり、コード変更なしに
  計測値がずれた場合（`baseline.json` の `rustc_version` で toolchain 起因か
  判別する。退行ではなく toolchain 起因と確認できた場合のみ理由を明記して更新する）
- 意図せず alloc 回数・バイト数が**増加**した場合は退行であり、ベースライン
  更新ではなく実装側の原因調査・修正で対処する（fail-closed、ラチェットの
  趣旨に反するため安易な更新は避ける）

CI（`.github/workflows/ci.yml` の `microbench` ジョブ）は PR/push ごとに
`bash benches/microbench.sh --check` を実行し、`ci-complete` の判定対象に
含まれる。

## webrtc-dc-churn.sh — 拒否データチャネルの開閉と RSS（イシュー #887）

`WebRtcConfig::with_max_data_channels_per_connection`（#877）は同時に開いている本数だけを
数える。1 接続で「開く → 拒否される → 閉じる」を大量に繰り返したときに、webrtc 0.21 / rtc
内部の状態が溜まらずプロセス RSS が有界に収まるかを確かめる、DoS 観点の長時間計測。
**PASS/FAIL 判定は持たない情報提供用**で、長時間かつ環境依存のため CI には組み込まない
（CI では `crates/plugin-webrtc/tests/webrtc_datachannel.rs` の短時間回帰テストが枠の漏れと
接続維持だけを見る）。結果は `benches/reports/issue887-webrtc-dc-churn.md`。

```bash
# 前景実行（動作確認向け、短縮例）
DURATION_SEC=30 POST_CLOSE_IDLE_SEC=10 bash benches/webrtc-dc-churn.sh

# 長時間実行は切り離して起動し、完了を有界に待つ（--wait は最長 SEC 秒で戻る）
DURATION_SEC=900 bash benches/webrtc-dc-churn.sh --detach   # OUT_DIR=... を表示
bash benches/webrtc-dc-churn.sh --wait <OUT_DIR> 540
```

環境変数は `OUT_DIR`・`SAMPLE_INTERVAL_SEC`（既定 5）・`IDLE_SEC`（server の同時チャネル数上限は 1 固定）と、
client 役へ渡る `DURATION_SEC`・`CONCURRENCY`・`LABEL_BYTES`・`REPORT_INTERVAL_SEC`・
`CLOSE_PC_AT_END`・`POST_CLOSE_IDLE_SEC`（既定値は example の doc 参照）。出力先に
`rss.csv`・`client.csv`・`summary.txt`・`done` を書く（前回成果物が残る `OUT_DIR` は拒否する）。

## ノイズ管理と環境マニフェスト（イシュー #1078）

計測値のばらつきを抑える固定手順と、計測時の環境を数値と紐付ける記録。

### 環境マニフェスト（`lib/env-manifest.sh`）

```bash
bash benches/lib/env-manifest.sh --nic eth0 --lock benches/refs/actix-ref/Cargo.lock | jq .
```

- 読み取り専用・sudo 不要。`jq` が必須（無ければ exit 2）
- 各葉は `{"status":"ok","value":...}` か `{"status":"unavailable","reason":"..."}`。権限不足・
  Linux 以外・コマンドなし・未対応カーネルでも項目を落とさず理由を残し、exit 0 で終わる。
  取得不可の総数は `unavailable_count`
- 項目: `host`（kernel・microcode・仮想化）、`cpu_power`（governor・turbo・C-state・SMT）、
  `irq_numa`（irqbalance・NIC の IRQ 配置・NUMA・プロセスの CPU/メモリ許可）、`limits`（fd 上限・
  somaxconn・ephemeral port・conntrack 等）、`nic`、`sysctl`（許可リストのみ）、`build`、`tools`
- 入れない情報: hostname・ユーザー名・環境変数・IP・MAC・PCI アドレス・シリアル（生データ公開のため）
- セルフテスト: `bash scripts/tests/run-env-manifest-tests.sh`（CI の actionlint ジョブで実行）

### 固定の適用と復元（`noise-controls.sh`）

```bash
bash benches/noise-controls.sh --dry-run --nic eth0 --irq-cores 2-3   # 予定のみ表示
sudo bash benches/noise-controls.sh --apply --state-file /root/noise.state --nic eth0 --irq-cores 2-3
sudo bash benches/noise-controls.sh --restore --state-file /root/noise.state
```

- 適用: governor=performance、turbo 無効、C-state（state2 以降）無効、`--smt off` 時のみ SMT 無効、
  irqbalance 停止、NIC の IRQ を指定コアへ固定、sysctl（somaxconn・port range・nr_open・file-max・
  conntrack）。いずれも揮発性で再起動で戻る。変更前の値は状態ファイルへ保存される
- カーネル引数（`intel_idle.max_cstate=1` `processor.max_cstate=1` 等）は手動で設定する
- プロセス単位の固定（適用対象外）: `noise-controls.sh --numa-node 0 --print-exec-prefix` が
  `ulimit -n N && numactl --cpunodebind=0 --membind=0 --` を出す。サーバ・負荷生成の起動時に前置する
- 適用の前後で `env-manifest.sh` を採り、結果 JSON と一緒に保存する

## 開ループ・pipelining 計測（イシュー #1084）

ツール選定は `docs/design/bench-load-tools.md`、A/A と CO 実証の結果は
`benches/reports/issue1084-load-tool-aa.md`。

```bash
cargo build --release --bin axum-ref
RATES=2000,5000 RUNS=3 DURATION=5s ./benches/bench-open-loop.sh   # 到着率を直接指定
M1_RPS=20000 ./benches/bench-open-loop.sh                          # M1 の 50/70/90% を自動展開
MODE=aa ./benches/bench-open-loop.sh                               # 同一バイナリの A/A
CO_CHECK=1 DURATION=10s ./benches/bench-open-loop.sh               # CO 補正の有無を比較
./benches/bench-pipeline.sh                                        # 要 wrk（自動導入はしない）
```

- 終了コード: 0 正常 / 1 エラー / 2 引数・前提エラー / 3 到着率未達（生成機律速の疑い）。
- 主な env: `RATES` / `M1_RPS` / `LOAD_FRACTIONS`（0.5,0.7,0.9） / `DURATION`（15s） / `WARMUP`（3s） /
  `CONNECTIONS`（128） / `RUNS`（3 以上） / `TARGET_BIN` / `TARGET_HOST` / `TARGET_PORT` / `ENDPOINT`（/health） /
  `RAW_DIR` / `RESULT_JSON` / `AA_PAIRS`（6） / `AA_RATE` / `AA_FRACTION`（0.5） / `CO_RATE` /
  `CO_CONNECTIONS`（8） / `STOP_SECS`（1）。
- `TARGET_HOST` はループバックのみ受け付ける。計測の判定は持たない雛形で、結果 JSON は
  スキーマ v1 のフィールド名に寄せている（スキーマでの検証は未接続）。
- 純粋なロジックのセルフテスト: `bash scripts/tests/run-bench-open-loop-tests.sh`（CI の `unsafe-triage` ジョブでも実行）。

## 結果 JSON スキーマ v1（イシュー #1079）

今後のハーネスが出す結果の正本は JSON とし、数値が環境・設定から切り離されないようにする。
md レポートは JSON から生成し、手で数値を書き写さない（md 生成器は各ハーネス側で持つ）。
既存の `RESULT_JSON`（`bench-http.sh` 等）と probe-null の `result.json` は対象外で、互換も移行もしない。

- スキーマ: `benches/schema/bench-result-v1.schema.json`（JSON Schema draft 2020-12。参照はローカルの `#/$defs` のみ）
- サンプル: `benches/schema/examples/v1/`（`full-saturated.json`・`m1-unsaturated.json`・`m1-unmeasurable.json`）。値は架空（run label は `example`）
- 検証: `bash benches/validate-result.sh <result.json>...`（0 妥当 / 1 不正 / 2 前提・使い方の誤り）
- 前提: `python3` と `jsonschema==4.26.0`（`python3 -m pip install --user "jsonschema==4.26.0"`。自動導入はしない）。入力は 2 MiB まで
- セルフテスト: `bash scripts/tests/run-bench-result-schema-tests.sh`（手動実行）

### 内容

| 項目 | 内容 |
|------|------|
| `run` / `harness` | run ID・UTC 時刻・commit・dirty・負荷ツール |
| `environment` | 環境マニフェスト（kernel・microcode・cpu_model・governor・turbo・cstate・smt・nic・numa・sysctl・rustc・tool_versions）。取得不可は理由付き |
| `targets[]` | 設定ダンプ: `Cargo.lock` の sha256・ビルド設定・feature・有効な全上限・golden 一致・応答ヘッダ |
| `cases[]` | 指標 `M1`/`M1p`/`M2`/`M3`/`M4`/`M5`、軸（応答サイズ・接続寿命）、負荷モデル、飽和判定、接続数 sweep、HDR 要約、perf stat、主要値 `result`、生データ参照 |

- 取得不可の値は黙って欠落させず `{"unavailable": {"reason": "..."}}` で書く（`cases[].latency`・`perf_stat` も同様で、`null` は許さない）
- 未知のキーは打ち間違い検出のため拒否する（開いた map は `environment`・`limits`・`perf_stat.counters`・`sysctl`・`tool_versions`）
- 実ホスト名・IP・ユーザー名・ホームのパス・環境変数の丸ごとのダンプは JSON にも生データ名にも入れない

### 飽和の表現

`saturation.conditions` は 4 条件（`server_cpu` ≥・`rps_growth` <・`loadgen_cpu` <・`errors` =）で、
使った閾値を `threshold` にデータとして記録する（閾値の確定・変更でスキーマの版は上がらない）。
`met` が `value`/`threshold`/`op` と食い違う場合は検証が失敗する。

- `saturated`: 4 条件すべて `met: true`
- `unsaturated`: 未達の条件を `unsaturated_reasons` に列挙し、`result` は `null`（主要な数値を出さない）。頭打ちの `sweep` を残す
- `not_applicable`: `M1p`（基準は M1 から導出。負荷は `load.model=open` と `rate_rps` が必須）・`M3`・`M4` だけに許す。`M1`・`M2`・`M5` は不可
- 条件の `value` が取得不可なら `null` + `unavailable_reason` とし、`met: false`（未飽和）になる

### 生データの置き場と命名規則

- git に入れる: 結果 JSON と、そこから生成した md のみ。`benches/reports/<topic>-<YYYYMMDD>.{json,md}`（同 stem）。1 ファイル 1 MiB 以下を目安にし、HDR は要約だけをインラインに書く
- git に入れない: `benches/out/<run-id>/`（`.gitignore` 済み）。run-id は `<UTC YYYYMMDDTHHMMSSZ>-<commit SHA 先頭 12 桁>-<label>`（label は `[a-z0-9-]{1,40}`）
  - 中身: `result.json`・`raw/<case-id>/{hdr-<n>.hlog,perf-stat-<n>.csv,loadgen-<n>.json,server-<n>.log}`・`env-manifest.json`
- JSON の `raw[].path` は run ディレクトリからの相対パスで、`sha256`・`bytes` と対にする（絶対パス・`..` は拒否）
- 任意の `run.raw_archive`（`<run-id>.tar.gz` + sha256）で保管先を記録できる。大きな tar.gz の外部保管先は未確定（人間判断待ち。結果履歴の保存先は #1171 と合わせて決める）。git に入れてよい生データの扱いは「再現手順と公開物」節

### 版の更新ルール

版は `major.minor`。スキーマは major ごとに 1 ファイル（`bench-result-v<major>.schema.json`）で、
major を上げたら新ファイルを足し、旧ファイルは過去の結果の検証用に残す。検証器は `schema_version`
の major でファイルを選び、未知の major・minor は失敗にする（fail-closed）。

- minor: 既存の妥当な文書が新スキーマでも妥当なままの変更（任意項目の追加・enum 値の追加・制約の緩和）。同じファイルを編集し `schema_version` の enum に値を足す
- major: 既存の妥当な文書が不正になる、または意味が変わる変更（項目の削除・改名・任意から必須・型や enum の縮小・単位や飽和条件の構成の変更）
- 閾値の数値の変更はデータであり版を上げない

| 版 | 内容 |
|----|------|
| 1.0 | 初版（イシュー #1079） |

## aa-mde.sh — A/A による MDE（イシュー #1073）

同一の `core-bench` を A/B の 2 系統として、毎回サーバを再起動する独立セッションを交互順（シード付き）で測る。
`spikes/probe-null/run-probe.sh` を 1 セッション 1 呼び出しで使い（ワーカ 1・2 × 接続 256）、解析は `lib/aa_mde.py`（標準ライブラリのみ）。

```bash
cargo build --release --example core-bench -p fandhe-backend-core
bash benches/aa-mde.sh run --run-dir benches/out/aa-mde/<UTC> --sessions-per-arm 20 --seed 1 --max-sessions 16
bash benches/aa-mde.sh resume --run-dir benches/out/aa-mde/<UTC> --max-sessions 16   # 全件まで繰り返す
bash benches/aa-mde.sh extend --run-dir benches/out/aa-mde/<UTC> --sessions-per-arm 40     # 増測。続きは resume
bash benches/aa-mde.sh analyze --run-dir benches/out/aa-mde/<UTC> --out benches/reports/issue1073-aa-mde.json
bash benches/aa-mde.sh render --input benches/reports/issue1073-aa-mde.json >benches/reports/issue1073-aa-mde.md
```

- 静穏確認は毎セッション直前に必ず通す。未達は BLOCKED（exit 2）で、resume で続きから再開する。
- 停止則は N=20→60（10 刻み）で、主指標の T <= 5% または MDE の縮み 10% 未満で確定する（暫定）。
- 結果 JSON は独自の `aa-mde/v1` で、結果 JSON スキーマ v1 の対象外（probe-null の `result.json` と同じ扱い）。
- 同一機・同一物理ノードの限界はレポートに記載する。セルフテスト: `bash scripts/tests/run-bench-aa-mde-tests.sh`

### 2 台構成の A/A（イシュー #1090）

3 系統（A・A2=A のコピー・B=配置 seed 違いの別ビルド）を、サーバ VM と生成機 VM に分けて測る。実測は未実施（ハーネスのみ。`benches/reports/issue1090-aa-mde-2host.md`）。

```bash
bash benches/aa-mde.sh build-arms --out-dir <D> --layout-seeds 1,2          # lld 必須。条件未達は止まる
bash benches/aa-mde.sh serve ...   # サーバ VM（--nonce 必須で drive と同値を HELLO で照合。制御ポートはプライベート IPv4 のみ。run.sh の BENCH_SERVER_CMD から）
bash benches/aa-mde.sh drive ...   # 生成機 VM（--nonce 必須、--tool closed|open|pipeline、開ループは --open-rate 必須、--duration は 300 秒以下）
bash benches/aa-mde.sh assemble --client-out client.out --server-log server.log --run-dir <R>
bash benches/aa-mde.sh analyze --run-dir <R> --out <json>   # meta の topology=two-host なら aa-mde/v2
```

- 解析は `lib/aa_mde_v2.py`。T = 3 x max(MDE_同一, MDE_別ビルド, |d_別ビルド|) を (b) 偽陽性率 5% 以下になるまで 0.5% ずつ上げ、上限 3 倍で「判定不能」。
- 生成機律速（loadgen busy 70% 以上）・開ループの未達（達成率 98% 未満）は除外し、件数を記録する。
- セルフテスト: `bash scripts/tests/run-bench-aa-mde-2host-tests.sh`（手動専用）

## loadgen-ceiling.sh — 負荷生成機の天井較正（イシュー #1089）

サーバ側で probe-epoll（固定応答、ワーカ 1・2・4・nproc を別ポートで同時起動）を動かし、生成機の oha で
接続数掃引（閉ループ）と到着率の段階（開ループ）を測る。サーバ全コア 95% 以上・生成機 CPU 70% 未満が
同時に成り立つ点があるかで、生成機の余裕を判定する。手順・状態は `benches/reports/issue1089-loadgen-ceiling.md`。

```bash
BENCH_SERVER_CMD='bash benches/loadgen-ceiling.sh server' \
  bash benches/infra/run.sh run -- bash benches/loadgen-ceiling.sh client --install-oha
bash benches/loadgen-ceiling.sh assemble --run-dir benches/out/infra/<run-id> --out benches/reports/loadgen-ceiling-<YYYYMMDD>.json
bash benches/loadgen-ceiling.sh render --input benches/reports/loadgen-ceiling-<YYYYMMDD>.json > benches/reports/loadgen-ceiling-<YYYYMMDD>.md
```

- 両 VM が `LGC-*` 行を標準出力に出し、`assemble` が時刻窓で突き合わせる（`run.sh` は無変更）。
- 接続先・bind はプライベート IPv4 のみ。結果に IP・ホスト名・ホームのパスが混ざると出力しない（fail-closed）。
- `--install-oha` は使い捨て VM 専用の明示 opt-in（oha 1.14.0 を `--locked` で導入）。手元・CI では自動導入しない。
- 環境変数（client）: `CONNS_LIST` `DURATION` `WARMUP` `RUNS` `WORKERS_LIST`（server の `--workers-list` と同じ集合にする。assemble が不一致を拒否） `PORT_BASE` `OPEN_CONNS` `RATE_START` `MAX_STAGES`
- 終了コード: 0 成功 / 1 実行失敗・結果不正 / 2 前提・入力の誤り
- セルフテスト: `bash scripts/tests/run-bench-loadgen-ceiling-tests.sh`

## bench-reject.sh — M5 拒否経路（イシュー #1086）

性能改善計画 v4 の指標 M5（拒否経路の RPS とリクエストあたり CPU）を計測し、結果 JSON スキーマ v1 で出す。
拒否が正常応答より安いほど、攻撃を受けたときの余力が大きい。2 台構成での本計測・ベースライン採取は #1089〜#1091 の担当で、
本ハーネスは単一機でも動くが、**コア分割なしの単一機の数値は未飽和になり、主張には使えない**。

- 計測対象: `benches/reject/`（standalone crate、`publish = false`）の `reject-server`。テスト用 `RequestGate` と `GET /health` ハンドラだけを登録する。テスト用ゲートはこの crate にだけ置き、公開クレートへは入れない
- 負荷: 同 crate の `reject-load`（生ソケットの閉ループ）。oha は不正バイト列や、ボディなしの過大 `Content-Length` を送れないため、全経路で同じツールを使うために自前とした
- 経路（`resultM5.path` の 6 値）と接続寿命

| 経路 | リクエスト | 期待 | 接続寿命 |
|---|---|---|---|
| `gate_401` / `gate_403` / `gate_429` | `GET /reject/{401,403,429}`（429 は `Retry-After`、401 は `WWW-Authenticate` 付き） | 401 / 403 / 429 | keep_alive |
| `not_found_404` | `GET /not-found` | 404 | keep_alive |
| `payload_too_large_413` | `POST /health` + `Content-Length: 1073741824`（ボディなし。`MAX_BODY_BYTES` 超過をボディ読み前に拒否） | 413 | reconnect_each（`Connection: close` の一発応答） |
| `malformed_400` | ヘッダ行にコロンがない要求 | 400 | reconnect_each（同上） |

- 比の分母: `healthy`（`GET /health` → 200）。ゲートを登録した構成での計測で、M1 の主張には使わない。gate・404 は keep_alive の正常と、413・400 は reconnect_each の正常と比べる。`ratio_vs_healthy` は **拒否 RPS ÷ 正常 RPS**
- 期待外のステータスは `non_2xx` に数え（M5 では「期待ステータスと異なる応答数」と読む）、飽和判定の `errors` 条件に入る。keep_alive でサーバが 1 接続あたり 1,000 要求の上限で `Connection: close` を返すのは正常な張り直しで、エラーにしない
- 使い方: `bash benches/bench-reject.sh`（`QUICK=1` で短縮）。出力は `benches/out/<run-id>/`（`result.json`・`summary.json`・`report.md`・`raw/`）。`summary.json` は未飽和でも rps・CPU/req・RPS 比・CPU 比を参考値として持つ（スキーマ外）。`result.json` は未飽和の主要値を `null` にする（スキーマどおり）
- 環境変数: `PATHS`・`RUNS`（3）・`DURATION_S`（15）・`WARMUP_S`（5）・`CONNECTIONS_SWEEP`（`64 128 256`、2 点以上が必須）・`SERVER_CPUS`・`LOADGEN_CPUS`（Linux の taskset 用 CPU リスト）・`SAT_SERVER_CPU_PCT`（95）・`SAT_RPS_GROWTH_PCT`（2）・`SAT_LOADGEN_CPU_PCT`（70）・`EXCLUSIVE=1`（専有ロック）・`SKIP_BUILD=1`・`TARGET_HOST`/`TARGET_PORT`
- 安全: 負荷は自分で起動した loopback のサーバにだけ向ける。`TARGET_HOST` は loopback のリテラル IP のみで、`TARGET_URL` は受け付けない。ポートが使用中なら中止する。無効化手段はない
- 終了コード: 0 成功 / 1 実行失敗・結果 JSON が不正 / 2 使い方・ガード違反

### CPU の求め方と既知の限界

- CPU/req [µs] = サーバ pid の `utime+stime` の増分 ÷ `CLK_TCK` ÷ 完了数。Linux の `/proc` のみ。割り込み文脈で処理された softirq の時間が含まれるかは、カーネルの IRQ 時間計上（`CONFIG_IRQ_TIME_ACCOUNTING`。x86 では `tsc=noirqtime` や TSC 不安定でも実行時に無効になりうる）で変わる。無効なら tick 時に動いていたプロセスの stime に入るため含みうる。有効なら含まない。ksoftirqd で処理された分はどちらでも含まない。#1107 の診断（カーネル 7.0.0-1021-gcp）では含んでいた（CPU/req × RPS がコアの softirq 込みの busy とほぼ一致。[レポート](reports/issue1107-s3-m5-reconnect-diag.md) 2.5 節）。loopback では受信処理（NET_RX）が送信側の CPU で走るため、含まれた softirq には相手（負荷生成）の受信処理の一部が入る。確かめるには、専有コア（`SERVER_CPUS` 指定）で CPU/req × RPS を `server_cpu` と比べる（ほぼ一致すれば含んでいる）。計上の設定は `environment.irq_time_accounting` に記録する
- `server_cpu` 条件は `SERVER_CPUS` を指定したときだけ、そのコア群の `/proc/stat` から求める。`loadgen_cpu` は `LOADGEN_CPUS` 指定時に、負荷クライアントの `/proc/self/stat` から求める。未指定・非 Linux では値を `null`（理由付き）とし、未飽和になる。`sweep` の該当列は 0 になる（スキーマが数値を要求するため。判定は `conditions` を参照）
- 正常側だけが未飽和でも、M5 側が飽和していれば比は出す。その場合は `harness.args.ratio_reference_saturated_all=false` で、`report.md` に「参考」と出る
- macOS では CPU 系がすべて取得不可になり、RPS だけが出る。`reconnect_each` は一時ポートと TIME_WAIT で律速・エラー化しやすい（Linux でも `ip_local_port_range` と `tcp_tw_reuse` を `environment.sysctl` に記録する）
- `environment.irq_time_accounting`（スキーマ外の追加キー）は `CONFIG_IRQ_TIME_ACCOUNTING` と `tsc=noirqtime` の有無を 1 行で記録する。config を読めない環境では「不明」、何も読めなければ理由付きの取得不可
- `environment` の microcode・turbo・cstate・nic・numa は env-manifest（#1078）が未導入のため取得不可。`limits_golden` は #1087 が未導入のため `not_applicable`
- `latency`・`perf_stat` は M5 の対象外で、理由付きの `unavailable`

### セルフテスト

`bash scripts/tests/run-bench-reject-tests.sh`（CI の `unsafe-triage` ジョブでも実行。計測もビルドも不要）。スタブ入力から `result.json` を作り、スキーマ検証・飽和/未飽和・CPU 取得不可・分母未飽和・ガードを確かめる。standalone crate のテストは `cargo test --manifest-path benches/reject/Cargo.toml`。

## bench-linger-probe.sh — 閉じる前の探り読みの影響（イシュー #1495）

#1421 で、サーバが正常応答の後に接続を閉じるとき、待たない探り読み（最大 2 回の 1 バイト read と 1 回の `yield_now`）が入った。この費用を、接続を毎回張り直す負荷で測る。**手動専用**（CI・schedule には配線しない）。負荷は自分で起動したループバックのサーバだけに向ける。

- 計測対象: `benches/linger-probe/`（standalone crate、`publish = false`）。`LINGER_PROBE=on` は既定の設定、`off` は `Server::linger_timeout(Duration::ZERO)`。同じバイナリを環境変数で切り替える。値が不正なら終了コード 2。`core-bench` には切替を足さない（`setter-check` と公開物の検査の対象外にするため）
- 負荷: `oha --disable-keepalive`。サーバが閉じる経路を保証するため、形を 2 つにする。`close11` は HTTP/1.1 + `Connection: close`、`http10` は `--http-version 1.0`。窓ごとに curl で 200 と `connection: close` を確かめる
- 腕と順序: `on-a`・`off`・`on-b`。`on-b` は `on-a` と同じ設定の A/A 番兵。ペアごとに順を 3 通りで巡回させる
- 窓は件数で区切る（`REQS`）。時間で区切ると一時ポートが尽きて `EADDRNOTAVAIL` になるため、窓の間に TIME_WAIT が抜けるまで待つ。`DRAIN_MAX` 秒たっても `DRAIN_THRESHOLD` 以下に減らなければ、その窓は測らず invalid（理由 `drain: ...`）として残す（TIME_WAIT を数えられない環境では `DRAIN_FALLBACK_SECS` 秒の固定待ちにし、待ち終えたものとして扱う。固定待ちの `sleep` が失敗したら、その窓も測らず invalid（理由 `drain: fixed wait failed (sleep <秒>, exit N)`）として残す）。待ちの終わり方は invalid でない窓にも `drain_wait`（`how` が `count`＝件数で待った・`fixed`＝固定待ち・`fixed_failed`＝固定待ちの失敗・`timeout`＝打ち切り、`waited_secs`・`time_wait_left`・`threshold`）として残し、窓の開始時刻（`started_at`）とウォームアップの結果（`warmup` の `requests`・`errors`。有効判定には使わない。oha の出力は窓ごとに `<ペア>-<腕>.warmup.json` として残す）も残す。サーバの起動確認・smoke・ウォームアップ・oha の失敗、起動したサーバの終了（bind の失敗などで別のプロセスが答えた場合。段階 `server check`）やシグナル（HUP・INT・TERM）で窓の途中に止まったら、その窓を invalid（理由 `aborted: <段階> failed (exit N)` または `aborted: signal <名前> during <段階>`）として 1 回だけ残し、run は非 0（失敗は 1、シグナルは 129・130・143）で終わる。その run で測った窓が 1 件以上あり、1 件も有効にならなければ（以前の run の有効な窓が残っていても）、窓を invalid で残したまま終了コード 4 で終わる。全窓を飛ばした run は 0。再開時は既存の invalid と同じく測り直す。SIGKILL や電源断では記録できないが、その窓のファイルは残らないので再開時に測り直される。全応答が 200 で `errorDistribution` が空の窓だけを有効とし、外れた窓は理由つきで残す（捨てない）。窓の判定は `benches/lib/linger-probe-window.jq`。load1 が数値でなければ欠損（`null`）として記録する
- 判定: 有効ペアの `off/on-a` の比の中央値と 1 の差が、A/A の最大の乖離 W を超えたら `exceeds_noise`、超えなければ `within_noise`。有効ペアが 3 未満なら `inconclusive`。rps と p99 のそれぞれで判定する。全体（`overall`）の優先順位は `exceeds_noise`（1 セルでもあれば）> `inconclusive`（セルが 0 件、または inconclusive のセルがある）> `within_noise`。inconclusive のセル名は `overall` に関係なく `inconclusive_cells` に残し、1 つでもあれば終了コード 3
- 使い方: `build` → セルごとに `CELL=close11:16 OUT_DIR=<絶対パス> bash benches/bench-linger-probe.sh run`（1 セル 1 回の呼び出し。有効な窓は飛ばし、invalid の窓は測り直すので、打ち切られても再開できる。同じ `OUT_DIR` にセルを足してよい。記録と照合はセルごとで、セルの最初の run で `OUT_DIR/<形>-<接続数>/run-params.json` にバイナリの sha256・`CELL`・`TARGET_PORT` と `REQS`・`WARMUP_REQS`・`DRAIN_MAX`・`DRAIN_THRESHOLD`・`DRAIN_FALLBACK_SECS` を書き、そのセルに窓があるのに記録が一致しない（読めない・無い場合も）と終了コード 2 で止まるので、別の `OUT_DIR` を指定する。記録を `OUT_DIR` 直下に置いていた版の出力も、セルの記録が無いので終了コード 2 になる。セルの窓が 0 件なら記録を今回の条件で書き直す。`PAIRS` は窓の条件ではないので照合せず、ペアを足して再開できる）→ `summarize <OUT_DIR>`（窓が 1 件も無ければ終了コード 1 で、`summary.json` を上書きしない）。環境変数は スクリプト冒頭を参照
- パラメータの下限: `REQS` は 1 以上、`PAIRS` は 3 以上。`WARMUP_REQS`・`DRAIN_MAX`・`DRAIN_THRESHOLD`・`DRAIN_FALLBACK_SECS` は 0 以上で、0 はそれぞれ「ウォームアップしない」「待たずに 1 回だけ数え、閾値を超えていればその窓を測らない」「TIME_WAIT が 1 件も残らなくなるまで待つ」「固定待ちをしない」を表す。固定待ちをしないと前の窓の TIME_WAIT が残ったまま測るので、一時ポートが足りなくなると窓が invalid になりうる。範囲外の値と整数でない値は、`OUT_DIR` に何も作らず終了コード 2 で止まる
- macOS の注意: `kern.ipc.somaxconn` が 128 なので、同時接続数は 128 未満にする（run は実際の somaxconn を読み、同時接続数がそれ以上なら警告する）。sysctl は読むだけで変えない。CPU 固定はできない
- 環境記録（`env.jsonl`）: run の呼び出しごとに 1 行（`started_at`・`cell` つき）を足すので、再開やセルの追加で環境が変わっても各回の記録が残る。macOS は sysctl、Linux は `/proc`・`/etc/os-release` から取る。Linux の `tcp_msl_ms` は設定が無いので `n/a`。バイナリの sha256（`bin_sha256`）、TIME_WAIT の数え方（`time_wait_counter`: `ss`・`netstat`・`none`＝固定待ち）、計測パラメータ（`params`: `PAIRS`・`REQS` などに加え、固定待ちの秒数の出どころ `drain_fallback_source`、起動確認と smoke の上限・試行回数）も残す
- セルフテスト: `bash scripts/tests/run-bench-linger-probe-tests.sh`（窓の判定と集計の判定規則の fixture、セルごとの再開時の照合、環境記録の追記、計測の中断の記録（ウォームアップの失敗・サーバの終了を含む）、待ちの終わり方の記録、固定待ちの失敗、パラメータの下限、有効な窓が無い run の終了コード 4、usage の出力。`ci.yml` の unsafe-triage ジョブで回す。oha は偽物を使い、中断のケースは curl・netstat・ss とサーバも、固定待ちの失敗のケースは sleep も偽物にする）。crate のテストは `cargo test --manifest-path benches/linger-probe/Cargo.toml`
- 結果: `benches/reports/issue1495-linger-probe-short-lived.md`

## baseline-2host.sh — 全比較実装のベースライン（イシュー #1091）

計画 v4 Phase 0 の項 9。サーバ VM（c3-standard-8）と負荷生成 VM（c4-standard-16）の 2 台構成で、比較実装を同条件で測る。**手動専用**（CI・schedule には配線しない）。VM の作成・削除は `benches/infra/run.sh`。

- 対象: `fandhe`（`crates/core/examples/core-bench`）・`axum`（`crates/axum-ref`）・`hyper`（`benches/refs/hyper-ref`）・`actix`（`benches/refs/actix-ref`）。全て `bench-compare` プロファイル（LTO fat・codegen-units 1・panic unwind、#1080）でビルドする。選定理由と除外した実装は `benches/reports/issue1091-baseline.md`
- 軸: 応答サイズ 2（`GET /health` の 2 バイト = `plaintext_small`、`GET /bench/large` の約 3.5 KB の JSON + 追加ヘッダ 10 本 = `json_headers_kb`）x 接続寿命 2（`keep_alive`、毎回張り直し `reconnect_each` = oha の `--disable-keepalive`）。`/bench/large` は 4 実装とも同じ本文・同じヘッダで、起動時に実装間で一致（`/bench/large` は status・Content-Type・Content-Length・本文・追加ヘッダの名前と値、`/health` は status・Content-Length・本文、404・不正リクエストの status）を検査し、不一致なら計測せず中止する。結果は META に残し、`assemble` も全スライス通して再検査する
- サーバは 4 実装を別ポートで同時に起動し、`taskset` で同じ CPU 集合（既定 `1,2`。#1090 の A/A で T = 2.5% を求めた条件）に固定する。同時に動くのは 1 実装の負荷だけ
- M1: 接続数 64・128・256・512 の掃引。飽和 4 条件（固定 CPU の**最小コア** busy >= 95%、次の接続数への RPS の伸び < 3%、生成機 CPU < 70%、エラー 0）を満たした点だけ RPS と CPU/req を出す。CPU/req はサーバ VM の**マシン全体**（user+nice+sys+irq+softirq）を完了数で割る（計画 v4 4.1 節）。固定 CPU のみの値も併記する
- M1': 同じセルの評価点の RPS の 50%・70%・90% を到着率にした開ループ（oha `-q` + `--latency-correction`、接続 256）。スキーマ v1 は M1p の基準 M1 が飽和していることを要求するため、基準が未飽和のセルの開ループは `.ext.json` の `m1p_unsaturated_reference` にだけ残す
- perf: c3 は PMU が使えないため HW カウンタは取らない。固定 CPU の `/proc/stat`（user・sys・softirq・irq・steal・idle）と、評価点の追加 1 窓での `perf record -e cpu-clock`（サーバプロセスのみ。kernel 割合と上位シンボル）を残す
- M5: サーバ VM の loopback で `bench-reject.sh` を実装ごとに実行する（`REJECT_SERVER_BIN` に実装を exec する薄いラッパーを渡す）。4 実装で共通に測れる経路は `not_found_404` と `malformed_400` のみ。gate 401/403/429 と 413 は fandhe の `reject-server`（`fandhe-reject-server` 名）だけで測る（結果 JSON では `targets` に `fandhe-reject-server` を足し、M5 のケースと `.ext.json` の `m5_rows` に取り込む）（他実装には対応する拒否機構・既定の上限が無く、同じ条件にならないため）
- 設定ダンプ（AC8）: `build.json` に golden のハッシュ・`limits_golden` テストの結果・ビルド設定・Cargo.lock のハッシュを残す。fandhe は golden テストの通過と、`core-bench` の上限 setter（`listen_backlog` など）の引数が golden と同じ既定値であることで `matched` とする（判定は `baseline_2host.py` の `core_bench_limits_status`。`BENCH_LISTEN_BACKLOG` の serve 時の上書きは server META と照合し、既定と違えば `mismatched`。`core-bench` に `--print-limits` は無い）。参照実装は上流の既定のままで `not_applicable`
- サブコマンド: `build`（サーバ VM）・`serve`（サーバ VM、`BENCH_SERVER_CMD`）・`drive`（生成機、`run.sh measure` のクライアントコマンド、`--install-oha` で oha 1.15.0 を導入し `tcp_tw_reuse` と一時ポート範囲を設定）・`m5`（サーバ VM、`detach`）・`assemble`・`render`。出力は `BL-*` 行（`client-<n>.out`・`server-<n>.log`）で、`assemble` が結果 JSON（正本）と `.ext.json`（補助。スキーマ外）を作り、`validate-result.sh` で検証する
- 手順（VM の作成から削除まで）と結果は `benches/reports/issue1091-baseline.md`。生データ（`client-*.out`・`server-*.log`・環境マニフェスト・M5 の raw）は git に入れず、`run.raw_archive`（tar.gz の名前・sha256）で結果 JSON に記録する

## alloc-compare.sh — アロケータの比較（イシュー #1140）

計画 v4 の L6b。グローバルアロケータの選択肢の効果を M1（飽和時の RPS・CPU/req）と M3（p99・負荷時 RSS）で測り、依存側の unsafe 増分を記録する。**手動専用**（CI には配線しない）。結果と再現手順は `benches/reports/issue1140-allocator.md`。

- 計測用バイナリは `benches/refs/alloc-ref`（`benches/refs` の独立 workspace のメンバー）。`crates/core/examples/core-bench.rs` を `build.rs` が複製して取り込み、`#[global_allocator]` の 1 行だけを feature（`mimalloc` / `jemalloc`、なしがシステムアロケータの対照）で切り替える。公開クレート・root の `Cargo.lock` には何も足さない（推奨は「利用者が自分のバイナリで同じ 1 行を書く」形）
- 腕は 4 つ: `glibc`（対照）・`glibcaa`（同一バイナリの A/A 対、実行内のノイズ幅）・`mimalloc`・`jemalloc`。すべて同じ `Cargo.lock`・`bench-compare` プロファイルでビルドする
- ハーネスは #1091 の `baseline-2host.sh` を再利用する（`BL_IMPLS` で腕の名前を差し替え）。サーバは 4 腕を別ポートで同時起動し CPU 1,2 に固定、同時に負荷を受けるのは 1 腕だけ。**ラウンドごとにサーバを起動し直し**（RSS を他ラウンドの履歴から切り離す）、腕の順を入れ替える
- `alloc-compare.sh summarize --run-dir <dir>` が `client-<n>.out`・`server-<n>.log`（n = ラウンド）から比較表を出す。差は「同じラウンド内の glibc に対する比」の中央値。T = 2.5%（#1090）と A/A の差の大きい方より小さい差は「検出できない」とする
- **セッション方式**（#1321）: `alloc-compare.sh run <run-id> --out-dir <絶対パス> [--sessions N] --profile on` が、作成済みの VM 組で build → `drive-sessions` → 回収を回す。large-rc・c=256 を 4 腕とも毎回 RESTART する独立セッション（1 窓 10 秒・暖機 2 秒）で N 回（既定 40、`ALLOC_SESSIONS`。8 = 2 x 腕数の倍数でないと拒否）測り、順序は `round_order` で回転・反転する。遅い回が起動ごとに決まる型でも回ごとに引き直せる（1 プロセスを使い回す上の方式では引き直せない）。`--profile` のときは計測の前に `perf-setup`（`lib/perf-setup.sh`、`baseline-2host.sh build` と共通）で perf を準備し、serve と同じイベント・CPU 指定で 1 秒だけ試し採りして、採れなければ（未導入・権限不足など）止める。serve の寿命の上限（14400 秒）を超えるセッション数（採取ありは 88 超、なしは 184 超）はビルドの前に拒否する。生ログは `${out}/sessions/client-1.out`・`server-1.log`、プロファイルは `${out}/profile/large-rc.tar.gz`、来歴は `build-sha256.txt`。遅い回は `baseline-2host.sh profile-compare --client-out <client-1.out> --profile-tar <tar>` で腕ごとに出す（`summarize` は 1 ファイルを 1 ラウンドに畳むので参考）。`--dry-run` で計画だけ表示
- `alloc-unsafe.sh`: 「feature あり − なし」の依存差分について、`scripts/unsafe-triage.sh` と同じパターンの Rust の unsafe 箇所数・cargo geiger・同梱 C/C++ の行数を表にする（C 本体は Rust の unsafe 計数に入らない）
- オフライン検査: `scripts/tests/run-bench-baseline-tests.sh`

## adr1-judge.sh — ADR-1 の判定手順（イシュー #1237）

`docs/design/world-fastest-benchmark-definition.md`（ADR-1）8.1 節の判定手順を回す。**手動専用**（CI には配線しない）。結果・手順は `benches/reports/issue1237-adr1-judge.md`。

- 流れ: 事前のスイープ（fandhe・actix、c=64〜512、3 窓の中央値）で飽和 4 条件（P = c=256、Q = c=512）を確かめる → セルごとに fandhe・番兵 `fandhe-aa`（fandhe と byte 同一のコピー）・actix を交互の独立セッションで N 回ずつ測る（既定 N = 40、`ADR1_SESSIONS` で変更。毎回サーバを再起動、CPU 1,2 固定、c=256 固定、1 セッション 1 窓）→ 条件 1（固定 CPU の最小コア busy >= 95%）と条件 4（非 2xx・接続エラー 0）で除外 → セル・全体の判定
- 判定は fail-closed: 採用が系統あたり 20 未満（`unsaturated`）、T が判定不能（`mde_stale`）、判定に使う T（RPS・CPU/req の大きい方）が 5% を超えた（`t_too_wide`。比は参考として残す。ADR-1 10.1 節）、事前のスイープの欠落・fandhe 側の未飽和、生成機 CPU が 70% 以上のセッションが 1 つでもある（回全体で `loadgen_limit`）は PASS にしない。比較先の actix が未飽和のセルは対象外で、対象のセルが 0 なら BLOCKED。`--cells` で 4 セルの一部だけを測った回は、セル別の結果を残したまま全体を BLOCKED（`cells_not_measured`）にし、4 セルがそろうまで PASS にしない（FAIL は部分でも FAIL）。終了コードは 0 PASS / 1 FAIL / 2 BLOCKED / 4 入力不正
- 1 コマンド: `bash benches/adr1-judge.sh run <run-id> --out-dir <絶対パス>`（VM 組は作成済み、`BENCH_GCP_*`・`BENCH_GIT_REF`・`BENCH_INFRA_OUT_BASE` を設定。ビルド → スイープ → セル別セッション → 回収 → 判定。VM・Cloud NAT の作成と削除は `benches/infra/README.md` の手順で呼び出し側が行う。`--dry-run` で計画だけ表示）。生データは `--out-dir` に残し、リポジトリには入れない
- 診断用のスイープ（#1322）: `bash benches/adr1-judge.sh run <run-id> --out-dir <絶対パス> --sweep-only [--sweep-restart cell] [--sweep-profile on]` でスイープだけを測る（ビルドは `run` と同じ。セッション・判定はしない）。`--sweep-restart cell` は実装・セルごとに先に `RESTART` を送り（失敗は止める）、どのセルも先行セルの負荷を受けない新しいプロセスで測る（セル内の c=64→512・3 窓の順は既定と同じ）。`--sweep-profile on` は集計する閉ループの窓ごとに `PROFSTART`/`PROFSTOP` を送り（warmup・開ループは採らない。タグ `s<窓の通し番号>-<セル>`、POINT に `profiled`・`profile_tag`）、`<out-dir>/profile/sweep.tar.gz` と `profile/summary.json` へ回収する。窓ごとの比較は `profile-compare --profile-tar <各回の sweep.tar.gz> --client-out <各回の sweep/client-1.out>`（POINT の `profile_tag` の番号をセッション番号に使う。複数の回をまとめて比べるときは `--sweep-tag-base` を回ごとに 1000 ずつずらしてタグを重ねない）。最後に `preflight` の値を `<out-dir>/sweep-preflight.json` に残す。下位は `sweep-drive --restart cell --profile on`（`baseline_2host.py drive` の `--restart off|cell`・スイープの `--profile on`・`--profile-tag-base N`。`--profile on` は `--perf-secs 0` と、`--restart` は `--ws-hold 0` と併用、`ab`・環境変数 `BENCH_SESSION_PROFILE` だけの指定はセッション専用）。既定（どちらも無し）では制御語・`BL-*` 行・META のキーは 1 つも増えない
- 診断用のスイープの扱い（フェイルクローズ）: 再起動・採取ありのスイープは 8.1 節 手順 1 の事前のスイープではない。client META の `args` に `restart`・`profile` があると、`preflight` は値（`rps_by_conns`・`conditions`）を残したまま全エントリを `status=diagnostic`（元の判定は `measured_status`）にして終了コード 2、`judge` は全セルを BLOCKED（`diagnostic_sweep`）にする。`baseline-2host.sh assemble` は結果 JSON を作らない（`--sweep` の経路で区別できなくなるため）。`run` の判定の回の事前のスイープへは `--sweep-restart`・`--sweep-profile` を渡せない。`--resume` は回収済みのスイープの再起動・採取・タグの始まり（client META の `args`）を今回の要求と照合し（`adr1_judge.py sweep-check`）、違えば止めて新しい `--out-dir` を求める。採取の負荷は測っていないので、採取ありの値は採取なしの値と直接は比べない
- アリーナ数の診断（#1320）: `run ... --malloc-arena-max N`（1〜64、先頭 0 なし。不正値・`--sweep-only` との併用は終了コード 2）は、セッションの `serve --malloc-arena-max` を通じてサーバの子プロセスにだけ `MALLOC_ARENA_MAX` を渡す（serve 自身・perf・生成機・スイープには渡さない）。server META の `malloc_arena_max`（設定時だけ）に残り、`judge` は `environment.malloc_arena_max`（値か `unset`）を残して全体を BLOCKED（`malloc_arena_max_set`。セルの値は残す）、スライス間の混在は終了コード 4。値ありのスイープは `diagnostic`、`assemble` は結果 JSON にしない。`--resume` はセルの server ログの記録値を要求と照合する（`adr1_judge.py arena-check`）
- 手元での再判定: `bash benches/adr1-judge.sh judge --sweep-dir <スイープの生ログ> --run-dir <セッションの生ログ> --out <JSON>`（`--sweep-dir` の代わりに `baseline-2host.sh assemble` の結果 JSON を `--sweep` で渡せる）、`render --input <JSON>` で md
- セッションモードは `baseline_2host.py` の `serve`（制御語 `RESTART <実装>`）・`drive --sessions N`（`--conns` 1 点）。T は番兵と fandhe の A/A から `aa_mde_v2.py` の規則（B なし）で、RPS・CPU/req（マシン全体）それぞれ求め、大きい方を目標の比較に使う。CPU/req は窓の両端 1 秒を削ったマシン全体の busy から求める
- 結果 JSON（`adr1-judge/v1`）: `overall`（判定・理由コード・対象外のセル）、`cells[]`（判定・理由コード・系統別の採用数と除外の理由・生値・T・比と区間）、`preflight`（4 条件の値）、`sessions`（全セッションの値）、`raw`（生ログの sha256）
- オフライン検査: `scripts/tests/run-bench-baseline-tests.sh`（`test_bench_adr1_judge.py`・`test_bench_adr1_resume.py`・`test_bench_adr1_perf.py`）

## セッション別プロファイル（`--profile`、イシュー #1311）

セッションモード（`serve` の `RESTART`・`drive --sessions`）の計測窓の間だけ、サーバの perf プロファイルと VM の指標を採る。**既定は無効**で、無効時は `BL-*` 行・META・POINT のキー・制御語が 1 つも増えない。診断用（#1292 の遅い回と速い回の差の切り分け）で、採取ありの回は `adr1-judge.sh` が PASS にしない（`BLOCKED`、理由コード `profiled_sessions`）。

- 有効化: サーバは `serve --profile [--profile-dir D] [--profile-freq 1〜4999（既定 499）] [--profile-callgraph fp|dwarf]`、クライアントは `drive --profile on|ab`（環境変数 `BENCH_SESSION_PROFILE` でも可。`--sessions` と併用。スイープの採取は `adr1-judge.sh` 節の「診断用のスイープ」）。`adr1-judge.sh run` と `commit-compare.sh run` は `--profile on|ab` で両方へ渡し、セルごとに畳んで `<out-dir>/profile/<セル>.tar.gz`（commit-compare は `sessions.tar.gz`）へ回収し（sha256 を照合）、`profile/summary.json` を作る。`ab` は系統ごとの k 番目のセッションが偶数のときだけ採取し、`session_profile.py summary` が採取あり・なしの RPS 中央値比（90% ブートストラップ、片側 5 件未満は `insufficient`）を出す。セッション数は 2 x 腕数（回転と反転の 1 周期）の倍数を勧める（腕数が偶数のとき、採取の有無が測定位置と重なり、周期の倍数でないと位置効果が採取あり・なしの比に混ざる）。`commit-compare.sh` の `commit-compare.json` は採取ありのセッションがあると `profiled_sessions` と `warnings` を持ち、その比は採取の影響を含む診断用（採取なしの回と同列に扱わない）。回収と畳み込みの共通処理は `lib/profile-collect.sh`。`adr1-judge.sh run`（`--sweep-profile on` を含む）・`commit-compare.sh run`・`alloc-compare.sh run` は、採取ありのとき最初の計測の前にサーバ VM で `perf-setup`（`lib/perf-setup.sh`）を 1 回実行し、serve と同じイベント・周波数・CPU の試し採りが失敗するか、`perf script` で読めるサンプルが 0 件なら、計測を始めずに非 0 で止まる（#1330・#1334）。`adr1-judge.sh` の終了コードは判定の `BLOCKED` と同じ 2 だが、標準エラーに「エラー:」の行が出て `adr1-judge.json`・`sweep-preflight.json` は作られない。直した後は同じ `--out-dir` に `--resume` で続ける（`--resume` で残りの計測が無ければ試し採りもしない）。`perf script` が時間切れや異常終了で途中までしか畳めなかったときは `fold.status=partial`・`truncated=true`
- perf: 窓の直前に `PROFSTART`、直後に `PROFSTOP`（クライアントから制御ポートへ）。`perf record -a -C <固定 CPU> -e cpu-clock -F <freq> -g` を、perf 自身を固定コアの外へ `taskset` で逃がして起動する（`-p` と `-C` は併用不可のため pid では絞らず、畳む段階で pid により server・kthread（ksoftirqd 等）・idle・other に分ける）。窓は oha の窓より前後に数百 ms 広い。コールグラフは既定 `fp`。Rust の既定ビルドでは user 側の呼び出し元が不完全で、self シンボルの割合は有効、kernel 側は信頼できる。`dwarf` は重く、サンプルを歪めうる
- VM 指標（窓の前後の差分）: `/proc/stat`（固定コアと全体の user・system・irq・softirq・steal・idle、ctxt）・`/proc/softirqs`・`/proc/interrupts`（NIC の行）・サーバの task ごとの ctxt。読めない項目は項目単位で `unavailable`
- 未取得: `perf` が無い・権限なし・即終了・ディスク残量 2 GiB 未満・停止せず kill などは例外にせず、`BL-PROF` と `profile.json` に理由つきで残して計測を続ける（クライアントは `profile_unavailable` の META）。窓は 120 秒で打ち切る
- 置き場: サーバ VM の `$BENCH_PROFILE_DIR`（既定 `~/bench-profile`。リポジトリの外の絶対パス・symlink 不可）の `<run-tag>/<session-tag>/<実装>/`（0700/0600）。`perf.data` と pid・argv を含む `meta.json` はここだけに置き、VM とともに消える。畳み込み（`baseline-2host.sh profile-fold`）は計測の外で実行し、`profile-pack` の tar には匿名化した `profile.json`（`session-profile/v1`）・`stacks.folded.gz`・`vm.json` だけを入れる（`--with-perf-data` を除く）。集計は IP・パスを除いて匿名化する
- 速い回と遅い回の比較: `baseline-2host.sh profile-compare --profile-tar T（または --profile-dir D）と --judge-json J（または --client-out C）[--slow-factor 0.975] [--top 15] [--min-share 0.05] [--out-json F] [--out-md F] [--md]`。系統・セルごとの RPS 中央値 x 0.975 未満を遅い回とし、上位関数・クラスの CPU 割合と VM 指標（steal・softirq・irq・ctxt・NIC 割り込み）の群中央値の差を `profile-compare/v1`（JSON と Markdown）で出す。tar は展開せず、tar 全体・メンバ数・保持量の上限を超えるか profile.json が上限を超えると全体がエラー（終了コード 1）になる。圧縮 folded の上限超過だけが回単位の `fold_truncated`（未取得扱い）。低標本の判定は実際に使えた標本数で行う。`--min-share` は有限で 0 以上（既定 0.05）。出力は IPv4・ホームのパスが残れば出さない。差は診断の手がかりで原因の断定ではない
- 実機（GCP c3 の `-a -C`・fp コールグラフ・softirq の見え方）と採取の負荷（RPS の差）の実測は未検証。#1313 で測る

## pgo-bolt.sh — PGO と BOLT の効果とビルドの来歴への影響（イシュー #1139）

`baseline-2host.sh`（#1091）の 2 台構成の上で、fandhe（`core-bench`）の 5 変種を測る。**手動専用**。結果・採否・来歴への影響は `benches/reports/issue1139-pgo-bolt.md`。

- 変種: `fandhe`（base）・`fandhe-aa`（base の byte 単位で同一のコピー。同じセッション内の A/A）・`fandhe-pgo`・`fandhe-bolt`・`fandhe-pgobolt`。全て `bench-compare` プロファイルで、違いは `RUSTFLAGS` と BOLT の後処理だけ（`-Clink-arg=-Wl,--emit-relocs` は全変種共通）
- `build`（サーバ VM、1 回で全変種）: PGO は `-Cprofile-generate` の計装ビルドを loopback の学習負荷（keep-alive・毎回張り直し x 小・大の応答）で走らせ SIGTERM で正常終了させ、`llvm-profdata merge` で統合して `-Cprofile-use` で再ビルドする。BOLT は `llvm-bolt -instrument`（c3 は PMU が無く LBR を使えない）。PGO+BOLT は PGO バイナリを計装する。再現性の対照（クリーン target での再ビルド・同じプロファイルでの再ビルド・プロファイルの再採取・同じ fdata での再最適化）の sha256 は `build.json` の `pairs` に残る
- 測定: `BENCH_SERVER_CMD='bash benches/pgo-bolt.sh serve --max-seconds N'` + `bash benches/baseline-2host.sh drive --install-oha --impls "fandhe fandhe-aa fandhe-pgo fandhe-bolt fandhe-pgobolt" --cells "small-ka large-ka" --conns 128 --runs 3 --open-runs 0 --perf-secs 0 --rounds 5 [--round-start K]`。ラウンドごとに測定順を回し（後半は逆順）、順序・ドリフトを位置で均す
- `analyze --session DIR ... --build-json build.json --out out.json`（`DIR` は client.out と server.log を持つ）、`render --input out.json`。比 = 同ラウンド・同セルの 変種 / base、中央値の 90% ブートストラップ区間、A/A から MDE と実効閾値 T_eff（`max(2.5%, ceil_0.5%(3 x max(MDE, |d_AA|)))`）を求める。有効ラウンドが 5 未満（変種側、または A/A 側）なら確定判定しない。接続数が複数ある入力（`--conns` に複数を指定した drive の出力）は拒否する
- オフライン検査: `bash scripts/tests/run-bench-baseline-tests.sh`

## 再現手順と公開物（イシュー #1142）

目的は、自前の機械・使い捨ての専有機で誰でも同じ手順で再計測し自己検証できるようにすること。外部への主張や順位づけではない（`docs/design/world-fastest-plan.md` Phase 5 の 2、方針は #1172）。数値の解釈は各レポートの限界節に従う。

### 公開物

| 区分 | 置き場 | 備考 |
|------|--------|------|
| ハーネス | `benches/*.sh`・`lib/`・`reject/`・`refs/`・`spikes/` | スクリプト一覧の表を参照 |
| IaC | `benches/infra/`（gcloud スクリプト。Terraform は使わない） | [`infra/README.md`](infra/README.md) |
| 結果 JSON | `reports/*.json`・`reports/<topic>/*.json` | 版は下表 |
| 生データ | git 管理は `reports/data/<topic>/` のみ（回帰検知の記録は `reports/data/regress-dedicated/`）。それ以外は `benches/out/`（git 管理外） | 下記の方針 |

生データの方針:
- git に入れるのは `reports/data/<topic>/` 配下で、1 ファイル 1 MiB 以下を目安にし、大きいものは gzip にする。コミット前に `bash benches/publish-audit.sh --dir <run-dir> --extra-pattern-file <リポジトリ外のファイル>` を通し、ヒットしたファイルはコミットしない（値を置換した場合は `raw[].sha256` との対応が崩れるので記録する）
- 形式で拾えない自分の値（GCP プロジェクト ID・請求アカウント ID・gcloud のアカウント・ユーザー名・ホスト名・self-hosted runner の名前・VM 名・run-id）は、リポジトリ外（例: `mktemp` で作ったファイル）に 1 行 1 個で書いて `--extra-pattern-file` に渡す。各行は固定文字列で、大文字小文字を区別せずに照合する。例: `gcloud config get-value project >"$f"`（値を画面やリポジトリに書かない）。使い終わったら消す。runner などの命名規則はリポジトリに置かないため、監査スクリプトの既定パターンには入れていない
- 監査は値を出さず `path:line:区分` だけを出す。ヒットの判断に迷うものは公開しない
- 大きな tar.gz は `run.raw_archive`（名前と sha256）で結果 JSON に記録する。外部保管先は未確定
- #1091 の生データは内部 IP・ホスト名・VM のホームのパスを含み、git に入れていない。同じ手順で再計測できる
- `benches/` の追跡ファイルの監査は `bash benches/publish-audit.sh --tracked`（実施記録は `reports/issue1142-publish-audit.md`）。`benches/` の外は対象外。CI には未配線
- 環境変数 `PUBLISH_AUDIT_ALLOWLIST` は許可リストを差し替える（セルフテスト用。差し替えると標準エラーに出る）。公開判断の監査では使わず、使った場合は監査記録に書く
- 列挙の失敗（読めないディレクトリ等）は 2、gzip の形式なのに展開できないファイル・読めないファイルは `unreadable`、`--tracked` で欠落・symlink の追跡ファイルは `missing`・`symlink` で 1。いずれも未走査をヒットなしにしない

### 前提

- ツール: `gcloud`・`jq`・`curl`・`python3`・`jsonschema==4.26.0`（結果の検証）・`oha`（VM へは `drive --install-oha` が版固定で導入する。使い捨て VM 専用）・M2 のみ `wrk`
- 権限・環境変数・ネットワーク（IAP 用の tcp:22 の規則、外部 IP なしなら Cloud NAT と Cloud Router は `run.sh` が作らない）は [`infra/README.md`](infra/README.md)。値は自分のものを使い、リポジトリに置かない
- 計測する commit は push 済みであること
- 費用と時間の目安（#1091 の実績）: VM の稼働は約 2 時間 10 分で 5 USD 未満の見込み。`run.sh` は 1 回 10 USD 超の見積もりを拒否し、予算アラートは月 50 USD。`BENCH_GCP_MAX_RUN_DURATION` は短く（例 3h）設定する

### 指標ごとの入口

| 指標 | 入口 | 実行場所 | 対象 | 限界 |
|------|------|----------|------|------|
| M1・M1' | `baseline-2host.sh build/serve/drive/assemble/render` | 2 台構成 | fandhe・axum・hyper・actix | 単発・同日・同じ VM 組での相対比較に限る |
| M2 | `bench-pipeline.sh`（`TARGET_BIN` で対象を指定） | サーバ VM の loopback | 任意のバイナリ | 出力は独自の小さな JSON（`mode: pipeline`・`rps`・`rps_runs`）で結果 JSON スキーマ v1 ではない。判定に使わない |
| M3 | CPU/req は M1、p99 は M1' から読む。負荷時 RSS は `spikes/zero-tax/s3/s3-measure.sh` | 2 台構成・VM | fandhe のみ | 比較実装の負荷時 RSS は未整備 |
| M4 | `bench-adversarial.sh` | サーバ VM の loopback（外部へは向けられない） | core-bench のみ | 比較実装は対象外 |
| M5 | `baseline-2host.sh m5`（中身は `bench-reject.sh`） | サーバ VM の loopback | 共通 2 経路は全実装。gate・413 は fandhe のみ | M1 とは条件が異なる |

### 通しの手順

`run.sh` は `benches/infra/run.sh`。`<run-id>` は `create` の標準出力。

1. `BENCH_GIT_REF=<push 済みの commit> run.sh create`。60〜90 秒待つ
2. `run.sh prepare <run-id>`、`run.sh detach <run-id> build -- bash benches/baseline-2host.sh build`。`run.sh status <run-id> build` が 0 になるまで待つ
3. M1・M1': `BENCH_SERVER_CMD='bash benches/baseline-2host.sh serve --max-seconds 4800' run.sh measure <run-id> -- bash benches/baseline-2host.sh drive --install-oha --impls "fandhe axum"`。実装を 2 つずつのスライスに分け、終わるたびに回収する（詳細は `reports/issue1091-baseline.md` の「再現手順」）
4. M5: `run.sh detach <run-id> m5 -- bash benches/baseline-2host.sh m5`
5. M2・M4（サーバ VM の loopback。env の一覧は各スクリプト冒頭のコメント）:
   - M2: `run.sh detach <run-id> m2 -- env TARGET_BIN=<対象バイナリのパス> RESULT_JSON=m2.json bash benches/bench-pipeline.sh`（`wrk` が要る。無ければ終了コード 2）。`run.sh status <run-id> m2` が 0 になったら `run.sh get <run-id> fandhe-backend/m2.json <手元のファイル>`（cwd は VM 上の `~/fandhe-backend` なので、相対パスの出力先はホームからは `fandhe-backend/` 付きになる）
   - M4: `run.sh detach <run-id> m4 -- env OUT_DIR=m4 bash benches/bench-adversarial.sh`。出力は `~/fandhe-backend/m4/result.json`（結果 JSON スキーマ v1）。同様に `status` の後 `run.sh get <run-id> fandhe-backend/m4/result.json <手元のファイル>` で回収する
6. 後始末（省略しない）: `run.sh destroy <run-id>` → `run.sh verify-clean <run-id>`。手動で作った Cloud NAT・Cloud Router を削除し、`gcloud compute instances / disks / addresses / resource-policies / routers list` の 5 種が空であることを確認する
7. 結果は JSON を正本として `baseline-2host.sh assemble` で作り、`render` で md を生成する（手で写さない）。続けて `bash benches/validate-result.sh <json>` で検証する

通しの再実行を第三者が実機で行った検証は未実施。手順は #1091 の実績と `run.sh --dry-run`・オフラインのセルフテストで確認している。

### 結果 JSON の版（`reports/` 配下の全件）

`git ls-files` の `benches/reports/**/*.json` 111 件を `schema` の値で数えた（2026-12-17 時点）。

| `schema` | 件数 | 検証 |
|----------|------|------|
| `fandhe-bench-result`（版 1.0） | 15 | `validate-result.sh`（15 件すべて妥当） |
| `aa-mde/v1`・`aa-mde/v2`・`aa-mde/v1-schedule` | 2・6・2 | 専用の形式（`aa-mde.sh`）。スキーマ検証なし |
| `probe-null/v2`・`probe-null-l1-profile/v1` | 1・3 | 専用の形式。同上 |
| `s3-items/v1`・`world-fastest-spikes/v1`・`s3-m5-smoke-report/v1`・`issue1107-s3-m5-reconnect-diag/v1` | 3・1・1・1 | スパイク集約・診断。同上 |
| `fandhe-bench-verdict` | 5 | 判定の記録。版は `schema` でなく `version: 1` で持つ。同上 |
| `regress-dedicated-job/v1` | 3 | 回帰検知（層 3）の実行設定（`reports/data/regress-dedicated/`）。同上 |
| `adr1-judge/v1`・`adr3-extra/v1`・`issue1130-eval/v1`・`issue1261-eval/v1`・`pgo-bolt-analysis/v1`・`bench-compare-gcp/v1`・`fandhe-bench-build-profile/1` | 各 1 | 個別の分析・集計。同上 |
| `schema` なし | 62 | 生データ・補助（`reports/data/compare-gcp/`・`reports/data/issue1101-l1-breakdown/`・`reports/data/issue1090*`・regress-dedicated の `env-manifest`/`meta`・`*.ext.json`・`reports/issue1100/` ほか）。`raw[].sha256` との対応を保つため版のフィールドを後から足さない |

版の更新ルールは「結果 JSON スキーマ v1」節。

## レポートの再現手順に使う道具のセルフテスト

対象は過去のレポートの再現手順で使うため残している。次の 2 本は CI の `unsafe-triage` ジョブでも実行する。

- `bash scripts/tests/run-bench-accept-ab-tests.sh`: `spikes/accept-ab/`（accept ループの A/B、`reports/issue1203-accept-on-worker.md`）の集計と引数の検査。計測はしない
- `bash scripts/tests/run-merge-blocks-tests.sh`: `reports/data/issue1090-w2-pinned/merge-blocks.py`（2 つの run-dir の連結、`reports/issue1090-aa-mde-2host.md`）が BLOCKED の件数を合算して残すこと。`jq` が要る

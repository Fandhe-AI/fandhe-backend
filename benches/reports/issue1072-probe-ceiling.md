# イシュー #1072 上限プローブ（Phase P）結果レポート: 暫定版（perf 本計測待ち）

## 状態・出典

- 本書は暫定版。perf 込みの本計測は未了で、生データ `benches/reports/data/issue1071-probe-perf/{result.json,result.md}` はまだ commit されていない。
  本計測は Linux の計測機での人の作業で、PR #1168 が要対応として残している。
- 計測機は 10 vCPU の VM。隣接 VM は同一物理ノードを共有する別 VM で、計測機ではない。
- 本書の数値の出典は `docs/design/world-fastest-plan.md` 15 章の速報（PR #1066 の受信処理の修正後に再計測済み）だけ。速報の生データはコミット対象外で、**リンクできない**。
- したがって受け入れ条件のうち「数値の出典となる生データへのリンク」は**未充足**。perf の内訳による速報の確定・修正も未了。
- 結論は速報の数値だけから導いた暫定の読みで、確定ではない。15 章に無い数値は書かない。推測値も置かない。

## 結論（計画 6 章 Phase P の分岐表 6 行）

> イシュー #1073 の A/A（`issue1073-aa-mde-procedure.md`）で MDE と S3 の Go 閾値は求まった（GCP c3 8 vCPU の同一機）。ただし本書の速報とは計測機が異なり、perf の内訳も未了のため、下表の暫定判定は確定していない。

根拠はワーカ 1・2 の点（サーバ CPU がほぼ飽和している点）。すべて perf 内訳待ちで「未確定」。6 行のうち当たるのは 2 行目「fandhe と tokio 版の差が大きい」だけ（計画の行動: L1 を優先）。4 行目・5 行目は、io_uring 版の差が中程度のためどちらにも当たらない。

| 分岐表の結果 | 暫定判定 | 根拠（速報の値） |
|---|---|---|
| fandhe が tokio 版に近く、tokio 版が epoll 版に近い | 当たらない | fandhe は tokio 版より約 30% 多く CPU を使う（4.1〜4.5 µs 対 3.1〜3.4 µs）ため前半が成り立たない |
| fandhe と tokio 版の差が大きい | **当たる（L1 を優先）** | tokio 版の RPS が約 1.32〜1.35 倍。ただし差には HTTP パース・ルーティング等の削れない処理も含まれ、30% は取り分の上限で全部は取れない |
| tokio 版と epoll 版の差が大きい | 当たらない（低ワーカ数のみ） | CPU はほぼ同じ、RPS 比 1.0〜1.09 倍。高コア数での効果は未測定（2 台構成が要る） |
| io_uring 版が epoll 版より大きく速い | 当たらない | CPU は約 20% 減（3.0〜3.3 µs 対 2.4〜2.7 µs）、RPS 比 約 1.13〜1.23 倍。中程度で昇格の決め手にならない |
| io_uring 版と epoll 版の差が小さい | 当たらない（決め手なし） | 差は中程度。L5 は打ち切りにはしないが、昇格の決め手にもならない |
| ワーカ数の曲線が早く寝る | 判定不能 | ワーカ 4 以上は oha が律速で、サーバ側の頭打ちとして読めない |

### 天井

固定応答サーバの最速（io_uring 版）でも、ワーカ 2 で fandhe の約 1.6〜1.7 倍。非 pipelining で全層を足しても、この機械・この負荷では 2 倍弱が上限で、10 倍は無い。

## 速報の読みと perf 内訳による確定

| 速報の読み | 状態 |
|---|---|
| fandhe 対 tokio 版は約 30% 差で L1 を優先する | 未確定（user / kernel の内訳待ち） |
| tokio 版対 epoll 版はほぼ同じで、低ワーカ数の L3 の取り分は小さい | 未確定 |
| epoll 版対 io_uring 版は CPU 約 20% 減で、打ち切りにも昇格にもならない | 未確定 |
| 最速の io_uring 版でも fandhe の約 1.6〜1.7 倍で、10 倍は無い | 未確定 |

速報時の perf は `perf_event_paranoid=4` のため SKIP だった。その後計測機は `perf_event_paranoid=1` になり perf が使える状態（#1070）。

## 限界

- ワーカ 4 以上は oha が 5〜5.7 コアを使って律速になり、上限としては読めない。判定に使えるのはワーカ 1・2 の点だけ。
- 負荷生成と被測定が同じ機械で CPU を奪い合う。softirq はマシン全体の値で、プロセスに帰属できない。得られるのは相対差の粗い上限だけ。
- 計測機は隣接 VM と同じ物理ノードを共有している。速報では計測中に同居する別 VM の負荷が上がった区間があり、影響は未切り分け。再計測時の計測機の load は約 3（他ユーザーのビルド）で、割り引いて読む。
- 固定応答サーバは機能を持たず上限も `MAX_HEAD` だけなので、差は上限側（実際の取り分より大きめ）に偏る。DoS 上限を緩めた構成の数値を「速さ」の根拠にしない。
- 「epoll 版」は素の epoll ではなく monoio の legacy ドライバ。
- 再計測の大半の点は修正前と 1% 以内で一致したが、差が出た 3 点（epoll w1 c256、w2 c1024 の両方、uring w1 c256）は修正による差と断定できない。

## 設定ダンプ（リポジトリから決まる値のみ）

- 有効な上限: `crates/core/examples/core-bench.rs` は `Server::new().handler(BenchHandler)` で上限を上書きしない。有効値は `crates/core/tests/golden/limits.golden` の既定値。
  特に `max_requests_per_connection = 1000`（fandhe 側だけに接続の再確立が生じる）、`max_connections = 10000`、`keep_alive = true`、`read_timeout_ms = 30000`、`max_header_bytes = 16384`。固定応答サーバ側は `MAX_HEAD` しか持たない。
- feature: `fandhe-backend-core` は `default = []`。core-bench は feature に依存しない。
- ビルド設定: `cargo build --release`。root と `benches/spikes/probe-null/` の双方で `[profile.release] lto = true`、他は既定値。`bench-compare` プロファイル（LTO fat・codegen-units=1）は速報時には未使用。
- 計測 commit の SHA は速報に記録が無く、**lock ハッシュは計測時のものを取得できない**。参考として本書作成時点の base の SHA-256 を載せる（計測時のものではない）。
  - `Cargo.lock`: `56cfa8a985e675f72ba7876bcf101f60ce7f485aac6f03a10309383553e0f12f`
  - `benches/spikes/probe-null/Cargo.lock`: `3bda77af79f55f0391a53f7bd13ea61bfab9dff0658be391cc640aa75dc4bbba`
- 計測環境（速報の記録。計画 15 章）: 計測機は 10 vCPU の VM、専有ロック下、3 run の中央値、io_uring は使えた、perf は SKIP。隣接 VM は計測機ではなく、同一物理ノードを共有する別 VM（負荷の観察対象）。
- 環境のうち**未記録**: カーネル版、CPU 型番、oha・rustc の版、計測 commit の SHA。環境スナップショットを持つ生データ（`result.json`）が未 commit のため、本書からは確認できない。

## 残作業（計測機での手順）

計測機は速報と同じ計測機（10 vCPU の VM）とする（隣接 VM は同一物理ノードを共有するだけで、計測機ではなく負荷記録の対象）。perf は #1070 で `perf_event_paranoid=1` になっている。手順は次のとおり。

1. `benches/spikes/probe-null/README.md` の perf 込み本計測を実行する（`EXCLUSIVE=1 PERF_REQUIRED=1 NEIGHBOR_REQUIRED=1 NEIGHBOR_LOADAVG_CMD='<隣接機の /proc/loadavg を 1 行出すコマンド>' PROBE_RUNS=3 WORKERS_LIST='1 2 4 8' CONNS_LIST='256 1024' JUDGE_WORKERS='1 2' bash benches/spikes/probe-null/run-probe.sh`）。`NEIGHBOR_REQUIRED=1` では `NEIGHBOR_LOADAVG_CMD` が必須で、未設定だと計測開始前に BLOCKED（exit 2）で終了する。
2. `run-probe.sh --sanitize` を通し、`benches/reports/data/issue1071-probe-perf/` に `result.json` と `result.md` だけを置く（`raw/` は commit しない）。
3. `environment.commit` の時点の lock ハッシュ（`git show <commit>:Cargo.lock | shasum -a 256`）を取り、本書を生データへのリンク付き・perf 内訳付きの確定版へ更新する。

## 次の動き（暫定）

L1 を優先する方向（S3 #1101〜#1107）。L3・L5 は perf 内訳の確定まで判断を保留する。

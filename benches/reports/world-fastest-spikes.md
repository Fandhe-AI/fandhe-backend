# world-fastest スパイク結果

> 本ファイルは `benches/lib/world_fastest_spikes.py render` が `world-fastest-spikes.json`（正本）から生成する。数値は手で書き写さない。
> 再生成: `python3 -E benches/lib/world_fastest_spikes.py render --input benches/reports/world-fastest-spikes.json > benches/reports/world-fastest-spikes.md`

収録: S1、S3。

## S1 実行モデル

### 結論

- 判定: **判定保留（どちらの腕も現状では採れない）**（総合判定コード `hold`）
- 規則「(a)-(b) の差が MDE 以下なら (b)」は寿命ごとに評価した。keep-alive は (b)、接続を張り直すセルでは (a) が (b) を上回り単一の腕を指さない
- Go 条件: M1 の RPS が基準比で T の 3.0 倍（7.50%）以上（接続寿命ごと）かつ AC13 の 4 条件で悪化なし。T = 2.50%（MDE、別の VM 組の A/A）

| 腕 | M1 が全寿命で Go 閾値以上 | AC13 で悪化なし | Go |
|---|---|---|---|
| 腕 (a) | はい | いいえ | いいえ |
| 腕 (b) | いいえ | いいえ | いいえ |

### 構成

| 項目 | 値 |
|---|---|
| 構成 | 2 台構成（同一機ではない） |
| サーバ / 負荷生成 | c3-standard-8 / c4-standard-16 |
| サーバ固定 CPU・ワーカ数 | 1,2・2 |
| 負荷ツール | oha 1.15.0 |
| 接続数の掃引 | 64 128 256 512 |

2 台構成（GCP 内部 IP 経由）。S3（同一機の loopback）の数値とは条件が違うため比較しない。

### M1（飽和）と基準比

基準は同じバイナリの `--arm baseline`。飽和 4 条件を満たす評価点だけを載せる。

| 実装 | 接続寿命 | 評価点の接続数 | RPS | CPU/req（µs、マシン全体） | RPS 基準比 | CPU/req 基準比 | RPS 基準比が 7.50% 以上 |
|---|---|---|---|---|---|---|---|
| 基準（tokio multi-thread） | keep_alive | 64 | 232593 | 8.48 | - | - | - |
| 腕 (a) | keep_alive | 64 | 251158 | 8.16 | +8.0% | -3.8% | はい |
| 腕 (b) | keep_alive | 64 | 257392 | 8.06 | +10.7% | -5.0% | はい |
| 基準（tokio multi-thread） | reconnect_each | 64 | 67378 | 31.80 | - | - | - |
| 腕 (a) | reconnect_each | 64 | 74747 | 29.80 | +10.9% | -6.3% | はい |
| 腕 (b) | reconnect_each | 64 | 67236 | 32.20 | -0.2% | +1.3% | いいえ |

接続数 128 の点（飽和 4 条件を満たす点）で比べた RPS の基準比:

| 実装 | 接続寿命 | RPS（c=128） | 基準比 |
|---|---|---|---|
| 基準（tokio multi-thread） | keep_alive | 238445 | - |
| 腕 (a) | keep_alive | 253211 | +6.2% |
| 腕 (b) | keep_alive | 258136 | +8.3% |
| 基準（tokio multi-thread） | reconnect_each | 67769 | - |
| 腕 (a) | reconnect_each | 75429 | +11.3% |
| 腕 (b) | reconnect_each | 68794 | +1.5% |

### 腕 (a) と腕 (b) の差

| 接続寿命 | (a)/(b) - 1 | T（2.50%）以内 | 3.0 倍（7.50%）以上 | 規則「差が MDE 以下なら (b)」の結果 |
|---|---|---|---|---|
| keep_alive | -2.4% | はい | いいえ | (b) |
| reconnect_each | +11.2% | いいえ | はい | 決まらない |

### AC13（退行条件）

p99 の悪化の閾値は T（p99）= 4.00%（別の VM 組の A/A）。c=256 の点（飽和 4 条件を満たす）を使う。p99・RSS は出典 md の表から取り、RPS は JSON の sweep と照合した。

#### spawn_blocking 圧縮（128 KiB の gzip）の c=256

| 実装 | RPS | p99（µs） | p99 基準比 | RSS（MiB） | RSS 基準比 | 悪化 |
|---|---|---|---|---|---|---|
| 基準（tokio multi-thread） | 6056 | 91141 | x1.00 | 92.4 | x1.00 | - |
| 腕 (a) | 5940 | 325565 | x3.57 | 139.3 | x1.51 | 悪化 |
| 腕 (b) | 6026 | 349193 | x3.83 | 139.5 | x1.51 | 悪化 |

#### 長時間 WebSocket 保持中の c=256（対照は WebSocket なしの同構成）

| 実装 | p99（µs） | 対照の p99（µs） | 対照比 | RSS（MiB） | 対照の RSS（MiB） | 悪化 |
|---|---|---|---|---|---|---|
| 基準（tokio multi-thread） | 1646 | 1645 | x1.001 | 295.1 | 8.3 | - |
| 腕 (a) | 2117 | 1757 | x1.205 | 295.5 | 8.5 | 悪化の可能性あり（単発・要追試） |
| 腕 (b) | 1195 | 1173 | x1.019 | 294.3 | 7.5 | - |

#### 数値を引用しない 2 条件

- c=16384 の大量接続: 悪化（RPS・CPU/req。出典 md の判定）。3 者とも既定の同時接続上限に当たり、クライアント側のエラーが出て飽和 4 条件を満たさない。数値を主張に使わない
- 遅い非同期ハンドラ（25 ms）: 悪化なし（出典 md の判定）。サーバ CPU が低く飽和していない。数値を主張に使わない

### 偏り（飽和したスライスのワーカ別 accepted）

| スライス | 実装 | ワーカ別 accepted | max/mean |
|---|---|---|---|
| compress | 腕 (a) | [2236, 2344] | 1.024 |
| compress | 腕 (b) | [2257, 2295] | 1.008 |
| ctrl | 腕 (a) | [17177, 16771] | 1.012 |
| ctrl | 腕 (b) | [17752, 17137] | 1.018 |
| ws | 腕 (a) | [17711, 18112] | 1.011 |
| ws | 腕 (b) | [18373, 17962] | 1.011 |

特定のワーカへ寄せた負荷の p99: 実施せず。特定のワーカへ接続を寄せる手段がなく、意図的な偏りを作れていない（出典 md）。

### M1'（開ループ、参考）

開ループの参考行（判定に使わない）。達成率が 98% 以上の点だけを載せる。腕どうしの p99 は比較しない。

| 実装 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| 基準（tokio multi-thread） | keep_alive | 50% | 116296 | 116261 | 528 | 9592 |
| 基準（tokio multi-thread） | keep_alive | 70% | 162815 | 162773 | 689 | 19257 |
| 基準（tokio multi-thread） | keep_alive | 90% | 209334 | 209268 | 1008 | 78109 |
| 基準（tokio multi-thread） | reconnect_each | 50% | 33688 | 33677 | 661 | 1248 |
| 基準（tokio multi-thread） | reconnect_each | 70% | 47164 | 47153 | 828 | 4087 |
| 基準（tokio multi-thread） | reconnect_each | 90% | 60639 | 60622 | 991 | 19356 |
| 腕 (a) | keep_alive | 50% | 125579 | 125540 | 524 | 21571 |
| 腕 (a) | keep_alive | 70% | 175810 | 175761 | 668 | 22542 |
| 腕 (a) | keep_alive | 90% | 226042 | 223306 | 1140 | 156190 |
| 腕 (a) | reconnect_each | 50% | 37373 | 37363 | 667 | 1998 |
| 腕 (a) | reconnect_each | 70% | 52323 | 52306 | 867 | 5166 |
| 腕 (a) | reconnect_each | 90% | 67272 | 67257 | 848 | 44147 |
| 腕 (b) | keep_alive | 50% | 128695 | 128669 | 510 | 10157 |
| 腕 (b) | keep_alive | 70% | 180174 | 180115 | 682 | 48262 |
| 腕 (b) | keep_alive | 90% | 231652 | 229163 | 1310 | 166463 |
| 腕 (b) | reconnect_each | 50% | 33617 | 33606 | 700 | 2557 |
| 腕 (b) | reconnect_each | 70% | 47064 | 47049 | 897 | 6144 |
| 腕 (b) | reconnect_each | 90% | 60512 | 60497 | 1000 | 21814 |

### #589 の tier 比較（#579 の localhost 値）を飽和時の 2 台構成の値で置き換える

| 実装 | 旧値（#579） | 新値（#1091、飽和） | 新値の接続数 | 新 / 旧 - 1 | 旧の actix 比 | 新の actix 比 |
|---|---|---|---|---|---|---|
| actix-web（tier 1 の代表） | 約 54 万 RPS（概数） | 256284 RPS | 64 | -52.5% | 100.0% | 100.0% |
| hyper 素実装 | 35.1 万 RPS（概数） | 236296 RPS | 128 | -32.7% | 65.0% | 92.2% |
| fandhe-backend | 31.7 万 RPS（概数） | 245136 RPS | 128 | -22.7% | 58.7% | 95.7% |
| axum | 32.6 万 RPS（概数） | 207163 RPS | 128 | -36.5% | 60.4% | 80.8% |

- 旧値の条件: #579: 同一機の localhost・12 コア・oha 64 接続・閉ループ。飽和判定なし。概数
- 新値の条件: #1091: 2 台構成（サーバ c3-standard-8・生成機 c4-standard-16）・サーバ CPU 2 コア固定・oha・各セルの評価点（飽和 4 条件を満たす点。接続数は表のとおり）
- 読み方: 条件が違うため絶対値の差ではなく actix 比で読む。固定 CPU が 2 コアのため、12 コアの旧値との絶対比較は意味を持たない
- S1 の 3 者（#1100）は別の VM 組の計測なので、本表と同じ表に混ぜない

置き換えていないもの:

- ntex・poem・salvo は #1091 の計測対象外で未計測（旧値のまま置き換えない）
- axum・hyper の再接続セルは未飽和のため新値なし
- 旧値に再接続の値はなく、再接続の置き換え対象はない

旧値がない参考（再接続、飽和）:

| 実装 | 接続寿命 | RPS | CPU/req（µs） | 接続数 |
|---|---|---|---|---|
| fandhe | reconnect_each | 66877 | 32.26 | 64 |
| actix | reconnect_each | 66824 | 32.70 | 128 |

### 推測・未確認の確認結果

| 項目 | 結果 | 出典 |
|---|---|---|
| 腕 (b) で accept したソケットを別のランタイムへ移して登録できるか | 確認済み（可） | benches/reports/issue1097-s1-handoff-preflight.md（結論の表「ソケットの受け渡し」） |
| 'LocalRuntime' を安定 API として扱えるか | 確認済み（採用可。tokio の最低版を 1.51 以上にする条件付き） | benches/reports/issue1097-s1-handoff-preflight.md（結論の表「'LocalRuntime'」） |
| 'tokio_util::task::LocalPoolHandle' を安定 API として扱えるか | 条件付き（スパイクでは使用可。本実装は tokio-util が 0.7 系のため新規依存になる） | benches/reports/issue1097-s1-handoff-preflight.md（結論の表「'LocalPoolHandle'」） |
| #589 の 'LocalSet' 案 | 腕 (b) に帰着 | benches/reports/issue1097-s1-handoff-preflight.md（結論の表「#589 の 'LocalSet' 案」、6 節） |
| 'SO_REUSEPORT' の振り分けを特定のコアへ寄せられるか | 未確認（寄せる手段が無く、意図的な偏りは作れていない） | benches/reports/issue1100-s1-2host.md（「偏り」の節） |
| ハンドラ内の 'tokio::spawn' | 未実施（計測用ハンドラが使わない） | benches/reports/issue1100-s1-2host.md（「確かめたこと」の節） |
| 接続を張り直す負荷での共有セマフォの費用 | 律速になった証拠は出ていない（perf の上位 user シンボルにも出ない） | benches/reports/issue1100-s1-2host.md（「確かめたこと」の節） |
| 利用者のランタイム上の資源 | 未実施（#1100 の計測は扱っていない） | docs/design/world-fastest-plan.md（S1 の「あわせて確かめるもの」） |
| 'available_parallelism' が cgroup の quota を考慮するか | 未確認（S1 の範囲外） | docs/design/world-fastest-plan.md（13 節） |

### 紐付け

| 結果ファイル | run.commit_sha | dirty | version | lock sha256（先頭 16 桁） | 設定ダンプ | build | raw の sha256（build.json / env-manifest） |
|---|---|---|---|---|---|---|---|
| benches/reports/issue1100/main.json | 34860c036933b2d5 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/compress.json | 34860c036933b2d5 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/ctrl.json | 34860c036933b2d5 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/ws.json | 1f146ebb08518685 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/c16384.json | 34860c036933b2d5 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/slow.json | 34860c036933b2d5 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/skew.json | 1f146ebb08518685 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/skew2.json | 1f146ebb08518685 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |
| benches/reports/issue1100/perf.json | 1f146ebb08518685 | false | per-core-spike+34860c036933 | 89ca1ea8ddd68363 | matched | release lto=fat cgu=16 | build.json=437aeb0f3b05805f; env-manifest-client.json=1b6b95eb8440f9d3; env-manifest-server.json=4e1a3bdff74d68cc |

tier の新値（#1091）の出典:

| 項目 | 値 |
|---|---|
| ファイル | benches/reports/issue1091-baseline.json（sha256 c66b81d2ecb9dbd9） |
| run.commit_sha | dfbebca2c4e792dcbede640370346dcd4ce12b79 |
| target actix | actix-web 4.20.0、lock adeac11c6cfa10b9、limits_golden=not_applicable |
| target axum | axum 0.8.9、lock 56cfa8a985e675f7、limits_golden=not_applicable |
| target fandhe | 0.6.1+dfbebca2c4e7、lock 56cfa8a985e675f7、limits_golden=matched |
| target hyper | hyper 1.13.1、lock adeac11c6cfa10b9、limits_golden=not_applicable |
| raw の sha256 | build.json=1eec60a8a25368cf; env-manifest-client.json=795b9355a5919e07; env-manifest-server.json=f764cfa2cce876a0 |

環境マニフェストの要約（S1・#1100）:

| 役割 | CPU | カーネル | NIC |
|---|---|---|---|
| サーバ | Intel(R) Xeon(R) Platinum 8481C CPU @ 2.70GHz | 7.0.0-1021-gcp | driver=gve speed=23000 mtu=1460 rx_queues=8 tx_queues=8 |
| 負荷生成 | INTEL(R) XEON(R) PLATINUM 8581C CPU @ 2.30GHz | 7.0.0-1021-gcp | driver=gve speed=23000 mtu=1460 rx_queues=16 tx_queues=16 |

MDE の出典: benches/reports/issue1090-aa-mde-2host-w2-pin12.json（sha256 2ac89f05c8db2320）。別の VM 組で測った A/A（同じ条件: ワーカ 2・サーバ CPU 1,2 固定）。#1100 の計測内に A2 の番兵はない。

### 引用しなかった計測

- c16384.json の M1 case: 飽和 4 条件を満たさない（status: unsaturated）ため RPS・CPU/req・p99 を引用しない
- slow.json の M1 case: 飽和 4 条件を満たさない（status: unsaturated）ため RPS・CPU/req・p99 を引用しない
- skew.json の M1 case: 飽和 4 条件を満たさない（status: unsaturated）ため RPS・CPU/req・p99 を引用しない
- skew2.json の M1 case: 飽和 4 条件を満たさない（status: unsaturated）ため RPS・CPU/req・p99 を引用しない
- perf.json の M1 case: 飽和 4 条件を満たさない（status: unsaturated）ため RPS・CPU/req・p99 を引用しない
- 少接続（2・4 本）の RPS の散らばりと accepted の偏りの比（skew / skew2）: サーバ CPU が低く未飽和。偏りは意図して作れていない
- 開ループ（M1'）の p99 の腕間比較: 開ループの p99 は T を確定できていない（#1090）。参考行として載せるが比較しない
- #1091 の axum・hyper の再接続セル: 未飽和

### 限界

- 単発の計測で、1 つの VM 組・1 日。腕の差は同日・同 VM 組の相対比較としてだけ読む
- MDE（T）は別の VM 組の A/A で、#1100 の計測内に A/A はない
- 基準は 'core-bench' ではなく、スパイクの '--arm baseline'（同じバイナリ・同じ接続処理）
- 結果ファイルの run.commit_sha は 2 種ある（同じ lock・同じ version のビルドを使う）
- 生データは git になく、AC13 の c=256 の p99・RSS とワーカ別の偏りは出典 md の表から取った（RPS は JSON の sweep と照合）
- 'build.json' は上限・feature の項目を再評価して差し替えたもので、各結果ファイルの raw の sha256 は差し替え後を指す
- ワーカ 2 の比較で、コア数を増やしたときの傾向（#579 の 12 コア）は未計測
- tier の旧値は概数で、新値とは条件が違う

### 出典

| パス | sha256 |
|---|---|
| benches/reports/issue1090-aa-mde-2host-w2-pin12.json | 2ac89f05c8db23202902c5415aa1bcc8a68c2fbe0cd7b0b666eb63f8d0b851fe |
| benches/reports/issue1091-baseline.json | c66b81d2ecb9dbd93916ca6f60b919c24907361632b901900ef2d901f23ea4ee |
| benches/reports/issue1097-s1-handoff-preflight.md | 251216bdc564fcbab7796f08b4031536ec7da6f9d6bf25479cb10b343102d404 |
| benches/reports/issue1100-s1-2host.md | 1f3aa20728f27ed712b0080bea6c0d8368c73dfbb9552087ace01307a6c3a4c3 |
| benches/reports/issue1100/c16384.json | 2e25001c441f123cc86921397e5bfe621fcf0d185b67920745f59068149dd5db |
| benches/reports/issue1100/compress.json | 4ad70258ff47018b5a7656fb5f4b1d458834b69ba27c5c871a1a4219be0ac90b |
| benches/reports/issue1100/ctrl.json | 514d266eb454c086accbfc0c9661270d5502a7131f87017e4e3e353d88163193 |
| benches/reports/issue1100/main.json | ac8fe74718464b3f5fff178002b34db6d1f68c7316f7cc4b423c93a52af42480 |
| benches/reports/issue1100/perf.json | 08deca47de9bbbf7c00c409749edd4a9f7b003b5f93cf0a02eda60d54240cd25 |
| benches/reports/issue1100/skew.json | 77ee007630fabb7b919660f426b98f1acc67d265a60deb00a544271e4d1d9a8a |
| benches/reports/issue1100/skew2.json | 4bc3fee60b4345fc2aa05b38c58ee2ad63a956bef762e3080dbeb2e8afbe07f6 |
| benches/reports/issue1100/slow.json | aebd0b0bc152e5b64315a83300919718678caf60d77f09cf03e1ca6d8549de2c |
| benches/reports/issue1100/ws.json | 5bd52e35e501acbaa7bd3bf59f7bd601ff8105224d0f5b8832443ada774052d9 |
| docs/design/per-core-runtime-decision.md | 156859143a2372dc5d845450b01d40353059383f4352777887ba32d0040469e7 |
| docs/design/world-fastest-plan.md | 8d889bfbaa960091d7a3d8248423031a806f6cce198d398d48154a712dd51385 |

## S3 フレームワーク税

### 結論

| 項目 | イシュー | 判定 | 改善幅 | T_used | MDE_run | m（有効 / 予定） | 根拠 |
|---|---|---|---|---|---|---|---|
| 導出フラグ分岐 | #1103 | No-Go | -0.44% | 5.00% | 1.54% | 30 / 30 | 改善幅 -0.44% が T_used 5.00% 未満 |
| 同期ハンドラの直接呼び出し | #1104 | No-Go | 0.12% | 5.00% | 1.54% | 30 / 30 | 改善幅 0.12% が T_used 5.00% 未満 |
| 時刻取得の削減 | #1105 | No-Go | 0.36% | 5.00% | 1.54% | 30 / 30 | 改善幅 0.36% が T_used 5.00% 未満 |
| 応答の事前直列化 | #1106 | 実施せず | - | - | - | - | 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし） |

- 主指標: `m13:w1c256:server_cpu_us_per_req`（改善幅 = 1 - 比。正が改善）
- 判定規則: go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。

### 閾値

| 項目 | 値 |
|---|---|
| MDE_run（実行内 A/A） | 1.54% |
| T_run（3 x MDE_run、0.5% 刻み） | 5.00% |
| T_ref（#1073、出典: benches/reports/issue1073-aa-mde.json、sha256 c9c68bf50d562160） | 5.00% |
| T_used = max(T_run, T_ref) | 5.00% |
| m（base / A/A / 予定） | 30 / 30 / 30 |

### 紐付け（腕ごと）

| 腕 | 設定ダンプ | golden sha256（先頭 16 桁） | AC18 | lock sha256（先頭 16 桁） | パッチ | 結果ファイル（sha256 先頭 16 桁） |
|---|---|---|---|---|---|---|
| base | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | なし | benches/reports/data/issue1107-s3-production/base.json（cb25cf07d6ec96ac） |
| base-aa | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | なし | benches/reports/data/issue1107-s3-production/base-aa.json（9fb7eb3d32b56995） |
| derived-flags | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | derived-flags.patch | benches/reports/data/issue1107-s3-production/derived-flags.json（203f50da81c6a23d） |
| s3-time | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | 00-baseline-instrument.patch, 01-share-now.patch | benches/reports/data/issue1107-s3-production/s3-time.json（a9290f38ab6cd854） |
| sync-direct | matched | 975b38e5041d7a2d | pass | ea64141daf8a9748 | 1104-sync-direct.patch | benches/reports/data/issue1107-s3-production/sync-direct.json（503774e883416c88） |

lock の sha256 は腕によって異なる: 56cfa8a985e675f7 = base, base-aa, derived-flags, s3-time; ea64141daf8a9748 = sync-direct。（腕ごとに紐付ける）

### 環境マニフェスト

| 項目 | 値 |
|---|---|
| CPU | Intel(R) Xeon(R) Platinum 8481C CPU @ 2.70GHz（x86_64、8 コア） |
| カーネル | 7.0.0-1021-gcp |
| rustc | rustc 1.100.1 (20ddd0171 2026-11-25) |
| tokio / oha | 1.54.1 / 1.15.0 |
| マシン・zone | c3-standard-8 / asia-northeast1-b |
| トポロジ hash | 1b9b0cea384e7bfb (3 回とも同じ) |
| 計測ハーネスの commit | 09005c60dab2bc71c3b0bbf205099787d4defd92 |
| 計測対象ビルドの commit（結果ファイルの run.commit_sha） | 0285e25a6fcc54fb5fa1fe2472033b50a136bd3b |
| ハーネスの dirty | false |

腕ごとの環境マニフェストは各結果ファイルの `environment` を参照する。

### 実施しなかった項目

- 応答の事前直列化（#1106）: 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）
  - 根拠（暫定・プロファイル由来）: serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）
  - 注記: arm64 の Docker VM での暫定プロファイル由来。飽和スループットの計測ではない。x86_64 での再採取は #1178
  - 出典: benches/reports/issue1106-s3-preserialize-decision.md

### 引用しなかった計測

- M1 の単一点計測: 飽和 4 条件のうち RPS の伸びを評価できず常に未飽和（result は null）。数値を引用しない
- w2c256（ワーカ 2）の各指標: worker_util の条件を満たすセッションが不足し、比が出ていない
- m13 系の rps: M1 スループットにあたり、未飽和のため引用しない
- 判定の根拠の飽和: 判定の CPU/req は worker_util >= 0.9 のセッションを飽和の代理として使う（M1 の飽和判定ではない）
- M1・w2c256 を受け入れ条件の充足とみなすか: 人の判断に残す（出典 0 節）。本ファイルは確定しない

### M5 の参考（判定に入らない）

判定に入らない参考値。claimable が n と一致した経路だけを載せる。

| 経路 | 腕 | CPU/req の比 | 95% 区間 | n | claimable / n |
|---|---|---|---|---|---|
| gate_401 | derived-flags | 1.0014 | 0.9979〜1.0049 | 10 | 50 / 50 |
| gate_401 | sync-direct | 1.0049 | 1.0007〜1.0077 | 10 | 50 / 50 |
| gate_401 | s3-time | 0.9923 | 0.9895〜0.9951 | 10 | 50 / 50 |
| gate_403 | derived-flags | 1.0007 | 0.9971〜1.0029 | 10 | 50 / 50 |
| gate_403 | sync-direct | 1.0022 | 0.9986〜1.0036 | 10 | 50 / 50 |
| gate_403 | s3-time | 0.9884 | 0.9863〜0.9906 | 10 | 50 / 50 |
| gate_429 | derived-flags | 1.0000 | 0.9972〜1.0028 | 10 | 50 / 50 |
| gate_429 | sync-direct | 1.0021 | 0.9986〜1.0056 | 10 | 50 / 50 |
| gate_429 | s3-time | 0.9902 | 0.9887〜0.9915 | 10 | 50 / 50 |
| not_found_404 | derived-flags | 0.9957 | 0.9936〜0.9993 | 10 | 50 / 50 |
| not_found_404 | sync-direct | 1.0021 | 0.9993〜1.0057 | 10 | 50 / 50 |
| not_found_404 | s3-time | 0.9886 | 0.9872〜0.9922 | 10 | 50 / 50 |
| payload_too_large_413 | derived-flags | 0.9983 | 0.9937〜1.0036 | 10 | 50 / 50 |
| payload_too_large_413 | sync-direct | 0.9988 | 0.9954〜1.0019 | 10 | 50 / 50 |
| payload_too_large_413 | s3-time | 0.9947 | 0.9913〜0.9976 | 10 | 50 / 50 |
| malformed_400 | derived-flags | 0.9990 | 0.9936〜1.0027 | 10 | 50 / 50 |
| malformed_400 | sync-direct | 0.9980 | 0.9938〜1.0005 | 10 | 50 / 50 |
| malformed_400 | s3-time | 0.9938 | 0.9894〜0.9980 | 10 | 50 / 50 |

### 限界

- 同一機の loopback 計測（負荷生成とサーバが同じ VM）
- T_ref は別の計測（#1073）由来の下限で、本計測の A/A とは独立
- 複数回の VM 実行にまたがる（持ち越して結合。実行ごとのセッション数は出典 issue1107-s3-production.md を参照）。VM 間差は個別に検証していない
- 実行（VM）ごとの meta.json は未収録のため、実行ごとの環境マニフェストは紐付けていない
- 95% 区間は記録のみで判定に使わない

### 出典

| パス | sha256 |
|---|---|
| benches/reports/data/issue1107-s3-production/base-aa.json | 9fb7eb3d32b56995cbedd2f82846c211af37475f79a40c20b985ec4effb49cfe |
| benches/reports/data/issue1107-s3-production/base.json | cb25cf07d6ec96ac8b440e31b696c9136a6de9354e0238d61702b09cb33bd9d7 |
| benches/reports/data/issue1107-s3-production/derived-flags.json | 203f50da81c6a23d437c1c9aa1baa926de636a2e3974fc130607cd74189b0617 |
| benches/reports/data/issue1107-s3-production/s3-time.json | a9290f38ab6cd8540bed2c5a18fe2a7bb3c5c9fd9aa73e5c7cb3dfe1925b5ae0 |
| benches/reports/data/issue1107-s3-production/sync-direct.json | 503774e883416c88e65bd18c17cb3ce7871fc8bce571a055650195aadf8e4fe7 |
| benches/reports/issue1073-aa-mde.json | c9c68bf50d56216067806641663f52e86d989fde3ee921b7fc16759ebbe89e66 |
| benches/reports/issue1106-s3-preserialize-decision.md | 35f1e9b73da57c7327e70c3b788802f088a77c6a9d7241fccbe449e8e098ee99 |
| benches/reports/issue1107-s3-production.json | 5cc17b3d9071f02ae63735b57b11d256d6fe41ff7940face42daff74fc8cf734 |

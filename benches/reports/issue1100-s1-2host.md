# イシュー #1100: S1 の 2 台構成での計測（基準 tokio・腕 a・腕 b）

S1（コアごとの実行モデル）の腕 (a)（OS スレッドごとの `current_thread` + `SO_REUSEPORT`、#1098）と腕 (b)（1 か所で accept しワーカへ配る、#1099）を、
現行の tokio multi-thread 版（基準）と同じ接続処理・同じ負荷で、2 台構成（サーバ c3-standard-8、負荷生成 c4-standard-16、GCP の内部 IP 経由）で測った。
3 者とも同じバイナリ（`benches/spikes/per-core`、`--arm baseline|a|b`）・ワーカ 2・サーバ CPU 1,2 固定（#1090 の T = 2.5% が成り立つ条件。#1091 と同じ VM 種別）。
基準は #1091 とは別に、この VM 組で測り直した。**単発の計測**で、同日・同 VM 組の相対比較としてだけ読む。公開クレートは変更していない。

結果 JSON（スキーマ v1、`validate-result.sh` 検証済み）はシナリオごとに `benches/reports/issue1100/` に置いた
（`main` = M1・M1'、`slow` / `compress` / `c16384` / `ctrl` / `ws` = AC13、`skew` / `skew2` = 偏り、`perf` = perf の内訳）。

## 結論（採る腕の判定）

- **判定は「どちらも現状では採れない（判定保留）」**。腕を選ぶ前に、AC13 の 2 条件（c=16384 の大量接続、`spawn_blocking` 圧縮の p99）が基準から悪化しており、これは腕 (a)・(b) の**両方**で同じ向きに出た。
- M1（keep-alive の `/health`）: 基準 232.6k RPS（8.48 µs/req）に対し、腕 (a) 251.2k（+8.0%、8.16 µs）、腕 (b) 257.4k（+10.7%、8.06 µs）。c=128 で比べると (a) +6.2%、(b) +8.3%。(b) は (a) より約 2.5%（= T）高い。
- M1（毎回張り直す `/health`）: 基準 67.4k に対し、(a) 74.7k（+10.9%）、(b) 67.2k（-0.2%）。**(a) は (b) より約 11% 高い**。(b) は 1 か所の accept から配る構成で、接続の確立が律速のセルでは基準と変わらなかった。
- 「腕の差が MDE 以下なら (b)」の規則: keep-alive の (a)-(b) 差は T = 2.5% とほぼ同じ（3 倍の 7.5% を大きく下回る）が、接続を張り直すセルでは (a) が (b) を約 11% 上回り、3T を超える。よって規則は単一の腕を指さない（keep-alive のみなら (b)、接続の張り直しが多い負荷なら (a)）。「差が T の 3 倍以上」の Go 条件を満たすのは、keep-alive では基準に対する (b)（+10.7%、c=128 では +8.3%）で、(a) は +8.0%（c=128 で +6.2%）と境界。
- 設定ダンプは 3 者とも既定の上限（スパイク自身の設定ダンプで golden と一致、上限を緩めた構成の数値は使っていない）。

## AC13（退行条件）の結果

| 条件 | 基準 | 腕 (a) | 腕 (b) | 悪化の有無 |
|---|---|---|---|---|
| c=16384 の大量接続（`/health`） | 214k RPS、11.0 µs/req、p99 272 ms、p99.9 3.1 s | 181k（-15%）、14.5 µs（+31%）、p99 62 ms、p99.9 0.67 s | 181k（-16%）、14.5 µs（+31%）、p99 58 ms、p99.9 0.30 s | **悪化**（RPS・CPU/req。p99・p99.9 は改善）。3 者とも既定の同時接続上限（1 万）に当たり、クライアント側のエラーが約 8〜9 千件ある（約 0.5%）ため、M1 としての数値は主張に使わない |
| 長時間の WebSocket（2000 本保持中の `/health`、c=64〜256） | p99 391〜1646 µs | 454〜2117 µs | 304〜1195 µs | (b) は悪化なし。**(a) は c=256 の p99 が対照（WebSocket なしの同構成）比 +20%**（1757 → 2117 µs、基準・(b) は ±2%）で、悪化の可能性あり（単発、要追試）。RSS は 3 者とも約 293 MiB（対照 5〜8 MiB）で同じだけ増加 |
| 遅い非同期ハンドラ（25 ms、c=256・1024） | p99 27.7 / 28.4 ms | 27.5 / 28.7 ms | 27.5 / 28.9 ms | 悪化なし（CPU/req は (a)・(b) が 8.5〜8.8 µs で基準の 11.2〜13.6 µs より低い） |
| `spawn_blocking` 圧縮（128 KiB の gzip、c=64・128・256） | c=256: p99 91 ms、RSS 92 MiB | p99 326 ms（3.6 倍）、RSS 139 MiB | p99 349 ms（3.8 倍）、RSS 140 MiB | **悪化**（c=256。c=64 は +33%、c=128 は ±2%）。RPS は 3 者とも約 6.0〜6.2k で同等 |

腕 (a)・(b) の AC13 の傾向は、WebSocket 保持時の (a) の p99 を除いて互いにほぼ同じで、悪化の原因は腕の選択ではなく「`current_thread` ワーカ + 共有の `spawn_blocking` プール」と「大量接続時の受け付け」にある可能性が高い（未切り分け）。

## 偏り（ワーカ間の比と、特定のワーカへ寄せた負荷）

- 少ない接続（2・4 本、`/health`）の繰り返しでは、ワーカ別の accepted の max/mean は (a) 1.006、(b) 1.000 で、`SO_REUSEPORT` の振り分けは平均では偏らなかった。c=16384 でも (a) 1.019、(b) 1.010。RPS・p99 は 3 者とも同等（`/health` は 2 接続で CPU 7%、4 接続で 16〜18%）。
- 特定のワーカへ接続を寄せる直接の手段は無い（`SO_REUSEPORT` のハッシュは負荷生成機の送信元ポートで決まる）ため、**意図的な偏りは作れていない**。代わりに、CPU を食う圧縮（2 接続の `/compress`、8 回の独立な計測）の RPS の散らばりで見ると、(a) は 3623〜4192（平均 3.9k、最小 -8% / 最大 +6%）、(b) は 5078〜5121（約 5.1k、±0.4%）、基準は 4003〜4113（約 4.0k）。(b) は (a) と基準より約 27〜29% 高く、(a) は基準と同等でばらつきが大きい。これは偏りというより、(a) では accept 先のワーカに圧縮のブロッキング処理が重なる影響の可能性があるが、原因は切り分けていない。

## 確かめたこと（`tokio::spawn`・共有セマフォ）

- ハンドラ内の `tokio::spawn`: 今回の計測用ハンドラは `tokio::spawn` を使わないため、直接は測っていない（未実施。#1100 の「あわせて確かめる」の 1 点目は残課題）。圧縮の `spawn_blocking` は上のとおり。
- 接続を張り直す負荷での共有セマフォの費用: 腕 (a) は accept → permit の順に 2 ワーカで共有する 1 つのセマフォを使い、毎回張り直すセルで基準より約 11% 速かった。共有セマフォが律速になった証拠は出ていない（perf の user 側の上位 3 シンボルには出ていない）。腕 (b) は acceptor が総上限を握る構成で、このセルは基準と同等だった。

## 計測結果（M1・M1'）


## M1 飽和時の処理能力

飽和 4 条件（サーバ固定 CPU の最小コア busy >= 95%、RPS の伸び < 3%、生成機 CPU < 70%、エラー 0）を満たした点だけ数値を載せる。未飽和は理由を示す。

| 実装 | 応答 | 接続寿命 | 判定 | RPS | CPU/req（µs、マシン全体） | 固定 CPU のみ（µs） | サーバ CPU（最小コア%） | 生成機 CPU% | 未達の条件 |
|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 飽和 | 232593 | 8.48 | 8.39 | 98.2 | 20.8 | - |
| tokio | plaintext_small | reconnect_each | 飽和 | 67378 | 31.80 | 29.09 | 98.6 | 27.3 | - |
| arm-a | plaintext_small | keep_alive | 飽和 | 251158 | 8.16 | 7.94 | 99.5 | 22.6 | - |
| arm-a | plaintext_small | reconnect_each | 飽和 | 74747 | 29.80 | 26.52 | 99.1 | 30.0 | - |
| arm-b | plaintext_small | keep_alive | 飽和 | 257392 | 8.06 | 7.78 | 100.0 | 22.9 | - |
| arm-b | plaintext_small | reconnect_each | 飽和 | 67236 | 32.20 | 29.10 | 98.3 | 27.8 | - |

未飽和の点の RPS と CPU/req は主張に使わない。参考の値は下の曲線に残す。

### 接続数の曲線（RPS / CPU/req µs）

| 実装 | 応答 | 接続寿命 | c=64 | c=128 | c=256 | c=512 |
|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 232593 / 8.5 | 238445 / 8.5 | 240533 / 8.5 | 238758 / 8.6 |
| tokio | plaintext_small | reconnect_each | 67378 / 31.8 | 67769 / 31.6 | 67408 / 32.0 | 67493 / 31.6 |
| arm-a | plaintext_small | keep_alive | 251158 / 8.2 | 253211 / 8.2 | 251570 / 8.2 | 247268 / 8.3 |
| arm-a | plaintext_small | reconnect_each | 74747 / 29.8 | 75429 / 29.5 | 74354 / 29.8 | 72705 / 30.3 |
| arm-b | plaintext_small | keep_alive | 257392 / 8.1 | 258136 / 8.0 | 255062 / 8.0 | 251486 / 8.1 |
| arm-b | plaintext_small | reconnect_each | 67236 / 32.2 | 68794 / 32.1 | 69247 / 32.0 | 68149 / 32.7 |

## M1' 開ループ（M1 の 50% / 70% / 90% の到着率）

基準の M1 は同じセルの評価点の RPS（飽和していなければ「基準未飽和」と付ける）。p50 / p99 は CO 補正あり。

| 実装 | 応答 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） | 基準 |
|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 50% | 116296 | 116261 | 528 | 9592 | 飽和 |
| tokio | plaintext_small | keep_alive | 70% | 162815 | 162773 | 689 | 19257 | 飽和 |
| tokio | plaintext_small | keep_alive | 90% | 209334 | 209268 | 1008 | 78109 | 飽和 |
| tokio | plaintext_small | reconnect_each | 50% | 33688 | 33677 | 661 | 1248 | 飽和 |
| tokio | plaintext_small | reconnect_each | 70% | 47164 | 47153 | 828 | 4087 | 飽和 |
| tokio | plaintext_small | reconnect_each | 90% | 60639 | 60622 | 991 | 19356 | 飽和 |
| arm-a | plaintext_small | keep_alive | 50% | 125579 | 125540 | 524 | 21571 | 飽和 |
| arm-a | plaintext_small | keep_alive | 70% | 175810 | 175761 | 668 | 22542 | 飽和 |
| arm-a | plaintext_small | keep_alive | 90% | 226042 | 223306 | 1140 | 156190 | 飽和 |
| arm-a | plaintext_small | reconnect_each | 50% | 37373 | 37363 | 667 | 1998 | 飽和 |
| arm-a | plaintext_small | reconnect_each | 70% | 52323 | 52306 | 867 | 5166 | 飽和 |
| arm-a | plaintext_small | reconnect_each | 90% | 67272 | 67257 | 848 | 44147 | 飽和 |
| arm-b | plaintext_small | keep_alive | 50% | 128695 | 128669 | 510 | 10157 | 飽和 |
| arm-b | plaintext_small | keep_alive | 70% | 180174 | 180115 | 682 | 48262 | 飽和 |
| arm-b | plaintext_small | keep_alive | 90% | 231652 | 229163 | 1310 | 166463 | 飽和 |
| arm-b | plaintext_small | reconnect_each | 50% | 33617 | 33606 | 700 | 2557 | 飽和 |
| arm-b | plaintext_small | reconnect_each | 70% | 47064 | 47049 | 897 | 6144 | 飽和 |
| arm-b | plaintext_small | reconnect_each | 90% | 60512 | 60497 | 1000 | 21814 | 飽和 |

## M5 拒否経路（サーバ VM 内 loopback、固定 CPU とコア分割）

| 実装 | 経路 | 接続寿命 | 接続数 | RPS | CPU/req（µs） | 正常比（RPS） | 飽和 | 分母飽和 |
|---|---|---|---|---|---|---|---|---|

「飽和」が「いいえ」の行は参考値で、主張に使わない。

## 応答の同等性（実装間）

| 実装 | /health（status / 本文 / Content-Type） | /bench/large（status / 本文 sha256 先頭 12 / ヘッダ数） | Date | 404 | 不正 400 |
|---|---|---|---|---|---|
| tokio | 200 / 2 B / (none) | 404 / e3b0c44298fc / 2 | あり | 404 | 400 |
| arm-a | 200 / 2 B / (none) | 404 / e3b0c44298fc / 2 | あり | 404 | 400 |
| arm-b | 200 / 2 B / (none) | 404 / e3b0c44298fc / 2 | あり | 404 | 400 |

## 設定ダンプ（AC8）

- tokio: limits_golden=matched、build=release lto=fat cgu=16、version=per-core-spike+34860c036933
- arm-a: limits_golden=matched、build=release lto=fat cgu=16、version=per-core-spike+34860c036933
- arm-b: limits_golden=matched、build=release lto=fat cgu=16、version=per-core-spike+34860c036933

S1 の 3 腕の上限は、スパイク自身の設定ダンプ（\`per-core-spike --print-config\`）で golden（sha256 975b38e5041d7a2d）の項目を照合し、あわせて golden テストの通過とスパイクの \`build_server\` が上限系の設定メソッドを呼ばないことを確かめた。ダンプに無い golden の項目（http_default_max_body_bytes, keep_alive, rebind_backlog_drain_limit, streaming_channel_capacity）は照合していない。有効な feature（compression, websocket）はビルド時の指定で、既定の構成（plain）では WebSocket・圧縮を登録しない。

## 環境

- マシン種別: server=c3-standard-8 / client=c4-standard-16、nproc: 8 / 16
- サーバ固定 CPU: 1,2、負荷: oha 1.15.0、接続数 64 128 256 512、窓 10 s（warmup 2 s）x 3 回
- 取得不可の項目: governor, rustc, turbo

## perf の内訳（perf スライス、keep-alive・毎回張り直しとも接続 128）（user / kernel）

c3 は PMU が使えないため HW カウンタは取らない。(1) 固定 CPU の /proc/stat の内訳（M1 の評価点、%）と、(2) `perf record -e cpu-clock` のサンプルの kernel 割合（サーバプロセスのみ。softirq の一部は含まない。カーネルモジュール（`[gve]`・`[sch_fq_codel]` 等）の分も kernel に数える）を示す。

| 実装 | 応答 | 接続寿命 | user% | sys% | softirq% | irq% | steal% | idle% | perf kernel% | perf user% | 主な user 側シンボル（上位 3） |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 34.4 | 45.0 | 19.8 | 0.0 | 0.0 | 0.8 | 67.1 | 32.9 | fandhe_backend_http::request::parse_requ 4.8%; fandhe_backend_core::server::handle_conn 4.8%; 0x000000000000099a 1.8% |
| tokio | plaintext_small | reconnect_each | 26.4 | 43.5 | 29.0 | 0.0 | 0.0 | 1.1 | 73.5 | 26.4 | fandhe_backend_http::request::parse_requ 2.2%; fandhe_backend_core::server::handle_conn 2.2%; \<fandhe_backend_core::server::BoundServe 1.6% |
| arm-a | plaintext_small | keep_alive | 31.6 | 47.3 | 20.9 | 0.0 | 0.0 | 0.2 | 68.2 | 31.8 | fandhe_backend_http::request::parse_requ 5.3%; fandhe_backend_core::server::handle_conn 3.4%; 0x000000000000099a 2.3% |
| arm-a | plaintext_small | reconnect_each | 23.4 | 43.7 | 32.3 | 0.0 | 0.0 | 0.6 | 75.3 | 24.7 | fandhe_backend_http::request::parse_requ 2.5% |
| arm-b | plaintext_small | keep_alive | 31.2 | 48.1 | 20.7 | 0.0 | 0.0 | 0.0 | 68.5 | 31.4 | fandhe_backend_http::request::parse_requ 5.6%; fandhe_backend_core::server::handle_conn 3.4%; 0x000000000000099a 2.0% |
| arm-b | plaintext_small | reconnect_each | 24.8 | 44.4 | 30.3 | 0.0 | 0.0 | 0.5 | 74.3 | 25.7 | fandhe_backend_http::request::parse_requ 2.3% |

プロセス単位の user / sys（µs/req、`/proc/<pid>/stat` の増分）:

| 実装 | 応答 | 接続寿命 | user | sys |
|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 2.93 | 5.50 |
| tokio | plaintext_small | reconnect_each | 7.66 | 20.91 |
| arm-a | plaintext_small | keep_alive | 2.46 | 5.33 |
| arm-a | plaintext_small | reconnect_each | 6.16 | 20.09 |
| arm-b | plaintext_small | keep_alive | 2.42 | 5.35 |
| arm-b | plaintext_small | reconnect_each | 7.12 | 21.64 |

## AC13・偏り・少接続の閉ループと開ループの表

各表の RPS・p99・RSS はスライス内の 2〜3 回の中央値（p50/p99 は RPS の中央の試行の値で、結果 JSON と同じ選び方。開ループの表も同じ）。エラー列は oha の接続エラーと非 2xx の合計。

### slow（25 ms の非同期ハンドラ）

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | slow_async_25ms | keep_alive | 256 | 9633 | 13.56 | 26471 | 27712 | 37181 | 7.1 | 0 | 5.7 |
| arm-a | slow_async_25ms | keep_alive | 256 | 9640 | 8.52 | 26488 | 27548 | 42507 | 6.7 | 0 | 4.0 |
| arm-b | slow_async_25ms | keep_alive | 256 | 9648 | 8.73 | 26481 | 27523 | 36504 | 6.8 | 0 | 4.1 |
| tokio | slow_async_25ms | keep_alive | 1024 | 37200 | 11.19 | 26719 | 28389 | 51214 | 15.4 | 0 | 20.6 |
| arm-a | slow_async_25ms | keep_alive | 1024 | 37782 | 8.48 | 26868 | 28681 | 41701 | 15.1 | 0 | 15.5 |
| arm-b | slow_async_25ms | keep_alive | 1024 | 37614 | 8.84 | 27043 | 28890 | 39122 | 14.9 | 0 | 16.3 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | slow_async_25ms | keep_alive | 4816 | 4803 | 25853 | 27046 |
| tokio | slow_async_25ms | keep_alive | 6742 | 6723 | 25789 | 26966 |
| tokio | slow_async_25ms | keep_alive | 8669 | 8645 | 25918 | 27214 |
| arm-a | slow_async_25ms | keep_alive | 4819 | 4806 | 26272 | 26882 |
| arm-a | slow_async_25ms | keep_alive | 6747 | 6729 | 26357 | 26862 |
| arm-a | slow_async_25ms | keep_alive | 8675 | 8651 | 25869 | 26985 |
| arm-b | slow_async_25ms | keep_alive | 4824 | 4811 | 26342 | 26824 |
| arm-b | slow_async_25ms | keep_alive | 6753 | 6734 | 26281 | 27075 |
| arm-b | slow_async_25ms | keep_alive | 8683 | 8659 | 25790 | 31249 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [3571, 3602] | 1.004 | [523, 533] |
| arm-b | [3587, 3586] | 1.000 | [512, 512] |
| tokio | [None] | - | [None] |

### compress（128 KiB を gzip、spawn_blocking）

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | gzip_128k_spawn_blocking | keep_alive | 64 | 6137 | 325.26 | 10137 | 23998 | 38826 | 75.8 | 0 | 99.2 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 64 | 6176 | 325.45 | 8907 | 32044 | 44463 | 87.5 | 0 | 100.0 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 64 | 6244 | 320.96 | 9970 | 32549 | 42914 | 88.7 | 0 | 99.9 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 128 | 6150 | 325.24 | 19915 | 47556 | 62771 | 86.9 | 0 | 99.7 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 128 | 6087 | 329.54 | 20616 | 46690 | 62363 | 99.3 | 0 | 100.0 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 128 | 6162 | 325.81 | 20190 | 46970 | 62615 | 95.2 | 0 | 100.0 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 256 | 6056 | 344.07 | 41020 | 91141 | 120385 | 92.4 | 0 | 99.6 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 256 | 5940 | 340.15 | 27280 | 325565 | 501049 | 139.3 | 0 | 99.9 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 256 | 6026 | 337.57 | 26825 | 349193 | 568582 | 139.5 | 0 | 99.7 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | gzip_128k_spawn_blocking | keep_alive | 3068 | 3067 | 727 | 1588 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 4295 | 4294 | 834 | 2238 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 5523 | 5522 | 985 | 2739 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 3087 | 3086 | 763 | 2026 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 4322 | 4321 | 818 | 2600 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 5558 | 5557 | 1462 | 12249 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 3121 | 3120 | 729 | 1689 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 4370 | 4369 | 923 | 2548 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 5619 | 5617 | 1272 | 7289 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [2236, 2344] | 1.024 | [138, 152] |
| arm-b | [2257, 2295] | 1.008 | [163, 163] |
| tokio | [None] | - | [None] |

### c=16384（大量接続）

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 16384 | 214408 | 11.03 | 1712 | 271941 | 3091181 | 96.9 | 9119 | 99.9 |
| arm-a | plaintext_small | keep_alive | 16384 | 181317 | 14.49 | 52850 | 61674 | 672309 | 99.0 | 7860 | 100.0 |
| arm-b | plaintext_small | keep_alive | 16384 | 180669 | 14.49 | 53710 | 58440 | 302330 | 92.7 | 9038 | 100.0 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 107203 | 107173 | 506 | 10052 |
| tokio | plaintext_small | keep_alive | 150085 | 150042 | 616 | 37616 |
| tokio | plaintext_small | keep_alive | 192967 | 192913 | 822 | 32688 |
| arm-a | plaintext_small | keep_alive | 90658 | 90631 | 358 | 2177 |
| arm-a | plaintext_small | keep_alive | 126921 | 126886 | 506 | 9425 |
| arm-a | plaintext_small | keep_alive | 163185 | 163132 | 602 | 32065 |
| arm-b | plaintext_small | keep_alive | 90334 | 90308 | 345 | 1910 |
| arm-b | plaintext_small | keep_alive | 126468 | 126423 | 511 | 23158 |
| arm-b | plaintext_small | keep_alive | 162602 | 162551 | 608 | 17115 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [31472, 30325] | 1.019 | [5675, 5136] |
| arm-b | [27604, 27066] | 1.010 | [5000, 5000] |
| tokio | [None] | - | [None] |

### 対照（ac13 構成の /health、WebSocket なし）

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 64 | 231924 | 8.63 | 273 | 390 | 536 | 5.5 | 0 | 98.3 |
| arm-a | plaintext_small | keep_alive | 64 | 247474 | 8.34 | 254 | 441 | 567 | 5.5 | 0 | 98.8 |
| arm-b | plaintext_small | keep_alive | 64 | 255149 | 8.07 | 249 | 310 | 507 | 5.1 | 0 | 99.9 |
| tokio | plaintext_small | keep_alive | 128 | 238490 | 8.47 | 535 | 782 | 1019 | 6.4 | 0 | 99.1 |
| arm-a | plaintext_small | keep_alive | 128 | 250176 | 8.20 | 512 | 946 | 1275 | 6.7 | 0 | 98.7 |
| arm-b | plaintext_small | keep_alive | 128 | 256150 | 7.98 | 496 | 580 | 957 | 5.9 | 0 | 100.0 |
| tokio | plaintext_small | keep_alive | 256 | 236947 | 8.58 | 1090 | 1645 | 1796 | 8.3 | 0 | 100.0 |
| arm-a | plaintext_small | keep_alive | 256 | 249706 | 8.25 | 967 | 1757 | 1878 | 8.5 | 0 | 100.0 |
| arm-b | plaintext_small | keep_alive | 256 | 254741 | 8.03 | 1003 | 1173 | 1502 | 7.5 | 0 | 100.0 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 115961 | 115926 | 514 | 9776 |
| tokio | plaintext_small | keep_alive | 162346 | 162293 | 684 | 20302 |
| tokio | plaintext_small | keep_alive | 208731 | 208672 | 979 | 41759 |
| arm-a | plaintext_small | keep_alive | 123736 | 123694 | 510 | 10962 |
| arm-a | plaintext_small | keep_alive | 173231 | 173184 | 656 | 32761 |
| arm-a | plaintext_small | keep_alive | 222726 | 220443 | 1072 | 126657 |
| arm-b | plaintext_small | keep_alive | 127574 | 127538 | 510 | 16074 |
| arm-b | plaintext_small | keep_alive | 178604 | 178552 | 676 | 19820 |
| arm-b | plaintext_small | keep_alive | 229634 | 227708 | 1241 | 131829 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [17177, 16771] | 1.012 | [215, 218] |
| arm-b | [17752, 17137] | 1.018 | [128, 128] |
| tokio | [None] | - | [None] |

### 長時間 WebSocket 2000 本を保持したまま /health

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 64 | 229086 | 8.73 | 274 | 391 | 566 | 292.7 | 0 | 98.3 |
| arm-a | plaintext_small | keep_alive | 64 | 245433 | 8.44 | 253 | 454 | 611 | 292.4 | 0 | 98.7 |
| arm-b | plaintext_small | keep_alive | 64 | 253693 | 8.08 | 249 | 304 | 501 | 292.0 | 0 | 99.9 |
| tokio | plaintext_small | keep_alive | 128 | 235695 | 8.56 | 540 | 793 | 1335 | 293.6 | 0 | 99.1 |
| arm-a | plaintext_small | keep_alive | 128 | 248485 | 8.32 | 506 | 997 | 1293 | 293.7 | 0 | 98.9 |
| arm-b | plaintext_small | keep_alive | 128 | 255550 | 8.00 | 497 | 582 | 1096 | 292.8 | 0 | 100.0 |
| tokio | plaintext_small | keep_alive | 256 | 237144 | 8.61 | 1056 | 1646 | 2144 | 295.1 | 0 | 100.0 |
| arm-a | plaintext_small | keep_alive | 256 | 247962 | 8.27 | 1014 | 2117 | 2332 | 295.5 | 0 | 99.9 |
| arm-b | plaintext_small | keep_alive | 256 | 253143 | 8.06 | 1000 | 1195 | 1835 | 294.3 | 0 | 100.0 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 114543 | 114506 | 483 | 15304 |
| tokio | plaintext_small | keep_alive | 160360 | 160315 | 653 | 20064 |
| tokio | plaintext_small | keep_alive | 206177 | 206116 | 988 | 47975 |
| arm-a | plaintext_small | keep_alive | 122716 | 122677 | 509 | 20360 |
| arm-a | plaintext_small | keep_alive | 171803 | 171746 | 634 | 22829 |
| arm-a | plaintext_small | keep_alive | 220889 | 218418 | 1047 | 127094 |
| arm-b | plaintext_small | keep_alive | 126846 | 126807 | 492 | 25219 |
| arm-b | plaintext_small | keep_alive | 177585 | 177543 | 685 | 25066 |
| arm-b | plaintext_small | keep_alive | 228323 | 226355 | 1236 | 128942 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [17711, 18112] | 1.011 | [197, 249] |
| arm-b | [18373, 17962] | 1.011 | [128, 128] |
| tokio | [None] | - | [None] |

WebSocket 保持: {"impl": "tokio", "held": 2000, "failed": 0}

WebSocket 保持: {"impl": "tokio", "sockets_at_end": 2000}

WebSocket 保持: {"impl": "arm-a", "held": 2000, "failed": 0}

WebSocket 保持: {"impl": "arm-a", "sockets_at_end": 2000}

WebSocket 保持: {"impl": "arm-b", "held": 2000, "failed": 0}

WebSocket 保持: {"impl": "arm-b", "sockets_at_end": 2000}

### 少接続（2・4 本）の /health

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 2 | 17564 | 9.02 | 100 | 306 | 494 | 4.4 | 0 | 7.0 |
| arm-a | plaintext_small | keep_alive | 2 | 17224 | 8.69 | 102 | 343 | 428 | 4.2 | 0 | 6.9 |
| arm-b | plaintext_small | keep_alive | 2 | 17032 | 9.81 | 103 | 332 | 473 | 4.2 | 0 | 8.1 |
| tokio | plaintext_small | keep_alive | 4 | 36648 | 9.82 | 104 | 246 | 345 | 4.4 | 0 | 18.1 |
| arm-a | plaintext_small | keep_alive | 4 | 36234 | 8.98 | 104 | 260 | 384 | 4.2 | 0 | 16.1 |
| arm-b | plaintext_small | keep_alive | 4 | 35791 | 9.34 | 105 | 265 | 397 | 4.2 | 0 | 16.8 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | plaintext_small | keep_alive | 8782 | 8779 | 151 | 203 |
| tokio | plaintext_small | keep_alive | 12295 | 12292 | 165 | 241 |
| tokio | plaintext_small | keep_alive | 15808 | 15803 | 175 | 267 |
| arm-a | plaintext_small | keep_alive | 8611 | 8609 | 146 | 199 |
| arm-a | plaintext_small | keep_alive | 12056 | 12053 | 155 | 230 |
| arm-a | plaintext_small | keep_alive | 15501 | 15497 | 161 | 256 |
| arm-b | plaintext_small | keep_alive | 8515 | 8513 | 144 | 193 |
| arm-b | plaintext_small | keep_alive | 11922 | 11919 | 156 | 237 |
| arm-b | plaintext_small | keep_alive | 15328 | 15324 | 169 | 329 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [2532, 2502] | 1.006 | [140, 140] |
| arm-b | [2508, 2506] | 1.000 | [128, 128] |
| tokio | [None] | - | [None] |

### 少接続 2 本の compress（偏り）

| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tokio | gzip_128k_spawn_blocking | keep_alive | 2 | 4009 | 332.45 | 452 | 843 | 1003 | 8.8 | 0 | 65.7 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 2 | 3948 | 295.28 | 401 | 1035 | 1447 | 13.6 | 0 | 50.6 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 2 | 5091 | 284.04 | 379 | 627 | 856 | 6.4 | 0 | 72.9 |

開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%、接続 256、p50 / p99 は CO 補正あり）:

| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |
|---|---|---|---|---|---|---|
| tokio | gzip_128k_spawn_blocking | keep_alive | 2004 | 2003 | 460 | 1023 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 2806 | 2805 | 706 | 1505 |
| tokio | gzip_128k_spawn_blocking | keep_alive | 3608 | 3607 | 767 | 1978 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 1973 | 1972 | 459 | 1277 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 2763 | 2762 | 709 | 1873 |
| arm-a | gzip_128k_spawn_blocking | keep_alive | 3553 | 3552 | 736 | 2346 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 2545 | 2544 | 701 | 1615 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 3563 | 3562 | 737 | 2258 |
| arm-b | gzip_128k_spawn_blocking | keep_alive | 4582 | 4581 | 1005 | 3249 |

ワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:

| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |
|---|---|---|---|
| arm-a | [961, 907] | 1.029 | [140, 134] |
| arm-b | [982, 981] | 1.001 | [128, 128] |
| tokio | [None] | - | [None] |

## 再現手順

前提・VM の作成と後片付けは `benches/reports/issue1091-baseline.md` の「再現手順」と同じ（Cloud NAT・Cloud Router・外部 IP なし・短い `BENCH_GCP_MAX_RUN_DURATION`）。

1. `run.sh create` → 60〜90 秒待つ → `run.sh prepare <run-id>` → `run.sh detach <run-id> build -- bash benches/baseline-2host.sh build-s1`（スパイクを 1 回ビルドし、`plain` と `ac13` の起動ラッパーを作る。ワーカ数は `S1_WORKERS`、既定 2）
2. サーバは `BENCH_SERVER_CMD='BASELINE_BUILD_DIR=$HOME/s1-build/<plain|ac13> bash benches/baseline-2host.sh serve --max-seconds 4800'` で起動する（`measure` が起動）。負荷は `run.sh measure <run-id> -- bash benches/baseline-2host.sh drive --impls "tokio arm-a arm-b" ...`。今回のスライス:
   - `main`（plain）: `--cells "small-ka small-rc"`（`--install-oha` は初回のみ）
   - `slow`（ac13）: `--cells slow-ka --conns "256 1024" --runs 2`
   - `compress`（ac13）: `--cells compress-ka --conns "64 128 256" --runs 2`
   - `c16384`（ac13）: `--cells small-ka --conns 16384 --runs 2`
   - `ctrl`（ac13）: `--cells small-ka --conns "64 128 256" --runs 2`、`ws`（ac13）: 同じ設定に `--ws-hold 2000`
   - `skew`（plain）: `--cells small-ka --conns "2 4" --runs 3`、`skew2`（ac13）: `--cells compress-ka --conns 2 --runs 8 --open-runs 1 --perf-secs 0`
   - `perf`（plain）: `--cells "small-ka small-rc" --conns 128 --runs 1 --open-runs 1 --perf-secs 10`
3. 各 `measure` の前に前回の `client.out` / `server.log` を回収する。サーバ側の統計（`~/s1-stats-<impl>.json`）は `run.sh exec` で読む（偏りの比）
4. 手元で `baseline-2host.sh assemble --run-dir <dir> --out <json>`（結果 JSON、検証込み）、`render --input <json>`、`python3 benches/lib/s1_summary.py --client ... --server ... --stats ...`（AC13 の閉ループ・開ループ・偏りの表）

実時間と費用: VM 稼働 約 1 時間 30 分（ビルド 5 分、スライス計 約 80 分）。VM + ディスク + NAT の費用は 3〜4 USD の見込み（上限 25 USD）。

## 限界

- **単発**。VM は 1 組・1 日、各点は 3 回（AC13 は 2 回、`skew2` は 8 回）の中央値。差が 5% 前後の比較は T = 2.5% の 2 倍程度で、順位を断定しない。#1091 とは別の VM 組のため、#1091 の絶対値（fandhe）とは直接比べない。
- 基準 `tokio` は fandhe の `BoundServer::run` ではなく、スパイクの `--arm baseline`（同じバイナリ・同じハンドラで `Server::bind().run()` を呼ぶ）。fandhe 本体（`core-bench`）とは別に測った値。
- 設定ダンプの `matched` は、スパイク自身の `--print-config`（`src/limits.rs`。core の定数の写しはテストで server.rs と照合）の値を golden の項目と突き合わせ、golden テストの通過とスパイクの `build_server` が上限系の設定メソッドを呼ばないことを確かめたことによる。ダンプに無い golden の項目（`http_default_max_body_bytes`・`keep_alive`・`rebind_backlog_drain_limit`・`streaming_channel_capacity`）は照合していない。`--ac13` の構成だけ WebSocket と圧縮を登録する（上限には影響しない）。
- M1' の到着率は各腕の自分の M1 の 50/70/90% で、腕ごとに異なる（(a)・(b) は基準より高い）。90% の p99 は腕間で比べない。50%（約 12 万 RPS 台で近い）の p99 はスライスにより、基準 9.6〜12 ms、(a) 11〜22 ms、(b) 9.6〜17 ms と散らばり、腕の差とは読まない。
- c=16384 は 3 者とも既定の同時接続上限（1 万）に当たり、クライアント側のエラーが残る（飽和の 4 条件の「エラー 0」を満たさない）。このため M1 としての数値ではなく相対比較のみ。
- PMU は c3 に無いため perf は `cpu-clock` のみ。3 者の kernel 割合（カーネルモジュールを含む）は 67〜69%（keep-alive）・74〜75%（毎回張り直し）でほぼ同じ。
- 特定ワーカへの偏りを意図的に作れていない（上記）。ハンドラ内の `tokio::spawn` は未測定。
- 結果 JSON は、レビュー指摘（上限の照合・feature の記録・perf のカーネルモジュール分類）を反映して生データから再生成した。`build.json` は VM が作ったものの上限・feature の項目だけを、現行ソースのスパイク（`limits.rs` は計測時のコミットから変更なし）の設定ダンプで再評価して差し替えたもので、結果 JSON の `build.json` の sha256 は VM 上のファイルと違う。
- 各スライスの記録上の commit が 2 種ある（前半はハーネス修正前、後半は修正後）。違いは実装名 `arm-a` / `arm-b` の PERF 要求の受け付けだけで、計測の対象バイナリは同じ。`main` の perf は `perf` スライスで測り直した。
- 生データ（`client-*.out`・`server-*.log`・統計・環境マニフェスト）は git に入れない。

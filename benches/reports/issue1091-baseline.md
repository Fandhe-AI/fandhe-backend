# イシュー #1091: 全比較実装のベースライン（M1・M1'・M5 と perf の内訳）

計画 v4 Phase 0 の項 9。2 台構成（サーバ c3-standard-8、負荷生成 c4-standard-16、GCP の同一サブネット内の内部 IP 経由）で、
比較実装 4 種の M1（飽和時の RPS と CPU/req）・M1'（開ループの p50/p99）・M5（拒否経路）と perf の内訳を取った。**単発の計測**で、
同日・同 VM 組の相対比較としてだけ読む。結果 JSON は `issue1091-baseline.json`（スキーマ v1、`validate-result.sh` で検証済み）、補助は `issue1091-baseline.ext.json`。

## 対象と範囲（承認済みの絞り込み）

- 対象: fandhe（`core-bench`）・axum（`crates/axum-ref`、受け入れ判定の基準）・hyper（`benches/refs/hyper-ref`、同じ tokio 上の床）・actix（`benches/refs/actix-ref`、コアごとの thread-per-core の代表で S1・#1100 に関係）。
- 除外: may-minihttp（#1082 のとおりリクエストヘッドのバッファが無制限で、既定の上限と比べられない）、ntex・xitca（範囲を絞るため）。
- 指標は M1・M1'・M5 のみ（M2〜M4 は範囲外）。全実装 x M1〜M5 の受け入れ条件は満たさないため PR は `Refs #1091`。
- 軸: 応答サイズ（`GET /health` の 2 バイト、`GET /bench/large` の約 3.5 KB の JSON + 追加ヘッダ 10 本）x 接続寿命（keep-alive、毎回張り直し）。サーバは CPU 1,2 に固定（#1090 の A/A の T = 2.5% と同じ条件）。
- 全実装を `bench-compare` プロファイル（LTO fat・codegen-units 1・panic unwind）でビルド。fandhe の既定の上限は `limits.golden` と一致（golden テスト通過）。参照実装は上流の既定のまま。

## 読み方の要点（単発のため断定しない）

- keep-alive の `/health` の RPS は actix 256k、fandhe 245k、hyper 236k、axum 207k。fandhe と actix・hyper の差は 5% 前後で、A/A のノイズ幅（#1090 の T = 2.5%）の 2 倍程度。axum だけが 15〜18% 低い。
- CPU/req（マシン全体）も同じ並び（actix 7.9、hyper 8.5、fandhe 8.3、axum 9.7 µs）。差は小さく、固定 CPU の時間の 60〜70% は 4 実装共通の kernel（sys + softirq）。
- 毎回張り直すセルは RPS が約 1/3.5 に落ち、CPU/req は 31〜38 µs でほぼ全て kernel（接続の確立と破棄）。axum・hyper はサーバの最小コア busy が 95% に届かず未飽和（数字を載せない）。
- 大応答（約 3.5 KB + 追加ヘッダ 10 本）は hyper が最小（keep-alive で 176k、11.5 µs）、fandhe は 159〜163k（12.5〜12.8 µs）で、actix・hyper より 5〜8% 遅い。fandhe の user 側の上位に `BenchHandler`（JSON 本文とヘッダの組み立て）が出る。
- `/health` の応答ヘッダは実装で違う（fandhe・hyper は `Content-Type` なし、axum・actix は `text/plain; charset=utf-8` を付ける）。#1080 の比較条件のとおり各実装の既定のままだが、2 バイトの応答では axum の差の一部になりうる。
- 負荷生成機の CPU は最大 27%（70% 未満）。負荷時 RSS は本ベースラインの対象外（M3）。


## M1 飽和時の処理能力

飽和 4 条件（サーバ固定 CPU の最小コア busy >= 95%、RPS の伸び < 3%、生成機 CPU < 70%、エラー 0）を満たした点だけ数値を載せる。未飽和は理由を示す。

| 実装 | 応答 | 接続寿命 | 判定 | RPS | CPU/req（µs、マシン全体） | 固定 CPU のみ（µs） | サーバ CPU（最小コア%） | 生成機 CPU% | 未達の条件 |
|---|---|---|---|---|---|---|---|---|---|
| fandhe | plaintext_small | keep_alive | 飽和 | 245136 | 8.25 | 8.08 | 99.2 | 20.4 | - |
| fandhe | plaintext_small | reconnect_each | 飽和 | 66877 | 32.26 | 29.21 | 98.6 | 26.6 | - |
| fandhe | json_headers_kb | keep_alive | 飽和 | 159043 | 12.82 | 12.42 | 99.0 | 18.0 | - |
| fandhe | json_headers_kb | reconnect_each | 飽和 | 58388 | 36.73 | 33.51 | 98.7 | 25.1 | - |
| axum | plaintext_small | keep_alive | 飽和 | 207163 | 9.66 | 9.54 | 99.3 | 17.6 | - |
| axum | plaintext_small | reconnect_each | 未飽和 | - | - | - | 93.6 | 20.4 | server_cpu |
| axum | json_headers_kb | keep_alive | 飽和 | 132996 | 14.55 | 14.35 | 97.7 | 15.0 | - |
| axum | json_headers_kb | reconnect_each | 未飽和 | - | - | - | 90.2 | 17.1 | server_cpu |
| hyper | plaintext_small | keep_alive | 飽和 | 236296 | 8.47 | 8.37 | 99.2 | 19.5 | - |
| hyper | plaintext_small | reconnect_each | 未飽和 | - | - | - | 88.2 | 25.1 | server_cpu |
| hyper | json_headers_kb | keep_alive | 飽和 | 175766 | 11.48 | 11.20 | 99.3 | 19.0 | - |
| hyper | json_headers_kb | reconnect_each | 未飽和 | - | - | - | 89.6 | 24.6 | server_cpu |
| actix | plaintext_small | keep_alive | 飽和 | 256284 | 7.93 | 7.80 | 99.9 | 21.4 | - |
| actix | plaintext_small | reconnect_each | 飽和 | 66824 | 32.70 | 29.60 | 99.1 | 26.6 | - |
| actix | json_headers_kb | keep_alive | 飽和 | 173927 | 11.74 | 11.50 | 100.0 | 19.3 | - |
| actix | json_headers_kb | reconnect_each | 飽和 | 58691 | 36.24 | 32.85 | 96.8 | 26.5 | - |

未飽和の点の RPS と CPU/req は主張に使わない。参考の値は下の曲線に残す。

### 接続数の曲線（RPS / CPU/req µs）

| 実装 | 応答 | 接続寿命 | c=64 | c=128 | c=256 | c=512 |
|---|---|---|---|---|---|---|
| fandhe | plaintext_small | keep_alive | 237220 / 8.4 | 245136 / 8.2 | 245725 / 8.3 | 244458 / 8.4 |
| fandhe | plaintext_small | reconnect_each | 66877 / 32.3 | 67256 / 32.2 | 67244 / 32.3 | 67206 / 32.4 |
| fandhe | json_headers_kb | keep_alive | 159043 / 12.8 | 163026 / 12.5 | 163213 / 12.6 | 162328 / 12.6 |
| fandhe | json_headers_kb | reconnect_each | 58388 / 36.7 | 59091 / 36.4 | 59107 / 36.6 | 59642 / 36.3 |
| axum | plaintext_small | keep_alive | 199931 / 9.8 | 207163 / 9.7 | 203161 / 9.9 | 202724 / 9.9 |
| axum | plaintext_small | reconnect_each | 49351 / 37.8 | 52855 / 37.8 | 52914 / 37.9 | 52596 / 37.8 |
| axum | json_headers_kb | keep_alive | 132996 / 14.6 | 134552 / 14.6 | 134772 / 14.4 | 136058 / 14.4 |
| axum | json_headers_kb | reconnect_each | 41669 / 45.0 | 41900 / 45.8 | 42189 / 45.6 | 41917 / 45.7 |
| hyper | plaintext_small | keep_alive | 226634 / 8.7 | 236296 / 8.5 | 238236 / 8.5 | 239153 / 8.4 |
| hyper | plaintext_small | reconnect_each | 59316 / 31.1 | 63096 / 30.8 | 63390 / 30.9 | 63310 / 31.1 |
| hyper | json_headers_kb | keep_alive | 168599 / 11.8 | 175766 / 11.5 | 174396 / 11.6 | 171006 / 11.8 |
| hyper | json_headers_kb | reconnect_each | 53491 / 34.9 | 56598 / 34.9 | 56817 / 35.0 | 56920 / 35.0 |
| actix | plaintext_small | keep_alive | 256284 / 7.9 | 248198 / 8.2 | 244259 / 8.3 | 242873 / 8.3 |
| actix | plaintext_small | reconnect_each | 64335 / 32.9 | 66824 / 32.7 | 67320 / 33.0 | 64786 / 33.0 |
| actix | json_headers_kb | keep_alive | 167468 / 12.2 | 173927 / 11.7 | 173042 / 11.8 | 170644 / 12.0 |
| actix | json_headers_kb | reconnect_each | 58691 / 36.2 | 60096 / 36.1 | 60004 / 36.7 | 59199 / 36.6 |

## M1' 開ループ（M1 の 50% / 70% / 90% の到着率）

基準の M1 は同じセルの評価点の RPS（飽和していなければ「基準未飽和」と付ける）。p50 / p99 は CO 補正あり。

| 実装 | 応答 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） | 基準 |
|---|---|---|---|---|---|---|---|---|
| fandhe | plaintext_small | keep_alive | 50% | 122568 | 122529 | 523 | 16587 | 飽和 |
| fandhe | plaintext_small | keep_alive | 70% | 171595 | 171541 | 698 | 22701 | 飽和 |
| fandhe | plaintext_small | keep_alive | 90% | 220622 | 217956 | 1110 | 130681 | 飽和 |
| fandhe | plaintext_small | reconnect_each | 50% | 33438 | 33429 | 660 | 1410 | 飽和 |
| fandhe | plaintext_small | reconnect_each | 70% | 46813 | 46788 | 837 | 6332 | 飽和 |
| fandhe | plaintext_small | reconnect_each | 90% | 60189 | 60167 | 977 | 52336 | 飽和 |
| fandhe | json_headers_kb | keep_alive | 50% | 79521 | 79496 | 540 | 11957 | 飽和 |
| fandhe | json_headers_kb | keep_alive | 70% | 111330 | 111299 | 748 | 31618 | 飽和 |
| fandhe | json_headers_kb | keep_alive | 90% | 143138 | 143098 | 873 | 70563 | 飽和 |
| fandhe | json_headers_kb | reconnect_each | 50% | 29194 | 29171 | 652 | 2994 | 飽和 |
| fandhe | json_headers_kb | reconnect_each | 70% | 40871 | 40859 | 823 | 6390 | 飽和 |
| fandhe | json_headers_kb | reconnect_each | 90% | 52549 | 52240 | 946 | 11386 | 飽和 |
| axum | plaintext_small | keep_alive | 50% | 103581 | 103554 | 507 | 4560 | 飽和 |
| axum | plaintext_small | keep_alive | 70% | 145013 | 144970 | 701 | 37669 | 飽和 |
| axum | plaintext_small | keep_alive | 90% | 186446 | 186390 | 985 | 44341 | 飽和 |
| axum | json_headers_kb | keep_alive | 50% | 66497 | 66480 | 525 | 3957 | 飽和 |
| axum | json_headers_kb | keep_alive | 70% | 93097 | 93070 | 747 | 8986 | 飽和 |
| axum | json_headers_kb | keep_alive | 90% | 119696 | 119666 | 872 | 44850 | 飽和 |
| hyper | plaintext_small | keep_alive | 50% | 118147 | 118113 | 527 | 27785 | 飽和 |
| hyper | plaintext_small | keep_alive | 70% | 165407 | 165367 | 697 | 21293 | 飽和 |
| hyper | plaintext_small | keep_alive | 90% | 212666 | 209202 | 1130 | 91363 | 飽和 |
| hyper | json_headers_kb | keep_alive | 50% | 87883 | 87856 | 543 | 4937 | 飽和 |
| hyper | json_headers_kb | keep_alive | 70% | 123036 | 123006 | 791 | 28112 | 飽和 |
| hyper | json_headers_kb | keep_alive | 90% | 158189 | 158148 | 811 | 59999 | 飽和 |
| actix | plaintext_small | keep_alive | 50% | 128142 | 128106 | 526 | 23780 | 飽和 |
| actix | plaintext_small | keep_alive | 70% | 179398 | 179338 | 714 | 33673 | 飽和 |
| actix | plaintext_small | keep_alive | 90% | 230655 | 227041 | 1616 | 183033 | 飽和 |
| actix | plaintext_small | reconnect_each | 50% | 33411 | 33400 | 773 | 2397 | 飽和 |
| actix | plaintext_small | reconnect_each | 70% | 46776 | 46763 | 895 | 4459 | 飽和 |
| actix | plaintext_small | reconnect_each | 90% | 60141 | 60069 | 1504 | 52066 | 飽和 |
| actix | json_headers_kb | keep_alive | 50% | 86963 | 86934 | 531 | 6928 | 飽和 |
| actix | json_headers_kb | keep_alive | 70% | 121748 | 121717 | 783 | 38985 | 飽和 |
| actix | json_headers_kb | keep_alive | 90% | 156534 | 156499 | 763 | 53986 | 飽和 |
| actix | json_headers_kb | reconnect_each | 50% | 29345 | 29336 | 750 | 1799 | 飽和 |
| actix | json_headers_kb | reconnect_each | 70% | 41083 | 41073 | 882 | 3989 | 飽和 |
| actix | json_headers_kb | reconnect_each | 90% | 52821 | 52567 | 1220 | 19228 | 飽和 |

### 基準 M1 が未飽和のセルの開ループ（参考。スキーマ上は M1p にできない）

| 実装 | 応答 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） | 基準 RPS（未飽和の最大点） |
|---|---|---|---|---|---|---|---|---|
| axum | plaintext_small | reconnect_each | 50% | 26427 | 26405 | 740 | 1534 | 52855 |
| axum | plaintext_small | reconnect_each | 70% | 36998 | 36988 | 946 | 8215 | 52855 |
| axum | plaintext_small | reconnect_each | 90% | 47569 | 47559 | 1524 | 13717 | 52855 |
| axum | json_headers_kb | reconnect_each | 50% | 20834 | 20827 | 683 | 1387 | 41669 |
| axum | json_headers_kb | reconnect_each | 70% | 29168 | 29147 | 934 | 5831 | 41669 |
| axum | json_headers_kb | reconnect_each | 90% | 37502 | 37495 | 1012 | 9842 | 41669 |
| hyper | plaintext_small | reconnect_each | 50% | 31548 | 31537 | 730 | 1532 | 63096 |
| hyper | plaintext_small | reconnect_each | 70% | 44167 | 44157 | 954 | 3912 | 63096 |
| hyper | plaintext_small | reconnect_each | 90% | 56786 | 56721 | 1553 | 66115 | 63096 |
| hyper | json_headers_kb | reconnect_each | 50% | 28299 | 28272 | 756 | 1503 | 56598 |
| hyper | json_headers_kb | reconnect_each | 70% | 39618 | 39608 | 951 | 2894 | 56598 |
| hyper | json_headers_kb | reconnect_each | 90% | 50938 | 50925 | 1157 | 13332 | 56598 |

## perf の内訳（user / kernel）

c3 は PMU が使えないため HW カウンタは取らない。(1) 固定 CPU の /proc/stat の内訳（M1 の評価点、%）と、(2) `perf record -e cpu-clock` のサンプルの kernel 割合（サーバプロセスのみ。softirq の一部は含まない。カーネルモジュール（`[gve]`・`[sch_fq_codel]` 等）の分も kernel に数える）を示す。

| 実装 | 応答 | 接続寿命 | user% | sys% | softirq% | irq% | steal% | idle% | perf kernel% | perf user% | 主な user 側シンボル（上位 3） |
|---|---|---|---|---|---|---|---|---|---|---|---|
| fandhe | plaintext_small | keep_alive | 32.7 | 46.1 | 21.3 | 0.0 | 0.0 | 0.8 | 67.6 | 32.4 | fandhe_backend_core::server::handle_conn 12.1%; 0x000000000000099a 2.1%; \<memchr::arch::x86_64::avx2::packedpair: 1.7% |
| fandhe | plaintext_small | reconnect_each | 26.8 | 43.4 | 28.6 | 0.0 | 0.0 | 1.4 | 73.0 | 27.0 | fandhe_backend_core::server::handle_conn 4.8%; \<fandhe_backend_core::server::BoundServe 1.6% |
| fandhe | json_headers_kb | keep_alive | 46.9 | 31.7 | 20.0 | 0.0 | 0.0 | 1.0 | 52.3 | 47.7 | fandhe_backend_core::server::handle_conn 9.1%; \<core_bench::BenchHandler as fandhe_back 8.0%; malloc 3.6% |
| fandhe | json_headers_kb | reconnect_each | 32.9 | 38.7 | 27.2 | 0.0 | 0.0 | 1.2 | 66.9 | 33.1 | fandhe_backend_core::server::handle_conn 3.9%; \<core_bench::BenchHandler as fandhe_back 2.3%; malloc 1.6% |
| axum | plaintext_small | keep_alive | 43.5 | 37.8 | 18.1 | 0.0 | 0.0 | 0.7 | 56.3 | 43.7 | \<hyper::proto::h1::dispatch::Dispatcher\< 3.7%; \<hyper::proto::h1::role::Server as hyper 2.8%; malloc 2.6% |
| axum | plaintext_small | reconnect_each | 33.7 | 37.2 | 22.9 | 0.0 | 0.0 | 6.0 | 64.3 | 35.7 | malloc 2.2%; \<axum::serve::Serve\<tokio::net::tcp::lis 1.6% |
| axum | json_headers_kb | keep_alive | 48.6 | 31.8 | 17.9 | 0.0 | 0.0 | 2.0 | 51.0 | 49.0 | \<axum_ref::large as axum::handler::Handl 2.7%; \<hyper::proto::h1::dispatch::Dispatcher\< 2.5%; \<http::header::map::HeaderMap\>::insert:: 2.3% |
| axum | json_headers_kb | reconnect_each | 36.5 | 34.9 | 19.0 | 0.0 | 0.0 | 9.5 | 59.7 | 40.3 | malloc 2.5% |
| hyper | plaintext_small | keep_alive | 30.7 | 47.2 | 21.1 | 0.0 | 0.0 | 0.8 | 68.0 | 32.0 | hyper_ref::serve::{closure#0}::{closure# 2.1%; \<hyper::proto::h1::role::Server as hyper 1.9%; malloc 1.9% |
| hyper | plaintext_small | reconnect_each | 20.9 | 40.9 | 26.7 | 0.0 | 0.0 | 10.9 | 76.3 | 23.7 | - |
| hyper | json_headers_kb | keep_alive | 39.8 | 39.3 | 19.9 | 0.0 | 0.0 | 0.7 | 60.9 | 39.1 | \<hyper::proto::h1::conn::Conn\<hyper_util 3.5%; hyper_ref::handle::{closure#0} 2.6%; \<hyper::proto::h1::role::Server as hyper 2.3% |
| hyper | json_headers_kb | reconnect_each | 24.6 | 40.2 | 26.3 | 0.0 | 0.0 | 8.9 | 72.4 | 27.6 | - |
| actix | plaintext_small | keep_alive | 34.7 | 46.2 | 19.0 | 0.0 | 0.0 | 0.1 | 65.5 | 34.5 | \<actix_http::h1::codec::Codec as tokio_u 2.2% |
| actix | plaintext_small | reconnect_each | 24.3 | 45.4 | 29.2 | 0.0 | 0.0 | 0.7 | 74.9 | 25.1 | - |
| actix | json_headers_kb | keep_alive | 44.0 | 34.6 | 22.2 | 0.0 | 0.0 | 0.0 | 57.6 | 42.4 | \<actix_http::h1::codec::Codec as tokio_u 3.2%; actix_web::handler::handler_service::\<ac 2.9%; \<actix_http::header::map::HeaderMap\>::in 2.4% |
| actix | json_headers_kb | reconnect_each | 28.4 | 41.5 | 27.1 | 0.0 | 0.0 | 2.9 | 70.1 | 29.9 | - |

プロセス単位の user / sys（µs/req、`/proc/<pid>/stat` の増分）:

| 実装 | 応答 | 接続寿命 | user | sys |
|---|---|---|---|---|
| fandhe | plaintext_small | keep_alive | 2.67 | 5.40 |
| fandhe | plaintext_small | reconnect_each | 7.94 | 20.95 |
| fandhe | json_headers_kb | keep_alive | 5.90 | 6.49 |
| fandhe | json_headers_kb | reconnect_each | 11.13 | 22.06 |
| axum | plaintext_small | keep_alive | 4.20 | 5.35 |
| axum | plaintext_small | reconnect_each | 12.68 | 21.96 |
| axum | json_headers_kb | keep_alive | 7.21 | 7.20 |
| axum | json_headers_kb | reconnect_each | 17.23 | 24.59 |
| hyper | plaintext_small | keep_alive | 2.58 | 5.77 |
| hyper | plaintext_small | reconnect_each | 6.54 | 20.59 |
| hyper | json_headers_kb | keep_alive | 4.46 | 6.64 |
| hyper | json_headers_kb | reconnect_each | 8.63 | 22.52 |
| actix | plaintext_small | keep_alive | 2.77 | 5.09 |
| actix | plaintext_small | reconnect_each | 7.20 | 22.09 |
| actix | json_headers_kb | keep_alive | 5.13 | 6.57 |
| actix | json_headers_kb | reconnect_each | 9.58 | 22.89 |

## M5 拒否経路（サーバ VM 内 loopback、固定 CPU とコア分割）

| 実装 | 経路 | 接続寿命 | 接続数 | RPS | CPU/req（µs） | 正常比（RPS） | 飽和 | 分母飽和 |
|---|---|---|---|---|---|---|---|---|
| fandhe | not_found_404 | keep_alive | 256 | 359035 | 5.55 | 1.002 | いいえ | いいえ |
| fandhe | malformed_400 | reconnect_each | 256 | 99810 | 19.35 | 1.000 | いいえ | いいえ |
| axum | not_found_404 | keep_alive | 256 | 298914 | 6.67 | 1.066 | いいえ | いいえ |
| axum | malformed_400 | reconnect_each | 256 | 73415 | 22.28 | 0.995 | いいえ | いいえ |
| hyper | not_found_404 | keep_alive | 256 | 345193 | 5.77 | 1.013 | いいえ | いいえ |
| hyper | malformed_400 | reconnect_each | 256 | 85855 | 16.32 | 1.054 | いいえ | いいえ |
| actix | not_found_404 | keep_alive | 256 | 351808 | 5.67 | 1.007 | いいえ | いいえ |
| actix | malformed_400 | reconnect_each | 256 | 89494 | 18.09 | 0.932 | いいえ | いいえ |
| fandhe-reject-server | gate_401 | keep_alive | 256 | 358180 | 5.57 | 0.989 | いいえ | いいえ |
| fandhe-reject-server | gate_403 | keep_alive | 256 | 365733 | 5.45 | 1.009 | いいえ | いいえ |
| fandhe-reject-server | gate_429 | keep_alive | 256 | 358753 | 5.54 | 0.990 | いいえ | いいえ |
| fandhe-reject-server | not_found_404 | keep_alive | 256 | 361790 | 5.52 | 0.999 | いいえ | いいえ |
| fandhe-reject-server | payload_too_large_413 | reconnect_each | 256 | 100118 | 19.37 | 0.996 | いいえ | いいえ |
| fandhe-reject-server | malformed_400 | reconnect_each | 256 | 99804 | 19.37 | 0.993 | いいえ | いいえ |

「飽和」が「いいえ」の行は参考値で、主張に使わない。

## 応答の同等性（実装間）

| 実装 | /health（status / 本文 / Content-Type） | /bench/large（status / 本文 sha256 先頭 12 / ヘッダ数） | Date | 404 | 不正 400 |
|---|---|---|---|---|---|
| fandhe | 200 / 2 B / (none) | 200 / 808f08106cc5 / 13 | あり | 404 | 400 |
| axum | 200 / 2 B / text/plain; charset=utf-8 | 200 / 808f08106cc5 / 13 | あり | 404 | 400 |
| hyper | 200 / 2 B / (none) | 200 / 808f08106cc5 / 13 | あり | 404 | 400 |
| actix | 200 / 2 B / text/plain; charset=utf-8 | 200 / 808f08106cc5 / 13 | あり | 404 | 400 |

起動時（`serve`）に 4 実装の応答を比べ、不一致なら計測せず中止する。比べる項目は、`/bench/large` が status・Content-Type・Content-Length（本文のバイト数と一致）・本文の sha256 とバイト数・追加ヘッダの名前と値、`/health` が status・Content-Length・本文、404 と不正リクエストの status。`/health` の Content-Type とヘッダ集合は #1080 の比較条件で各実装の既定のままなので比べない（上表のとおり差がある）。

今回の生データ（2 スライス x 4 実装、計 8 件の記録）を同じ検査（`check_parity`）で再検査し、全て一致した（`/bench/large` の本文 sha256・Content-Length 3478・ヘッダ名 13 個）。ただし今回の生データはヘッダの値を記録していない（起動時の検査に値の比較を足す前の計測）。値の比較は次回以降の計測から効く。代わりに、手元（macOS、debug ビルド、loopback）で 4 実装のバイナリを起動して同じプローブと `check_parity` を実行し、追加ヘッダの名前と値・Content-Length・本文が 4 実装で一致することを確かめた（GCP の計測そのものの値ではない）。

## 設定ダンプ（AC8）

- fandhe: limits_golden=matched、build=bench-compare lto=fat cgu=1、version=0.6.1+dfbebca2c4e7
- axum: limits_golden=not_applicable（参照実装は上流の既定設定のまま（#1080 の比較条件）。fandhe の golden は fandhe のみが対象）、build=bench-compare lto=fat cgu=1、version=axum 0.8.9
- hyper: limits_golden=not_applicable（参照実装は上流の既定設定のまま（#1080 の比較条件）。fandhe の golden は fandhe のみが対象）、build=bench-compare lto=fat cgu=1、version=hyper 1.13.1
- actix: limits_golden=not_applicable（参照実装は上流の既定設定のまま（#1080 の比較条件）。fandhe の golden は fandhe のみが対象）、build=bench-compare lto=fat cgu=1、version=actix-web 4.20.0
- fandhe-reject-server: limits_golden=not_applicable（limits golden（#1087）が未導入）、build=release lto=fat cgu=1、version=0.6.1+dfbebca2c4e7

fandhe の既定の上限は crates/core/tests/golden/limits.golden（sha256 975b38e5041d7a2d）。限界: 上限の実効値の直接ダンプ（--print-limits 相当）は core-bench に無いため、golden テストの通過（既定値の固定）と core-bench の Server 構築が \`Server::new().handler(..)\` のみで設定 setter を呼ばないことの 2 点で matched とした。

## 環境

- マシン種別: server=c3-standard-8 / client=c4-standard-16、nproc: 8 / 16
- サーバ固定 CPU: 1,2、負荷: oha 1.15.0、接続数 64 128 256 512、窓 10 s（warmup 2 s）x 3 回
- 取得不可の項目: governor, rustc, turbo

## 再現手順

前提: `gcloud` の認証済みプロジェクト（`BENCH_GCP_PROJECT`・`BENCH_GCP_ZONE`）、`bench-net` / `bench-subnet`、Cloud NAT と Cloud Router（外部 IP なしの VM が apt・crates.io に出るため。`run.sh` は作らない）、`BENCH_GCP_EXTERNAL_IP=none`。`BENCH_GCP_MAX_RUN_DURATION` は必ず短く（3h）。以下の `run.sh` は `benches/infra/run.sh`。

1. VM 作成: `BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 BENCH_GIT_REF=<push 済みの commit> benches/infra/run.sh create`。標準出力の `<run-id>` を控え、60〜90 秒待つ
2. ビルド: `run.sh prepare <run-id>`、続けて `run.sh detach <run-id> build -- bash benches/baseline-2host.sh build`。`run.sh status <run-id> build` が終了（exit 0）になるまで待つ
3. M1・M1'（長いので実装を 2 つずつのスライスに分ける。各 `measure` は回収先の前の `client.out` / `server.log` を消すため、終わるたびに次の手順 4 の回収をする）:
   - スライス 1: `BENCH_SERVER_CMD='bash benches/baseline-2host.sh serve --max-seconds 4800' run.sh measure <run-id> -- bash benches/baseline-2host.sh drive --install-oha --impls "fandhe axum"`
   - スライス 2: 同じ形で `--impls "hyper actix"`（`--install-oha` は初回のみ）
4. 成果物の回収と配置（以後の `<dir>` は手元の作業ディレクトリ。リポジトリの外に置く。生データには VM のホームのパス・内部 IP・ホスト名が含まれるため、git に入れない・そのままコピーしない）:
   - 各 `measure` の後、`benches/out/infra/<run-id>/` の `client.out` を `<dir>/client-<n>.out`、`server.log` を `<dir>/server-<n>.log` へ移す（`<n>` = 1, 2。同じ `n` の組が 1 スライス）。`env-manifest-server.json`・`env-manifest-client.json`（と `infra-config.json`）も `<dir>` へ置く
   - `run.sh get <run-id> baseline-build/build.json <dir>/build.json`
   - M5: `run.sh detach <run-id> m5 -- bash benches/baseline-2host.sh m5`（約 38 分、`status` で終了を確認）、`run.sh get <run-id> baseline-m5.tar.gz <dir>/baseline-m5.tar.gz`、`mkdir <dir>/m5 && tar -xzf <dir>/baseline-m5.tar.gz -C <dir>/m5 --strip-components=1`（`<dir>/m5/<実装>/` と `<dir>/m5/fandhe-reject-server/` ができる）
5. VM の削除: `run.sh destroy <run-id>`、続けて `run.sh verify-clean <run-id>`（残存 0 件で exit 0）。Cloud NAT と Cloud Router を手動で作っていれば、その順に削除する。最後に `gcloud compute instances / disks / addresses / resource-policies / routers list` の 5 種が空（終了コード 0・標準エラー空）であることを確認する。計測が失敗・中断しても VM は `--max-run-duration` で自動削除されるが、確認は省かない
6. 手元で結果 JSON を作る: `benches/baseline-2host.sh assemble --run-dir <dir> --out benches/reports/issue1091-baseline.json`（`.ext.json` も同じ場所に出る。スキーマ検証込み。実装間の応答の不一致・server META の欠落・ログの列不足・機密らしい文字列の混入は失敗する）、`benches/baseline-2host.sh render --input benches/reports/issue1091-baseline.json`（数値は JSON から生成し手で写さない）

実時間の目安: ビルド 5 分、M1・M1' が 2 スライスで約 65 分、M5 約 38 分（VM 稼働は約 2 時間 10 分）。VM + ディスク + NAT の費用は 5 USD 未満の見込み。

## 限界

- **単発**。各点は 3 回の中央値だが、VM は 1 組・1 日のみ。VM 組が変わると絶対値は動く。差が 5% 前後の比較は A/A のノイズ幅（T = 2.5%）の 2 倍程度で、順位を断定しない。
- c3 は PMU が無いため HW カウンタ（IPC・キャッシュミス）は取っていない。perf は `cpu-clock` のサンプルのみ（kernel 割合とユーザー側シンボルの上位。softirq の一部はプロセスに帰属しない）。
- M5 は 4 実装で共通に測れる `not_found_404` と `malformed_400` のみ。gate 401/403/429 と 413 は fandhe の `reject-server`（`fandhe-reject-server`）でだけ測った（他実装には対応する拒否機構・既定の上限が無い）。M5 は loopback・固定 CPU とコア分割（サーバ 1,2、負荷 0,3,4,7）で M1 の 2 台構成とは条件が違い、「飽和」が「いいえ」の行は参考値。
- 開ループ（M1'）は接続 256 固定。M1 が未飽和のセルの開ループは、スキーマ上 M1p にできないため `.ext.json` の `m1p_unsaturated_reference` にだけ載せた。
- 設定ダンプ: fandhe の上限の実効値の直接ダンプ（`--print-limits` 相当）は `core-bench` に無い。golden テストの通過と `core-bench` が `Server::new().handler(..)` のみで setter を呼ばないことで `matched` とした。
- 生データ（`client-*.out`・`server-*.log`・環境マニフェスト・M5 の raw）は git に入れず、結果 JSON の各ケースの `raw` に sha256 を記録した。

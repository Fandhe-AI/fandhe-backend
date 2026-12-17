# #1260: small 接続張り直し（c=512）で fandhe に出る接続エラーの原因

#1237（ADR-1 の判定）で、small-rc の fandhe に同時接続 512 の窓で接続エラーが出て、全体判定が BLOCKED（`unsaturated`）になった。
その原因を調べた結果です。**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- **最有力の原因（機構は観測で裏づけ）は fandhe の listen backlog が 128 だったこと**。`Server::bind` が使う `TcpListener::bind`（tokio → mio）は backlog を 128 に固定する。
  接続を毎回張り直す負荷で同時接続数が 128 を超えると、accept キューがあふれて kernel が SYN を捨て（`ListenOverflows`）、
  クライアントは 1 秒後（以降 3 秒・7 秒）の SYN 再送を待つ。この待ちが p99.9 を約 1.2 秒、最大を数秒に張り付かせ、
  待ちが長いと oha の接続タイムアウトが接続エラーになる。比較対象の actix は backlog 1024 で、同じ負荷でもあふれない。
- 生成機側（oha の張り直し・一時ポート・TIME_WAIT）と OS 設定（somaxconn・conntrack 等）は主因ではない（4 節）。
- 修正: `Server::listen_backlog(u32)` を追加（**既定は 128 のままで挙動は変えない**）。計測用の `core-bench` example は actix-ref と
  per-core の rebind 経路（1024）にそろえて 1024 にした（`BENCH_LISTEN_BACKLOG` で上書き）。
- 修正後（backlog 1024）の small-rc: c=512 の fandhe 系 15 窓（条件 D の 12 窓と事前スイープの 3 窓）で接続エラー 0・
  `ListenOverflows` 0・p99.9 約 8〜17 ms。ただし接続エラー自体の発生率が低く（修正前でも 24 窓中 1 窓）、エラー 0 件だけでは
  効果の証拠にならない。結論は `ListenOverflows`・SYN 再送・p99.9 の変化で支えている。
  ADR-1 の small-rc を再判定して **PASS**（RPS 比 1.0062、CPU/req 比 0.9797）。全体は 4 セルのうち 1 セルしか測っていないため BLOCKED
  （`cells_not_measured`）で、これは本イシューの原因ではない。

## 2. 仮説ごとの結論

| 仮説 | 結論 | 根拠 |
|---|---|---|
| fandhe の接続の扱い（backlog・accept） | **原因（機構を観測で確認）** | backlog 128 の 24 窓のうちサーバ NET がある 23 窓（1 窓は欠測）すべてで `ListenOverflows` 約 8700〜9900、修正後の 12 窓で 0。#1237 の事前スイープでも、p99.9 は c=128 で約 2.5 ms、c=256 で約 1.02 秒、c=512 で約 1.2 秒と 128 と 256 の間で段差が出ており（small-rc・large-rc とも）、backlog 128 の境界と合う。`ss -ltn` の Send-Q は fandhe 128・actix 1024。サーバに kernel の「possible SYN flooding」が 4 件 |
| 生成機 oha の張り直し（一時ポート・TIME_WAIT） | 除外 | 生成機の一時ポートは 1024〜65535、`tcp_tw_reuse=1`。`TCPTimeWaitOverflow` は増えず、TIME_WAIT 再利用の量（約 16〜21 万/窓）は backlog 128・1024・actix で同水準。backlog だけ変えて 0 件になった |
| OS 設定（somaxconn・conntrack・nofile 等） | 除外 | サーバ・生成機とも somaxconn 4096（実効 backlog を制限していない。128 が上限だった）、conntrack 0/262144、nofile hard 1048576、dmesg に conntrack full・TW overflow なし |
| サーバ側で先に閉じる（TIME_WAIT の偏り） | fandhe と actix で差なし | サーバの TW は A・D・actix とも 1 窓で約 70〜80 万。閉じ方の差は原因ではない |

計画にあった条件 B（somaxconn=4096）・C（生成機の一時ポート拡大と `tcp_tw_reuse=1`）は、#1237 の環境マニフェストの時点で
すでに満たされていた（somaxconn 4096、生成機のポート 1024〜65535、`tcp_tw_reuse=1`）ため、変える意味がなく**実施していない**。
代わりに、効く変数である backlog を A（128）と D（1024）で振った。

## 3. 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-17（UTC）。VM 稼働は約 62 分 |
| 構成 | #1237 と同じ 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし） |
| commit | この PR の計測用 commit（`0e692c26`、VM が clone。dirty なし）。ビルド来歴は結果 JSON（`raw`）に記録 |
| サーバ | CPU 1,2 固定・ワーカ 2。fandhe・fandhe-aa（同一バイナリ）・actix |
| 負荷 | oha 1.15.0、small-rc（毎回張り直し）、c=512、1 窓 10 秒（warmup 2 秒）。1 つのサーバプロセスで窓を連続 |
| 条件 A | `BENCH_LISTEN_BACKLOG=128`（修正前の挙動）。fandhe・fandhe-aa・actix × 6 窓（run1）＋ fandhe × 12 窓（run2） |
| 条件 D | 既定（backlog 1024）。fandhe・fandhe-aa・actix × 6 窓 |
| 判定 | `adr1-judge.sh run --cells small-rc`（ビルド → 事前のスイープ c=64〜512 × 3 窓 → 24 セッション × 3 系統 → 判定） |
| 採取 | サーバ 1 秒ごとの kernel カウンタ（`BL-NET`）・生成機の窓ごとの差分（`lg_net`）・oha のエラー種別（`err_kinds`）・`ss -ltn` の Send-Q |

サーバの NET は 1 秒間隔のため、窓ごとの増分は前後最大 1 秒ずつ広く数える（厳密な件数ではなく、窓との対応を見る材料）。

## 4. 結果

fandhe 系（fandhe・fandhe-aa）の c=512、1 窓 10 秒。

| 条件 | 窓数 | 接続エラー（窓数 / 件数） | サーバ `ListenOverflows`（窓あたり） | 生成機 `TCPSynRetrans` | p99.9 | 最大遅延 | RPS |
|---|---|---|---|---|---|---|---|
| A: backlog 128 | 24 | 1 窓 / 15 件（種別: `timeout`） | 8667〜9866（NET がある 23 窓すべて。1 窓は欠測） | 2751〜3104 | 1.06〜1.23 秒 | 最大 7.6 秒 | 68194〜69083 |
| D: backlog 1024 | 12 | 0 / 0 | 0 | 増えず | 8.1〜16.8 ms | 57 ms 以下 | 68066〜69045 |
| actix（1024、参考） | A・D で各 6 | 0 / 0 | 0 | 増えず | 約 19 ms | 53 ms 以下 | 65749〜67531 |

- 接続エラーは A の 24 窓のうち 1 窓だけ（15 件、oha の `timeout`）。#1237 では 3 窓中 1 窓・撮り直しで 2 窓と出ており、
  エラーの出方は窓ごとにばらつく。**SYN 捨て（ListenOverflows と p99.9 の約 1 秒）は A の全窓で出ていて、エラーはその裾**という位置づけ（この解釈は機構からの推定で、エラーとオーバーフローを 1 件ずつ突き合わせてはいない）。
  エラー種別を直接観測できたのは 1 窓のみで、種別の一般化はしない。
- 修正後の事前スイープ（c=64〜512 × 3 窓）: fandhe・actix とも非 2xx・接続エラー 0、飽和の 4 条件を満たす（c=512 の fandhe: p99.9 約 8 ms、最大 39 ms 以下）。
- 修正後の判定用 24 セッション（c=256、3 系統 = 72 セッション）: 非 2xx・接続エラー 0。
- 再判定の small-rc: T は RPS 3.0%・CPU/req 3.5%（A/A、判定可能）。RPS 比 1.0062（下限 0.965）、CPU/req 比 0.9797（上限 1.035）→ PASS。
  中央値は fandhe 68683、actix 68257 RPS。
- ローカル（Docker の Linux・veth 2 台）でも再現した。backlog 128 で `ListenOverflows` と SYN 再送が一致し p99.9 約 1.0 秒、
  1024 で 0・約 30〜77 ms。ただし Docker の VM は RPS が窓ごとに大きく揺れ、絶対値は使えない（原因の切り分けにだけ使った）。

## 5. 変更

- `crates/core/src/server.rs`: `Server::listen_backlog(u32)`（既定 128、0 は 1 に切り上げ）、`ServerLimits::listen_backlog`、
  `bind_listener`（`SO_REUSEADDR` は Unix のみ・全アドレス失敗で最後のエラー、mio の `bind` と同じ性質で backlog だけ選べる）。
  `Server::bind` と `RebindHandle::rebind` が使う。テスト: 既定 128 と設定値が実効 backlog になる（Linux、accept しない接続の確立数で確認、
  `somaxconn` で頭打ちを考慮）、`RebindHandle` への引き継ぎ、0 の切り上げ、doc test。
- `crates/core/examples/core-bench.rs`: `BENCH_LISTEN_BACKLOG`（既定 1024）。
- `benches/lib/baseline_2host.py`: `serve` が `BL-NET` と `listen_send_q`、`drive` が `err_kinds`・`lg_net`、`BENCH_LISTEN_BACKLOG` の中継。
  `benches/lib/net_diag_summary.py`: 窓ごとの対応表。既存の集計は NET・追加キーを読まない。単体検査: `scripts/tests/test_bench_baseline_2host.py`。

## 6. 再現手順

```bash
# 窓ごとの対応表（client.out は drive の出力、server.log は serve のログ）
python3 -I benches/lib/net_diag_summary.py --client client.out --server server.log --conns 512
# 条件 A（修正前の挙動）: サーバコマンドに BENCH_LISTEN_BACKLOG=128 を付ける
BENCH_SERVER_CMD='BENCH_LISTEN_BACKLOG=128 bash benches/adr1-judge.sh serve --max-seconds 1500' \
  bash benches/infra/run.sh measure <run-id> -- bash benches/adr1-judge.sh sweep-drive --cells small-rc --conns 512 --runs 6 --impls "fandhe fandhe-aa actix"
# 条件 D は BENCH_LISTEN_BACKLOG を付けない（既定 1024）
```

## 7. 残課題・注意

- ライブラリの既定 backlog は 128 のまま。per-core の rebind 経路は 1024、`bind_per_core` の初回 bind は `Server` の設定（既定 128）で、
  既定値の食い違いがある。既定を上げるかは挙動変更のため、別 issue で判断が要る。
  （追記: #1277 で既定を 1024 に変更し、食い違いを解消した。`docs/design/listen-backlog-default.md`）
- ADR-1 の全体判定は、4 セルを同じビルドで測り直すまで PASS にできない（small-rc のみ再測定）。**large-rc も同じ影響を受けている**:
  #1237 の事前スイープで large-rc の p99.9 は c=256 で約 1.02 秒、c=512 で約 1.23 秒だった（判定用の c=256 の窓にも SYN 捨てがあった）。
  RPS の中央値の差は小さい（small-rc の fandhe は #1237 の 68285 に対し今回 68683。VM 組・日が違うため環境差の範囲かもしれない）が、rc の 2 セルは backlog 修正後の測り直しが望ましい。
  keep-alive の 2 セルは接続を張り直さないため影響は小さい見込みだが、未確認。
- `core-bench` の既定を 1024 にしたため、core-bench を使う他のハーネスの rc・c>128 の尾部遅延は過去値と直接比較できない。
  ADR-1 では fandhe だけが既定外の設定（backlog 1024）で測られる。これを公平とみなすか（actix-ref は 1024）は人の判断が要る。
  （追記: #1277 以降は fandhe も既定のままで 1024 になる。`crates/axum-ref` は tokio の 128 のままで、条件がそろっていない）
- 費用: VM 約 62 分（create 開始から削除まで）× 24 vCPU × 0.08 USD/vCPU・時 ≈ 2.0 USD（安全側単価で積算、上限 5 USD の範囲内）。VM・NAT・ルータは削除済み。

## 8. 成果物

- `benches/reports/data/issue1260/`: 再判定の結果 JSON（`adr1-judge-small-rc.json`）、条件 A・D の窓ごとの対応表（`cond-*.json`）。VM は 16 桁のハッシュでだけ識別し、名前・IP・プロジェクトは含まない。
- 生ログは git に入れず、リポジトリの外に保管（sha256）:
  - 条件 A run1: client `711c8f7d719a422c7ca52f06a8fdd9ae2f31431eb9041535519e0abe0fd1d0cb`、server `77ac74a82f353130913d8bc84869e0e8f568fc940c41466ae3cca857c0081b5b`
  - 条件 A run2: client `2a56170b6b03d219c7d0b451f374a9bdabcb5191ef070e35daf9de2480f3e932`、server `f58256adf018914e0666d629379268418b2795b781d89a04d5e8a84e02f14bae`
  - 条件 D: client `f006bcacb7b3d3ab4778f5cda141cddeadd955c9d142cb8e0429de9f31f3080e`、server `c5c55d056ca921e9adad7ce67fd4a34677671a62f24186e832fcb1e3b783c332`
  - 事前のスイープ: client `9d53cfc441a2c39720ca5d47cdd64d7089908cda376680678507ff50824945ee`、server `67de346ac0d4cb7ba797af3f084821b398e46f865444a9b0f84fa7c1bc11ff28`
  - セッション: client `ea078bbd218d8872510b244b1afb467865d4538daeae0d6ea3c43886f9f21a95`、server `a5471999b46573cd1b97dc364a270e2b28f67875670bdd43dca8104b6272c2ae`

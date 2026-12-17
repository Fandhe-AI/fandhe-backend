# listen backlog の既定値（イシュー #1277・#1283）

親: #1260（c=512 の接続エラーと p99.9 約 1 秒の裾の原因が listen backlog 128 のあふれだった）。

**決定: 既定の listen backlog は 1024 とする。** 人（リポジトリ管理者）が 2026-12-17 に判断した（#1283）。
全経路（`Server::bind`・`RebindHandle::rebind`・`unstable-per-core` の `PerCoreRebindHandle::rebind`）が
`Server::listen_backlog` に従い、既定は 1024 にそろう。旧挙動の 128 へは `Server::listen_backlog(128)` で戻せる。

## 経緯

- #1277（PR #1279）は、自動運転のランが人の承認なしに既定の受理待ち上限を緩めないため 128 据え置きで決着した。
- その後、人が既定を 1024 に上げると判断した（2026-12-17、#1283）。本文書の決定はこの判断に従う。
- 安全性評価（受理待ち接続とメモリ）は下の「根拠」2 に記録した。バイト数の実測はしていない。

## 背景

- 接続を毎回張り直す負荷で同時接続数が backlog を超えると、accept キューがあふれて kernel が SYN を捨て、
  クライアントは 1 秒後の再送を待つ。#1260 の実測では、backlog 128 で `ListenOverflows` が約 9000 件/窓出て、
  1024 では 0 件になった（`benches/reports/issue1260-c512-conn-errors.md`）。
- #1260 の時点では `Server::bind` と `RebindHandle::rebind` が 128、`PerCoreRebindHandle::rebind` が 1024 固定で、
  経路によって既定が食い違っていた。#1277 で全経路を `Server::listen_backlog` に従わせた。

## 選択肢

| 案 | 内容 | 判断 |
|----|------|------|
| 採用 | 既定 1024、全経路が `Server::listen_backlog` に従う | 実測であふれが消える。人が 2026-12-17 に判断した。128 へは `listen_backlog(128)` で戻せる |
| 据え置き | 128 のまま。per-core の rebind も `Server::listen_backlog` に従わせる | #1277 の決定。張り直し負荷で約 1 秒の裾が出るため、人の判断で退けた |
| 固定を残す | 128 のまま per-core の 1024 固定を残す | 経路ごとに既定が違う状態が残る |

## 根拠

1. **同時接続の多い構成**: 128 は同時接続が 128 を超える張り直し負荷で約 1 秒の裾と接続エラーを生む。
   既定 1024 ならこの規模で防げる。
2. **メモリ・DoS**: 受理待ちに滞留しうる確立済みソケットは `min(backlog, net.core.somaxconn) + 1` 件。
   既定を上げると滞留の最大が増え、`max_connections` の飽和や accept の詰まりの間は、受理後の保護
   （`max_connections`・各 timeout）が効かない領域で kernel のメモリを使う。実効値は
   `min(backlog, net.core.somaxconn)` で頭打ちになる（古い kernel の既定 `somaxconn` は 128、
   5.4 以降は 4096）。あふれた分は OS 側で拒否され、フェイルクローズは保たれる。
   受理待ちを厳しく絞りたい運用は `listen_backlog(128)` で戻す。
3. **他フレームワークの既定**: actix-web 4 は 1024、actix-server は 2048、tokio/mio の `TcpListener::bind` は 128。
   `crates/axum-ref` は ADR-1 の比較をそろえるため `TcpSocket` で 1024 にした
   （`BENCH_LISTEN_BACKLOG` で上書き可、core-bench・actix-ref と同条件。#1278・#1282）。
4. **利用者への影響**: `Server::bind`・`RebindHandle::rebind` の既定が 128 から 1024 に変わる。
   `unstable-per-core` の rebind は 1024 固定から `Server::listen_backlog`（既定 1024）に従う形になり、
   既定の値は変わらない。旧挙動が要る場合は `Server::listen_backlog(128)`（CHANGELOG に記載）。
   core-bench は `BENCH_LISTEN_BACKLOG` 既定 1024 を明示しており、計測条件は変わらない。

## 見直す条件

受理待ち接続のメモリが問題になる報告があれば、実測して値を見直す（人の判断を経る）。

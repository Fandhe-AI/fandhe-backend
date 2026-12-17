# listen backlog の既定値（イシュー #1277）

親: #1260（c=512 の接続エラーと p99.9 約 1 秒の裾の原因が listen backlog 128 のあふれだった）。

**決定: 既定の listen backlog は 128 のまま据え置く。** 高並行の用途は `Server::listen_backlog` で明示的に上げる。
`PerCoreRebindHandle::rebind` の 1024 固定はやめ、`Server::listen_backlog` に従わせて経路間の既定をそろえる。

既定を 1024 に上げる案は、受理待ちで kernel が抱える接続（リソース枯渇の上限）を既定で緩めるため、
安全性の評価と人の承認が済むまで採らない（`AGENTS.md` の Security・エスカレーション基準）。
この判断は自動運転のランで下した。人の承認は得ていない。

## 背景

- 接続を毎回張り直す負荷で同時接続数が backlog を超えると、accept キューがあふれて kernel が SYN を捨て、
  クライアントは 1 秒後の再送を待つ。#1260 の実測では、backlog 128 で `ListenOverflows` が約 9000 件/窓出て、
  1024 では 0 件になった（`benches/reports/issue1260-c512-conn-errors.md`）。
- #1260 の時点では `Server::bind` と `RebindHandle::rebind` が 128、`PerCoreRebindHandle::rebind` が 1024 固定で、
  経路によって既定が食い違っていた。

## 選択肢

| 案 | 内容 | 判断 |
|----|------|------|
| 採用 | 128 のまま。per-core の rebind も `Server::listen_backlog` に従わせ、経路間の既定をそろえる | 既定の攻撃表面を緩めない。高並行は利用者が明示する |
| 上げる | 既定 1024、全経路が `Server::listen_backlog` に従う | 実測であふれは消えるが、滞留上限が増える。安全性評価と人の承認が未了のため採らない |
| 固定を残す | 128 のまま per-core の 1024 固定を理由付きで残す | 経路ごとに既定が違う状態が残る |

## 根拠

1. **同時接続の多い構成**: 128 は同時接続が 128 を超える張り直し負荷で約 1 秒の裾と接続エラーを生む。
   実効値は `min(backlog, net.core.somaxconn)`。該当する用途は `listen_backlog(1024)` で防げる。
2. **メモリ・DoS**: 受理待ちに滞留しうる確立済みソケットは `min(backlog, somaxconn) + 1` 件。
   既定を上げると滞留の最大が増え、`max_connections` の飽和や accept の詰まりの間は、受理後の保護
   （`max_connections`・各 timeout）が効かない領域で kernel のメモリを使う。バイト数は実測していない。
3. **他フレームワークの既定**: actix-web 4 は 1024、actix-server は 2048、tokio/mio の `TcpListener::bind` は 128。
   `crates/axum-ref` は当初 128 で動いたが、ADR-1 の比較をそろえるため `TcpSocket` で 1024 にした
   （`BENCH_LISTEN_BACKLOG` で上書き可、core-bench・actix-ref と同条件。#1278）。
4. **利用者への影響**: 既定の挙動は変わらない。per-core の rebind だけ 1024 から 128 になる（unstable、CHANGELOG に記載）。
   必要なら `Server::listen_backlog(1024)`。

## 見直す条件

既定を上げる場合は、受理待ち接続とメモリの安全性評価をこの文書へ記録し、人の承認を得てから行う。

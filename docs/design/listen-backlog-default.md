# listen backlog の既定値（イシュー #1277）

親: #1260（c=512 の接続エラーと p99.9 約 1 秒の裾の原因が listen backlog 128 のあふれだった）。

**決定: 既定の listen backlog を 128 から 1024 に上げる。** この決定は自動運転のランで下した。
人の承認は得ていないので、PR レビューで人が確認する。

## 背景

- 接続を毎回張り直す負荷で同時接続数が backlog を超えると、accept キューがあふれて kernel が SYN を捨て、
  クライアントは 1 秒後の再送を待つ。#1260 の実測では、backlog 128 で `ListenOverflows` が約 9000 件/窓出て、
  1024 では 0 件になり p99.9 は 8〜17 ms になった（`benches/reports/issue1260-c512-conn-errors.md`）。
- #1260 の時点では `Server::bind` と `RebindHandle::rebind` が 128、`PerCoreRebindHandle::rebind` が 1024 固定で、
  経路によって既定が食い違っていた。

## 選択肢

| 案 | 内容 | 判断 |
|----|------|------|
| 採用 | 既定を 1024 にし、全経路（`bind`・`RebindHandle::rebind`・`PerCoreRebindHandle::rebind`）が `Server::listen_backlog` に従う | 実測であふれが消え、経路間の食い違いも解消する |
| A | 128 のまま、per-core を 128 にそろえる | 既定の構成が劣化すると実測で分かっている。per-core を下げるのは性能目標に反する |
| B | 128 のまま、per-core の 1024 固定を理由付きで残す | 経路ごとに既定が違う状態が残る |
| C | somaxconn を読む／`-1` を渡す | kernel・OS 依存で値が予測しにくく、`u32` の API と合わない |

## 根拠

1. **同時接続の多い構成**: 128 は同時接続が 128 を超える張り直し負荷で約 1 秒の裾と接続エラーを生む。
   実効値は `min(backlog, net.core.somaxconn)`。Linux 5.4 以降は somaxconn の既定が 4096 なので 1024 がそのまま効く。
   macOS など somaxconn が 128 の環境では 128 に頭打ちになるだけで害はない。
2. **メモリ**: 受理待ちに滞留しうる確立済みソケットは `min(backlog, somaxconn) + 1` 件で抑えられる。
   滞留の最大が 128 件から 1024 件になるので、kernel のソケット 1 本ぶん（受信バッファ含む）× 最大 1025 本が増えうる。
   バイト数は実測していないので載せない。`DEFAULT_MAX_CONNECTIONS`（10,000）の受理後の接続に比べると小さい量である。
3. **他フレームワークの既定**（依存ソースで確認）:
   actix-web 4 の `HttpServer`: 1024（`actix-web-4.22.0/src/server.rs`）。
   actix-server の `ServerBuilder`: 2048（`actix-server-2.9.0/src/builder.rs`）。
   tokio の `TcpListener::bind`（mio 1.2.5）: 128（「std と同じ値」。mio 0.8.11 は 1024 だった）。
   `crates/axum-ref` は `TcpListener::bind` なので 128 で動く。
   高並行を狙う HTTP サーバは 128 より大きい値を既定にする傾向があり、tokio/mio は std に合わせた低水準 API の既定である。
4. **利用者への影響**: 挙動変更になる（0.6.1 は 128）。バースト時や張り直し負荷で SYN 捨てと約 1 秒の裾が既定で起きなくなる。
   一方、`max_connections` の飽和や accept の詰まりのとき、OS に拒否されるまで kernel で待つ接続が最大 1024 件に増え、
   待ちが長くなる場合がある。旧挙動へは `Server::listen_backlog(128)`。API のシグネチャは変えない。

## セキュリティ（リソース枯渇）

- 滞留の上限は kernel が強制する（`min(1024, somaxconn) + 1`）。あふれた分は従来どおり OS が拒否・破棄し、フェイルクローズは保たれる。
  accept 後は `max_connections`・`read_timeout`・`max_connection_lifetime` が従来どおり効く。
- SYN flood の防御は kernel 設定（`tcp_max_syn_backlog`・syncookies）で、backlog を上げても変わらない。
  #1260 で出た「possible SYN flooding」のログは、backlog 128 が小さくて起きた症状だった。
- `REBIND_BACKLOG_DRAIN_LIMIT`（1024）は既定の backlog（キューは最大 backlog + 1 件）とほぼ一致し、
  旧 listener の滞留分をほぼ全部回収できる。上限を超えた分と、利用者がそれより大きい backlog を設定した場合の超過分は
  従来どおり RST になる（`rebind.md` 6 章）。drain 上限の値は変えない。

## 実装

- `listen_on`（`crates/core/src/server.rs`）を `bind_listener` と per-core の `bind_on_runtime` で共有する。
- `PerCoreRebindHandle::rebind` は `RebindHandle` の backlog を使う（1024 固定をやめた）。

## 見直す条件

Linux の somaxconn の既定が変わったとき、または利用者から「拒否を早めたい」という要求が出たとき。

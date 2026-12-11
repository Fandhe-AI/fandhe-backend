# イシュー #1097: S1 前調査（接続の受け渡しとランタイム API の安定性）

`docs/design/world-fastest-plan.md` 13 節「推測・未確認の一覧」にある次の 2 項目への回答。腕 (b)
（1 か所で accept し、接続をコアごとの実行枠へ渡す構造）の実装（#1099）より前に確かめた。

- accept したソケットを別ランタイムへ移して登録できるか
- `tokio_util::task::LocalPoolHandle` を安定 API として扱えるか

あわせて `LocalRuntime` の安定化状況と、#589（`docs/design/per-core-runtime-decision.md` 6 節）の
`LocalSet` 案の帰着先を記録する。計画文書・公開クレート（`crates/`）は変更していない。

## 1. 結論

| 論点 | 判定 | 要点 |
|------|------|------|
| ソケットの受け渡し | **可** | `TcpStream::into_std` → チャネルで `std::net::TcpStream` を転送 → ワーカの文脈で `TcpStream::from_std`。fd は複製されず、二重登録もない |
| `LocalRuntime` | **採用可** | tokio 1.51.0 で安定化（#7557）。`Builder::build_local` に `tokio_unstable` は不要（1.54.1 で確認）。tokio の最低版を 1.51 以上に置く条件が付く |
| `LocalPoolHandle` | スパイクでは使用可 / 本実装は**条件付き** | API は `rt` feature のみで unstable cfg 不要。ただし tokio-util は 0.7 系（pre-1.0）で、コアへ新規依存になる。推奨は自前の N スレッド × `LocalRuntime` + 有界チャネル |
| #589 の `LocalSet` 案 | 腕 (b) に帰着 | 6 節 |

## 2. 環境

- OS: macOS（darwin）と Linux（Docker、OrbStack の aarch64、kernel 7.0.14）。T6（epoll 検査）は Linux のみ
- rustc 1.100.1、tokio 1.54.1、tokio-util 0.7.19（`benches/spikes/handoff-check/Cargo.lock`）
- tokio は root `Cargo.lock` と同じ版、tokio-util は root には無く `benches/refs/Cargo.lock` と同じ版
- `RUSTFLAGS` は空、`.cargo/config.toml` なし。`--cfg tokio_unstable` なしでビルド・テストが通る

## 3. 最小コードと再現手順

場所: `benches/spikes/handoff-check/`（standalone workspace、`#![forbid(unsafe_code)]`、CI 非対象）。

- `src/lib.rs`: `accept_and_detach`（accept → `set_nodelay` → `into_std`）、`serve_echo`（ワーカ文脈で
  `from_std`）、`spawn_local_runtime_worker`（専用スレッド + `build_local` + 有界 mpsc + `spawn_local`）、
  `handoff_via_pool`（`spawn_pinned`）、`serve_without_detach`（陰性対照）、`epoll_instances_watching`（Linux）
- `tests/handoff.rs`: T1〜T5、`tests/registration.rs`: T6、`tests/registration_control.rs`: T6 の対照ケース（fd 番号の衝突を避けるためそれぞれ単独ファイル）

```sh
cargo test --locked --manifest-path benches/spikes/handoff-check/Cargo.toml -- --nocapture
cargo run  --locked --manifest-path benches/spikes/handoff-check/Cargo.toml   # handoff ok: echo="hello"
# Linux（T6 を含む）
docker run --rm -v "$PWD":/w -w /w rust:slim cargo test --locked \
  --manifest-path benches/spikes/handoff-check/Cargo.toml --target-dir /tmp/t -- --nocapture
```

## 4. 観測結果

| テスト | 内容 | macOS | Linux |
|--------|------|-------|-------|
| T1 | acceptor から `LocalRuntime` ワーカへ受け渡し、echo が返る | ok | ok |
| T2 | `into_std` の前後で raw fd が同じ（複製なし） | ok | ok |
| T3 | 受け渡し後に acceptor ランタイムを破棄しても、ワーカで I/O を続けられる | ok | ok |
| T4 | 陰性対照（`into_std` を経ず tokio の `TcpStream` を別ランタイムへ move） | 下記 | 下記 |
| T5 | `LocalPoolHandle::spawn_pinned` 経由で T1 と同じ内容 | ok | ok |
| T6 | epoll 登録数: accept 後 1 → `into_std` 後 0 → ワーカの `from_std` 後 1 | 対象外 | ok |

T4（診断。assert せず観測値を出す）: クライアントは接続後にチャネルで待機し、acceptor ランタイムの
`shutdown_timeout` 完了後にだけ要求を送る（時間待ちではなく順序で固定。初版は接続前の 500ms sleep で、
停止前にワーカが echo を完了しうる欠陥があった）。この構成では macOS で 1 回、Linux で 8 回とも
`A Tokio 1.x context was found, but it is being shutdown.`（ワーカ）と、クライアント側の読み取り失敗
（`failed to fill whole buffer` / 接続リセット）になった。したがって、`into_std` を経ずに move した
`tokio::net::TcpStream` は登録が acceptor の reactor に残るため、acceptor 停止後は I/O が進まない。
`into_std` / `from_std` を経る方式が決定的に動くことは T3・T6 が示す。

T6 の補足: tokio は epoll fd を `dup` して持つため同じ epoll が複数の fd 番号で見える。Linux の epoll の
`ino:` は匿名 inode で全インスタンス共通のため独立 epoll の区別に使えず、`fdinfo` 全体（`events` / `data`
を含む）が一致するものを同一インスタンスとして数えている。検出器の妥当性は対照ケース
（`tests/registration_control.rs`: mio で独立した 2 つの epoll に同じ fd を登録し、2 と数えられること）で確認した。
限界として、登録内容が完全に同一の独立 epoll は 1 個に数える。

## 5. 根拠（tokio 1.54.1 / tokio-util 0.7.19 のソース）

- `LocalRuntime`: tokio `CHANGELOG.md` 1.51.0「runtime: stabilize `LocalRuntime` (#7557)」。
  `src/runtime/mod.rs` は `pub use local_runtime::{LocalRuntime, LocalOptions}` を cfg なしで公開し、
  `Builder::build_local`（`builder.rs` 1186 行付近）にも `tokio_unstable` のゲートはない。
  `local_runtime/runtime.rs` に残る `tokio_unstable` は taskdump・tracing 用の内部のみ
- `TcpStream::into_std` / `from_std`（`src/net/tcp/stream.rs` 225・271 行付近）: `into_std` は reactor から
  deregister して fd を複製せず返す。`from_std` は non-blocking を検査して現在のランタイムの reactor へ登録する
  （IO 有効なランタイム文脈の外では panic）
- `LocalSet`（`src/task/local.rs` 86〜87・126〜129 行付近）: `block_on` 直下でしか使えず、`tokio::spawn` の
  内側では使えない。doc 自身が「専用スレッドに `current_thread` ランタイムと `LocalSet` を置き、チャネルで
  仕事を渡す」方式を案内している
- `LocalPoolHandle`（tokio-util `task/spawn_pinned.rs`）: `spawn_pinned` は最小負荷のワーカへ、
  `spawn_pinned_by_idx` はワーカを指定して配置する。`rt` feature のみでゲートされる。tokio-util の
  CHANGELOG に `spawn_pinned` 追加（#3370）・`LocalPoolHandle` 改善（#4680）・miri テスト（#7023）がある

## 6. #589 の `LocalSet` 案の帰着

`LocalSet` は multi-thread ランタイムのワーカ上や `tokio::spawn` の内側では使えないため、`!Send` な
ハンドラを走らせるには「専用 OS スレッド + `current_thread` ランタイム（または `LocalRuntime`）へ仕事を
チャネルで渡す」形になる。仕事とは接続そのものなので、これは腕 (b)（accept 1 か所 + 接続の 1 hop 受け渡し）
と同じ構造である。`LocalRuntime` はこの専用スレッド側を `LocalSet` なしで書けるようにしたもので、
`LocalPoolHandle` は同じ構造のプール実装である。

## 7. 腕 (b) の実装方針（#1099 向け）

- acceptor: listener は 1 本。accept 後に `set_nodelay` 等を済ませ、`into_std` で reactor から外す
- 受け渡し: ワーカごとに有界 `tokio::sync::mpsc` を持ち、`std::net::TcpStream`（`Send`）を送る（1 hop）。
  配分はラウンドロビンか接続数最少
- 背圧（fail-closed）: チャネルが満杯なら待たずに次のワーカを試し、全ワーカが満杯ならその接続を閉じる
- ワーカ: 専用 OS スレッドの `LocalRuntime` が受信ループで受け取り、ワーカの文脈の内側で `from_std` して
  `spawn_local` で serve する。`from_std` が失敗したら drop して閉じる（fd を漏らさない）
- 採らない方式: 登録済みの `tokio::net::TcpStream` をそのまま move する方式（4 節 T4）、`tokio::spawn` の
  内側で `LocalSet` を使う方式
- `LocalPoolHandle` は比較対象。ワーカ指定配置（`spawn_pinned_by_idx`）はあるが、コアへ tokio-util を
  足す費用（pay-for-what-you-use・依存最小化）に見合うかは #1099 で評価する。既定は自前実装を推奨する

## 8. 残る未確認事項

- 1 hop の費用と、短命接続での accept 1 か所のスケール上限は未測定（#1099 / #1100 で測る）
- ワーカの死活と再起動、shutdown / rebind（#485/#488）/ WS 世代キャンセル（#489〜#499）/
  `SessionDrain`（#498）の伝播は設計未了（#1099）
- 計画 4 節の Linux 限定方針との整合（macOS でも動くが、検証は Linux を正とする）

# graceful shutdown（`BoundServer::run_until`）設計判断

イシュー #313（`feat(core): graceful shutdown を実装する`）対応。
`crates/core/src/server.rs` に実装した `BoundServer::run_until` の設計判断・
根拠・既知の限界を記録する。API・実装の詳細は同ファイルの doc comment を
正とし、本書は「なぜその選択をしたか」を補足する。

## 1. 背景・受け入れ条件

従来の `BoundServer::run()` は無限 accept ループであり、停止手段がプロセス
kill しかなかった。デプロイ更新のたびに処理中（in-flight）のリクエスト・
接続が強制切断される問題があった。

イシュー #313 の受け入れ条件（4 項目）:

1. 既存 `run()` の後方互換を維持（新 API の追加とする）
2. in-flight 完了待ちに上限時間を設け、超過時は強制クローズ（フェイルクローズ）
3. シグナル受信後に新規接続を受け付けないことを統合テストで担保
4. tokio への追加 feature 依存が最小（pay-for-what-you-use）

## 2. 公開 API

```rust,ignore
impl Server {
    pub fn shutdown_grace_period(mut self, grace: Duration) -> Self;
}

impl BoundServer {
    pub async fn run_until<F>(self, shutdown: F) -> io::Result<()>
    where
        F: Future<Output = ()>;
}
```

`run()` は `run_until(std::future::pending::<()>()).await` へ委譲する薄い
ラッパーへ置き換えた。挙動・シグネチャとも完全な後方互換を維持する
（受け入れ条件 1）。既存の `run()` 利用箇所（examples・統合テスト）は無変更
のまま動作する。

シグナル源（Ctrl-C 等）はコアで扱わない。利用者が任意の `Future` を
`shutdown` として渡す設計とし、`tokio::signal` feature をコアの
`[dependencies]` に追加しない（受け入れ条件 4、下記 4 節）。利用例は
`crates/core/examples/graceful_shutdown.rs` を参照。

## 3. shutdown シーケンス

1. **accept 停止**: shutdown Future 完了を検知したら、shutdown フラグ
   （`Arc<AtomicBool>`）を立てて grace 期限を 1 点で確定し、**accept キューに
   残っている接続（handshake 完了済み・未 `accept()`）を待たずに有界回収して
   応答する**（イシュー #1420）。回収は rebind と同じ `drain_listener_backlog`
   で、件数は `BACKLOG_DRAIN_LIMIT`（1024）以下かつ `connection_limit` の
   permit 以下（迂回しない）。回収分は `shutdown_flag` を見て最初の応答に
   `Connection: close` を付けて閉じ、2. 以降の期限に従う。その後リスニング
   ソケットを明示的に `drop` する。以降の新規接続は OS レベルで拒否される
   （受け入れ条件 3）。per-core のワーカ停止による fail-fast では回収せず
   破棄する
2. **in-flight 完了待ち**: `Server::shutdown_grace_period`（既定
   `DEFAULT_SHUTDOWN_GRACE_PERIOD` = 30 秒）を上限に、`connection_limit`
   セマフォの全 permit（`permit_total` 個）が解放されるのを待つ
3. **上限超過時は強制クローズ**: 上限内に全 permit が解放されなければ、
   残存コネクションタスクを `JoinSet::shutdown` で abort したのち、
   `Server::diagnostics`（イシュー #720、`docs/design/diagnostics-sink.md`）で
   登録したシンクへ `DiagnosticEvent::ShutdownGraceExceeded` を通知する
   （既定は `StderrDiagnostics` による警告ログ 1 行、現行互換の文言・
   出力先）。強制クローズの確定を通知より先に行うのは、利用側シンクの
   異常・遅延がフェイルクローズ（有界時間でのクローズ）を妨げないため
   （受け入れ条件 2）

どちらの経路でも `run_until` は `shutdown_grace_period` + ε 以内に必ず
`Ok(())` で戻る。

## 4. `tokio::select!` を使わない理由（`macros` feature 非追加）

`tokio::select!` は `macros` feature（proc-macro 系推移依存を伴う）を要求
する。`crates/core/Cargo.toml` の tokio feature は `rt` / `net` / `io-util` /
`time` / `sync` の 5 つに限定する既存規約（pay-for-what-you-use）があり、
本イシューでもこれを増やさない方針とした。

代わりに `std::future::poll_fn` + `std::pin::pin!` で「shutdown Future と
accept Future を競合させる」私有ヘルパー（`race_shutdown_or_accept`、
`crates/core/src/server.rs`）を実装した。shutdown Future はループの外で
1 度だけ pin し、反復をまたいで poll し続ける（各反復で pin し直すと
Future の内部状態が失われる）。accept 側の Future は反復ごとに新規生成し、
cancel-safe（shutdown 側が先に完了して drop されても、取得済み permit は
自動解放されるだけで接続を取りこぼさない）。

`race_shutdown_or_accept` は shutdown を先にポーリングする実装とし、
shutdown・accept が同一 poll で同時に Ready になりうる場合でも
「shutdown 優先」を保証する（shutdown 直後に新規接続を受理してしまう
競合を避ける）。

## 5. in-flight 完了待ちを「セマフォの全 permit 回収」で実現する理由

`bind()` で確定する同時接続数上限（`max_connections.max(1)`）を
`permit_total: u32` として `BoundServer` に保持する。shutdown 後は
`tokio::time::timeout(grace, connection_limit.acquire_many_owned(permit_total))`
で待つ。

`permit_total` は `Semaphore::new` に渡す値と**同一の式**（`bind()` 内で
1 回だけ計算）から導出しており、二重計算による乖離を防いでいる。値が
異なると次のいずれかの不整合が生じる:

- `permit_total` が実際より小さい → drain が早期に完了したと誤判定し、
  in-flight 接続を残したまま次のフェーズへ進んでしまう
- `permit_total` が実際より大きい → drain が絶対に完了せず、常に grace
  タイムアウトへ落ちる

WebSocket 委譲で専用タスクへ move された permit も同じセマフォで解放
されるため、WS セッションを含む全 in-flight を漏れなく待てる
（`crate::plugin::try_handle_upgrade` の doc「permit の契約」を参照）。

## 6. 強制クローズを `tokio::task::JoinSet` で実現する理由

accept ループはコネクションタスクを `JoinSet`（`rt` feature のみで利用可、
新規依存なし）へ spawn する。各反復で `while join_set.try_join_next().is_some() {}`
により完了済みタスクを全件回収する（1 件のみの回収だと accept 待ちが続く
間に完了タスクが溜まり続けるため）。

grace 超過時は `join_set.shutdown().await` で残タスクを abort する。abort
により保持中の `TcpStream` が drop され、ソケットは即時クローズされる
（half-open 残留・fd リークなし）。

### 6.1 `run_until` 自体の外部キャンセルからの保護（PR #336 レビュー是正）

`JoinSet::drop` は保持中の未完了タスクを全 abort する。`run_until` が返す
`Future` 自体が呼び出し側の `tokio::select!` 等で外部キャンセルされ
Future が drop されるケース（一般的な shutdown パターン）では、素の
`JoinSet` だと accept 済みの in-flight 接続まで即座に abort されてしまい、
「`run()` の cancel は accept 停止のみで処理中のリクエストは継続する」と
いう従来（detached `tokio::spawn` 時代）の挙動から退行する（レビュー指摘、
review comment 3615287445, PR #336）。

`CancelSafeJoinSet`（`workers.rs` 内のラッパー型）で `JoinSet` を包み、
`Drop` を `abort_all` ではなく `detach_all`（タスクを追跡から外すだけで
abort しない）に差し替えて是正した。内部の grace 超過時強制クローズは
`join_set.shutdown().await` を明示的に呼ぶ経路であり `Drop` を経由しない
ため、この変更後も強制クローズの挙動自体は変わらない。

## 7. keep-alive 接続の早期クローズ

shutdown シグナル受信を `Arc<AtomicBool>` で `handle_connection_with_permit`
へ伝える。既存の keep-alive 判定（`should_keep_alive(&request.head) && ...`）
に `&& !shutdown_flag` を加えることで、処理中のリクエストは完走させつつ
応答に `Connection: close` を付与して接続を閉じる既存機構へ自然に合流する。

`keep_alive` はリクエスト受信直後（`on_request` 直後）に一度算出するが、
`try_intercept` / `Handler::handle` の呼び出しが非同期に長引く間に
shutdown が入ると、算出時点の値のまま古い判定で応答してしまう
（`max_connection_lifetime` の再チェックと同型の問題）。これを防ぐため、
応答送信直前にも `!shutdown_flag` を再チェックし、`Connection: close` を
確実に付与する（レビュー指摘、review comment 3615144800, PR #336
"Stale keep-alive after shutdown" の是正）。

公開 API の `handle_connection(&Server, S)` はシグネチャ不変（内部で
「シャットダウンなし」の固定 `false` フラグを渡す）。`pub(crate)` の
`handle_connection_with_permit` のみ引数を追加した。

### 7.1 Upgrade 分岐への shutdown_flag 適用（PR #336 レビュー是正）

`shutdown_flag` は元々 HTTP の keep-alive 判定にしか影響せず、Upgrade
（WebSocket 等）分岐はこれを一切参照していなかった。shutdown 後に
Upgrade を許すと、その permit は `crate::plugin::try_handle_upgrade`
内で `JoinSet` 外の detached セッションタスクへ move され、grace
force-close を過ぎても動き続けうる（レビュー指摘、review comment
3615144815, PR #336 "Upgrade ignores shutdown flag" の是正）。

`UpgradeHandler` がマッチした直後・`try_handle_upgrade` 呼び出し前に
`shutdown_flag` をチェックし、`true` なら 503 で明示的に拒否して
`Connection: close` で接続を閉じるよう是正した（shutdown_flag 受信前に
既に委譲済みのセッションは対象外、8 節参照）。

判定は `AsyncRequestCheck` を待ち終えた後に読むため、待つ間に停止が始まった Upgrade も 503 になる。検査の拒否応答の
`Connection` も、待った後の状態で決め直す（`docs/design/async-request-check.md` 4.3 節）。

### 7.2 idle keep-alive 接続と後続リクエスト受理の公開契約（イシュー #518）

7 節の実装（`shutdown_flag` は keep-alive 判定にのみ関与し、read 待ち自体を
中断しない）は #313 導入当初から一貫した挙動だったが、公開契約か実装詳細か
がリファレンス（rustdoc・ガイド）に明記されていなかった。下流の
Fandhe-AI/local-llm-server がこの挙動（drain 開始後も idle keep-alive 接続は
閉じられず、猶予期間内の後続リクエストを処理し続ける）に**実測のみ**を
根拠に依存し E2E テスト（local-llm-server PR #557）を追加していたため、
リファレンス上の保証がないまま実装変更で黙って陳腐化するリスクがあった。

イシュー #518 で次を**公開契約**（`docs/design/versioning-policy.md` の
破壊的変更手続きの対象）として `BoundServer::run_until` の doc へ明記した:

- (a) drain 開始を理由として idle keep-alive 接続を即座に閉じない
- (b) grace 期限内に処理が完了する範囲で、通常リクエストを受理・完走する。
  保証されるのは「到着」ではなく「到着かつ grace 期限内の完了」であり、
  grace 直前に到着してもハンドラの処理が grace 期限をまたぐ場合は (d) の
  強制クローズが優先し、処理途中でも abort されうる。grace 期限内に完了
  した場合、応答に `Connection: close` が付与されて以降その接続では次の
  リクエストを受け付けない（接続あたり drain 後に処理する後続リクエストは
  最大 1 件）。`read_timeout` / `body_read_timeout` / `max_connection_lifetime` /
  `max_requests_per_connection` / `RequestGate` 拒否等の既存上限は drain 中も
  従来どおり適用される
- (c) Upgrade リクエストは 7.1 節のとおり 503 で拒否される（(b) の例外）
- (d) 接続は grace + ε 以内に必ず閉じる（強制クローズのフェイルセーフ、
  6 節）

一方、後続リクエストが来ない場合に接続が閉じる具体的タイミング（read
タイムアウト到達か grace 超過強制クローズかの別）・shutdown シグナル発火から
各接続タスクにフラグが可視化されるまでの微小な遅延窓は、引き続き**実装
詳細**（保証しない）として扱う。

判断根拠: 下流（local-llm-server）が既に (a)(b) に依存しており、実装側も
#313 当初から一貫した挙動であること。契約化に伴い、8 節の「アイドル
keep-alive 接続への即時 wakeup」改善は、実施するなら破壊的変更手続きを
要する。この区分により、フェイルセーフ（(d) の有界クローズ）は不変のまま
陳腐化リスク（#518 の動機）を解消できる。

契約 (a)(b) は `crates/core/tests/graceful_shutdown.rs` の
`shutdown_serves_request_arriving_on_idle_keep_alive_connection_then_closes`・
`crates/core/tests/rebind.rs` の
`rebind_serves_request_arriving_on_idle_old_generation_connection_then_closes`
（最終 graceful shutdown・rebind 旧世代 drain の両経路）で回帰テストとして
固定した。

### 7.3 閉じる正常応答の後の読み捨て（イシュー #1421）

shutdown・`Connection: close`・HTTP/1.0・`keep_alive(false)`・`max_requests_per_connection`
で閉じる正常応答の後も、未読の入力が残っていればエラー応答の後と同じく書き込み側を閉じて読み捨てる
（`crates/core/src/linger.rs` の `close_after_response`）。

- 理由: パイプラインで続く要求を読まずに閉じると TCP が RST を送り、送り終えた大きな応答の末尾が相手に届かないことがある
- 既定値をエラー応答と同じにする理由: 同じ処理で、上限も同じ `min(linger_timeout, read_timeout, 残り生存期間)` と
  `linger_max_bytes`。正常応答の側だけ別の値にすると、設定と確かめ方が 2 通りになる
- 対象の絞り方: 受信バッファに未読があるか、待たない探り読みで入力が見えたときだけ読み捨てる。
  未読の入力が無い接続はすぐ閉じる。残り生存期間が 0 の接続は探り読みもしない
- 受け入れる費用: 該当する接続は最大 `linger_timeout`（既定 2 秒）だけ `max_connections` の枠を 1 つ使う。
  減らすには `linger_timeout` を短くし、`Duration::ZERO` で読み捨てを止める（エラー応答の後も止まる）
- Upgrade 要求への 503（shutdown 後）・501（委譲先なし）も対象（イシュー #1497）。shutdown 後の 503 の読み捨ての期限は
  ほかの閉じる応答と同じ `linger_budget`（`min(linger_timeout, read_timeout, 残り生存期間)`）で決まり、
  `shutdown_grace_period` は期限の計算に入らない。grace のほうが先に来れば、`run_until` が `JoinSet::shutdown` で
  接続のタスクを止め、読み捨てはそこで終わる。このため `run_until` が戻るまでの時間は grace + ε を超えない
  （`crates/core/tests/linger_close.rs` の `upgrade_after_shutdown_drain_ends_at_the_grace_period`）
- 計測（#1495）: 探り読み（未読の無い接続で最大 2 回の read と 1 回の再スケジュール）が短命接続の req/s・p99 に与える影響を、読み捨て有効と無効で手元のループバックで比べた。4 セルとも誤差を超える差は検出されなかった。ただし検出力は低く、数 % の差の有無は決められないため、見直しの要否は専有ホストでの再計測待ちとする（`benches/reports/issue1495-linger-probe-short-lived.md`、手順は `benches/README.md` の bench-linger-probe.sh 節）

## 8. 既知の限界・スコープ外

- **shutdown 時の accept キュー回収の限界（#1420）**: 次の接続は RST を
  受ける。permit を取れなかった分、`BACKLOG_DRAIN_LIMIT` 超過分、回収中の accept
  エラー以降の分、空と判定した時点でキューに届いていない接続（handshake 未完了
  を含む）。macOS では connect 完了からキュー到着まで数十〜百 µs の遅れがあり
  この窓の接続は対象外。非 unix では `Pending` を空とみなす（`rebind.md` 7 節と
  同じ）。回収した接続が要求を送らない場合、shutdown はそれが read timeout
  または grace で閉じるまで待ち得る（上限は grace + ε で、超過分は
  強制クローズ）
- **アイドル keep-alive 接続への即時 wakeup**: read 待ち中のアイドル
  keep-alive 接続はこのフラグに即応しない（次の read タイムアウト、または
  grace 超過の強制クローズで確実に閉じる）。`tokio::sync::Notify` 等による
  即時中断は本イシューのスコープ外。**7.2 節（イシュー #518）でこの挙動
  自体（即座には閉じない・猶予期間内の後続リクエストは受理する）を公開
  契約化したため、即時クローズ化を実装する場合は `docs/design/
  versioning-policy.md` 4 節の破壊的変更手続き（`feat!:` /
  `BREAKING CHANGE:`）が必要になる**
- **WebSocket 専用タスクへのキャンセル伝播（解消済み）**: shutdown_flag
  受信前に既に Upgrade へ委譲済みの WebSocket 専用タスク
  （`fandhe_backend_plugin_websocket` 側の `tokio::spawn`）は今も
  `run_until` が管理する `JoinSet` の外にあるため、grace 超過時の
  `JoinSet` 強制 abort 対象にはならない（shutdown_flag 受信後の「新規」
  Upgrade は 7.1 節の是正で 503 拒否される）。ただしイシュー #490
  （[`docs/design/ws-cancellation-propagation.md`](ws-cancellation-propagation.md)）
  で設計し、#491（コア配線）・#492（`fandhe_backend_plugin_websocket` 側の
  Close ハンドシェイク実装）で実装済みの世代キャンセル伝播機構により、
  shutdown_flag セット直後に既存の委譲済みセッションへも明示的な
  キャンセルシグナルが伝わり、正常な Close ハンドシェイク（close code
  1001 Going Away → `WebSocketConfig::close_grace`（既定 10 秒、イシュー
  #500 で設定可能化）上限で応答待ち）で終端する。残る限界は、Close に
  応答しないクライアントは `run_until` 復帰後も最大 `close_grace` まで
  detached タスクとして生存しうる点のみで、
  `run_until` 自体の「grace + ε 以内に必ず戻る」フェイルセーフ（permit
  回収タイムアウト）は不変（`BoundServer::run_until` の doc「既知の限界」
  を参照）。両経路（最終 shutdown・rebind 世代 drain）の end-to-end 検証は
  イシュー #493 の統合テスト（`crates/core/tests/ws_cancellation.rs`）が、
  居座りクライアントの有界終端・rebind 反復での permit 単調消費なしを
  含めて担保する
- **OS シグナル（SIGTERM/SIGINT）ヘルパーのコア提供**: 現状は利用者側で
  Future を用意する設計とし、コアはシグナルハンドラを持たない（4 節）

いずれも [[out-of-scope-tracking]] に従い、Issue 起票はユーザー承認を得て
から行う。

## 9. 検証

```bash
cargo build -p fandhe-backend-core                  # feature なし
cargo build -p fandhe-backend-core --all-features   # 全 feature
cargo test -p fandhe-backend-core --test graceful_shutdown
cargo test -p fandhe-backend-core --lib -- shutdown_    # backlog 回収（#1420）
cargo test -p fandhe-backend-core --all-features
cargo tree -p fandhe-backend-core -e normal          # tokio feature が 5 つのまま
cargo clippy -p fandhe-backend-core --all-targets --all-features -- -D warnings
```

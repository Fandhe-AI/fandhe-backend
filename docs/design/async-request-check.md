# 要求ごとに `await` できる検査点 `AsyncRequestCheck`（イシュー #1544）

全ての `RequestGate` が許可した後、`UpgradeHandler::matches` の前に走る非同期の検査点を足した理由と、
時間切れなどの扱いを決めた理由。実装は `crates/core/src/request_check.rs` と、`crates/core/src/server.rs` の
`handle_connection_with_permit`。使い方は [`docs/guide/extension-points.md`](../guide/extension-points.md)。

## 1. 背景と、既存の拡張点で表せない理由

取り消したトークンを、取り消した直後から全てのインスタンスで拒むには、要求のたびに共有の DB を引く必要がある。
HTTP の要求と WebSocket のアップグレードの両方に、同じ検査を 1 か所で掛けたい。

| 既存の手段 | 足りない点 |
|---|---|
| `RequestGate` | 同期で、I/O を待てない（ワーカーのスレッドを塞ぐ） |
| `Handler` | アップグレードを通らない。HTTP でも、検査を呼び忘れたハンドラが素通しになる |
| `UpgradeHandler`・`WsHandshakeCheck` | 同期。アップグレードだけが対象 |
| `Middleware` | 観測専用で、拒否できない |
| `Interceptor` | 同期。アップグレードの判定より後に走る |

`RequestGate` を非同期にする案は採らない。同期の契約（[`async-handler.md`](./async-handler.md) 2 節）と既存の実装を
壊し、I/O の要らないゲートにも future の確保を払わせる。

## 2. 公開 API

```rust,ignore
pub type RequestCheckFuture<'a> = Pin<Box<dyn Future<Output = GateOutcome> + Send + 'a>>;

pub trait AsyncRequestCheck: Send + Sync {
    fn name(&self) -> &'static str;
    fn check<'a>(&'a self, ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a>;
}

impl Server {
    pub fn async_check(self, check: impl AsyncRequestCheck + 'static) -> Self;
}
```

- **戻り値は `GateOutcome`**: 拒否の応答の扱い（検証済みの `Response`、200〜999 以外は空の 500）を `RequestGate` と揃える
- **入力は `RequestCheckContext`**: `head()`・`peer_addr()`・`insert()`・`is_exempt_preflight()` だけを持つ
  - ゲートの値は、検査を始める前に `RequestHead` へ移す。`JwtGate::verified(head)` のように `&RequestHead` を
    受け取る公開の補助関数が、検査の中でもそのまま使える
  - `&mut RequestHead` や `&mut RequestExtensions` は渡さない。渡すと、`version` の書き換えや器ごとの差し替え
    （検証済みの値やプリフライトの免除の印の消去）ができてしまう
- **future は借用できる**: `&self` と要求を借りたまま待てる。`Arc` の複製を強いない
- **型消去は std だけ**: `Handler` と同じく `Pin<Box<dyn Future>>` を手書きし、依存を足さない
- feature は不要。`Interceptor` と同じく外部依存のないコアの機能で、登録しなければ何も確保しない（5 節）

## 3. 評価の順序と拒否

```text
Middleware::on_request → RequestGate（全て許可）→ AsyncRequestCheck（登録順に 1 つずつ）
  → UpgradeHandler::matches → Interceptor::intercept → プラグイン → Handler
```

- 本文は、ゲートと同じく検査の前に読み終えている。検査には渡さない
- 拒否の扱いはゲートの拒否と同じ。`Interceptor::map_response`・CORS・圧縮は通さず、`Middleware::on_response_with_status`
  は呼ぶ。拒否した要求の値は捨て、この観測フックにも見せない
- 拒否しても接続は続けて使える（`Connection` は 4.3 節）

## 4. 決めたこと

どれも、判定できないときに要求を通さない側へ倒す。

### 4.1 時間切れ: コアが長い上限を持ち、短い時間切れは実装に任せる

- コアの上限は、全ての検査を通して 1 つ。まとめて送る応答の期限と同じ式で、接続の残り生存期間（既定 300 秒）。残りが
  少なくても `min(30 秒, max_connection_lifetime)` は残す。達したら検査を drop し、空の 503 を返して接続を閉じる
- 期限は `tokio::time::timeout_at` で待つ。接続で使い回すタイマーを素のまま poll すると、tokio の協調予算を使い切り
  続ける検査（すぐ返る非同期処理を回し続けるループなど）の間は鳴らず、503 にならないまま枠を握り続けるため
- 達したら、止まっていた検査の名前を付けて `DiagnosticEvent::RequestCheckTimedOut` を 1 件、503 の送信前に報告する。
  検査自身が返した 503 では報告しないため、両者を区別できる。上限の長さは要求ごとに変わるので載せない
- この上限は、終わらない検査が `max_connections` の枠を握り続けるのを防ぐためのもの。利用者を待たせない長さではないので、
  問い合わせには実装側で短い時間切れを付け、時間切れを拒否にする

| ほかの案 | 採らなかった理由 |
|---|---|
| 上限を持たず、全て実装に任せる（`Handler` と同じ） | 付け忘れた検査が止まると、枠が戻らない。検査は全要求に掛かるため影響が大きい |
| 専用の設定（`async_check_timeout` など）を足す | 適切な値は問い合わせ先ごとに違い、検査ごとに実装側で決められる。必要になってから足せる |
| 残り生存期間だけで切る | keep-alive の接続の終わり近くに届いた要求が、正しくても 503 になる |

### 4.2 相手の切断: 監視せず、最後まで走らせる

`Handler` と同じ扱い。送信側だけを閉じた相手（half-close）と切断は EOF では区別できず、EOF で捨てると前者が応答を
受け取れない。枠を握る時間は 4.1 節の上限で有界になる。

ただし、future は途中で drop されることがある。検査は、途中で drop されても壊れないように書く。

- drop される: コアの上限、停止や `rebind` の猶予の超過、ランタイムの終了。`handle_connection` を直接呼ぶ場合は、
  その future の破棄も
- drop されない: `run`・`run_until` の future を外から取り消したとき。処理中の接続は独立したタスクとして完走する
  （`run_until` の doc）ため、検査も続く

| ほかの案 | 採らなかった理由 |
|---|---|
| EOF ですぐ drop する | half-close の相手と、要求を書いてすぐ送信側を閉じる相手が応答を受け取れない |
| ストリーミングと同じく EOF の後に猶予を付ける（[`streaming-peer-close.md`](./streaming-peer-close.md)） | 検査が猶予より長いかどうかで結果が変わる。要求を読む経路に次の要求の先読みも加わる。短い問い合わせでは得るものが少ない |

### 4.3 graceful shutdown: 要求は最後まで処理し、アップグレードは 503 で拒む

- 通常の要求: 猶予の中で検査を待ち、許可なら `Handler` まで処理する（処理中の要求を完走させる既存の契約と同じ）
- `Connection` は、待った後の状態で決め直す。待つ間に停止が始まるか生存期間が過ぎれば、拒否の応答も `close` にする
- アップグレード: 停止の判定は検査の後に読むため、許可しても `101` を返さず 503 になる
- 猶予を超えたら、検査ごと強制クローズする。要求は通らず、応答も返らない
- `rebind` も同じ。差し替えた時点の接続は旧世代として停止の扱いになるため、サーバが動き続けていても、待っていた
  アップグレードは許可しても 503 になり、通常の要求は処理した後に `Connection: close` で閉じる。猶予も同じく掛かる

ほかの案は、停止が始まった時点で検査を打ち切って 503 を返すもの。処理中の要求を完走させる契約に反するため採らない。

### 4.4 プリフライトの免除: 検査を走らせ、見分けられるようにする

認証のゲートが免除した要求（印 `CorsPreflight`）にも検査を走らせる。ほかの `RequestGate` が免除した要求でも
評価されるのと同じ扱い。検証済みの値はないため、`RequestCheckContext::is_exempt_preflight()` で見分ける。

- 見分けずに値を必須とした検査は、プリフライトも拒否する。CORS は通らなくなるが、通す側には倒れない
- 許可しても、届く先は `Handler::handle_exempt_preflight` だけで変わらない
- **未認証の要求でも検査が走る**。プリフライトの形の要求は誰でも送れるため、見分ける前に問い合わせると、認証なしで
  DB への問い合わせを起こせる。`is_exempt_preflight()` の分岐は、問い合わせより前に置く

ほかの案は、`UpgradeHandler` などと同じく飛ばすもの。実装は楽になるが、接続元のアドレスなど認証によらない検査まで
素通しになり、しかも検査の実装からはそれが見えない。

### 4.5 panic: 報告してから巻き戻しを再開し、応答なしで接続を閉じる

相手から見た動作は `Handler` の panic と同じ。接続のタスクが巻き戻り、後段の処理へ進む道がないため、要求は通らない。
ほかの接続とサーバは動き続ける。`handle_connection` を直接呼ぶ場合は、元の payload のまま呼び出し側へ伝わる。

`Middleware` からは見えないので、検査の名前を付けて `DiagnosticEvent::RequestCheckPanicked` を 1 件報告する。

- 検査の列を回す future の poll を `catch_unwind` で包む。捕まえたら報告し、必ず `resume_unwind` する。許可へ合流する
  道は作らない。`check` が future を作る前の panic も入る
- 報告は巻き戻しの外で行う。シンクが panic しても二重の panic（プロセスの停止）にならず、要求も通らない
- panic のメッセージは要求の内容を含みうるため、payload の中身は見ない
- 期限で drop した検査の `Drop` が panic したときは、panic だけを報告し、応答は返らない。503 なら時間切れ、応答なしなら
  panic、という対応を保つ

| ほかの案 | 採らなかった理由 |
|---|---|
| 捕まえて 500 を返す | 相手には親切だが、`Handler` と扱いが分かれる |
| `Drop` のガードで `std::thread::panicking()` を見る | 同じタスクの別の処理の panic で巻き戻るとき、待っていただけの検査も panic と誤って報告する。シンクを巻き戻しの最中に呼ぶことにもなる |
| 検査を別のタスクで走らせ、`JoinError` を見る | future が要求を借りているため、`'static` にできない |

## 5. 費用

- 登録しないとき: 要求ごとに `Vec` が空かを 1 回見るだけ。future もタイマーの操作も増えない。接続 future も大きくしない
  （検査を回す future は `Box` に入れ、ゲートの結果を待ちの間に持ち越さない）
- 登録したとき: 要求ごとに `Box` が 1 つと、検査ごとに 1 つ。検査がすぐ終わらず待ちに入ったときだけ、タイマーの
  登録と解除が 1 回ずつ。接続で使い回すタイマーを使わない理由は 4.1 節。検査の poll ごとに `catch_unwind` が 1 回
  （4.5 節）

## 6. 制限

- 検査が future の中でスレッドを塞ぐ（`await` に戻らない）と、コアの上限でも止められない
- 接続を確立した後は検査しない。WebSocket の接続中の取り消しは利用側の処理になる
- `panic = "abort"` のビルドでは panic を捕まえられず、プロセスが止まり、診断（`Diagnostics`）へも報告されない
- 時間切れと panic の報告は間引かない。既定のシンクへの影響は [`diagnostics-sink.md`](./diagnostics-sink.md) 7 節

## 7. 確かめ方

`crates/core/tests/async_request_check.rs`。順序・拒否・値の受け渡しと、4 節の各項目を実 TCP で確かめる。
WebSocket の実際の委譲先での確認は、同ファイルの `websocket` モジュール（`websocket` feature 有効時）。

イシュー #1544 と #1564 の受け入れ基準との対応（試験名は上のファイルのもの）。

| 受け入れ基準 | 確かめるもの |
|---|---|
| `await` の間も、同じワーカーのほかの接続が進む | `other_connections_progress_while_a_check_awaits` |
| 同期のゲートが 1 つでも拒否したら、検査が走らない | `gate_rejection_skips_checks` |
| 拒否した HTTP の要求は後段へ進まず、検査の応答がそのまま届く | `rejected_request_gets_the_check_response_and_stops`・`rejected_request_does_not_reach_intercepting_plugin`（`openapi` feature） |
| 拒否したアップグレードでは `101` が返らず、検査の応答が届く | `rejected_upgrade_never_reaches_the_upgrade_handler`・`websocket::check_runs_before_101_and_its_values_reach_the_session` |
| ゲートの値を読め、足した値を `Handler` とアップグレード後の処理が読める | `values_flow_to_the_handler_and_stay_within_the_request`・`websocket::check_runs_before_101_and_its_values_reach_the_session` |
| 値は要求ごとに分かれ、次の要求へ残らない | `values_flow_to_the_handler_and_stay_within_the_request`・`concurrent_requests_do_not_share_values` |
| 登録した順に走り、最初の拒否で止まる | `checks_run_in_order_and_stop_at_the_first_rejection` |
| panic しても、`Handler` にもアップグレードにも届かない | `panicking_check_never_lets_the_request_through`・`websocket::no_101_after_panic_or_shutdown` |
| 時間切れの扱い（4.1 節） | `check_exceeding_the_deadline_is_dropped_and_rejected`・`check_exhausting_the_coop_budget_still_hits_the_deadline`・`deadline_closes_the_connection_regardless_of_elapsed_lifetime`・`check_keeps_a_minimum_budget_near_the_end_of_the_lifetime` |
| 切断の扱い（4.2 節） | `check_runs_to_completion_after_the_peer_disconnects`・`half_closed_peer_still_gets_the_response` |
| graceful shutdown の扱い（4.3 節） | `shutdown_during_a_check_closes_requests_and_refuses_upgrades`・`rebind_during_a_check_closes_requests_and_refuses_upgrades`・`check_exceeding_the_shutdown_grace_is_dropped` |
| 時間切れの報告（4.1 節、#1564） | `timed_out_check_is_reported_once_by_name` |
| panic の報告（4.5 節、#1564） | `panicking_check_is_reported_once_by_name`・`panic_while_dropping_a_timed_out_check_is_reported_as_panic`・`panic_payload_reaches_the_direct_caller_unchanged` |
| 許可・拒否・切断・猶予の超過・別の処理の panic では報告しない（#1564） | `decided_checks_are_not_reported`・`check_runs_to_completion_after_the_peer_disconnects`・`check_exceeding_the_shutdown_grace_is_dropped`・`check_dropped_by_an_unrelated_panic_is_not_reported` |
| シンクが panic しても要求は通らない（#1564） | `panicking_sink_does_not_change_the_rejection` |
| 登録しないとき、既存のベンチマークが悪化しない | 専用の試験はない。増える処理は 5 節のとおり `Vec` が空かの確認 1 回だけ |
| 既存の拡張点の API と動作が変わらない | 専用の試験はない。`crates/core` の既存の試験で確かめる |
| 評価の順序の説明が新しい順序に直る | `docs/guide/extension-points.md` と、`crates/core/src/interceptor.rs` の冒頭（文書。試験はない） |

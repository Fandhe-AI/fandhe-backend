//! コアループ（接続受理・リクエストループ）と 3 拡張点の実接続。
//!
//! [`extension`][crate::extension] が定義する `Middleware` / `UpgradeHandler` / `RequestGate` を
//! 実接続上で呼び出す。[`Server`] が拡張点実装（`Box<dyn ...>`）を保持し、[`Server::bind`] で得た
//! [`BoundServer`] の [`BoundServer::run`] が accept ループを回して 1 接続ごとに [`handle_connection`]
//! を spawn する。同時接続数は `DEFAULT_MAX_CONNECTIONS`（[`Server::max_connections`] で変更可）が
//! 上限で、リソース枯渇 DoS を防ぐ（`.claude/rules/security.md`）。
//!
//! # コアループ本体は feature で分岐しない
//!
//! `handle_connection` 内に `#[cfg(feature = "...")]` を持たない（`docs/spec/03-poc` PoC-3）。
//! 要求ごとのプラグインの処理のうち、公開の拡張点だけでは表せないものは、feature 分岐を内部に閉じた
//! `plugin` モジュールの次の関数（シーム）から呼ぶ（一覧と詳細は `docs/design/plugin-boundary.md` 3 節）:
//! - `plugin::try_handle_upgrade`（非同期）: `UpgradeHandler::matches` が真の要求を、長時間接続（WebSocket）へ
//!   委譲する。委譲しなければ `Some(stream)` を返し（`websocket` feature 無効時は常に）、呼び出し側が 501 を返す
//! - `plugin::try_intercept`（非同期）: `Interceptor::intercept` が応答を決めなかった要求を、パスを見て処理する
//!   プラグイン（GraphQL・静的ファイル配信等）へ、`Handler` より先に渡す
//! - `plugin::finalize_response`（非同期）: 一括で送る応答に CORS → 圧縮の順で後処理を適用する。
//!   `Middleware::on_response` は観測専用で、応答を変えられないため
//! - `plugin::finalize_streaming_head`（同期）: ストリーミング応答のヘッドに CORS ヘッダを付ける（HTTP/1.0 でも呼ぶ）
//! - `plugin::prepare_streaming_compression`（同期）: ストリーミング応答の本文をチャンク単位で圧縮するかを決め、
//!   変換器を返す（HTTP/1.1 だけ。設定の `compress_streaming` は既定で無効）
//!
//! # 1 接続あたりの処理フロー
//!
//! ```text
//! loop {
//!   read_request（fandhe_backend_http::connection、ヘッド + body 読了、タイムアウト付き）
//!                       （本文が未着の `Expect: 100-continue` には、body を読む前に 100 を 1 回返す）
//!     Ok(None)          → 正常クローズ
//!     Err(e)            → e に応じた 4xx/5xx を返し、残りを上限つきで読み捨ててクローズ
//!                         （途中 EOF・I/O エラーは応答せずクローズ。`crate::linger`）
//!     Ok(Some(req)) →
//!       1. Middleware::on_request（登録順）
//!       2. RequestGate::check（登録順、最初の Reject を優先。フェイルクローズ）
//!       2.5. AsyncRequestCheck::check（登録順に await し、最初の拒否で止まる。
//!          フェイルクローズ。登録がなければ何もしない。`crate::request_check`）
//!       3. UpgradeHandler::matches（登録順。マッチしたら読み取りバッファを
//!          明示解放してから try_handle_upgrade へ委譲）
//!       3.5. Interceptor::intercept（ユーザー向けインターセプト拡張点、
//!          イシュー #420。登録順、最初の Some(response) なら以降の
//!          plugin::try_intercept・Handler::handle をスキップ）
//!       4. plugin::try_intercept（パスインターセプト型プラグイン。
//!          3.5 で確定済みならスキップ。Some(response) なら以降の
//!          Handler::handle をスキップ）
//!       5. Handler::handle（未登録時、または 3.5/4 が None の場合。
//!          未登録時は 404）
//!       5.4. Interceptor::map_response（ユーザー向けレスポンス改変拡張点、
//!          イシュー #420。登録順に逐次適用。3.5/4/5 いずれの応答にも適用）
//!       （ここで 200〜999 以外の応答を空の 500 に変える。`ensure_final`）
//!       5.5. plugin::finalize_response（レスポンス後処理型プラグイン。
//!          5.4 適用後の応答に適用）
//!       （5 がストリーミング応答を返したら、5.4〜6 の書き込みまでは `write_streaming_response` が担い、
//!        5.5 の代わりに plugin::finalize_streaming_head と、HTTP/1.1 では
//!        plugin::prepare_streaming_compression を呼ぶ）
//!       6. レスポンス書き込み → Middleware::on_response_with_status（送出
//!          ステータス付き、イシュー #721。既定実装が on_response へ委譲）
//!       7. should_keep_alive(head) が false なら接続を閉じる
//!          （未読の入力が残るときは上限つきで読み捨ててから。`crate::linger`）
//! }
//! ```
//!
//! `RequestGate` を `UpgradeHandler` より先に評価するのは、将来の hub TenantGate（TASK-9.1）が
//! WebSocket アップグレードも既定拒否でゲートできるようにするため（フェイルクローズ、
//! `docs/spec/archive/04-requirements.pre-behavior.md` REQ-9）。
//! `AsyncRequestCheck` も同じ理由で `UpgradeHandler` より先に走らせる（`docs/design/async-request-check.md`）。
//! `plugin::try_intercept` も `UpgradeHandler` の後、`Interceptor::intercept` も
//! `RequestGate`/`UpgradeHandler` より後に評価し、ユーザーコードやプラグインがゲートの既定拒否を
//! 迂回できないようにする（`Interceptor` の設計判断は [`crate::interceptor`] モジュール doc を参照）。

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

use fandhe_backend_http::body::{BodyError, BodyLength, body_length_with_limit};
use fandhe_backend_http::buffer::RecvBuffer;
use fandhe_backend_http::chunked::ChunkedError;
use fandhe_backend_http::connection::{
    CONTINUE_RESPONSE, Request, RequestError, expects_continue, read_request_body,
    read_request_head, should_keep_alive, wait_for_request_start,
};
use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::{HttpVersion, ParseError, RequestHead};
use fandhe_backend_http::response::Response;

use crate::body_read::ProgressReader;
use crate::bounded_write::{
    DeadlineWriter, PeerWatch, remaining_lifetime, response_deadline, write_response,
};
use crate::extension::{
    GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate, UpgradeHandler,
};
use crate::interceptor::Interceptor;
use crate::linger::Drain;
use crate::request_check::AsyncRequestCheck;
use crate::send_buffer::{SendBuffer, omits_body};
use crate::streaming::{RecvOutcome, StreamingResponse};
use crate::workers::{Coordinator, ShutdownBacklog, SingleWorker, WorkerFailure, WorkerSet};

/// 読み取りタイムアウトの既定値（スロークライアント対策）。
///
/// 次のリクエストを待つアイドル待ちとヘッドの読み取りの期限、および本文の
/// 無進捗（1 バイトも届かない時間）の上限に使う。既定ではヘッドと本文を通した 1 要求の
/// 期限になる（[`Server::body_read_timeout`] で本文だけ別にできる）。値のチューニングは
/// [`Server::read_timeout`] で行う（`.claude/rules/security.md` のリソース
/// 枯渇対策）。
///
/// 待機・ヘッドの期限と本文全体の期限は届いたバイトでは延びない
/// （`read_timeout_resets_at_first_byte` の 1 回の取り直しを除く）。本文の無進捗の上限だけは
/// 届くたびに数え直すので、少しずつ送り続けるクライアントも本文全体の期限で切れる。
/// この隙間は [`Server::max_connection_lifetime`]（接続の総生存期間上限）と
/// [`Server::max_requests_per_connection`]（keep-alive 中の最大リクエスト数）
/// で埋める（`.claude/rules/security.md` のリソース枯渇観点）。
///
/// [`handle_connection`] は実際の read 待ちにこの値をそのまま使わず、
/// 残り生存期間（`max_connection_lifetime - 経過時間`）とのうち短い方を使う。
/// これにより「生存期間チェックの直後に最大 `read_timeout` だけ read が
/// ブロックし、その間 permit を握ったまま総生存期間を超過する」経路を塞ぐ。
pub(crate) const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// 本文の期限切れで返す 408 の書き込みに許す時間の上限。接続の残り生存期間とは別に固定で掛ける。
///
/// 送れなければ読み捨てを待たず接続を閉じる（`docs/design/body-read-timeout.md`）。
pub(crate) const TIMEOUT_RESPONSE_WRITE_CAP: Duration = Duration::from_secs(2);

/// read タイムアウトの deadline 計算（`Instant::checked_add`）が桁あふれした
/// 場合の fail-safe フォールバック。実質的に発火しない
/// 遠未来の deadline へ倒すことで `Instant` 加算の panic を防ぐ
/// （`.claude/rules/coding-rust.md` の panic 非許容方針）。既定構成では
/// `read_timeout` が `max_connection_lifetime` の残りに丸められるため
/// （[`ConnScope::remaining`]）通常経路では到達しない。
const FAR_FUTURE_FALLBACK: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// 今から `timeout` 後の期限。桁あふれは [`FAR_FUTURE_FALLBACK`] へ倒し、panic しない。
pub(crate) fn deadline_after(timeout: Duration) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    now.checked_add(timeout)
        .unwrap_or_else(|| now.checked_add(FAR_FUTURE_FALLBACK).unwrap_or(now))
}

/// 応答の送信の時間に関わる固定値。値を調整する API は無い（`crate::bounded_write`）。
///
/// - 猶予: まとめて送る応答の期限は接続の残り生存期間で、残りがこの値より少ないときだけ
///   `min(この値, max_connection_lifetime)` に広げる。ストリーミング応答には付けない
/// - 1 回の待ちの上限: ストリーミング応答では、書き込み 1 回と flush の時間（[`Server::streaming_write_resets_on_progress`]
///   が `true` のときは 1 バイトも書けない時間）と、次のチャンクを待つ時間がこの値に達したら、期限の前でも接続を閉じる
pub(crate) const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// 1 接続あたりの総生存期間の既定上限（リソース枯渇 DoS 対策）。
///
/// `read_timeout`（[`Server::read_timeout`]）と `body_read_timeout` は
/// 各段階の期限であり、接続全体は縛らないため、これらより短い間隔で（例えば 1 バイトずつ）送信し続ける
/// クライアントは、本上限がなければ
/// `DEFAULT_MAX_CONNECTIONS` の permit を無期限に占有できてしまう。
/// [`handle_connection`] はコネクション開始時刻からの経過時間がこの値に達した
/// 時点で（読み取り待ちに入る前に）接続を閉じ、permit を解放する。
/// 値のチューニングは [`Server::max_connection_lifetime`] で行う。
const DEFAULT_MAX_CONNECTION_LIFETIME: Duration = Duration::from_secs(300);

/// keep-alive 接続 1 本あたりに処理を許すリクエスト数の既定上限（リソース枯渇 DoS 対策）。
///
/// `DEFAULT_MAX_CONNECTION_LIFETIME` とは独立に、短時間に大量の軽量リクエストを
/// 送り続けて 1 接続でハンドラ処理を占有し続ける経路を塞ぐ。上限に達した
/// リクエストへの応答は `Connection: close` を伴い、以後 [`handle_connection`] は
/// 同じ接続で次のリクエストを待たない。値のチューニングは
/// [`Server::max_requests_per_connection`] で行う。
const DEFAULT_MAX_REQUESTS_PER_CONNECTION: usize = 1_000;

/// 同時接続数の既定上限（リソース枯渇 DoS 対策）。
///
/// accept ループが際限なく `tokio::spawn` すると、`read_timeout`
/// （[`Server::read_timeout`]）による 1 接続あたりのスロークライアント対策が
/// あっても、大量の同時接続による
/// fd・メモリ消費（リソース枯渇 DoS）は防げない（`.claude/rules/security.md`）。
/// [`BoundServer::run`] はこの上限を `tokio::sync::Semaphore` で強制し、
/// 上限に達している間は新規 `accept` 自体を保留する（カーネルの listen
/// backlog に滞留させ、あふれた分は OS 側で拒否させるフェイルクローズ設計）。
/// 値のチューニングは [`Server::max_connections`] で行う。
const DEFAULT_MAX_CONNECTIONS: usize = 10_000;

/// `Server::bind` が `max_connections` を切り詰める上限。`acquire_many_owned` の `u32` と
/// `Semaphore::MAX_PERMITS`（32-bit では `u32::MAX` より小さい）の小さい方。
const MAX_CONNECTION_PERMITS: usize = if (u32::MAX as usize) < Semaphore::MAX_PERMITS {
    u32::MAX as usize
} else {
    Semaphore::MAX_PERMITS
};

/// listen backlog の既定値（イシュー #1260・#1277・#1283）。
///
/// 1024。従来の `TcpListener::bind`（mio）の 128 では、接続を毎回張り直す負荷で同時接続数が 128 を
/// 超えると accept キューがあふれて SYN が捨てられ、クライアントは 1 秒後の再送を待つ。人（リポジトリ
/// 管理者）の判断で既定を上げた（`docs/design/listen-backlog-default.md`）。受理待ちの接続は kernel の
/// メモリを使うため、実効値は kernel の `net.core.somaxconn` で頭打ちになり、
/// [`Server::listen_backlog`] で旧値の 128 へ戻せる。
pub(crate) const DEFAULT_LISTEN_BACKLOG: u32 = 1024;

/// `listener.accept()` がエラーを返した際、次の accept 試行までの待機時間。
///
/// EMFILE/ENFILE（fd 枯渇）のように accept エラーが連続しうる状況で、
/// 待機なしにループし続けると CPU を専有するビジーループになる
/// （`.claude/rules/security.md` のリソース枯渇観点）。[`BoundServer::run`]
/// の doc を参照。
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(10);

/// エラー応答の後の読み捨ての時間上限の既定値（[`Server::linger_timeout`]）。
///
/// 応答を受け取った中継が送信をやめて接続を閉じるまで（1 秒前後）を待てる長さにする。
const DEFAULT_LINGER_TIMEOUT: Duration = Duration::from_secs(2);

/// エラー応答の後の読み捨ての量の上限の既定値（[`Server::linger_max_bytes`]）。
///
/// 中継が応答を見て送信をやめるまでに届く量より大きくする。本文 約 3.6 MB に対して 1 MiB では
/// 中継越しの 5xx が残り、16 MiB では 0 件だった（#1392）。
const DEFAULT_LINGER_MAX_BYTES: usize = 16 * 1024 * 1024;

/// graceful shutdown（[`BoundServer::run_until`]）の in-flight リクエスト完了待ち
/// 上限の既定値（イシュー #313）。
///
/// シャットダウンシグナル受信後、accept を止めた上でこの時間だけ処理中の
/// 接続の完了を待つ。上限を超えても完了しない接続は強制クローズする
/// （ハング防止のフェイルクローズ、`.claude/rules/security.md` の
/// リソース枯渇・可用性観点）。値のチューニングは
/// [`Server::shutdown_grace_period`] で行う。
const DEFAULT_SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(30);

/// accept backlog に滞留した接続を回収する件数の上限（イシュー #501）。
///
/// rebind での旧 listener の drop 前と、最終 shutdown で listener を閉じる前の
/// 両方で [`drain_listener_backlog`] が使う。滞留分を応答なしの切断にせず
/// サーブするための回収で、件数を有界にして接続が届き続けても
/// 完了通知や grace 期限を遅延させない（リソース上限の観点、
/// `.claude/rules/security.md`）。詳細: `docs/design/rebind.md` 6 節。
pub(crate) const BACKLOG_DRAIN_LIMIT: usize = 1024;

/// [`Handler::respond`] の結果。ストリーミング応答か、一括応答の future のどちらか一方。
///
/// 後から種類を足しても互換を保てるよう `#[non_exhaustive]` にしている（外のクレートで `match` するときは
/// `_` の腕が要る）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::{HandlerResponse, StreamingResponse};
/// use fandhe_backend_http::response::Response;
///
/// fn is_streaming(r: &HandlerResponse) -> bool {
///     match r {
///         HandlerResponse::Buffered(_) => false,
///         HandlerResponse::Streaming(_) => true,
///         // 外のクレートでは、後から足された種類のための腕が要る。
///         _ => false,
///     }
/// }
///
/// let buffered = HandlerResponse::Buffered(Box::pin(async { Response::empty(204) }));
/// let (stream, _writer) = StreamingResponse::new(200);
/// assert!(!is_streaming(&buffered));
/// assert!(is_streaming(&HandlerResponse::Streaming(stream)));
/// ```
#[non_exhaustive]
pub enum HandlerResponse {
    /// 一括応答（`Content-Length`）の future。コアが `.await` する。
    Buffered(fandhe_backend_routes::HandlerFuture),
    /// chunked で逐次送るストリーミング応答。
    Streaming(StreamingResponse),
}

/// リクエストに対する最終応答を生成する、コアが公開する既定ハンドラ拡張点。
///
/// 3 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）とは異なり
/// 「拡張点は 3 種に集約」の対象ではなく、ルーティング結果を最終応答へ
/// 変換する既定レスポンダの差し込み口という位置づけ。`fandhe_backend_routes::Router`
/// （TASK-1.5 / #14、下記 `impl Handler for fandhe_backend_routes::Router` 参照）を
/// 直接登録できるほか、トイハンドラ・テスト用の固定レスポンダ等の任意実装も
/// 引き続き受け付ける。
///
/// イシュー #315（`docs/design/async-handler.md` 採用案 (c)）で async 契約へ
/// 移行した。3 拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）は
/// 意図的に同期のまま据え置き、本トレイトのみ async 化する非対称設計である点に
/// 注意（`extension.rs` モジュール doc の対比記載も参照）。戻り値は
/// `fandhe_backend_routes::HandlerFuture`（`Pin<Box<dyn Future<Output = Response> +
/// Send>>`、`'static` 契約）で、`async-trait` 等の外部依存を追加せず std のみで
/// 型消去する。実装者はハンドラ本体で `sqlx` 等の非同期 I/O を直接 `.await` できる。
pub trait Handler: Send + Sync {
    /// リクエストヘッドと body からレスポンスを組み立てる future を返す。
    ///
    /// 呼び出し元（[`handle_connection`]）が `.await` する。ハンドラ内 panic は
    /// 接続単位で spawn されたタスク内に閉じ込められ、他コネクションの処理を
    /// 妨げない（`docs/design/async-handler.md` 7 節、`crates/core/tests/
    /// async_handler.rs` で実証）。
    fn handle(&self, head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture;

    /// レスポンス側 chunked ストリーミング送信の opt-in 拡張点。
    ///
    /// [`Self::handle`]（async）とは非対称に同期のまま。非同期 I/O は producer 側タスク
    /// （[`crate::streaming::StreamingResponse::channel`] を `tokio::spawn`）が担う。
    ///
    /// 既定実装は常に `None` を返し、通常どおり [`Self::handle`] の一括応答（`Content-Length`）経路を使う。
    /// 既存の `Handler` 実装は override しなくても挙動が変わらない（後方互換、
    /// `.claude/rules/feature-modification.md` の受け入れ基準 2）。
    ///
    /// `Some(streaming)` を返すと、コアは [`crate::streaming::StreamingResponse`] を chunked framing で
    /// 逐次送信する。典型的には [`crate::streaming::BodyWriter`] を `tokio::spawn` した producer タスクへ
    /// move し、`send` / `finish` を呼ぶ。
    ///
    /// `HEAD` への応答はヘッダだけを送って完了とし、以後の `send` / `finish` は `StreamClosed` を返す。
    ///
    /// # 応答の期限と、進まないときの上限
    ///
    /// 期限は応答の開始時に 1 つ決まり、チャンクを送っても延びない。長さは接続の残り生存期間
    /// （[`Server::max_connection_lifetime`]、既定 300 秒）そのもので、猶予は付けない。生存期間を過ぎてから始まった応答は、
    /// ヘッドも送らずに接続を閉じる。期限は書き込みのたびに確かめ、過ぎてから渡されたチャンクと `finish` は送らずに閉じる。
    ///
    /// 1 回の待ちには、別に「30 秒と、期限までの残りの短い方」の上限がある。書き込み 1 回（ヘッド・チャンク 1 つ・終端）と
    /// flush は開始から 30 秒（[`Server::streaming_write_resets_on_progress`] が `true` のときは、30 秒の間に 1 バイトも
    /// 書けないとき）、次のチャンクの待ちは 30 秒 `send` / `finish` が来ないときに達する。SSE のハートビートや long-poll の
    /// ようにイベントがまばらな producer は、30 秒未満の間隔で実データを送る（SSE ならコメント行 `: ping\n\n`）。
    /// 空チャンク（`BodyWriter::send(Vec::new())`）はワイヤへ何も出さないため、中継の無通信タイムアウトの回避にも、
    /// 書き込みの失敗による切断の検知にも使えない（`docs/guide/streaming.md`）。
    ///
    /// `finish` の前に期限か上限に達すると、HTTP/1.1 では終端チャンクを送らずに接続を閉じる。HTTP/1.0 では本文の終わりを
    /// 接続の終了で示すため、切れた本文を相手は見分けられない。
    ///
    /// 次のチャンクを待つ間は相手の切断も見る。読み取りエラーはすぐ、EOF は 1 秒チャンクが来なければ応答を打ち切り、
    /// producer の次の `send` / `finish` が `StreamClosed` になる（`docs/design/streaming-peer-close.md`）。
    ///
    /// SSE のように長く続ける応答では `max_connection_lifetime` を伸ばすか、クライアント側で再接続する。
    ///
    /// ```
    /// use fandhe_backend_core::server::Handler;
    /// use fandhe_backend_core::streaming::StreamingResponse;
    /// use fandhe_backend_http::request::RequestHead;
    /// use fandhe_backend_http::response::Response;
    ///
    /// struct StreamingHandler;
    ///
    /// impl Handler for StreamingHandler {
    ///     fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
    ///         Box::pin(async { Response::empty(404) })
    ///     }
    ///
    ///     fn handle_streaming(
    ///         &self,
    ///         _head: &RequestHead,
    ///         _body: &[u8],
    ///     ) -> Option<StreamingResponse> {
    ///         let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
    ///         tokio::spawn(async move {
    ///             writer.send(b"hello ".to_vec()).await.ok();
    ///             writer.send(b"world".to_vec()).await.ok();
    ///             writer.finish().await.ok();
    ///         });
    ///         Some(response)
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// use fandhe_backend_http::request::ParseOutcome;
    ///
    /// let handler = StreamingHandler;
    /// let ParseOutcome::Complete { head, .. } =
    ///     fandhe_backend_http::request::parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
    /// else {
    ///     panic!("expected complete head");
    /// };
    /// assert!(handler.handle_streaming(&head, b"").is_some());
    /// # }
    /// ```
    fn handle_streaming(
        &self,
        _head: &RequestHead,
        _body: &[u8],
    ) -> Option<crate::streaming::StreamingResponse> {
        None
    }

    /// ストリーミングか通常の応答かを 1 回の呼び出しで決める入口。コアは応答を作るときにこちらだけを呼ぶ。
    ///
    /// 既定は [`Self::handle_streaming`] が `Some` なら [`HandlerResponse::Streaming`]、`None` なら
    /// [`Self::handle`] の future を [`HandlerResponse::Buffered`] で返す（両方を呼ぶ順序は今までと同じ）。
    /// `Router` はルートの解決を 1 回で済ませ、登録の誤り（ストリーミングルートが
    /// [`StreamingResponse`] 以外を返した）を [`crate::DiagnosticEvent::StreamingPayloadMismatch`] で
    /// `diagnostics` へ報告して空の 500 を返す。`diagnostics` は [`Server::diagnostics`] で登録したシンク。
    ///
    /// `Router` を包む独自のハンドラは本メソッドも内側へ委譲すると、解決が 1 回になり報告も届く
    /// （委譲しなくても応答は同じ。解決が 2 回になり、型違いの報告は届かない）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_core::{DiagnosticEvent, Diagnostics, Handler, HandlerResponse, StreamingResponse};
    /// use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
    /// use fandhe_backend_routes::{HandlerFuture, Router};
    ///
    /// /// `Router` を包むハンドラ。応答の決定と診断は内側へ任せる。
    /// struct Wrapped(Router);
    ///
    /// impl Handler for Wrapped {
    ///     fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
    ///         self.0.handle(head, body)
    ///     }
    ///
    ///     fn handle_streaming(&self, head: &RequestHead, body: &[u8]) -> Option<StreamingResponse> {
    ///         self.0.handle_streaming(head, body)
    ///     }
    ///
    ///     fn respond(&self, head: &RequestHead, body: &[u8], diagnostics: &dyn Diagnostics) -> HandlerResponse {
    ///         self.0.respond(head, body, diagnostics)
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// // 低水準 API に `StreamingResponse` 以外を返すハンドラを登録した誤り。
    /// let wrapped = Wrapped(Router::new().route_streaming_erased(
    ///     "GET",
    ///     "/events",
    ///     Box::new(|_h, _p, _b| Box::new(42u32)),
    /// ));
    /// let ParseOutcome::Complete { head, .. } =
    ///     parse_request_head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
    /// else {
    ///     unreachable!()
    /// };
    /// let reported = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    /// let counter = std::sync::Arc::clone(&reported);
    /// let sink = move |event: &DiagnosticEvent<'_>| {
    ///     if matches!(event, DiagnosticEvent::StreamingPayloadMismatch) {
    ///         counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ///     }
    /// };
    /// let HandlerResponse::Buffered(future) = wrapped.respond(&head, b"", &sink) else {
    ///     panic!("expected the buffered 500");
    /// };
    /// assert_eq!(future.await.status, 500);
    /// assert_eq!(reported.load(std::sync::atomic::Ordering::Relaxed), 1);
    /// # }
    /// ```
    fn respond(
        &self,
        head: &RequestHead,
        body: &[u8],
        diagnostics: &dyn crate::diagnostics::Diagnostics,
    ) -> HandlerResponse {
        let _ = diagnostics;
        match self.handle_streaming(head, body) {
            Some(streaming) => HandlerResponse::Streaming(streaming),
            None => HandlerResponse::Buffered(self.handle(head, body)),
        }
    }

    /// 認証ゲートが CORS プリフライトとして認証を免除した要求に応答する opt-in の受け口。
    ///
    /// 免除された要求（[`CorsPreflight`] 付き）は**認証されていない**。コアはそれを
    /// [`Self::handle`] へ渡さず、本メソッドだけを呼ぶ。既定は `None` で、コアが 403 を返す
    /// （ゲートの通過を認証済みとみなす既存のハンドラへ届かせない、フェイルクローズ）。
    ///
    /// `Router` は `options_fallback` だけを呼ぶ実装を持つ。`Router` を包む独自のハンドラは、内側の
    /// `Router` の本メソッドへ委譲する。独自に実装する場合は、プリフライトへの応答だけを行うこと。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_core::Handler;
    /// use fandhe_backend_http::request::RequestHead;
    /// use fandhe_backend_routes::{HandlerFuture, Router};
    ///
    /// /// `Router` を包むハンドラ。プリフライトの応答は内側へ任せる。
    /// struct Wrapped(Router);
    ///
    /// impl Handler for Wrapped {
    ///     fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
    ///         self.0.handle(head, body)
    ///     }
    ///     fn handle_exempt_preflight(&self, head: &RequestHead) -> Option<HandlerFuture> {
    ///         self.0.handle_exempt_preflight(head)
    ///     }
    /// }
    /// # let _ = Wrapped(Router::new());
    /// ```
    fn handle_exempt_preflight(
        &self,
        _head: &RequestHead,
    ) -> Option<fandhe_backend_routes::HandlerFuture> {
        None
    }
}

/// `fandhe_backend_routes::Router`（依存方向 `server → routes → http::*` の実体化、
/// TASK-1.5 / #14）をそのままコアの既定ハンドラとして登録できるようにする。
///
/// [`Router::dispatch`][fandhe_backend_routes::Router::dispatch] へ委譲するだけの薄い
/// アダプタであり、ルーティングの意味論（method + target 完全一致を最優先し、
/// miss 時のみ `{name}` パスパラメータ（TASK-176、#176）を登録順で照合・
/// 404/405 のフェイルクローズ）は `crates/routes` 側の責務のまま変わらない。
/// `Router::dispatch` 自体は同期関数で `HandlerFuture` を返す設計のため
/// （ルーティング解決は同期・ハンドラ本体実行のみ非同期、イシュー #315）、
/// このアダプタも素通しでよい。
impl Handler for fandhe_backend_routes::Router {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        self.dispatch(head, body)
    }

    /// [`RouterStreamingExt`] で登録したストリーミングルートに一致する要求だけ `Some` を返す。
    /// 他は `None` で、通常の [`Self::handle`]（`dispatch`）に任せる。型が違う（低水準 API に別の型を
    /// 登録した）ときも `None` で、`dispatch` が 500 にする（報告するのは [`Self::respond`] だけ）。
    fn handle_streaming(&self, head: &RequestHead, body: &[u8]) -> Option<StreamingResponse> {
        self.dispatch_streaming(head, body)?
            .downcast::<StreamingResponse>()
            .ok()
            .map(|boxed| *boxed)
    }

    /// ルートを 1 回だけ解決する（`Router::dispatch_with_streaming`）。型が違うときは診断へ 1 件
    /// 報告し、ハンドラを呼び直さずに空の 500 を返す。
    fn respond(
        &self,
        head: &RequestHead,
        body: &[u8],
        diagnostics: &dyn crate::diagnostics::Diagnostics,
    ) -> HandlerResponse {
        match self.dispatch_with_streaming(head, body) {
            fandhe_backend_routes::RouteDispatch::Buffered(future) => {
                HandlerResponse::Buffered(future)
            }
            fandhe_backend_routes::RouteDispatch::Streaming(payload) => {
                match payload.downcast::<StreamingResponse>() {
                    Ok(boxed) => HandlerResponse::Streaming(*boxed),
                    Err(_) => {
                        crate::diagnostics::emit(
                            diagnostics,
                            crate::diagnostics::DiagnosticEvent::StreamingPayloadMismatch,
                        );
                        HandlerResponse::Buffered(Box::pin(std::future::ready(Response::empty(
                            500,
                        ))))
                    }
                }
            }
            // 後から足された種類は解釈できないため、通常の応答として完了させない（fail-closed）。
            _ => HandlerResponse::Buffered(Box::pin(std::future::ready(Response::empty(500)))),
        }
    }

    /// 印のある要求を `dispatch` が `options_fallback` だけへ渡す。印のない要求は受けない。
    fn handle_exempt_preflight(
        &self,
        head: &RequestHead,
    ) -> Option<fandhe_backend_routes::HandlerFuture> {
        head.extensions()
            .contains::<CorsPreflight>()
            .then(|| self.dispatch(head, &[]))
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for fandhe_backend_routes::Router {}
}

/// `Router` にストリーミング応答（[`StreamingResponse`]）のルートを登録する拡張 trait。
///
/// `Router` を自作の [`Handler`] で包まずに、パスごとにストリーミングのハンドラを登録できる。
/// ルートの規則（静的 → パラメータは登録順 → `HEAD` は `GET` へ委譲 → fallback、405 の `Allow`、
/// `options_fallback`、`merge` の重複検出）は通常のルートと同じ。fallback はストリーミングに
/// できない。ハンドラは同期で `StreamingResponse` を返し、非同期の処理は producer タスクを
/// `tokio::spawn` して担わせる。
///
/// `Router` を `Server::handler` へ直接登録すると `handle_streaming` が働く。`Router` を包む
/// 独自のハンドラは `handle_streaming` も内側へ委譲すること（しないと 500 になる）。解決を 1 回にし、
/// 登録の誤りを診断で受け取るには `respond` も委譲する（[`Handler::respond`] を参照）。
///
/// 後からメソッドを足しても互換を保てるよう sealed にしている。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::{Handler, RouterStreamingExt, StreamingResponse};
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_routes::Router;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let router = Router::new()
///     .route_streaming("GET", "/events", |_head, _body| {
///         let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
///         tokio::spawn(async move {
///             writer.send(b"hello".to_vec()).await.ok();
///             writer.finish().await.ok();
///         });
///         response
///     })
///     .route_param_streaming("GET", "/logs/{id}", |_head, params, _body| {
///         let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
///         let id = params.get("id").unwrap_or("").to_owned();
///         tokio::spawn(async move {
///             writer.send(id.into_bytes()).await.ok();
///             writer.finish().await.ok();
///         });
///         response
///     })
///     .unwrap();
///
/// let head = |raw: &[u8]| match parse_request_head(raw).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert!(router.handle_streaming(&head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n"), b"").is_some());
/// assert!(router.handle_streaming(&head(b"GET /logs/7 HTTP/1.1\r\nHost: h\r\n\r\n"), b"").is_some());
/// // 登録していないパスは `None`（通常の `handle` が 404 を返す）。
/// assert!(router.handle_streaming(&head(b"GET /other HTTP/1.1\r\nHost: h\r\n\r\n"), b"").is_none());
/// # }
/// ```
pub trait RouterStreamingExt: sealed::Sealed + Sized {
    /// `method` + `path`（静的パス）に完全一致する要求を、ストリーミングの `handler` へ委譲する。
    /// 不正な `path` は [`fandhe_backend_routes::Router::route`] と同じく debug ビルドで警告する。
    #[must_use]
    fn route_streaming(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> StreamingResponse + Send + Sync + 'static,
    ) -> Self;

    /// [`Self::route_streaming`] の検査付き版。`path` が
    /// [`fandhe_backend_routes::RoutePathError`] に該当すれば登録せず `Err` を返す
    /// （検査は [`fandhe_backend_routes::Router::try_route`] と同じ）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_core::{RouterStreamingExt, StreamingResponse};
    /// use fandhe_backend_http::request::RequestHead;
    /// use fandhe_backend_routes::{RoutePathError, Router};
    ///
    /// fn handler(_head: &RequestHead, _body: &[u8]) -> StreamingResponse {
    ///     StreamingResponse::new(200).0
    /// }
    /// assert!(Router::new().try_route_streaming("GET", "/events", handler).is_ok());
    /// let err = Router::new().try_route_streaming("GET", "/events?x=1", handler);
    /// assert!(matches!(err, Err(RoutePathError::QueryOrFragment)));
    /// ```
    fn try_route_streaming(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> StreamingResponse + Send + Sync + 'static,
    ) -> Result<Self, fandhe_backend_routes::RoutePathError>;

    /// `method` + `pattern`（`{name}`・末尾 `{*name}` を含む）に一致する要求を、
    /// ストリーミングの `handler` へ委譲する。`pattern` が不正なら `Err`。
    fn route_param_streaming(
        self,
        method: impl Into<String>,
        pattern: impl Into<String>,
        handler: impl Fn(
            &RequestHead,
            &fandhe_backend_routes::PathParams<'_>,
            &[u8],
        ) -> StreamingResponse
        + Send
        + Sync
        + 'static,
    ) -> Result<Self, fandhe_backend_routes::RoutePatternError>;
}

impl RouterStreamingExt for fandhe_backend_routes::Router {
    fn route_streaming(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> StreamingResponse + Send + Sync + 'static,
    ) -> Self {
        self.route_streaming_erased(
            method,
            path,
            Box::new(move |head, _params, body| Box::new(handler(head, body))),
        )
    }

    fn try_route_streaming(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> StreamingResponse + Send + Sync + 'static,
    ) -> Result<Self, fandhe_backend_routes::RoutePathError> {
        self.try_route_streaming_erased(
            method,
            path,
            Box::new(move |head, _params, body| Box::new(handler(head, body))),
        )
    }

    fn route_param_streaming(
        self,
        method: impl Into<String>,
        pattern: impl Into<String>,
        handler: impl Fn(
            &RequestHead,
            &fandhe_backend_routes::PathParams<'_>,
            &[u8],
        ) -> StreamingResponse
        + Send
        + Sync
        + 'static,
    ) -> Result<Self, fandhe_backend_routes::RoutePatternError> {
        self.route_param_streaming_erased(
            method,
            pattern,
            Box::new(move |head, params, body| Box::new(handler(head, params, body))),
        )
    }
}

/// `Server::openapi()` / `Server::openapi_with()` が設定する、`GET` / `HEAD` の
/// `/openapi.json` / `/openapi.yaml` の配信登録状態（`openapi` feature
/// 限定、TASK-2.1 / #256、イシュー #320）。
///
/// `crate::plugin::try_intercept` がこの enum を参照して応答内容を判定
/// する。`Server::openapi()` と `Server::openapi_with()` は排他ではなく
/// **後勝ち**（どちらを先に呼んでも、最後に呼んだ方の variant が残る。
/// builder メソッドが `self` を消費して返す一般的な直感に一致する）。
#[cfg(feature = "openapi")]
pub(crate) enum OpenApiRegistration {
    /// 未登録（既定、fail-closed）。feature が有効でも常にフォールスルー
    /// する（`Server::openapi` の doc・A01/A05 観点を参照）。
    Disabled,
    /// `Server::openapi()` で登録した、フレームワーク固定スキーマ
    /// （`fandhe_backend_plugin_openapi::OPENAPI_JSON` / `OPENAPI_YAML`）。
    Embedded,
    /// `Server::openapi_with(doc)` で登録した、利用者アプリ独自のスキーマ
    /// （イシュー #320）。
    Custom(fandhe_backend_plugin_openapi::OpenApiDoc),
}

/// 3 拡張点・既定ハンドラを登録するビルダー。
///
/// 各登録メソッドは `self` を消費して返すため、メソッドチェーンで組み立てる。
/// [`Server::bind`] を呼ぶと以降は不変（`Arc<Server>`）として複数コネクション
/// タスクから共有参照される。
///
/// ```
/// use fandhe_backend_core::server::Server;
///
/// let server = Server::new();
/// // bind() はソケットを開くため doctest では実行しない（`no_run` 相当）。
/// // 実際の起動例は crates/core/examples/minimal.rs を参照。
/// let _ = server;
/// ```
pub struct Server {
    middlewares: Vec<Box<dyn Middleware>>,
    gates: Vec<Box<dyn RequestGate>>,
    /// [`Server::async_check`]。全ての `gates` が許可した要求にだけ走らせる。
    async_checks: Vec<Box<dyn AsyncRequestCheck>>,
    upgrade_handlers: Vec<Box<dyn UpgradeHandler>>,
    /// ユーザー向けインターセプト・レスポンス改変拡張点（イシュー #420）。
    /// `handle_connection_with_permit` が `RequestGate`/`UpgradeHandler` の後・
    /// `plugin::try_intercept` の前に `intercept` を、最終応答確定後・
    /// `plugin::finalize_response` の前に `map_response` を評価する（登録順、
    /// `crate::interceptor` モジュール doc の評価順序を参照）。feature ゲート
    /// 不要（外部依存ゼロの純コア機能、`.claude/rules/pay-for-what-you-use.md`）。
    interceptors: Vec<Box<dyn Interceptor>>,
    handler: Option<Box<dyn Handler>>,
    max_connections: usize,
    /// listen backlog（[`Server::listen_backlog`]、既定 `DEFAULT_LISTEN_BACKLOG`）。
    listen_backlog: u32,
    max_connection_lifetime: Duration,
    max_requests_per_connection: usize,
    /// body として許容する最大バイト数（既定
    /// `fandhe_backend_http::body::MAX_BODY_BYTES`、イシュー #311）。
    /// `handle_connection_with_permit` がこの値を `read_request_body`
    /// （`fandhe_backend_http::connection`）へ渡し、固定長・chunked 両経路の
    /// 413 判定に使う。
    max_body_bytes: u64,
    /// chunked の本文のチャンク数の上限（[`Server::max_chunk_count`]）。
    max_chunk_count: u64,
    read_timeout: Duration,
    /// [`Server::body_read_timeout`]。
    body_read_timeout: Option<Duration>,
    /// [`Server::read_timeout_resets_at_first_byte`]。
    read_timeout_resets_at_first_byte: bool,
    linger_timeout: Duration,
    linger_max_bytes: usize,
    /// [`Server::streaming_write_resets_on_progress`]。
    streaming_write_resets_on_progress: bool,
    keep_alive_enabled: bool,
    /// graceful shutdown（[`BoundServer::run_until`]）の in-flight 完了待ち
    /// 上限（イシュー #313）。既定は `DEFAULT_SHUTDOWN_GRACE_PERIOD`。
    pub(crate) shutdown_grace_period: Duration,
    /// ライブラリ内部の実行時診断（accept 失敗・grace 超過強制クローズ等）の
    /// 送信先（イシュー #720）。既定は [`crate::diagnostics::StderrDiagnostics`]
    /// （現行の `eprintln!` 出力と完全互換）。`Arc` で保持するのは、
    /// `spawn_generation_drain`（detached `tokio::spawn` タスク）へ `Server`
    /// 全体ではなくシンクだけを安価に `clone` して渡すため。
    pub(crate) diagnostics: std::sync::Arc<dyn crate::diagnostics::Diagnostics>,
    /// `diagnostics` が既定シンク（[`crate::diagnostics::StderrDiagnostics`]、
    /// `Server::diagnostics` 未呼び出し）のままかどうか。`Server::diagnostics` 呼び出しで `false` に
    /// 固定する（一度カスタムシンクへ差し替えたら、以後 `StderrDiagnostics`
    /// を明示的に再登録しても「既定」とは扱わない。利用者が明示的に選んだ
    /// シンクである以上、既定シンクに許される「非ブロッキング契約の対象
    /// 外」という意図的な例外を暗黙に適用しないため）。
    ///
    /// `run_until` の grace 超過通知（`ShutdownGraceExceeded`）で、既定
    /// シンク向けの「返却前に必ず完了させる」経路とカスタムシンク向けの
    /// 「有界時間だけ待って fire-and-forget へフォールバックする」経路を
    /// 分岐するために使う（`docs/design/diagnostics-sink.md` 9 節・該当
    /// 箇所の doc コメントを参照）。
    pub(crate) diagnostics_is_default: bool,
    /// `webrtc-proxy` feature（TASK-2.1 / #18）有効時のみ意味を持つ設定。
    /// `crate::plugin::try_intercept` がこのフィールドを参照して `POST
    /// /rtc/offer` を上流へ中継するかどうかを判定する。feature 無効時は
    /// フィールド自体が構造体から消え、依存・コードともゼロコストになる
    /// （pay-for-what-you-use、.claude/rules/pay-for-what-you-use.md）。
    #[cfg(feature = "webrtc-proxy")]
    webrtc_proxy_config: Option<fandhe_backend_plugin_webrtc_proxy::ProxyConfig>,
    /// `webrtc` feature（TASK-8.1 / #26）有効時のみ意味を持つ設定。
    /// `crate::plugin::try_intercept` がこのフィールドを参照して `POST /rtc/offer`
    /// を in-process の `PeerConnection` シグナリングへ委譲するかどうかを判定
    /// する。feature 無効時はフィールド自体が構造体から消え、依存・コードとも
    /// ゼロコストになる（pay-for-what-you-use、.claude/rules/pay-for-what-you-use.md）。
    #[cfg(feature = "webrtc")]
    webrtc_config: Option<fandhe_backend_plugin_webrtc::WebRtcConfig>,
    /// `websocket` feature（TASK-4.1 / #22）有効時のみ意味を持つ設定群。
    /// `crate::plugin::try_handle_upgrade` がこのフィールドを参照して
    /// `UpgradeHandler` 委譲成立後に `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` へ
    /// 渡す。`Server::websocket` を複数回呼ぶと複数パスを登録でき、
    /// 登録順に `fandhe_backend_plugin_websocket::matches` を評価して最初に一致した
    /// 設定を使う（`upgrade_handlers` 側の `WebSocketUpgradeAdapter` も
    /// 同じ登録順で `matches` するため、両者は常に整合する）。単一
    /// `Option` だと 2 回目の呼び出しで 1 回目の設定が上書きされ、最初に
    /// 登録したパスへのアップグレードが 501 になる不整合が生じるため
    /// `Vec` として保持する。feature 無効時はフィールド自体が構造体から
    /// 消え、依存・コードともゼロコストになる（pay-for-what-you-use、
    /// .claude/rules/pay-for-what-you-use.md）。
    #[cfg(feature = "websocket")]
    websocket_configs: Vec<fandhe_backend_plugin_websocket::WebSocketConfig>,
    /// `graphql` feature（TASK-5.1 / #38）有効時のみ意味を持つ、登録済み
    /// GraphQL スキーマ設定。`crate::plugin::try_intercept` がこのフィールド
    /// を参照して `POST /graphql` を実行するかどうかを判定する。`None`
    /// （未登録、既定）の場合は feature が有効でもフォールスルーする
    /// （`webrtc-proxy`・`webrtc` と同じ「設定登録型」パターン、
    /// `crates/plugin-graphql` の crate doc を参照）。feature 無効時は
    /// フィールド自体が構造体から消え、依存・コードともゼロコストになる
    /// （pay-for-what-you-use、.claude/rules/pay-for-what-you-use.md）。
    #[cfg(feature = "graphql")]
    graphql_config: Option<fandhe_backend_plugin_graphql::GraphQlConfig>,
    /// `openapi` feature（TASK-2.1 / #256）有効時のみ意味を持つ、`GET` / `HEAD` の
    /// `/openapi.json` / `/openapi.yaml` の配信登録状態
    /// （[`OpenApiRegistration`]）。`crate::plugin::try_intercept` がこの
    /// フィールドを参照して応答内容を判定する。既定 `Disabled`（未登録）
    /// では feature が有効でもフォールスルーする（`webrtc-proxy`・
    /// `graphql` と同じ「設定登録型」パターン。API 構造の開示を利用者の
    /// 明示的 opt-in に限定する意図、`.claude/rules/security.md` の
    /// A01/A05 観点）。feature 無効時はフィールド自体が構造体から消え、
    /// 依存・コードともゼロコストになる（pay-for-what-you-use）。
    #[cfg(feature = "openapi")]
    openapi_registration: OpenApiRegistration,
    /// `cors` feature（イシュー #305）有効時のみ意味を持つ、登録済み CORS
    /// 設定。`crate::plugin::finalize_response`（一括で送る応答）と
    /// `crate::plugin::finalize_streaming_head`（ストリーミング応答）が
    /// このフィールドを参照して実リクエスト応答へ CORS ヘッダを付与する
    /// かどうかを判定する。`None`（未登録、既定）の場合は feature が有効でも
    /// レスポンスを一切変更しない（`graphql`・`openapi` と同じ「設定登録型」
    /// パターン）。プリフライト応答は本フィールドを介さず、利用者が
    /// `fandhe_backend_plugin_cors::preflight_response` を直接
    /// `Router::options_fallback` へ配線する（`crates/plugin-cors/src/lib.rs`
    /// の doc を参照）。feature 無効時はフィールド自体が構造体から消え、
    /// 依存・コードともゼロコストになる（pay-for-what-you-use）。
    #[cfg(feature = "cors")]
    cors_config: Option<fandhe_backend_plugin_cors::CorsConfig>,
    /// `compression` feature（イシュー #321）有効時のみ意味を持つ、登録済み
    /// レスポンス圧縮設定。`crate::plugin::finalize_response`（レスポンス
    /// 後処理型シーム）がこのフィールドを参照し、`Some` の場合のみ
    /// `fandhe_backend_plugin_compression::plan_compression` を呼んで
    /// 実リクエスト応答へ gzip 圧縮を適用するかどうかを判定する。
    /// ストリーミング応答では `crate::plugin::prepare_streaming_compression` が参照する。
    /// `None`（未登録、既定）の場合は feature が有効でもレスポンスを一切
    /// 変更しない（`cors`・`graphql`・`openapi` と同じ「設定登録型」
    /// パターン）。feature 無効時はフィールド自体が構造体から消え、
    /// 依存・コードともゼロコストになる（pay-for-what-you-use）。
    #[cfg(feature = "compression")]
    compression_config: Option<fandhe_backend_plugin_compression::CompressionConfig>,
    /// `static` feature（イシュー #318）有効時のみ意味を持つ、登録済み静的
    /// ファイル配信設定。`crate::plugin::try_intercept` がこのフィールドを
    /// 参照して `GET` / `HEAD` リクエストに応えるかどうかを判定する。`None`
    /// （未登録、既定）の場合は feature が有効でもフォールスルーする
    /// （`graphql`・`openapi`・`cors` と同じ「設定登録型」パターン）。
    /// feature 無効時はフィールド自体が構造体から消え、依存・コードとも
    /// ゼロコストになる（pay-for-what-you-use）。
    #[cfg(feature = "static")]
    static_files_config: Option<fandhe_backend_plugin_static::StaticFilesConfig>,
}

/// [`Server`] が持つ DoS 上限・タイムアウトの有効値（[`Server::limits`] の戻り値）。
///
/// 数値と真偽値のみで機密を含まない。既定値は `tests/golden/limits.golden` で固定され、
/// 値を変える変更は golden の更新とレビューを伴う。
///
/// ```
/// use fandhe_backend_core::Server;
///
/// let limits = Server::new().max_connections(64).limits();
/// assert_eq!(limits.max_connections, 64);
/// assert_eq!(Server::new().limits().max_body_bytes, 1024 * 1024);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerLimits {
    /// 同時接続数の上限。設定値そのままで、`0` の最低 `1` への切り上げは [`Server::bind`] で行う。
    pub max_connections: usize,
    /// listen backlog の設定値（[`Server::listen_backlog`]）。kernel の `net.core.somaxconn` で頭打ちになる。
    pub listen_backlog: u32,
    /// 1 接続あたりの総生存期間の上限。
    pub max_connection_lifetime: Duration,
    /// 1 接続あたりに処理するリクエスト数の上限。
    pub max_requests_per_connection: usize,
    /// body として許容する最大バイト数。
    pub max_body_bytes: u64,
    /// chunked の本文のチャンク数の上限（[`Server::max_chunk_count`]）。
    pub max_chunk_count: u64,
    /// 読み取りタイムアウト。
    pub read_timeout: Duration,
    /// 本文の読み取り期限（[`Server::body_read_timeout`]）。
    pub body_read_timeout: Option<Duration>,
    /// 最初のバイトで読み取り期限を取り直すか（[`Server::read_timeout_resets_at_first_byte`]）。
    pub read_timeout_resets_at_first_byte: bool,
    /// エラー応答の後に残りの入力を読み捨てる時間の上限（[`Server::linger_timeout`]）。
    pub linger_timeout: Duration,
    /// エラー応答の後に読み捨てる最大バイト数（[`Server::linger_max_bytes`]）。
    pub linger_max_bytes: usize,
    /// keep-alive を許可するか。
    pub keep_alive: bool,
    /// graceful shutdown の完了待ち上限。
    pub shutdown_grace_period: Duration,
    /// まとめて送る応答の送信の猶予の上限と、ストリーミング応答の 1 回の待ちの上限（固定値。設定 API なし）。
    pub write_timeout: Duration,
    /// rebind 時に accept backlog から取り込む上限件数（固定値。設定 API なし）。
    pub rebind_backlog_drain_limit: usize,
    /// ストリーミング応答の既定チャネル容量（固定値。設定 API なし）。
    pub streaming_channel_capacity: usize,
    /// ストリーミング応答の書き込みが進む限り続けるか（[`Server::streaming_write_resets_on_progress`]）。
    pub streaming_write_resets_on_progress: bool,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            middlewares: Vec::new(),
            gates: Vec::new(),
            async_checks: Vec::new(),
            upgrade_handlers: Vec::new(),
            interceptors: Vec::new(),
            handler: None,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            listen_backlog: DEFAULT_LISTEN_BACKLOG,
            max_connection_lifetime: DEFAULT_MAX_CONNECTION_LIFETIME,
            max_requests_per_connection: DEFAULT_MAX_REQUESTS_PER_CONNECTION,
            max_body_bytes: fandhe_backend_http::body::MAX_BODY_BYTES,
            max_chunk_count: fandhe_backend_http::chunked::MAX_CHUNK_COUNT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            body_read_timeout: None,
            read_timeout_resets_at_first_byte: false,
            linger_timeout: DEFAULT_LINGER_TIMEOUT,
            linger_max_bytes: DEFAULT_LINGER_MAX_BYTES,
            streaming_write_resets_on_progress: false,
            keep_alive_enabled: true,
            shutdown_grace_period: DEFAULT_SHUTDOWN_GRACE_PERIOD,
            diagnostics: std::sync::Arc::new(crate::diagnostics::StderrDiagnostics),
            diagnostics_is_default: true,
            #[cfg(feature = "webrtc-proxy")]
            webrtc_proxy_config: None,
            #[cfg(feature = "webrtc")]
            webrtc_config: None,
            #[cfg(feature = "websocket")]
            websocket_configs: Vec::new(),
            #[cfg(feature = "graphql")]
            graphql_config: None,
            #[cfg(feature = "openapi")]
            openapi_registration: OpenApiRegistration::Disabled,
            #[cfg(feature = "cors")]
            cors_config: None,
            #[cfg(feature = "compression")]
            compression_config: None,
            #[cfg(feature = "static")]
            static_files_config: None,
        }
    }
}

impl Server {
    /// 拡張点・ハンドラを 1 件も持たない空の [`Server`] を作る。
    /// 同時接続数上限は `DEFAULT_MAX_CONNECTIONS`。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 現在有効な上限値を返す（読み取り専用）。
    #[must_use]
    pub fn limits(&self) -> ServerLimits {
        ServerLimits {
            max_connections: self.max_connections,
            listen_backlog: self.listen_backlog,
            max_connection_lifetime: self.max_connection_lifetime,
            max_requests_per_connection: self.max_requests_per_connection,
            max_body_bytes: self.max_body_bytes,
            max_chunk_count: self.max_chunk_count,
            read_timeout: self.read_timeout,
            body_read_timeout: self.body_read_timeout,
            read_timeout_resets_at_first_byte: self.read_timeout_resets_at_first_byte,
            linger_timeout: self.linger_timeout,
            linger_max_bytes: self.linger_max_bytes,
            keep_alive: self.keep_alive_enabled,
            shutdown_grace_period: self.shutdown_grace_period,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
            rebind_backlog_drain_limit: BACKLOG_DRAIN_LIMIT,
            streaming_channel_capacity: crate::streaming::DEFAULT_CHANNEL_CAPACITY,
            streaming_write_resets_on_progress: self.streaming_write_resets_on_progress,
        }
    }

    /// 同時接続数の上限を設定する（既定 `DEFAULT_MAX_CONNECTIONS`）。
    ///
    /// [`BoundServer::run`] の accept ループはこの上限に達している間、
    /// 新規接続の受理を保留する（リソース枯渇 DoS 対策、本モジュール冒頭の
    /// doc・`DEFAULT_MAX_CONNECTIONS` の doc を参照）。`0` を指定した場合は
    /// accept ループが永久に許可待ちでブロックし新規接続を一切受理できなく
    /// なるため、[`Server::bind`] 側で最低 `1` に切り上げる。
    /// 上限は `bind` で `u32::MAX`（32-bit では `Semaphore::MAX_PERMITS`）に切り詰める。
    #[must_use]
    pub fn max_connections(mut self, max: usize) -> Self {
        self.max_connections = max;
        self
    }

    /// listen backlog を設定する（既定 1024。イシュー #1260・#1277・#1283）。
    ///
    /// 接続を毎回張り直す負荷で、同時接続数が backlog を超えると accept キューがあふれ、
    /// kernel が SYN を捨てる（`ListenOverflows`）。クライアントは 1 秒後の再送を待つため、
    /// 尾部遅延が約 1 秒に張り付き、再送が尽きると接続エラーになる。同時接続数に見合う値へ
    /// 引き上げると防げる。実効値は `net.core.somaxconn` で頭打ちになる（Linux の `ss -ltn` の
    /// `Send-Q` で確かめられる）。大きくするほど、受理待ちの接続が kernel のメモリを使う。
    /// [`Server::bind`]・[`RebindHandle::rebind`]・`unstable-per-core` の
    /// `PerCoreRebindHandle::rebind` のすべてに効く。`0` は最低 `1` に切り上げる。
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// assert_eq!(Server::new().limits().listen_backlog, 1024);
    /// assert_eq!(Server::new().listen_backlog(128).limits().listen_backlog, 128);
    /// ```
    #[must_use]
    pub fn listen_backlog(mut self, backlog: u32) -> Self {
        self.listen_backlog = backlog.max(1);
        self
    }

    /// 1 接続あたりの総生存期間の上限を設定する（既定 `DEFAULT_MAX_CONNECTION_LIFETIME`）。
    ///
    /// [`handle_connection`] はコネクション開始からの経過時間がこの値に達すると、
    /// 次のリクエストの読み取り待ちに入る前に接続を閉じる（`DEFAULT_READ_TIMEOUT`
    /// の doc・`.claude/rules/security.md` のリソース枯渇観点を参照）。`Duration::ZERO`
    /// を指定すると最初のリクエストを読む前に接続を閉じてしまうため、実運用では
    /// 避けること。
    ///
    /// 応答の送信中にこの値へ達した場合も、途中で接続を閉じる。時間のかかる大きな応答を返すなら
    /// 値を伸ばす。ただし、まとめて送る応答には送信の開始から `min(30 秒, この値)` を必ず残すため、
    /// 接続は 1 応答分だけこの値を超えうる。ストリーミング応答はこの値で閉じ、過ぎてから始まった応答は送らない。
    #[must_use]
    pub fn max_connection_lifetime(mut self, max: Duration) -> Self {
        self.max_connection_lifetime = max;
        self
    }

    /// keep-alive 接続 1 本あたりに処理を許すリクエスト数の上限を設定する
    /// （既定 `DEFAULT_MAX_REQUESTS_PER_CONNECTION`）。
    ///
    /// 上限に達したリクエストへの応答は `Connection: close` を伴い、以後
    /// [`handle_connection`] は同じ接続で次のリクエストを待たない
    /// （`DEFAULT_READ_TIMEOUT` の doc・`.claude/rules/security.md` の
    /// リソース枯渇観点を参照）。`0` を指定した場合でも最低 1 リクエストは処理してから閉じる
    /// （[`handle_connection`] 側で `.max(1)` に切り上げる）。
    #[must_use]
    pub fn max_requests_per_connection(mut self, max: usize) -> Self {
        self.max_requests_per_connection = max;
        self
    }

    /// body として許容する最大バイト数の上限を設定する
    /// （既定 `fandhe_backend_http::body::MAX_BODY_BYTES` = 1 MiB）。
    ///
    /// [`handle_connection`] はこの値を `read_request_body`（`fandhe_backend_http::connection`）へ渡し、
    /// `Content-Length` 固定長 body・chunked の復号後総量の双方に適用する。上限を超えたリクエストは
    /// `413 Payload Too Large` を返す（body なしで拒否、内部の上限値はレスポンスへ含めない）。
    ///
    /// - `0` を指定すると body を持つリクエストを一律 413 で拒否する（`Content-Length: 0` またはヘッダ不在の
    ///   body なしリクエストは正常応答する）。より厳しい側への設定でありフェイルクローズ方向のため許容する
    /// - 既定より大きい値を設定すると、1 接続あたりの body バッファリング最大メモリが増える。最悪ケースの
    ///   概算は `max_body_bytes × max_connections`（[`Server::max_connections`]）に比例するため、大値設定は
    ///   リソース枯渇（DoS）耐性の後退になりうることを踏まえて利用者が判断すること（`.claude/rules/security.md`）
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// let server = Server::new().max_body_bytes(64 * 1024); // 64 KiB
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn max_body_bytes(mut self, max: usize) -> Self {
        self.max_body_bytes = max as u64;
        self
    }

    /// chunked の本文で受け取るチャンク数の上限を設定する
    /// （既定 `fandhe_backend_http::chunked::MAX_CHUNK_COUNT` = 16,384、終端のチャンクは数えない）。
    ///
    /// [`Server::max_body_bytes`] を変えても、この上限は変わらない。超えた要求は `400 Bad Request` で拒否する。
    /// - `0` を指定すると、chunk-data を含む chunked の本文を一律に拒否する（[`Server::max_body_bytes`] の `0` と同じく、
    ///   値をそのまま使う）
    /// - 上げても本文 1 バイトあたりの処理量は増えない（`docs/design/chunked-limits.md`）
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// let server = Server::new().max_body_bytes(64 * 1024 * 1024).max_chunk_count(1024 * 1024);
    /// assert_eq!(server.limits().max_chunk_count, 1024 * 1024);
    /// ```
    #[must_use]
    pub fn max_chunk_count(mut self, max: usize) -> Self {
        self.max_chunk_count = max as u64;
        self
    }

    /// 読み取りタイムアウトを設定する（既定 `DEFAULT_READ_TIMEOUT` = 30 秒）。
    ///
    /// keep-alive 接続が次のリクエストを送ってくるまでのアイドル待ちとヘッドの読み取りの期限で、
    /// 本文の段階では「1 バイトも届かない時間」の上限になる。本文全体の期限は
    /// [`Server::body_read_timeout`] で別に設定する（`DEFAULT_READ_TIMEOUT` の doc を参照）。
    /// 最初のバイトで期限を取り直すには [`Server::read_timeout_resets_at_first_byte`] を使う。
    ///
    /// - `Duration::ZERO` を指定すると、まだ届いていないリクエストの読み取り待ちには即座にタイムアウトし、
    ///   応答を送らず接続を閉じる（待機・ヘッドの段階に限る。本文の段階では無進捗の上限が 0 になり、未着の本文には 408 を返す。フェイルクローズ。[`Server::max_connection_lifetime`] の `ZERO` 時と
    ///   同じ「閉じる側に倒れる」設計で、実運用では避けること）。内部は接続単位の `tokio::time::Sleep` を
    ///   毎リクエスト `reset()` する deadline 方式で、`poll_fn` により読み取りを先にポーリングする。
    ///   そのため読み取り時点で既にデータが到着済み（パイプライン済みリクエスト等）の場合は
    ///   タイムアウトより先に読み取りが完了しうる（`0` は「待たない」設定であり、到着済みデータの処理を
    ///   禁止するものではない）
    /// - 実効タイムアウトは常に [`Server::max_connection_lifetime`] の残り生存期間との短い方に丸められる
    ///   （`DEFAULT_READ_TIMEOUT` の doc を参照）。極端に大きい値でも、読み取り待ちが
    ///   `max_connection_lifetime` を超えて続くことはない
    /// - エラー応答の後の読み捨て（[`Server::linger_timeout`]）も、この値を超えない
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_core::server::Server;
    ///
    /// let server = Server::new().read_timeout(Duration::from_secs(5));
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn read_timeout(mut self, timeout: Duration) -> Self {
        self.read_timeout = timeout;
        self
    }

    /// 本文の読み取り期限を、ヘッドの期限とは別に設定する（既定 `None`）。
    ///
    /// 既定ではヘッドと本文を通した 1 要求の期限が [`Server::read_timeout`] で、従来と同じ。
    /// 設定すると、本文はヘッドを読み終えた時点から数えるこの期限になり、バイトが届いても延びない。
    /// 大きな本文を遅い回線から受け取るときに、ヘッドの期限を緩めずにこの値だけを伸ばす。
    ///
    /// - 打ち切り: 期限までに読み終わらない本文、または [`Server::read_timeout`] の間に
    ///   1 バイトも届かない本文。打ち切るときは 408 と `Connection: close` を返して閉じる。
    ///   既定は枠を延ばさないため待たずに 1 回だけ書いて読み捨てない。この値を設定したときだけ、408 の書き込み（固定 2 秒まで）と読み捨て（`min(linger_timeout, read_timeout, 残り生存期間)` まで）を待つ
    ///   （ヘッド・待機の期限切れは従来どおり無応答で閉じる）
    /// - `Duration::ZERO`: 未着の本文は即座に打ち切る。到着済みの本文は処理する
    /// - 実効値は [`Server::max_connection_lifetime`] の残りで丸める
    /// - 1 要求が枠を占有する最悪値は、設定すると待機とヘッド + この値 + 408 の書き込み（固定 2 秒まで）と読み捨て（`min(linger_timeout, read_timeout, 残り生存期間)` まで）。既定は従来と同じ `read_timeout`
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_core::Server;
    ///
    /// assert_eq!(Server::new().limits().body_read_timeout, None);
    /// let server = Server::new().body_read_timeout(Duration::from_secs(120));
    /// assert_eq!(server.limits().body_read_timeout, Some(Duration::from_secs(120)));
    /// ```
    #[must_use]
    pub fn body_read_timeout(mut self, timeout: Duration) -> Self {
        self.body_read_timeout = Some(timeout);
        self
    }

    /// 使い回しの接続で、次の要求の最初のバイトが届いた時点で読み取り期限を 1 回取り直すか（既定 `false`）。
    ///
    /// - `false`: アイドル待ちとヘッドの読み取りで通算 1 つの期限（従来どおり）
    /// - `true`: 待機に使った時間をヘッドの読み取りから差し引かない。取り直しは要求ごとに 1 回で、
    ///   以後バイトが届いても延びない。取り直した期限も [`Server::max_connection_lifetime`] の残りで丸める
    ///
    /// `true` にすると、待機とヘッドで permit を握れる時間は最大で約 2 × `read_timeout` になる（本文は別に [`Server::body_read_timeout`]）。
    /// 新しい接続の最初の要求は取り直さない。
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// assert!(!Server::new().limits().read_timeout_resets_at_first_byte);
    /// let server = Server::new().read_timeout_resets_at_first_byte(true);
    /// assert!(server.limits().read_timeout_resets_at_first_byte);
    /// ```
    #[must_use]
    pub fn read_timeout_resets_at_first_byte(mut self, enabled: bool) -> Self {
        self.read_timeout_resets_at_first_byte = enabled;
        self
    }

    /// エラー応答の後に、残りの入力を読み捨てる時間の上限を設定する（既定 2 秒）。
    ///
    /// 読み取りの誤り（400・408・413・431・501・505）に応答した後は、書き込み側だけを閉じ、残りを読み捨てて
    /// から接続を閉じる。未読を残して閉じると TCP が RST を送り、応答が相手や中継に届かないことがあるため。
    /// 正常応答で `Connection: close` にして閉じるときも、未読の入力が残っていれば同じ上限で読み捨てる
    /// （未読がなければ待たない。探り読みはベストエフォート）。Upgrade 要求を 503（shutdown 後）・501（委譲先なし）で
    /// 拒否して閉じるときも同じ。応答を書き終えなかったときは読み捨てない。
    ///
    /// - 相手が閉じればすぐ終わる。期限は応答を書き終えた時に 1 回だけ決め、送り続けられても延びない
    /// - 実効値は [`Server::read_timeout`] と [`Server::max_connection_lifetime`] の残りとの最小
    /// - shutdown の後は、[`Server::shutdown_grace_period`] が先に来ればその時点で接続ごと止まり、読み捨ても終わる
    /// - 読み捨て中も [`Server::max_connections`] の枠を 1 つ使う。長くするほど、枠を占有されやすい
    /// - `Duration::ZERO` なら読み捨てず、応答の直後に閉じる
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_core::Server;
    ///
    /// assert_eq!(Server::new().limits().linger_timeout, Duration::from_secs(2));
    /// let server = Server::new().linger_timeout(Duration::from_millis(500));
    /// assert_eq!(server.limits().linger_timeout, Duration::from_millis(500));
    /// ```
    #[must_use]
    pub fn linger_timeout(mut self, timeout: Duration) -> Self {
        self.linger_timeout = timeout;
        self
    }

    /// ストリーミング応答の書き込みを、進む限り続けるかを設定する（既定 `false`）。
    ///
    /// - `false`: 書き込み 1 回（ヘッド・チャンク 1 つ・終端）と flush は、開始から 30 秒と応答全体の期限までの
    ///   残りの短い方で打ち切る
    /// - `true`: 書き込み 1 回ごとの 30 秒を外し、30 秒の間に 1 バイトも書けないときと、応答全体の期限で打ち切る。
    ///   少しずつ受け取る相手にも、大きなチャンクを送り切れる
    ///
    /// `true` にすると、少しずつ受け取り続ける接続は応答全体の期限（[`Server::max_connection_lifetime`] の残り）まで
    /// [`Server::max_connections`] の枠を使う。生存期間を伸ばすときは、長く続く応答の数と枠の数を合わせて決める。
    /// 次のチャンクの待ち（30 秒）と、まとめて送る応答には影響しない。
    /// 有効にしてよい条件は `docs/design/streaming-write-limits.md` を参照。
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// assert!(!Server::new().limits().streaming_write_resets_on_progress);
    /// let server = Server::new().streaming_write_resets_on_progress(true);
    /// assert!(server.limits().streaming_write_resets_on_progress);
    /// ```
    #[must_use]
    pub fn streaming_write_resets_on_progress(mut self, enabled: bool) -> Self {
        self.streaming_write_resets_on_progress = enabled;
        self
    }

    /// エラー応答・未読の入力が残る正常応答・Upgrade 要求への 503/501 の後に読み捨てる最大バイト数を設定する（既定 16 MiB）。
    ///
    /// 読み捨ての目的と時間の上限は [`Server::linger_timeout`] を参照。この上限は、速い相手が期限までに
    /// 送り込める量（帯域と CPU）を抑える。メモリは、読み捨て中の接続ごとに最大 16 KiB の固定のバッファだけを使い、この値には比例しない。
    ///
    /// - 上限に達したら接続を閉じる。相手がまだ送信中なら、応答が届かないことがある
    /// - `0` なら読み捨てず、応答の直後に閉じる
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// assert_eq!(Server::new().limits().linger_max_bytes, 16 * 1024 * 1024);
    /// let server = Server::new().linger_max_bytes(1024 * 1024);
    /// assert_eq!(server.limits().linger_max_bytes, 1024 * 1024);
    /// ```
    #[must_use]
    pub fn linger_max_bytes(mut self, max: usize) -> Self {
        self.linger_max_bytes = max;
        self
    }

    /// keep-alive の有効/無効を設定する（既定 `true` = 有効）。
    ///
    /// `false` を指定すると、[`handle_connection`] は `should_keep_alive` の
    /// 判定結果によらず常に `Connection: close` を付けて応答し、1 接続で
    /// 1 リクエストのみ処理して閉じる（`RequestGate` 拒否応答・通常応答の
    /// 両経路に適用される）。エラー応答は本設定と無関係に常時クローズする
    /// （既存のフェイルセーフ挙動のまま）。
    ///
    /// 本設定は HTTP リクエスト/応答の keep-alive ループのみに適用され、
    /// `UpgradeHandler` への委譲（WebSocket 等）成立後のセッション寿命は
    /// スコープ外（Upgrade はこの keep-alive ループから離脱する既存契約の
    /// まま変わらない）。
    ///
    /// ```
    /// use fandhe_backend_core::server::Server;
    ///
    /// let server = Server::new().keep_alive(false);
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn keep_alive(mut self, enabled: bool) -> Self {
        self.keep_alive_enabled = enabled;
        self
    }

    /// graceful shutdown（[`BoundServer::run_until`]）の in-flight リクエスト
    /// 完了待ち上限を設定する（既定 `DEFAULT_SHUTDOWN_GRACE_PERIOD` = 30 秒、
    /// イシュー #313）。
    ///
    /// シャットダウンシグナル受信後、[`BoundServer::run_until`] は新規接続の
    /// 受理を止めた上で、処理中の全接続（WebSocket セッション等の長時間
    /// 委譲先を含む。`BoundServer::run_until` の doc の「既知の限界」を参照）が
    /// 完了するのをこの時間だけ待つ。上限を超えても完了しない接続は
    /// 強制クローズし、必ず有界時間で `run_until` が戻る（ハング防止の
    /// フェイルクローズ、`.claude/rules/security.md` のリソース枯渇・
    /// 可用性観点）。
    ///
    /// drain 開始時点で idle 状態にある keep-alive 接続がこの猶予期間中
    /// どう扱われるか（即座には閉じない・grace 期限内に完了する範囲で
    /// 後続リクエストを受理・完走する等）は `BoundServer::run_until` の
    /// doc「idle keep-alive 接続の扱い（公開契約、イシュー #518）」を参照。
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_core::server::Server;
    ///
    /// let server = Server::new().shutdown_grace_period(Duration::from_secs(10));
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn shutdown_grace_period(mut self, grace: Duration) -> Self {
        self.shutdown_grace_period = grace;
        self
    }

    /// ライブラリ内部の実行時診断（accept 失敗・TCP_NODELAY 設定失敗・
    /// graceful shutdown / rebind の grace 超過強制クローズ・検査の時間切れと panic 等）の送信先を
    /// 差し替える（イシュー #720）。
    ///
    /// 未登録時（既定）は [`crate::diagnostics::StderrDiagnostics`] が使われ、
    /// 現行の `eprintln!` 出力と完全互換の文言・接頭辞・出力先（stderr）を
    /// 維持する。複数回呼ぶと最後の登録が有効になる（置き換え式、単一
    /// シンクのみ保持）。
    ///
    /// 対象イベントの一覧・呼ばれるスレッド・タスクの文脈は
    /// [`crate::diagnostics::DiagnosticEvent`] を参照。`sink` の `report` は
    /// [`BoundServer::run_until`] の accept ループ・rebind の背景 drain タスク・接続タスク
    /// 上で同期的に呼ばれるため、ブロッキング I/O を行ってはならない
    /// （[`crate::diagnostics::Diagnostics`] の契約。既定シンク
    /// [`crate::diagnostics::StderrDiagnostics`] はこの契約の意図的な例外
    /// であり、前提・影響・緩和策は `crate::diagnostics` モジュール doc を
    /// 参照）。
    ///
    /// ```
    /// use fandhe_backend_core::DiagnosticEvent;
    /// use fandhe_backend_core::server::Server;
    ///
    /// // 出力を抑止する。
    /// let server = Server::new().diagnostics(|_event: &DiagnosticEvent<'_>| {});
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn diagnostics(mut self, sink: impl crate::diagnostics::Diagnostics) -> Self {
        self.diagnostics = std::sync::Arc::new(sink);
        // 利用者が明示的にシンクを登録した時点で「既定シンク」扱いを外す
        // （`StderrDiagnostics` を明示的に再登録した場合も含む。`diagnostics_is_default`
        // の doc を参照）。
        self.diagnostics_is_default = false;
        self
    }

    /// [`Middleware`] を登録する（登録順に `on_request` /
    /// `on_response_with_status`（イシュー #721。既定実装が `on_response` へ
    /// 委譲するため、後者だけを実装する既存コードも動作する）が呼ばれる）。
    #[must_use]
    pub fn middleware(mut self, middleware: impl Middleware + 'static) -> Self {
        self.middlewares.push(Box::new(middleware));
        self
    }

    /// [`RequestGate`] を登録する（登録順に評価し、最初の `Reject` を優先する）。
    #[must_use]
    pub fn gate(mut self, gate: impl RequestGate + 'static) -> Self {
        self.gates.push(Box::new(gate));
        self
    }

    /// [`AsyncRequestCheck`] を登録する（複数可。登録順に走り、最初の拒否で止まる）。
    ///
    /// 全ての [`RequestGate`] が許可した後、HTTP の要求とアップグレードの両方に走る。
    /// 契約は [`crate::request_check`]、自作の例は [`AsyncRequestCheck`] の doc を参照。
    ///
    /// ```
    /// use fandhe_backend_core::{
    ///     AsyncRequestCheck, GateOutcome, RequestCheckContext, RequestCheckFuture, Server,
    /// };
    ///
    /// struct DenyAll;
    /// impl AsyncRequestCheck for DenyAll {
    ///     fn name(&self) -> &'static str {
    ///         "deny-all"
    ///     }
    ///     fn check<'a>(&'a self, _ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a> {
    ///         Box::pin(async { GateOutcome::reject(403, Vec::new()) })
    ///     }
    /// }
    ///
    /// let server = Server::new().async_check(DenyAll);
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn async_check(mut self, check: impl AsyncRequestCheck + 'static) -> Self {
        self.async_checks.push(Box::new(check));
        self
    }

    /// [`UpgradeHandler`] を登録する（登録順に `matches` を評価する）。
    #[must_use]
    pub fn upgrade_handler(mut self, handler: impl UpgradeHandler + 'static) -> Self {
        self.upgrade_handlers.push(Box::new(handler));
        self
    }

    /// [`Interceptor`]（イシュー #420）を登録する。複数登録可能で、
    /// `intercept` は登録順に評価して最初の `Some` が勝ち、`map_response` は
    /// 登録順に逐次適用する（評価位置・fail-closed 除外は
    /// [`crate::interceptor`] モジュール doc を参照）。
    ///
    /// ```
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::interceptor::Interceptor;
    ///
    /// struct Noop;
    /// impl Interceptor for Noop {
    ///     fn name(&self) -> &'static str {
    ///         "noop"
    ///     }
    /// }
    ///
    /// let server = Server::new().interceptor(Noop);
    /// let _ = server;
    /// ```
    #[must_use]
    pub fn interceptor(mut self, interceptor: impl Interceptor + 'static) -> Self {
        self.interceptors.push(Box::new(interceptor));
        self
    }

    /// 既定ハンドラ（[`Handler`]）を登録する。未登録時は 404 を返す。
    #[must_use]
    pub fn handler(mut self, handler: impl Handler + 'static) -> Self {
        self.handler = Some(Box::new(handler));
        self
    }

    /// WebRTC シグナリングプロキシプラグイン（`crates/plugin-webrtc-proxy`）を
    /// 有効化する（`webrtc-proxy` feature 限定 API、TASK-2.1 / #18）。
    ///
    /// 登録すると `POST /rtc/offer` が `RequestGate` → `UpgradeHandler` →
    /// `Interceptor::intercept` の評価を通過した後、既定 [`Handler`] より先に
    /// パスインターセプトされ、`config` が指す上流 WebRTC サービスへ中継される（対象外パスは素通り
    /// し、既定 `Handler` へフォールスルーする。`crate::plugin::try_intercept`
    /// の doc を参照）。
    #[cfg(feature = "webrtc-proxy")]
    #[must_use]
    pub fn webrtc_proxy(mut self, config: fandhe_backend_plugin_webrtc_proxy::ProxyConfig) -> Self {
        self.webrtc_proxy_config = Some(config);
        self
    }

    /// `plugin::try_intercept` が参照する、登録済み WebRTC プロキシ設定
    /// （`webrtc-proxy` feature 限定、TASK-2.1 / #18）。
    #[cfg(feature = "webrtc-proxy")]
    pub(crate) fn webrtc_proxy_config(
        &self,
    ) -> Option<&fandhe_backend_plugin_webrtc_proxy::ProxyConfig> {
        self.webrtc_proxy_config.as_ref()
    }

    /// in-process WebRTC プラグイン（`crates/plugin-webrtc`）を有効化する
    /// （`webrtc` feature 限定 API、TASK-8.1 / #26）。
    ///
    /// 登録すると `POST /rtc/offer` が `RequestGate` → `UpgradeHandler` →
    /// `Interceptor::intercept` の評価を通過した後、既定 [`Handler`] より先にパスインターセプトされ、`config` を
    /// 使って `PeerConnection` を生成しシグナリングを完結させる（ICE の UDP ソケットは
    /// `WebRtcConfig::udp_bind_addrs`、既定 `0.0.0.0:0`（IPv4 のみ。0.17 系の既定は
    /// IPv4 / IPv6 の両方だった）へバインドする。空リスト、または `SocketAddr` として
    /// 解釈できない要素（ホスト名を含む）がある設定は `500` で拒否する。対象外パスは
    /// 素通りし、既定 `Handler` へフォールスルーする。`crate::plugin::try_intercept`
    /// の doc を参照）。`webrtc-proxy`（別プロセス切り出し型）と同時に登録した
    /// 場合は `webrtc-proxy` が優先される（`crate::plugin::try_intercept` の doc）。
    #[cfg(feature = "webrtc")]
    #[must_use]
    pub fn webrtc(mut self, config: fandhe_backend_plugin_webrtc::WebRtcConfig) -> Self {
        self.webrtc_config = Some(config);
        self
    }

    /// `plugin::try_intercept` が参照する、登録済み in-process WebRTC 設定
    /// （`webrtc` feature 限定、TASK-8.1 / #26）。
    #[cfg(feature = "webrtc")]
    pub(crate) fn webrtc_config(&self) -> Option<&fandhe_backend_plugin_webrtc::WebRtcConfig> {
        self.webrtc_config.as_ref()
    }

    /// WebSocket プラグイン（`crates/plugin-websocket`）を有効化する
    /// （`websocket` feature 限定 API、TASK-4.1 / #22）。
    ///
    /// 登録すると `config.path`（既定 `/ws`）への `GET` + `Upgrade: websocket`
    /// リクエストが `RequestGate` の評価を通過した後、
    /// [`UpgradeHandler`] 拡張点経由で検知
    /// され（`WebSocketUpgradeAdapter` を内部で自動登録する）、
    /// `crate::plugin::try_handle_upgrade` が
    /// `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` へ完全委譲する
    /// （REQ-4「コア自身の HTTP パーサでアップグレードを検知し既存拡張点
    /// 経由で委譲する」という建て付けを維持する。`crates/plugin-websocket/src/lib.rs`
    /// の doc を参照）。異なる `path` で複数回呼び出すと複数パスを登録
    /// できる（`websocket_configs()` の doc を参照）。`config` に
    /// `WebSocketConfig::with_handler` でユーザー定義メッセージハンドラを
    /// 登録しておけば、Text/Binary 受信ごとにそのハンドラへ委譲される
    /// （既定は `EchoHandler`、Issue #179）。コア自身はハンドラ呼び出しに
    /// 関与せず、`fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` 以下に閉じる。
    #[cfg(feature = "websocket")]
    #[must_use]
    pub fn websocket(mut self, config: fandhe_backend_plugin_websocket::WebSocketConfig) -> Self {
        self.upgrade_handlers
            .push(Box::new(WebSocketUpgradeAdapter {
                config: config.clone(),
            }));
        self.websocket_configs.push(config);
        self
    }

    /// `crate::plugin::try_handle_upgrade` が参照する、登録済み WebSocket
    /// 設定群（`websocket` feature 限定、TASK-4.1 / #22）。
    ///
    /// `Server::websocket` を呼んだ順に格納されており、`upgrade_handlers`
    /// 内の `WebSocketUpgradeAdapter` の登録順と一致する。呼び出し元は
    /// 登録順に `fandhe_backend_plugin_websocket::matches` を評価し、最初に一致した
    /// 設定を使うこと（複数パス登録時に先に登録したパスが後の登録で
    /// 上書きされて失われないようにするための契約）。
    #[cfg(feature = "websocket")]
    pub(crate) fn websocket_configs(&self) -> &[fandhe_backend_plugin_websocket::WebSocketConfig] {
        &self.websocket_configs
    }

    /// GraphQL プラグイン（`crates/plugin-graphql`）を有効化する
    /// （`graphql` feature 限定 API、TASK-5.1 / #38）。
    ///
    /// 登録すると `POST /graphql` が `RequestGate` → `UpgradeHandler` →
    /// `Interceptor::intercept` の評価を通過した後、既定 [`Handler`] より先にパスインターセプトされ、`config`
    /// が保持するスキーマでクエリを実行する（対象外パスは素通りし、既定
    /// `Handler` へフォールスルーする。`crate::plugin::try_intercept` の doc
    /// を参照）。**未登録の場合は feature が有効でも常にフォールスルー**
    /// する（`webrtc-proxy`・`webrtc` と同じ設定登録型パターン）。
    ///
    /// ゲートの検証結果を resolver で読むには、`config` を
    /// [`GraphQlConfig::with_request_data`][fandhe_backend_plugin_graphql::GraphQlConfig::with_request_data]
    /// で作る。
    #[cfg(feature = "graphql")]
    #[must_use]
    pub fn graphql(mut self, config: fandhe_backend_plugin_graphql::GraphQlConfig) -> Self {
        self.graphql_config = Some(config);
        self
    }

    /// `plugin::try_intercept` が参照する、登録済み GraphQL スキーマ設定
    /// （`graphql` feature 限定、TASK-5.1 / #38）。
    #[cfg(feature = "graphql")]
    pub(crate) fn graphql_config(&self) -> Option<&fandhe_backend_plugin_graphql::GraphQlConfig> {
        self.graphql_config.as_ref()
    }

    /// OpenAPI ドキュメント配信プラグイン（`crates/plugin-openapi`）をフレームワーク固定スキーマ
    /// （[`ApiDoc`][fandhe_backend_plugin_openapi::ApiDoc]）で有効化する（`openapi` feature 限定 API）。
    ///
    /// 登録すると `GET` / `HEAD` の `/openapi.json` と `/openapi.yaml` の両方が `RequestGate` → `UpgradeHandler`
    /// → `Interceptor::intercept` の評価を通過した後、既定 [`Handler`] より先にパスインターセプトされ、
    /// `fandhe_backend_plugin_openapi::OPENAPI_JSON` / `OPENAPI_YAML`（コンパイル時埋め込みの静的文字列）を
    /// それぞれ `Content-Type: application/json` / `application/yaml` で返す（`HEAD` は同じ status・ヘッダを本文なしで返す）。
    ///
    /// パスは完全一致で比べ、`/openapi.json?v=1` のようなクエリ付きの要求は対象にしない。対象外の要求は
    /// `static` の配信、既定 `Handler`（未登録なら 404）の順に進む。**未登録の場合は feature が有効でも
    /// 配信せず**、すべての要求が同じ順に進む。API 構造の開示となるため既定非公開
    /// （fail-closed）とし、利用者の明示登録を必須とする（`.claude/rules/security.md` の A01/A05 観点）。
    ///
    /// 利用者アプリ独自のスキーマは [`Server::openapi_with`] を使う。両方呼んだ場合は最後に呼んだ方が勝つ。
    ///
    /// # Examples
    /// ```
    /// use fandhe_backend_core::Server;
    ///
    /// let server = Server::new().openapi();
    /// let _ = server;
    /// ```
    #[cfg(feature = "openapi")]
    #[must_use]
    pub fn openapi(mut self) -> Self {
        self.openapi_registration = OpenApiRegistration::Embedded;
        self
    }

    /// 利用者アプリ独自の OpenAPI ドキュメント（[`OpenApiDoc`][fandhe_backend_plugin_openapi::OpenApiDoc]）を
    /// 登録して OpenAPI 配信プラグインを有効化する（`openapi` feature 限定 API）。
    ///
    /// [`Server::openapi`]（フレームワーク固定スキーマ）と異なり、利用者が自前で生成した OpenAPI ドキュメント
    /// （`utoipa` 由来・他ツール生成いずれも可）を `GET` / `HEAD` の `/openapi.json` / `/openapi.yaml` として配信する。
    /// [`OpenApiDoc::from_json`][fandhe_backend_plugin_openapi::OpenApiDoc::from_json] が構築時に JSON 妥当性を
    /// 一度だけ検証済みのため、本メソッドは追加検証を行わない（fail-closed の検証責務は `OpenApiDoc` 側、
    /// `crates/plugin-openapi/src/custom.rs` の doc を参照）。`OpenApiDoc::yaml()` が `None`
    /// （`with_yaml` 未呼び出し）の場合、`/openapi.yaml` への要求は `static` の配信、
    /// 既定 `Handler`（未登録なら 404）の順に進む。パスの比べ方は [`Server::openapi`] と同じ。
    ///
    /// [`Server::openapi`] と `openapi_with` は排他ではなく**後勝ち**（`crate::plugin::try_intercept` は
    /// 最後に登録された配信登録状態のみを参照する）。
    ///
    /// # Examples
    /// ```
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_plugin_openapi::OpenApiDoc;
    ///
    /// let doc = OpenApiDoc::from_json(r#"{"openapi":"3.0.0","info":{"title":"t","version":"1"}}"#)
    ///     .expect("妥当な JSON");
    /// let server = Server::new().openapi_with(doc);
    /// let _ = server;
    /// ```
    #[cfg(feature = "openapi")]
    #[must_use]
    pub fn openapi_with(mut self, doc: fandhe_backend_plugin_openapi::OpenApiDoc) -> Self {
        self.openapi_registration = OpenApiRegistration::Custom(doc);
        self
    }

    /// `plugin::try_intercept` が参照する、`GET` / `HEAD` の
    /// `/openapi.json` / `/openapi.yaml` の配信登録状態（`openapi` feature 限定、
    /// TASK-2.1 / #256、イシュー #320）。
    #[cfg(feature = "openapi")]
    pub(crate) fn openapi_registration(&self) -> &OpenApiRegistration {
        &self.openapi_registration
    }

    /// CORS プラグイン（`crates/plugin-cors`）を有効化する（`cors` feature
    /// 限定 API、イシュー #305）。
    ///
    /// 登録すると、一括で送る応答には `crate::plugin::finalize_response`、
    /// ストリーミング応答のヘッドには `crate::plugin::finalize_streaming_head` が
    /// `fandhe_backend_plugin_cors::apply_cors_headers` を適用し、
    /// 許可オリジンからの実リクエストへ CORS ヘッダを付与する。応答を決めたのが
    /// `Interceptor`・プラグイン・`Handler` のどれかは問わない。`RequestGate` の
    /// 拒否応答・パースエラーの応答・Upgrade の 501 と 503 には付けない。**未登録の
    /// 場合は feature が有効でも常にレスポンスを変更しない**
    /// （`webrtc-proxy`・`graphql`・`openapi` と同じ設定登録型パターン）。
    ///
    /// プリフライト（`OPTIONS` + `Origin` + `Access-Control-Request-Method`）は
    /// 本メソッドの登録対象外。利用者が
    /// `fandhe_backend_plugin_cors::preflight_response` を
    /// `fandhe_backend_routes::Router::options_fallback`（イシュー #304）へ
    /// 直接配線する 2 点構成とする（`crates/plugin-cors/src/lib.rs` の
    /// crate doc・`crates/core/examples/cors_demo.rs` を参照）。
    ///
    /// # Examples
    /// ```
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_plugin_cors::CorsConfig;
    ///
    /// let config = CorsConfig::builder()
    ///     .allow_origin("https://app.example.com")
    ///     .build()
    ///     .unwrap();
    /// let server = Server::new().cors(config);
    /// let _ = server;
    /// ```
    #[cfg(feature = "cors")]
    #[must_use]
    pub fn cors(mut self, config: fandhe_backend_plugin_cors::CorsConfig) -> Self {
        self.cors_config = Some(config);
        self
    }

    /// `crate::plugin::finalize_response` と `finalize_streaming_head` が参照する、登録済み CORS 設定
    /// （`cors` feature 限定、イシュー #305）。
    #[cfg(feature = "cors")]
    pub(crate) fn cors_config(&self) -> Option<&fandhe_backend_plugin_cors::CorsConfig> {
        self.cors_config.as_ref()
    }

    /// 圧縮プラグイン（`crates/plugin-compression`）を有効化する
    /// （`compression` feature 限定 API、イシュー #321）。
    ///
    /// 登録すると、一括で送る応答（`Interceptor`・プラグイン・`Handler` のどれが
    /// 決めたかを問わない。`RequestGate` の拒否応答・パースエラーの応答・
    /// Upgrade の 501 と 503 は除く）に対して `crate::plugin::finalize_response` が
    /// `fandhe_backend_plugin_compression::plan_compression`
    /// で圧縮要否を判定し、`fandhe_backend_plugin_compression::CompressionConfig` の
    /// 判定基準（ステータス・`Content-Type`・body サイズ・
    /// `Accept-Encoding`）を満たすレスポンスを gzip 圧縮する。**未登録の
    /// 場合は feature が有効でも常にレスポンスを変更しない**
    /// （`cors`・`graphql`・`openapi` と同じ設定登録型パターン）。
    ///
    /// `cors` feature も同時に有効な場合、`finalize_response` は CORS
    /// ヘッダ付与を先に適用してから圧縮を適用する（body を確定させる
    /// 後処理は必ず最後、`crates/plugin-compression/src/lib.rs` の
    /// crate doc を参照）。
    ///
    /// ストリーミング応答は、HTTP/1.1 で、かつ設定の `compress_streaming`（既定は無効）を
    /// 有効にした場合だけ、`crate::plugin::prepare_streaming_compression` がチャンク単位で圧縮する。
    ///
    /// # Examples
    /// ```
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder().build();
    /// let server = Server::new().compression(config);
    /// let _ = server;
    /// ```
    #[cfg(feature = "compression")]
    #[must_use]
    pub fn compression(
        mut self,
        config: fandhe_backend_plugin_compression::CompressionConfig,
    ) -> Self {
        self.compression_config = Some(config);
        self
    }

    /// `crate::plugin::finalize_response` と `prepare_streaming_compression` が参照する、登録済み圧縮設定
    /// （`compression` feature 限定、イシュー #321）。
    #[cfg(feature = "compression")]
    pub(crate) fn compression_config(
        &self,
    ) -> Option<&fandhe_backend_plugin_compression::CompressionConfig> {
        self.compression_config.as_ref()
    }

    /// 静的ファイル配信プラグイン（`crates/plugin-static`）を有効化する
    /// （`static` feature 限定 API、イシュー #318）。
    ///
    /// 登録すると `crate::plugin::try_intercept` が `config.mount()`
    /// プレフィックスに一致する `GET` / `HEAD` リクエストを
    /// `fandhe_backend_plugin_static` へパスインターセプトし、`config.root()`（構築時に canonicalize 済み）配下のファイルを
    /// 返す。**未登録の場合は feature が有効でも常にフォールスルーする**
    /// （`graphql`・`openapi`・`cors` と同じ設定登録型パターン）。
    ///
    /// mount `/` で静的サイトと `Router` の動的エンドポイント（例
    /// `GET /healthz`）を共存させる構成には
    /// [`fandhe_backend_plugin_static::StaticFilesConfigBuilder::fallthrough_on_miss`]
    /// を有効にする（既定 `false`。未指定だと未ヒット GET が静的層で一律
    /// 404 確定し `Router` に到達しない、イシュー #419）。
    ///
    /// `HEAD` は同じパスへの `GET` と同じステータスとヘッダ（`Content-Length` を含む）を
    /// 本文なしで返す。
    ///
    /// # Examples
    /// ```
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::plugin_static::StaticFilesConfig;
    ///
    /// let config = StaticFilesConfig::builder("/static", std::env::temp_dir())
    ///     .build()
    ///     .unwrap();
    /// let server = Server::new().static_files(config);
    /// let _ = server;
    /// ```
    #[cfg(feature = "static")]
    #[must_use]
    pub fn static_files(mut self, config: fandhe_backend_plugin_static::StaticFilesConfig) -> Self {
        self.static_files_config = Some(config);
        self
    }

    /// `crate::plugin::try_intercept` が参照する、登録済み静的ファイル配信
    /// 設定（`static` feature 限定、イシュー #318）。
    #[cfg(feature = "static")]
    pub(crate) fn static_files_config(
        &self,
    ) -> Option<&fandhe_backend_plugin_static::StaticFilesConfig> {
        self.static_files_config.as_ref()
    }

    /// トレーシングプラグイン（`crates/plugin-tracing`）を有効化する
    /// （`tracing` feature 限定 API、TASK-10.1 / #56）。
    ///
    /// 内部で `TracingMiddleware` を組み立てて既存の `middlewares` へ登録する
    /// （`webrtc-proxy` / `websocket` のような専用フィールドを `Server` に追加
    /// する必要はない。汎用 [`Server::middleware`] の薄いラッパーとして実装
    /// できる点が本プラグインの拡張点である `Middleware` の特徴。他プラグイン
    /// が使う「設定登録型」パターンとは異なる）。登録すると全リクエストの
    /// `on_response_with_status` フックで [`fandhe_backend_plugin_tracing::TracingLayer::record_response`]
    /// が呼ばれ、`config.exclude_paths`（TASK-10.3 / #58）に完全一致するパス
    /// は記録・サンプリング周期の消費のいずれも行わずスキップされ、それ以外は
    /// `config.sample_interval` に従いサンプリングされたリクエストの応答時
    /// 1 イベント（TASK-10.2 / #57 で span+2 イベントから統合）のみが記録される
    /// （`crates/plugin-tracing/src/layer.rs` の doc を参照）。ヘルスチェック等の
    /// 高頻度パスを `exclude_paths` に登録することで、TASK-10.4 の性能再検証
    /// （RPS 劣化 5% 以内）の前提を満たせる。記録先（非同期・バッファ済み I/O）は別途
    /// `fandhe_backend_plugin_tracing::init_tracing` で初期化する契約とし、本メソッドは
    /// グローバルサブスクライバの初期化には関与しない。
    #[cfg(feature = "tracing")]
    #[must_use]
    pub fn tracing(mut self, config: fandhe_backend_plugin_tracing::TracingConfig) -> Self {
        self.middlewares
            .push(Box::new(TracingMiddleware::new(&config)));
        self
    }

    /// `addr` に TCP リスナーをバインドし、[`BoundServer`] を返す。
    ///
    /// 以降 `self` は `Arc` で包まれ、accept したコネクションタスク間で
    /// 共有される（拡張点実装は `Send + Sync` を要求される理由）。
    pub async fn bind(self, addr: impl ToSocketAddrs) -> io::Result<BoundServer> {
        let listener = bind_listener(addr, self.listen_backlog).await?;
        // 0 は accept が永久に許可待ちになるため 1 へ切り上げる。上限は `Semaphore` の
        // 最大値と `u32` に収め、セマフォ総数と `permit_total` を常に一致させる
        // （`run_until` は「全 permit の回収 = 全接続完了」とみなす）。
        let permit_count = self.max_connections.clamp(1, MAX_CONNECTION_PERMITS);
        let connection_limit = Arc::new(Semaphore::new(permit_count));
        let permit_total = u32::try_from(permit_count).unwrap_or(u32::MAX);
        Ok(BoundServer {
            listener,
            server: Arc::new(self),
            connection_limit,
            permit_total,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            rebind: None,
            rebind_rx: None,
        })
    }
}

/// [`Server::websocket`] が内部登録する [`UpgradeHandler`] アダプタ
/// （`websocket` feature 限定、TASK-4.1 / #22）。
///
/// `UpgradeHandler::matches` は「委譲判定のみ」の契約（同期 API、
/// `crates/core/src/extension.rs` の doc）のため、本アダプタは
/// `fandhe_backend_plugin_websocket::matches`（純関数）を呼ぶだけの薄い委譲先とし、
/// 実際のハンドシェイク検証・フレーミング委譲（非同期処理）は
/// `crate::plugin::try_handle_upgrade` → `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr`
/// が担う。`config` は `Server::websocket` 呼び出し時にクローンして保持する
/// （`upgrade_handlers: Vec<Box<dyn UpgradeHandler>>` は `Server` 本体と
/// ライフタイムを共有しないため、参照ではなく所有値として持つ）。
#[cfg(feature = "websocket")]
struct WebSocketUpgradeAdapter {
    config: fandhe_backend_plugin_websocket::WebSocketConfig,
}

#[cfg(feature = "websocket")]
impl UpgradeHandler for WebSocketUpgradeAdapter {
    fn name(&self) -> &'static str {
        "websocket"
    }

    fn matches(&self, head: &RequestHead) -> bool {
        fandhe_backend_plugin_websocket::matches(head, &self.config)
    }
}

/// [`Server::tracing`] が内部登録する [`Middleware`] アダプタ
/// （`tracing` feature 限定、TASK-10.1 / #56）。
///
/// `Middleware` は同期 API（dyn 互換性維持、`crates/core/src/extension.rs` の
/// doc）のため、本アダプタは `on_request` を no-op とし、`on_response_with_status` でのみ
/// `fandhe_backend_plugin_tracing::TracingLayer::record_response` へ委譲する（`crates/
/// plugin-tracing/src/layer.rs` の doc「判定・記録は 1 点に集約する」
/// を参照。`Middleware` trait には request/response を跨いで per-request 状態を
/// 運ぶ経路がなく、`on_request` と応答時フックで独立にサンプリング判定すると
/// 同一リクエストの記録が対にならないため）。`TracingLayer` 自体が
/// `Sampler`（`AtomicU64`）を保持し内部可変性で判定するため、本アダプタは
/// `&self` の不変参照のみで足りる（AGENTS.md「規約: ミドルウェア非同期 I/O
/// 必須化」が要求する非ブロッキング操作の要件を満たす）。
#[cfg(feature = "tracing")]
struct TracingMiddleware {
    layer: fandhe_backend_plugin_tracing::TracingLayer,
}

#[cfg(feature = "tracing")]
impl TracingMiddleware {
    fn new(config: &fandhe_backend_plugin_tracing::TracingConfig) -> Self {
        Self {
            layer: fandhe_backend_plugin_tracing::TracingLayer::new(config),
        }
    }
}

#[cfg(feature = "tracing")]
impl Middleware for TracingMiddleware {
    fn name(&self) -> &'static str {
        "tracing"
    }

    fn on_request(&self, _head: &RequestHead) {
        // 記録は on_response_with_status に一本化する（本 struct の doc を参照）。
    }

    fn on_response_with_status(&self, head: &RequestHead, status: u16, elapsed: Duration) {
        self.layer.record_response(head, status, elapsed);
    }
}

/// [`Server::bind`] が返す、リスニングソケットを保持した状態のサーバ。
pub struct BoundServer {
    listener: TcpListener,
    server: Arc<Server>,
    /// 同時接続数の上限を強制するセマフォ（`DEFAULT_MAX_CONNECTIONS` の doc を参照）。
    /// permit は [`BoundServer::run`] が spawn するコネクションタスクへ move し、
    /// タスク終了（`handle_connection` の戻り）時に自動で解放される。
    /// graceful shutdown（[`BoundServer::run_until`]）は shutdown 後に
    /// `permit_total` 個の permit を全回収することで「全 in-flight 接続が
    /// 完了した」を検知する（[`Server::bind`] の doc を参照）。
    connection_limit: Arc<Semaphore>,
    /// `connection_limit` の初期 permit 総数（[`Server::bind`] で
    /// `max_connections` を `MAX_CONNECTION_PERMITS` へ切り詰めて導出。セマフォ総数と一致）。
    /// [`BoundServer::run_until`] が in-flight 完了待ちで
    /// `acquire_many_owned(permit_total)` に使う。
    permit_total: u32,
    /// graceful shutdown シグナル受信を各コネクションタスクへ伝える
    /// フラグ（イシュー #313）。[`BoundServer::run_until`] がシャットダウン
    /// 検知時に `true` を立て、[`handle_connection_with_permit`] の
    /// keep-alive 判定に反映される（処理中のリクエストは完走させつつ、
    /// 以降は `Connection: close` を付けて早期に接続を閉じる）。`rebind()`
    /// による listener 差し替え（イシュー #485）でも、差し替え直前の
    /// 「旧世代」の接続にだけ同じ役割のフラグを立てる（本フィールドは
    /// 常に「現行世代」を指す。世代交代の詳細は `RebindHandle::rebind` の
    /// doc・`docs/design/rebind.md` を参照）。
    shutdown_flag: Arc<AtomicBool>,
    /// [`BoundServer::rebind_handle`] が初回呼び出し時に生成するハンドル
    /// （`mpsc` チャネルの送信側と、`run` / `run_until` を呼んだ時点で立つフラグ。
    /// フラグは開始前の `rebind` を即 `Err` にするため）。2 回目以降の `rebind_handle` 呼び出しは
    /// これを `clone` して返すだけで、チャネル自体は再生成しない。
    /// `rebind_handle` を一度も呼ばなければ `None` のままであり、チャネルも
    /// 生成されない（pay-for-what-you-use。呼ばない利用者には mpsc の
    /// ランタイムコストを一切払わせない）。
    rebind: Option<RebindHandle>,
    /// `rebind` と対になる受信側。[`BoundServer::run_until`] が `self` から
    /// 取り出し、accept ループ内で shutdown・rebind コマンド・accept の
    /// 3-way race に使う。`rebind_handle` が一度も呼ばれなければ `None` のまま
    /// （その場合 `run_until` は rebind コマンドを一切ポーリングしない）。
    rebind_rx: Option<mpsc::Receiver<RebindCommand>>,
}

/// `addr` へ bind し、指定の backlog で listen する `TcpListener` を作る。
///
/// `TcpListener::bind`（mio）は backlog を 128 に固定する。それと同じ性質（Unix では
/// `SO_REUSEADDR`、全アドレスで失敗したら最後のエラー）のまま backlog だけを選べるようにした
/// もの。本フレームワークの既定は `DEFAULT_LISTEN_BACKLOG`。
pub(crate) async fn bind_listener(
    addr: impl ToSocketAddrs,
    backlog: u32,
) -> io::Result<TcpListener> {
    let mut last_err = None;
    for a in tokio::net::lookup_host(addr).await? {
        match listen_on(a, backlog) {
            Ok(listener) => return Ok(listener),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(no_address_error))
}

/// 解決済みの 1 アドレスへ bind して listen する。呼び出し元は tokio ランタイムの文脈
/// （reactor）に入っていること。Windows では `SO_REUSEADDR` が別の意味（ポートの奪取）に
/// なるため設定しない（mio と同じ）。
fn listen_on(addr: SocketAddr, backlog: u32) -> io::Result<TcpListener> {
    let socket = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    socket.listen(backlog)
}

/// bind 先アドレスが 1 つも解決できなかったときのエラー。
fn no_address_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "bind 先アドレスが解決できません",
    )
}

/// [`RebindHandle::rebind`] が [`BoundServer::run_until`] の accept ループへ
/// 送る、listener 差し替え 1 回分の指示（非公開）。
///
/// `listener` は `RebindHandle::rebind` が呼び出し元で bind 済みの新規
/// `TcpListener`（bind 失敗時はそもそもこの構造体が作られない、fail-closed）。
/// `reply` は `run_until` 側が実際に listener を差し替えた直後に `()` を
/// 送って完了を通知するための oneshot。`RebindHandle::rebind` はこれの
/// 受信をもって「新アドレスへの差し替えが完了した」とみなし `local_addr` を
/// 返す。
struct RebindCommand {
    listener: TcpListener,
    reply: oneshot::Sender<()>,
}

/// 稼働中の [`BoundServer::run_until`] へ、リスニングアドレスの差し替えを
/// 指示するためのハンドル。[`BoundServer::rebind_handle`] から得る。
///
/// `Clone` 可能で複数タスク・複数回の呼び出しに使い回せる。内部は
/// `run_until` の accept ループへコマンドを送る `mpsc::Sender` のみを保持する
/// 薄いラッパー。
///
/// # セキュリティ
///
/// [`RebindHandle::rebind`] に渡すアドレスへ、HTTP リクエスト由来の値
/// （クエリパラメータ・ヘッダ等の外部入力）を直接渡さないこと。信頼できない
/// 値を bind 先に使うと、意図しないインターフェースへの待受につながる
/// （`.claude/rules/security.md` の入力検証観点）。運用者が制御する設定値・
/// 環境変数からのみ呼び出すこと。
#[derive(Clone)]
pub struct RebindHandle {
    tx: mpsc::Sender<RebindCommand>,
    /// 新 listener の listen backlog（[`Server::listen_backlog`] と同じ値）。
    backlog: u32,
    /// `run` / `run_until` の呼び出し済みフラグ（複製したハンドルと [`BoundServer`] で共有）。
    started: Arc<AtomicBool>,
}

impl RebindHandle {
    /// `run` / `run_until` が呼ばれていなければ、bind せずに `Err` を返す。
    pub(crate) fn ensure_started(&self) -> io::Result<()> {
        if self.started.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(io::Error::other(
                "rebind: BoundServer::run / run_until がまだ呼ばれていません",
            ))
        }
    }

    /// 新 listener の listen backlog（per-core の rebind に引き継がれることの試験用）。
    #[cfg(all(test, target_os = "linux", feature = "unstable-per-core"))]
    pub(crate) fn backlog(&self) -> u32 {
        self.backlog
    }

    /// `addr` へ新規 `TcpListener` を bind し、成功したら稼働中の [`BoundServer::run_until`]
    /// accept ループへ listener の差し替えを依頼する。差し替えが完了したら実際にバインドされた
    /// アドレスを返す。
    ///
    /// # fail-closed（bind 失敗時は旧 listener・in-flight に無影響）
    ///
    /// bind はこのメソッド内で完結する。アドレス使用中等で失敗した場合は `Err` を返すのみで、
    /// `run_until` へは何も送らないため、旧 listener・処理中の接続に影響しない。
    ///
    /// # 差し替え後の挙動（世代別 drain）
    ///
    /// 成功後は新規接続のみ新アドレスで受理され、旧 listener は即座に閉じられる。旧アドレス経由で
    /// 確立済みの in-flight 接続（「旧世代」）は [`Server::shutdown_grace_period`] を上限に完走を待ち、
    /// 超過分は強制クローズする。[`BoundServer::run_until`] の graceful shutdown と同じ仕組みを
    /// 世代ごとに適用したもので、drain は背景タスクで進み `run_until` をブロックしない
    /// （`docs/design/rebind.md`）。旧世代の idle keep-alive 接続には `BoundServer::run_until` の doc
    /// 「idle keep-alive 接続の扱い（公開契約、イシュー #518）」の契約が最終 shutdown と同一のまま適用される。
    ///
    /// # WebSocket 委譲セッションは `JoinSet` の drain 対象外（キャンセルは伝播する）
    ///
    /// 世代別 drain（`JoinSet::shutdown` による強制 abort）の対象は `run_until` が管理するコネクション
    /// タスクのみ。WS 専用タスクへ permit ごと move された接続は管理外のため、grace 超過時の強制 abort に
    /// 含まれない（permit は世代共有の `connection_limit` 経由で、最終 shutdown の待機には反映される）。
    /// drain タスク冒頭で世代キャンセルを発火し、正常な Close ハンドシェイクで終端させる。応答しない
    /// クライアントのタスクが残っても `run_until`／`rebind` の復帰には影響しない（[`BoundServer::run_until`]
    /// の doc「既知の限界」・`crates/core/tests/ws_cancellation.rs`）。
    ///
    /// # `Server::webrtc` 登録済みの場合、rebind と無関係な進行中 WebRTC 通話も強制切断される
    ///
    /// `Server::webrtc` 登録済みなら `rebind` のたびに `crate::plugin::SessionDrain` が発火し、
    /// `fandhe_backend_plugin_webrtc::WebRtcConfig` のレジストリ上のアクティブな `PeerConnection` を
    /// **全件** `close()` する。新旧の世代を区別しないため、単なるポート切り替えのつもりでも進行中の
    /// WebRTC 通話はすべて強制切断されうる。WS 委譲セッションと異なり `Server::shutdown_grace_period` の
    /// 猶予は適用されず、`per_close_timeout`（有界）内で即座に close が試みられる
    /// （`docs/design/ws-cancellation-propagation.md` 10 節、`crate::plugin::SessionDrain` の doc を参照）。
    ///
    /// # キャンセル安全性・並行呼び出し
    ///
    /// - **呼び出し元タスクのキャンセル**: `tx.send` 成功後 `reply_rx.await` 完了前にこの Future が
    ///   外部キャンセルされても、`run_until` は受理済みコマンドを独立に処理するため差し替えは実行されうるが、
    ///   呼び出し元は新アドレスを受け取れない。成否を確実に知るにはキャンセルせず完了を待つこと
    ///   （待てない場合は新アドレスへの疎通確認を運用側で行う。`BoundServer` は move 済みで `local_addr()` は使えない）
    /// - **並行呼び出し**: `RebindHandle` は `Clone` 可能。内部の `mpsc::channel`（容量 1、
    ///   `docs/design/rebind.md` 3.2 節）で直列化され、処理順は `send` の到着順に一致するのみで、
    ///   後に処理されたコマンドが最終的に有効な listener になる（全呼び出しが `Ok` を返しつつ有効な
    ///   アドレスは最後の 1 つだけ、という状態になりうる）。並行発行は避け、単一の呼び出し元から逐次呼ぶこと
    ///
    /// # エラー
    ///
    /// - `addr` への bind に失敗した場合
    /// - `run` / `run_until` がまだ呼ばれていない場合（呼び出した時点を開始とみなす。bind せず即 `Err`。
    ///   `tokio::spawn(async move { bound.run().await })` は呼び出しが遅れるため
    ///   `tokio::spawn(bound.run())` の形で開始すること）
    /// - `run_until` が既に終了している（shutdown 済み）場合
    /// - shutdown 確定以降に呼び出した・呼び出し中だった場合。`run_until` は shutdown 受理直後に
    ///   `rebind_rx` を閉じるため、grace 期間の終了を待たず速やかに `Err` を返し、bind 済みの新
    ///   `TcpListener` もすぐ drop されてポートを保持し続けない
    ///
    /// # Examples
    /// ```no_run
    /// # #[tokio::main]
    /// # async fn main() -> std::io::Result<()> {
    /// use fandhe_backend_core::Server;
    ///
    /// let mut bound = Server::new().bind("127.0.0.1:0").await?;
    /// let rebind = bound.rebind_handle();
    /// tokio::spawn(bound.run());
    ///
    /// let new_addr = rebind.rebind("127.0.0.1:0").await?;
    /// let _ = new_addr;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn rebind(&self, addr: impl ToSocketAddrs) -> io::Result<SocketAddr> {
        self.ensure_started()?;
        // per-core は IO とタイマが進まない `Handle::block_on` で呼ぶ。それらに頼る待ちを足さない。
        let listener = bind_listener(addr, self.backlog).await?;
        let local_addr = listener.local_addr()?;
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(RebindCommand {
                listener,
                reply: reply_tx,
            })
            .await
            .map_err(|_| {
                io::Error::other("rebind: BoundServer::run_until はすでに終了しています")
            })?;
        reply_rx.await.map_err(|_| {
            io::Error::other("rebind: BoundServer::run_until が差し替え完了前に終了しました")
        })?;
        Ok(local_addr)
    }
}

/// per-core 経路（同期 API）向けの内部入口。
#[cfg(feature = "unstable-per-core")]
impl RebindHandle {
    /// `run_until` が終了済み（受信側が閉じた）か。
    pub(crate) fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// [`BoundServer::run_until`] が shutdown Future・rebind コマンド・accept
/// Future を競合させた結果（本モジュール内の非公開ヘルパー、tokio `macros`
/// feature（`select!` が要求する）を追加しないための選択。
/// `std::future::poll_fn` + `std::pin::pin!` で同等のことを最小依存で実現する）。
enum Raced<T> {
    /// shutdown Future が先に完了した。
    Shutdown,
    /// [`RebindHandle::rebind`] からの listener 差し替え指示を受信した。
    Rebind(RebindCommand),
    /// ワーカ集合がワーカの停止を報告した（`WorkerSet::poll_failure`）。
    WorkerFailed(WorkerFailure),
    /// accept 側の Future が（shutdown・rebind より先に、またはどちらも
    /// なしで）完了した。
    Completed(T),
}

/// `shutdown`（1 度だけ pin して以後のループ反復をまたいで poll し続ける
/// 必要がある。呼び出し側が `Pin<&mut S>` を渡す契約）・`rebind_rx`
/// （[`BoundServer::rebind_handle`] が一度も呼ばれていなければ `None`。
/// `None` の間は常に pending 扱いでポーリングしない）・`accept`
/// （反復ごとに新規生成される Future）を競合させる。
///
/// `tokio::select!` は `macros` feature（proc-macro 系推移依存）を要求する
/// ため使わない（`crates/core/Cargo.toml` の tokio feature コメント・
/// `.claude/rules/pay-for-what-you-use.md` を参照）。`accept` は cancel-safe
/// （`shutdown`・`rebind` のどちらかが先に完了して drop されても、取得済み
/// permit が自動解放されるだけで接続を取りこぼさない。`BoundServer::run_until`
/// の doc を参照）。
///
/// ポーリング優先順位は shutdown > ワーカ停止 > rebind > accept の固定順。
/// ワーカ停止の分岐は accept しないので、shutdown の次に置いても新規受理を増やさない。
/// shutdown を最優先するのは、shutdown 直後の新規受理・差し替えを避けるため。rebind を accept
/// より先にポーリングするのは、同一 poll で両方 Ready になりうる場合に
/// 新規接続を「差し替え前の古い listener」で受理してしまう競合を避けるため。
async fn race_shutdown_or_accept<S, A>(
    mut shutdown: Pin<&mut S>,
    mut poll_failure: impl FnMut(&mut Context<'_>) -> Poll<WorkerFailure>,
    mut rebind_rx: Option<&mut mpsc::Receiver<RebindCommand>>,
    accept: A,
) -> Raced<A::Output>
where
    S: Future<Output = ()>,
    A: Future,
{
    let mut accept = std::pin::pin!(accept);
    std::future::poll_fn(move |cx| {
        // shutdown を最優先でポーリングする（既存 doc の理由をそのまま踏襲）。
        if shutdown.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Raced::Shutdown);
        }
        // ワーカ停止（既定経路の `SingleWorker` は常に Pending）。
        if let Poll::Ready(failure) = poll_failure(cx) {
            return Poll::Ready(Raced::WorkerFailed(failure));
        }
        // rebind コマンドはワーカ停止の次に優先してポーリングする。
        // `rebind_rx` が `None`（`rebind_handle` 未呼び出し）の間はチャネル
        // 自体が存在しないため常に pending 扱いになる。送信側が全て drop
        // された場合（`RebindHandle` が全て破棄された場合）は
        // `poll_recv` が `Poll::Ready(None)` を返しうるが、これは
        // 「今後 rebind コマンドは来ない」ことを意味するだけで shutdown
        // 相当ではないため無視し、以降は accept のみをポーリングし続ける。
        if let Some(rx) = rebind_rx.as_mut()
            && let Poll::Ready(Some(cmd)) = rx.poll_recv(cx)
        {
            return Poll::Ready(Raced::Rebind(cmd));
        }
        match accept.as_mut().poll(cx) {
            Poll::Ready(value) => Poll::Ready(Raced::Completed(value)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

/// `rebind()` と最終 shutdown で listener を drop する直前に、kernel の accept backlog に滞留していた
/// 「3-way handshake 完了済みだが未 `accept()`」の接続を非ブロッキング・有界に回収する。
///
/// `run_until` の `Raced::Rebind` 分岐では listener 差し替えの**前**に呼ばれ、回収した接続は
/// 旧世代として grace 付き drain の対象に合流する（`docs/design/rebind.md` 7 節）。
/// 最終 shutdown では `Coordinator::shutdown` から呼ばれ、現行世代として共通の grace 期限に従う。
/// どちらも `Coordinator::serve_backlog` を通る。
///
/// # 有界性（DoS 対策）
///
/// 一切待たず、以下のいずれかで直ちに打ち切る:
/// - `max`（[`BACKLOG_DRAIN_LIMIT`]）件に達した
/// - `connection_limit` の permit が枯渇した（`try_acquire_owned` 失敗。同時接続数上限を迂回しない
///   フェイルクローズ。滞留分は drain されず RST を受ける）
/// - backlog が空、または accept がエラーを返した（unix の空判定は [`accept_bypassing_readiness`]）
///
/// `Pending` 観測時の waker 登録は、直後に呼び出し元が `listener` を drop するため無害。
pub(crate) async fn drain_listener_backlog(
    listener: &TcpListener,
    connection_limit: &Arc<Semaphore>,
    max: usize,
    diagnostics: &dyn crate::diagnostics::Diagnostics,
) -> Vec<(TcpStream, SocketAddr, OwnedSemaphorePermit)> {
    let mut drained = Vec::new();
    // readiness を介さず accept するための複製 fd（`Pending` を見たときだけ 1 回作る）。
    #[cfg(unix)]
    let mut bypass: Option<std::net::TcpListener> = None;
    for _ in 0..max {
        // permit ゲートを迂回しない（fail-closed）。枯渇したら残りは
        // 従来どおり旧 listener の drop と共に破棄される。
        let Ok(permit) = Arc::clone(connection_limit).try_acquire_owned() else {
            break;
        };
        let accepted = match std::future::poll_fn(|cx| Poll::Ready(listener.poll_accept(cx))).await
        {
            Poll::Ready(Ok(pair)) => Some(pair),
            #[cfg(unix)]
            Poll::Pending => accept_bypassing_readiness(listener, &mut bypass),
            // 非 unix の Pending は backlog 空とみなす。Err（ECONNABORTED 等）も打ち切る。
            _ => None,
        };
        // 打ち切り時の `permit` はスコープアウトで自動解放される。
        let Some((stream, peer_addr)) = accepted else {
            break;
        };
        // 旧世代の接続にも主 accept ループと同じ TCP_NODELAY 契約を適用する。
        configure_accepted_stream(&stream, diagnostics);
        drained.push((stream, peer_addr, permit));
    }
    drained
}

/// tokio の readiness を介さず、`listener` の accept キューから非ブロッキングに 1 件取り出す。
/// readiness がキューへの到着より遅れて反映され、`poll_accept` が `Pending` を返す場合があるため。
///
/// - 前提: `poll_accept` が `Pending` を返した直後に呼ぶ。`bypass` は呼び出し側の 1 回の drain
///   の間だけ保持する（初回呼び出しで `listener` の fd を複製して入れる）
/// - 戻り値: 取り出せた接続。キューが空（`WouldBlock`）・fd 複製や設定の失敗・accept のエラー
///   はすべて `None`（呼び出し側は打ち切る、fail-closed）。待つことは一切しない
#[cfg(unix)]
fn accept_bypassing_readiness(
    listener: &TcpListener,
    bypass: &mut Option<std::net::TcpListener>,
) -> Option<(TcpStream, SocketAddr)> {
    use std::os::fd::AsFd as _;
    if bypass.is_none() {
        let dup = std::net::TcpListener::from(listener.as_fd().try_clone_to_owned().ok()?);
        // O_NONBLOCK は複製元と共有されるが、ブロッキングだとワーカを止めるため明示する。
        dup.set_nonblocking(true).ok()?;
        *bypass = Some(dup);
    }
    let (std_stream, peer_addr) = bypass.as_ref()?.accept().ok()?;
    // Linux の accept(2) は O_NONBLOCK を引き継がない。tokio へ渡す前に必ず立てる。
    std_stream.set_nonblocking(true).ok()?;
    let stream = TcpStream::from_std(std_stream).ok()?;
    Some((stream, peer_addr))
}

/// accept 直後のソケットへ `fandhe_backend_http::socket::configure_stream`
/// （TCP_NODELAY 有効化）を適用する。
///
/// コアの接続受理経路 2 箇所（[`BoundServer::run_until`] の主 accept ループ・
/// rebind 時の旧 listener backlog 回収 [`drain_listener_backlog`]）双方から
/// 呼ばれ、「accept したソケット全件」へ漏れなく適用する契約とする。
///
/// TCP_NODELAY はレイテンシ最適化であり、正当性・認可・入力検証のいずれにも
/// 関与しない。設定失敗時は該当接続を拒否せずログのみ残して処理を継続する
/// フェイルオープン方針を採る（`.claude/rules/security.md` の「安全性に関わる
/// 判定はフェイルクローズ、最適化はフェイルオープン」に整合。既存の同時接続数
/// 上限・accept エラーバックオフは本関数の影響を受けない）。
fn configure_accepted_stream(
    stream: &TcpStream,
    diagnostics: &dyn crate::diagnostics::Diagnostics,
) {
    if let Err(err) = fandhe_backend_http::socket::configure_stream(stream) {
        crate::diagnostics::emit(
            diagnostics,
            crate::diagnostics::DiagnosticEvent::TcpNodelayFailed { error: &err },
        );
    }
}

impl BoundServer {
    /// バインドしたローカルアドレスを返す。`0` ポート指定時の実ポート確認に使う。
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// 稼働中の [`BoundServer::run_until`] へ listener 差し替え（rebind）を
    /// 指示するための [`RebindHandle`] を返す。
    ///
    /// `run_until`（または `run`）を呼ぶ**前**に呼び出す契約。初回呼び出しで
    /// 容量 1 の `mpsc` チャネルを遅延生成し（本メソッドを一度も呼ばなければ
    /// チャネルは作られない、pay-for-what-you-use）、2 回目以降は既存の
    /// 送信側を `clone` して返すだけで済む（`RebindHandle` 自体も `Clone`
    /// 可能なため、複数箇所へ配りたい場合は返り値を `clone` する方が簡潔）。
    ///
    /// # Examples
    /// ```no_run
    /// # #[tokio::main]
    /// # async fn main() -> std::io::Result<()> {
    /// use fandhe_backend_core::Server;
    ///
    /// let mut bound = Server::new().bind("127.0.0.1:0").await?;
    /// let rebind = bound.rebind_handle();
    /// tokio::spawn(bound.run());
    /// let _new_addr = rebind.rebind("127.0.0.1:0").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn rebind_handle(&mut self) -> RebindHandle {
        if let Some(handle) = &self.rebind {
            return handle.clone();
        }
        // 容量 1: `RebindHandle::rebind` は listener を bind 済みの状態で
        // 1 コマンドを送るだけであり、`run_until` 側がそれを処理するまで
        // 次のコマンドを受け付ける必要はない（DoS 耐性、コマンド滞留を
        // 有界化する。`.claude/rules/security.md` のリソース枯渇対策）。
        let (tx, rx) = mpsc::channel(1);
        self.rebind_rx = Some(rx);
        let handle = RebindHandle {
            tx,
            backlog: self.server.listen_backlog,
            started: Arc::new(AtomicBool::new(false)),
        };
        self.rebind.insert(handle).clone()
    }

    /// accept ループを回し、コネクションごとに [`handle_connection`] を spawn する。
    /// シャットダウン手段を持たない（`std::future::pending` を shutdown Future
    /// として渡すだけの）[`BoundServer::run_until`] の薄いラッパー。accept エラー処理・
    /// 同時接続数上限の詳細は [`BoundServer::run_until`] の doc を参照。
    ///
    /// 呼び出した時点で「開始」とみなす（開始前の `rebind` は `Err`）。
    pub fn run(self) -> impl Future<Output = io::Result<()>> {
        self.run_until(std::future::pending::<()>())
    }

    /// `shutdown` Future が完了するまで accept ループを回し、その後 graceful shutdown
    /// シーケンスを実行する。
    ///
    /// 各コネクションは独立した tokio タスクで処理され、1 接続の停滞が他接続をブロックしない。
    /// 同時接続数は `connection_limit` セマフォで上限を強制する。上限に達している間は `accept`
    /// を呼ばずに待機し、あふれた接続は listen backlog に滞留して、尽きれば OS 側で拒否される
    /// （`DEFAULT_MAX_CONNECTIONS` の doc を参照）。
    ///
    /// # accept エラーの扱い（可用性）
    ///
    /// `listener.accept()` のエラー（`ECONNABORTED`・`EMFILE`/`ENFILE` 等）の大半はリスナーの
    /// 破損ではなく一過性のため、`run_until` を終了させず `ACCEPT_ERROR_BACKOFF` だけ待って
    /// 再試行する（`.claude/rules/security.md` の可用性・リソース枯渇観点）。戻り値が
    /// `io::Result` なのは API 安定性のためで、現状は `Err` を返さず `shutdown` 完了後に
    /// 必ず `Ok(())` で戻る。
    ///
    /// # graceful shutdown シーケンス
    ///
    /// `shutdown` が完了すると、以下の順序で処理する:
    ///
    /// 1. **accept 停止**: shutdown フラグを立て、リスニングソケットを `drop` する（以降の新規接続は
    ///    OS レベルで拒否される）。フラグは keep-alive 判定にも伝わり、処理中のリクエストは
    ///    完走させつつ、以後は `Connection: close` で早期に閉じる。フラグ受信後に到着した
    ///    `UpgradeHandler` マッチのリクエストは Upgrade へ委譲せず 503 で拒否する
    /// 2. **in-flight 完了待ち**: [`Server::shutdown_grace_period`]（既定
    ///    `DEFAULT_SHUTDOWN_GRACE_PERIOD` = 30 秒）を上限に、`connection_limit` の全 permit
    ///    （`permit_total` 個）の解放を待つ。WebSocket 委譲で専用タスクへ move された permit も
    ///    同じセマフォで解放されるため WS セッションも待てる（`crate::plugin::try_handle_upgrade`
    ///    の doc「permit の契約」を参照）
    /// 3. **上限超過時は強制クローズ**: 解放されなければ残存タスクを `JoinSet::shutdown` で abort し
    ///    （ハング防止のフェイルクローズ）、[`Server::diagnostics`] のシンクへ
    ///    `DiagnosticEvent::ShutdownGraceExceeded` を通知する（既定は stderr への警告 1 行）。
    ///    通知の完了は最大 200ms だけ待ち、超えると待たずに返る（届く前にプロセスが終了すると
    ///    失われうる）
    ///
    /// どちらの経路でも `Server::shutdown_grace_period` + ε 以内に必ず `Ok(())` で戻る。
    /// `run_until` の `Future` が呼び出し側の `tokio::select!` 等で外部キャンセルされても、
    /// `crate::workers::CancelSafeJoinSet`（型 doc を参照）により in-flight 接続は abort されず独立タスクとして完走する。
    ///
    /// # 稼働中の再バインド（`rebind`）
    ///
    /// [`BoundServer::rebind_handle`] を `run_until` 呼び出し前に取得すると、accept ループを止めずに
    /// listening アドレスを差し替えられる（設計は `docs/design/rebind.md`）。rebind コマンドは
    /// shutdown > rebind > accept の優先順位で受理され、旧世代の `shutdown_flag` を `true` にし、
    /// accept backlog の滞留分を有界（`BACKLOG_DRAIN_LIMIT` 件・`connection_limit` の permit
    /// ゲート内）に回収して旧世代としてサーブしたうえで listener を差し替える。旧世代のタスク一式は
    /// 背景タスクで `Server::shutdown_grace_period` を上限に drain する（超過分は強制クローズ。
    /// `run_until` はブロックしない）。bind 失敗は `run_until` の状態に影響しない
    /// （fail-closed、`RebindHandle::rebind` の doc を参照）。
    ///
    /// # idle keep-alive 接続の扱い（公開契約、イシュー #518）
    ///
    /// drain（最終 graceful shutdown・上記「稼働中の再バインド」の旧世代 drain とも同一機構）開始時点で
    /// リクエスト待ちの idle keep-alive 接続について、以下 (a)〜(d) を**公開契約**
    /// （[`docs/design/versioning-policy.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/versioning-policy.md)
    /// の破壊的変更手続きの対象）として保証する:
    ///
    /// - **(a) 即座には閉じない**: drain 開始を理由に idle 接続を強制クローズしない
    ///   （`shutdown_flag` を立てるのみで、read 待ち自体は中断しない）
    /// - **(b) grace 期限内に完了する範囲で後続リクエストを受理・完走する**: 保証されるのは
    ///   「到着」ではなく「到着かつ grace 期限内の完了」。処理が grace 期限をまたぐ場合は (d) の
    ///   強制クローズが優先し、処理途中でも abort されうる。期限内に完了した応答には
    ///   `Connection: close` が付き、その接続で drain 後に処理する後続リクエストは最大 1 件。
    ///   `read_timeout` / `body_read_timeout` / `max_connection_lifetime` / `max_requests_per_connection` /
    ///   [`RequestGate`] 拒否等の既存上限は drain 中も適用される
    /// - **(c) Upgrade は例外**: `UpgradeHandler` がマッチするリクエストは「既知の限界」節のとおり
    ///   503 で拒否する
    /// - **(d) 有界クローズのフェイルセーフは不変**: 後続リクエストが来ない場合も、read タイムアウト
    ///   または [`Server::shutdown_grace_period`] 超過の強制クローズにより grace + ε 以内に必ず閉じる
    ///
    /// 後続リクエストが来ない場合に閉じる具体的なタイミング（read タイムアウトか強制クローズか）と、
    /// shutdown 発火から各タスクへ `shutdown_flag` が可視化されるまでの遅延窓は実装詳細で、保証しない。
    /// idle 接続の即時中断（`tokio::sync::Notify` 等）は未実装で（`docs/design/graceful-shutdown.md`
    /// 8 節でスコープ外）、将来実装する場合は (a)(b) を変更する破壊的変更として扱う（同 7.2 節）。
    ///
    /// # TCP_NODELAY
    ///
    /// accept した全ソケット（主 accept ループと rebind backlog 回収 `drain_listener_backlog`）に
    /// `configure_accepted_stream` 経由で TCP_NODELAY を有効化し、Nagle による ACK 待ち遅延
    /// （特に [`Handler::handle_streaming`] の多段 write）を避ける。設定失敗はフェイルオープン
    /// （ログのみ・接続は継続。安全性判定はフェイルクローズ・最適化はフェイルオープン、
    /// `.claude/rules/security.md`）。
    ///
    /// # 既知の限界
    ///
    /// 503 拒否は shutdown_flag 受信「後」に到着した Upgrade にのみ適用される。受信前に Upgrade へ
    /// 委譲済みの WebSocket 専用タスクは `JoinSet` の外にあるため、grace 超過時の強制 abort 対象に
    /// ならない（in-flight 完了待ちは permit 回収のタイムアウトなので、`run_until` 自体は
    /// grace + ε 以内に必ず戻る）。`Coordinator::shutdown` が `shutdown_flag` を立てた直後に世代キャンセル
    /// （`crate::plugin::GenerationCancel::fire`）を発火して委譲済みタスクへ伝播し、
    /// `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` は close code 1001 Going Away の正常終端
    /// （`WebSocketConfig::close_grace`、既定 10 秒が上限）を行う。応答しないクライアントのタスクは
    /// detached で残ることがあるが、`run_until` の復帰には影響しない（`crate::plugin::try_handle_upgrade`
    /// の doc「世代キャンセルシグナル」・`docs/design/ws-cancellation-propagation.md`・
    /// `crates/core/tests/ws_cancellation.rs` を参照）。
    ///
    /// # 実行スレッド
    ///
    /// accept・rebind・最終 drain のループは `tokio::spawn` した worker タスクで回る
    /// （multi_thread ランタイムなら `#[tokio::main]` の本体で直接 await しても worker で回る。
    /// current_thread ランタイムでは spawn したタスクも呼び出しスレッドで動く）。
    /// `shutdown` は呼び出し側 Future で poll し、完了をタスクへ中継する。利用者側での
    /// spawn は不要だが害もない。ループは別タスクになるため、呼び出し側の文脈（`task_local!` の
    /// `scope`、`tracing` の `Instrument` span）は accept ループへ引き継がれず、そこから呼ばれる
    /// 診断シンクは参照できない（未設定の `task_local` の `with` は panic する）。
    /// task_local・span に頼るシンクは構築時に値を捕捉すること。
    /// 外部キャンセル時はタスクを abort するため、listener が閉じるのはランタイムが abort を
    /// 処理した時点（非同期）になる。
    /// 設計は `docs/design/accept-loop-on-worker.md`。
    pub fn run_until<F>(self, shutdown: F) -> impl Future<Output = io::Result<()>>
    where
        F: Future<Output = ()>,
    {
        // 呼び出した時点（await 前）を開始とし、`RebindHandle::rebind` を受け付ける。
        self.mark_run_started();
        async move {
            run_on_worker_with_shutdown(shutdown, |stop| {
                self.run_loop_with(
                    async move {
                        // 送信側の drop は shutdown ではない（外部キャンセルは abort で止める）。
                        if stop.await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    },
                    SingleWorker::new(),
                )
            })
            .await
        }
    }

    /// `rebind` を受け付ける状態にする（冪等）。
    pub(crate) fn mark_run_started(&self) {
        if let Some(handle) = &self.rebind {
            handle.started.store(true, Ordering::Release);
        }
    }

    /// per-core の入口が使う読み取り口（`crate::per_core`）。
    #[cfg(feature = "unstable-per-core")]
    pub(crate) fn permit_total(&self) -> u32 {
        self.permit_total
    }

    /// per-core の入口が診断シンクを引くための読み取り口。
    #[cfg(feature = "unstable-per-core")]
    pub(crate) fn server(&self) -> &Arc<Server> {
        &self.server
    }

    /// `run_until` の本体。ワーカ集合 `workers` を差し替えられる。
    /// 所有値だけを持つため（`F` が `Send` なら）`tokio::spawn` できる。
    pub(crate) async fn run_loop_with<F, W>(self, shutdown: F, workers: W) -> io::Result<()>
    where
        F: Future<Output = ()>,
        W: WorkerSet,
    {
        self.mark_run_started();
        let BoundServer {
            mut listener,
            server,
            connection_limit,
            permit_total,
            shutdown_flag,
            // `rebind`（送信側）は使わない: 送信側は `RebindHandle` 経由で
            // 呼び出し元が保持しており、`run_until` 側は受信側だけを消費する。
            rebind: _,
            mut rebind_rx,
        } = self;

        let mut shutdown = std::pin::pin!(shutdown);
        // 世代（shutdown フラグ・キャンセル発火源・タスク集合）・`SessionDrain`・grace 付き
        // shutdown は協調層が持つ（`crate::workers`、`docs/design/worker-set-coordination.md`）。
        // ここは acceptor（accept・rebind の受理と listener の保持）だけを担う。
        let session_drain = crate::plugin::SessionDrain::new(&server);
        let mut coordinator = Coordinator::new(
            Arc::clone(&server),
            Arc::clone(&connection_limit),
            permit_total,
            shutdown_flag,
            session_drain,
            workers,
        );

        let mut failed_worker: Option<usize> = None;
        let mut backlog = ShutdownBacklog::Serve;
        loop {
            // 完了済みタスクを反復のたびに全件回収する。
            coordinator.reap();

            // セマフォが閉じられることはない（`close()` を呼ぶ経路がない）ため
            // `acquire_owned` は必ず成功する。accept 側の Future は
            // 「permit 取得 → accept」を 1 つの Future にまとめる。shutdown・
            // rebind のどちらかが先に完了してこの Future が drop されても、
            // 取得済み permit は自動解放されるだけで接続を取りこぼさない
            // （cancel-safe）。
            let connection_limit_for_accept = Arc::clone(&connection_limit);
            let accept_fut = async {
                let permit = connection_limit_for_accept
                    .acquire_owned()
                    .await
                    .expect("connection_limit semaphore is never closed");
                match listener.accept().await {
                    // `peer_addr` は `GateContext` 経由で `RequestGate::check` へ伝搬する。
                    Ok((stream, peer_addr)) => {
                        // 主 accept 経路（`configure_accepted_stream` の doc を参照）。
                        configure_accepted_stream(&stream, &*server.diagnostics);
                        Some((stream, peer_addr, permit))
                    }
                    Err(err) => {
                        on_accept_error(&err, permit, &*server.diagnostics).await;
                        None
                    }
                }
            };

            let raced = race_shutdown_or_accept(
                shutdown.as_mut(),
                |cx| coordinator.poll_worker_failure(cx),
                rebind_rx.as_mut(),
                accept_fut,
            )
            .await;
            match raced {
                Raced::WorkerFailed(failure) => {
                    // fail-fast: 新規受理を止め、共通の shutdown 手順（grace 内で in-flight を
                    // 完走させ、超過分は強制クローズ）で全ワーカを止めて `Err` を返す。
                    report_worker_stopped(&*server.diagnostics, failure.worker);
                    drop(rebind_rx.take());
                    failed_worker = Some(failure.worker);
                    backlog = ShutdownBacklog::Discard;
                    break;
                }
                Raced::Shutdown => {
                    // shutdown 確定時点で rebind チャネルを即座に閉じる（grace drain 開始前）。
                    // 握ったままだと以降の `RebindHandle::rebind` が最大
                    // `shutdown_grace_period` ブロックし、新 `TcpListener` もポートを保持し続ける。
                    // 閉じれば `send` は即失敗し、reply 待ちのコマンドも解消して新 listener が
                    // drop される。
                    drop(rebind_rx.take());
                    break;
                }
                Raced::Rebind(RebindCommand {
                    listener: new_listener,
                    reply,
                }) => {
                    // 世代別 drain（`docs/design/rebind.md`）。
                    // 1. 旧世代フラグを立て、keep-alive 接続を早期クローズ側へ倒す。
                    coordinator.mark_generation_closing();
                    // 1.5. 旧 listener を drop する前に accept backlog を有界 drain し、
                    // 旧世代接続としてサーブする（`drain_listener_backlog` の doc を参照）。
                    coordinator.serve_backlog(&listener).await;
                    // 2. listener を差し替える。以降の accept は新アドレスのみ。
                    listener = new_listener;
                    // 3〜4. 旧世代を切り離して背景 drain へ渡し、新世代へ替える。
                    coordinator.rotate_generation();
                    // 差し替え完了を通知する。`reply_rx` が drop 済みでも送信失敗は無視してよい。
                    let _ = reply.send(());
                    continue;
                }
                Raced::Completed(None) => continue,
                Raced::Completed(Some((stream, peer_addr, permit))) => {
                    coordinator.dispatch(stream, peer_addr, permit);
                }
            }
        }

        let stopped_during_shutdown = coordinator.shutdown(listener, backlog).await;
        match (failed_worker, stopped_during_shutdown) {
            (None, None) => Ok(()),
            (Some(worker), _) => Err(worker_stopped_error(worker)),
            (None, Some(worker)) => {
                // shutdown の手順の途中で起きた停止。握りつぶさず通知して `Err` にする。
                report_worker_stopped(&*server.diagnostics, worker);
                Err(worker_stopped_error(worker))
            }
        }
    }
}

/// 診断 `PerCoreWorkerStopped` を出す（`unstable-per-core` 無効時は何もしない）。
fn report_worker_stopped(diagnostics: &dyn crate::diagnostics::Diagnostics, worker: usize) {
    #[cfg(feature = "unstable-per-core")]
    crate::diagnostics::emit(
        diagnostics,
        crate::diagnostics::DiagnosticEvent::PerCoreWorkerStopped { worker },
    );
    #[cfg(not(feature = "unstable-per-core"))]
    let _ = (diagnostics, worker);
}

fn worker_stopped_error(worker: usize) -> io::Error {
    io::Error::other(format!(
        "per-core ワーカ {worker} が停止したため全ワーカを停止しました"
    ))
}

/// accept 失敗の後始末。permit を戻し、`AcceptFailed` を通知し、`ACCEPT_ERROR_BACKOFF` だけ
/// 待つ（この順序と値は既定経路・per-core で共通）。
async fn on_accept_error(
    err: &io::Error,
    permit: OwnedSemaphorePermit,
    diagnostics: &dyn crate::diagnostics::Diagnostics,
) {
    // permit はここで解放され、次のループ先頭で再取得される。
    drop(permit);
    crate::diagnostics::emit(
        diagnostics,
        crate::diagnostics::DiagnosticEvent::AcceptFailed { error: err },
    );
    tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
}

/// drop 時にタスクを abort する `JoinHandle` のラッパー。
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// `make(stop)` が返すループを tokio worker タスクで回し、`shutdown` 完了を `stop` へ中継する。
/// - 前提: tokio ランタイム上で呼ぶ。`shutdown` は呼び出し側で poll する（`Send`/`'static` 不要）
/// - 戻り値: ループの結果。panic は呼び出し側へ再送出し、cancel は `io::Error` にする
/// - 外側の Future が drop されたらタスクを abort する
async fn run_on_worker_with_shutdown<F, M, Fut>(shutdown: F, make: M) -> io::Result<()>
where
    F: Future<Output = ()>,
    M: FnOnce(oneshot::Receiver<()>) -> Fut,
    Fut: Future<Output = io::Result<()>> + Send + 'static,
{
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let mut handle = AbortOnDrop(tokio::spawn(make(stop_rx)));
    let mut stop_tx = Some(stop_tx);
    let mut shutdown = std::pin::pin!(shutdown);
    let joined = std::future::poll_fn(|cx| {
        if stop_tx.is_some()
            && shutdown.as_mut().poll(cx).is_ready()
            && let Some(tx) = stop_tx.take()
        {
            let _ = tx.send(());
        }
        Pin::new(&mut handle.0).poll(cx)
    })
    .await;
    match joined {
        Ok(result) => result,
        Err(err) if err.is_panic() => std::panic::resume_unwind(err.into_panic()),
        Err(err) => Err(io::Error::other(format!(
            "accept ループが中断されました: {err}"
        ))),
    }
}

/// 1 コネクション分の keep-alive ループ本体。
///
/// `S` を [`AsyncRead`] + [`AsyncWrite`] にジェネリック化しているのは、実ソケット
/// （[`TcpStream`]）だけでなく `tokio::io::duplex` によるソケット不要の統合テストを
/// 可能にするため（`.claude/rules/coding-rust.md`）。
///
/// 接続単位で読み取りバッファ `buf` を 1 本だけ確保し、`fandhe_backend_http::connection`
/// のパイプライン契約（未消費の残余バイトを `buf` に残す）に従って繰り返し `read_request` を呼ぶ。
/// 本関数の中に `#[cfg(feature = "...")]` を一切持たない（本モジュール冒頭の doc を参照）。
///
/// `permit` を持たない薄いラッパー（`handle_connection_with_permit`（`pub(crate)`）に `None` を
/// 渡すだけ）。実接続（[`BoundServer::run_until`]）は `permit` を伴う内部版を直接呼ぶ。
/// graceful shutdown のシグナルも `run_until` 経由でしか発生しないため、本関数は常に `false`
/// のフラグを渡す。
///
/// `stream` は書き込みを溜めてもよい（TLS やバッファつきのラッパーなど）。応答ごとに、ストリーミング応答では
/// ヘッドとチャンクごとに flush する。flush が終わらなければ、応答の送信と同じ期限で接続を閉じる。
///
/// 非ソケット経路のため、[`GateContext::peer_addr`] と（`websocket` feature 有効時の）
/// `WsOpenContext::peer_addr` は常に `None` になる。実 peer address を注入したい呼び出し元は
/// [`handle_connection_with_peer_addr`] を使う。
pub async fn handle_connection<S>(server: &Server, stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    // `BoundServer::run_until` を経由しない呼び出し（直接統合テスト等）は
    // シャットダウン対象にならないため、常に `false` のローカルフラグを渡す。
    let no_shutdown = Arc::new(AtomicBool::new(false));
    // 世代の概念がない直接呼び出し経路のため、発火しないキャンセルハンドル
    // を渡す（`crate::plugin::UpgradeCancel` の doc を参照）。
    handle_connection_with_permit(
        server,
        stream,
        None,
        &no_shutdown,
        None,
        crate::plugin::UpgradeCancel::disabled(),
    )
    .await;
}

/// [`handle_connection`] に実 peer address を注入できる版。
///
/// カスタム accept ループ・`tokio::io::duplex` 以外の非標準ソケット経路から
/// [`RequestGate::check`] へ実 peer address を伝搬させたい呼び出し元向けの
/// 公開 API。`BoundServer::run_until` が内部で呼ぶ経路（実 TCP accept）とは
/// 独立しており、両者は同じ `handle_connection_with_permit` に収斂する。
/// `websocket` feature 有効時、`peer_addr` は Upgrade 委譲が確定した接続の
/// `WsOpenContext::peer_addr` へも同時に伝搬する。`stream` の flush の扱いも [`handle_connection`] と同じ。
///
/// # Examples
///
/// ```no_run
/// # async fn example() -> std::io::Result<()> {
/// use fandhe_backend_core::{Server, handle_connection_with_peer_addr};
/// use tokio::net::TcpListener;
///
/// let server = Server::new();
/// let listener = TcpListener::bind("127.0.0.1:0").await?;
/// let (stream, peer_addr) = listener.accept().await?;
/// handle_connection_with_peer_addr(&server, stream, peer_addr).await;
/// # Ok(())
/// # }
/// ```
pub async fn handle_connection_with_peer_addr<S>(
    server: &Server,
    stream: S,
    peer_addr: std::net::SocketAddr,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let no_shutdown = Arc::new(AtomicBool::new(false));
    // 世代の概念がない直接呼び出し経路のため、発火しないキャンセルハンドル
    // を渡す（`crate::plugin::UpgradeCancel` の doc を参照）。
    handle_connection_with_permit(
        server,
        stream,
        None,
        &no_shutdown,
        Some(peer_addr),
        crate::plugin::UpgradeCancel::disabled(),
    )
    .await;
}

/// [`handle_connection`] の内部実装（`pub(crate)`）。
///
/// - `permit`: [`BoundServer::run_until`] が保持する同時接続数上限の `OwnedSemaphorePermit`
///   （`.claude/rules/security.md` のリソース枯渇 DoS 対策）。関数が戻る時点でスコープを抜けて
///   drop され、`Some` なら解放される。WebSocket 委譲が確定した場合は
///   `crate::plugin::try_handle_upgrade` が `permit.take()` でセッション専用タスクへ move し、
///   この関数側は `None` のまま戻る。長時間の WS セッションも `max_connections` から漏れない
///   （同関数 doc の「permit の契約」を参照）
/// - `shutdown_flag`: [`BoundServer::run_until`] の graceful shutdown シグナル。`true` の間は
///   keep-alive 判定を早期クローズ側へ倒すが、**処理中のリクエストへの応答は必ず完走させる**
///   （次リクエストへ進むかの判定にのみ関与し、処理中のリクエストは中断しない）
/// - `peer_addr`: accept したソケットの実 peer address。接続中は不変のため、ループ先頭で 1 回だけ
///   [`GateContext`] を構築して `RequestGate::check` へ渡す。`websocket` feature 有効時は
///   Upgrade 委譲でも `crate::plugin::try_handle_upgrade` へ同じ値を渡す
///   （`WsOpenContext::peer_addr` から観測可能）
/// - `cancel`（[`crate::plugin::UpgradeCancel`]）: 接続が属する世代のキャンセルハンドル。
///   Upgrade 委譲が確定した場合のみ `try_handle_upgrade` へ渡す（WS 委譲タスクだけが対象、
///   `docs/design/ws-cancellation-propagation.md`）
pub(crate) async fn handle_connection_with_permit<S>(
    server: &Server,
    mut stream: S,
    mut permit: Option<OwnedSemaphorePermit>,
    shutdown_flag: &Arc<AtomicBool>,
    peer_addr: Option<std::net::SocketAddr>,
    cancel: crate::plugin::UpgradeCancel,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let gate_ctx = GateContext::new(peer_addr);
    let mut buf = RecvBuffer::new();
    // 接続単位で再利用する送信バッファ。keep-alive 接続の通常応答経路・gate 拒否経路
    // （下記 2 箇所）で、応答ごとの `Vec` 新規確保を接続の生存期間で 1 回に減らす
    // （`crate::send_buffer::SendBuffer` の doc を参照）。エラー応答・503・501 等の直後に
    // `return` する一発経路は効果が薄いため対象外で、`serialize_close_with_date` を使う。
    let mut send_buf = SendBuffer::new();
    // 接続の総生存期間・keep-alive 中の総リクエスト数を計測する（`.claude/rules/security.md`
    // のリソース枯渇観点。DEFAULT_READ_TIMEOUT の doc・Server::max_connection_lifetime /
    // max_requests_per_connection の doc を参照）。
    let conn = ConnScope {
        server,
        started_at: Instant::now(),
        shutdown_flag,
    };
    let mut requests_served: usize = 0;
    // 0 を指定しても最低 1 リクエストは処理してから閉じる
    // （Server::max_requests_per_connection の doc を参照）。
    let max_requests = server.max_requests_per_connection.max(1);

    // read タイムアウト用の `Sleep` を接続単位で 1 本だけ確保し、各反復で `reset()` して
    // deadline を更新する（per-request の構築・drop で tokio 共有タイマーホイールへの
    // 登録/解除が走ると、高 RPS・多接続下でロック競合源になるため）。初期 deadline は
    // ループ先頭で必ず reset するため仮値でよい。`Sleep` は `!Unpin` のため
    // `tokio::pin!` でスタック上に固定し、`Box::pin` の追加アロケーションを避ける。
    let sleep = tokio::time::sleep_until(tokio::time::Instant::now());
    tokio::pin!(sleep);

    loop {
        let mut slot = None;
        let read = read_next_request(
            &mut stream,
            sleep.as_mut(),
            &mut buf,
            &conn,
            requests_served > 0,
            &mut slot,
        );
        let request = match read.await {
            Ok(request) => request,
            Err(rejection) => {
                drop(buf);
                drop(send_buf);
                if let Some(rejection) = rejection {
                    reject_and_close(&mut stream, sleep.as_mut(), &conn, rejection).await;
                }
                return;
            }
        };

        requests_served += 1;

        let started_at = Instant::now();
        for middleware in &server.middlewares {
            middleware.on_request(&request.head);
        }

        // クライアントが keep-alive を要求していても、`Server::keep_alive(false)`
        // で無効化されている場合・総リクエスト数上限に達した場合・総生存期間
        // 上限に達した場合は `Connection: close` で応答し、この接続では次の
        // リクエストを待たない（Server::keep_alive / max_requests_per_connection /
        // max_connection_lifetime の doc を参照）。
        // graceful shutdown: シャットダウンシグナル受信後は
        // 処理中のリクエストを完走させつつ、応答へ `Connection: close` を
        // 付けてこの接続を閉じる（`handle_connection_with_permit` の doc・
        // `BoundServer::run_until` の doc「accept 停止」を参照）。
        let mut keep_alive = server.keep_alive_enabled
            && should_keep_alive(&request.head)
            && requests_served < max_requests
            && conn.may_continue();

        // RequestGate はルーティング・アップグレードより先に評価する
        // （フェイルクローズ、モジュール冒頭の doc を参照）。全て許可なら、続けて検査を待つ。
        // 検査の future は、登録があるときだけ確保する。接続 future を大きくしないため、ゲートの
        // 結果を待ちの間に持ち越さない（`match` で受けると待ちの間も残る）。
        if let Some(mut response) =
            if let Some(rejected) = first_rejection(&server.gates, &mut request.head, &gate_ctx) {
                Some(rejected)
            } else if server.async_checks.is_empty() {
                None
            } else {
                let rejected = Box::pin(crate::request_check::first_rejection(
                    &server.async_checks,
                    &mut request.head,
                    gate_ctx,
                    response_deadline(conn.started_at, server.max_connection_lifetime),
                    &mut keep_alive,
                    &*server.diagnostics,
                ))
                .await;
                // 待つ間に停止や生存期間の終わりが来ていれば、拒否の応答も `Connection: close` にする。
                keep_alive = keep_alive && conn.may_continue();
                rejected
            }
        {
            ensure_final(server, &mut response);
            // ゲート・検査の実装が組み立てた検証済み `Response` を、200〜999 以外を除きそのまま送出する
            // （イシュー #424）。`Content-Length` / `Connection` は
            // `serialize_into(keep_alive, ..)` がフレーミング管理の一元責務
            // として上書き決定するため、ゲート側の値を尊重する必要はない
            // （`Response::with_header` が両ヘッダ名を予約名として拒否済み）。
            // この経路はループ内で `continue` するため `send_buf`
            // （接続単位再利用、イシュー #584）の再利用対象。
            if write_response(
                &mut stream,
                sleep.as_mut(),
                conn.started_at,
                server.max_connection_lifetime,
                None,
                send_buf.serialize_response(
                    &request.head,
                    &response,
                    keep_alive,
                    Some(&crate::date::current()),
                ),
            )
            .await
            .is_err()
            {
                return;
            }
            // 応答送信完了後に縮小（次リクエストの read 待ちの間、大容量を
            // 抱えない。`RecvBuffer::shrink_if_oversized` と同一ポリシー）。
            send_buf.shrink_if_oversized();
            for middleware in &server.middlewares {
                middleware.on_response_with_status(
                    &request.head,
                    response.status,
                    started_at.elapsed(),
                );
            }
            if !keep_alive {
                close_gracefully(&mut stream, sleep.as_mut(), &conn, buf, send_buf).await;
                return;
            }
            continue;
        }
        // 認証ゲートがプリフライトとして免除した（＝認証されていない）要求は、プリフライトに
        // 応答する opt-in の受け口 `Handler::handle_exempt_preflight` だけへ渡す（なければ 403）。
        // 他の拡張点と `handle` は、ゲートを通った要求だけが届く前提で書かれているため飛ばす。
        let preflight_exempt = request.head.extensions().contains::<CorsPreflight>();

        if !preflight_exempt
            && server
                .upgrade_handlers
                .iter()
                .any(|handler| handler.matches(&request.head))
        {
            // graceful shutdown 後に Upgrade を許すと、その permit は
            // `crate::plugin::try_handle_upgrade` 内で JoinSet 外の
            // detached セッションタスクへ move され、grace force-close
            // （`BoundServer::run_until` の doc「上限超過時は強制クローズ」）
            // を過ぎても動き続けうる。shutdown 後の新規 Upgrade は 503 で
            // 明示的に拒否し、`Connection: close` で確実に閉じる。
            let shutting_down = shutdown_flag.load(Ordering::Relaxed);
            let drain = Drain::for_buffer(&buf);
            // どちらの道も、応答や委譲を待つ前に `buf` と `send_buf` を確保済み容量ごと解放する（Conditional Go 条件 (1)）。
            let (mut stream, status) = if shutting_down {
                // 委譲しないため、残りの入力は取り出さない。
                drop(buf);
                drop(send_buf);
                (stream, 503)
            } else {
                // 要求の後ろに届いていた入力（WebSocket の先行フレーム等）を失わないよう、解放の前に退避して委譲先へ渡す。
                let leftover = buf.unread().to_vec();
                drop(buf);
                drop(send_buf);
                match crate::plugin::try_handle_upgrade(
                    stream,
                    &request.head,
                    leftover,
                    server,
                    &mut permit,
                    cancel,
                    peer_addr,
                )
                .await
                {
                    // websocket feature 無効時、または `UpgradeHandler` が
                    // マッチしたのに対応する Upgrade 型プラグインが未登録の
                    // 場合、委譲先がない状態を黙って落とさず 501 で明示的に
                    // 拒否する（本モジュール冒頭の doc・
                    // `crate::plugin::try_handle_upgrade` の doc を参照）。
                    // on_response は「委譲時は呼ばない」契約のため呼ばない
                    // （この 501 応答は委譲失敗のフォールバックであり実処理の
                    // 完了ではないため）。結果として on_request は呼ばれるが
                    // 対になる on_response が呼ばれない非対称が生じる点は
                    // 意図的な仕様であり、Middleware 実装側は「on_request が
                    // 必ず on_response を伴う」と仮定しないこと。
                    Some(stream) => (stream, 501),
                    None => return,
                }
            };
            // 503・501 とも、書き終えたときだけ未読を読み捨ててから閉じる（RST で応答を失わないため）。
            // 手元の未読は読み取り済みなので読み直さない（501 では `try_handle_upgrade` に渡した `leftover` がその中で破棄される）。
            // 手元に未読があれば探り読みを省いてソケットに残る続きだけを読み、手元が空のときだけ探り読みで続きの有無を調べる。
            let rejection = Rejection::without_write_cap(status, drain);
            reject_and_close(&mut stream, sleep.as_mut(), &conn, rejection).await;
            return;
        }

        // ユーザー向けインターセプト拡張点（`Interceptor::intercept`、イシュー
        // #420）は `plugin::try_intercept` より先に評価する。利用者が
        // 登録済みプラグイン（plugin-static 等）の応答を先取りできるように
        // するためで、登録順に評価し最初の `Some` が勝つ（`crate::interceptor`
        // モジュール doc の評価順序を参照）。
        let intercepted = server
            .interceptors
            .iter()
            .filter(|_| !preflight_exempt)
            .find_map(|interceptor| interceptor.intercept(&request.head, &request.body));

        // パスインターセプト型プラグイン（TASK-2.1 / #18）は既定 Handler より
        // 先に評価する。`try_intercept` が `Some` を返した場合はプラグインが
        // 処理を完結させたことを意味し、既定 Handler は呼ばない
        // （モジュール冒頭の処理フロー doc・`crate::plugin::try_intercept` の
        // doc を参照）。ユーザー `Interceptor::intercept` が既に確定させた
        // 場合はここをスキップする。
        let intercepted = match intercepted {
            Some(response) => Some(response),
            None if preflight_exempt => None,
            None => crate::plugin::try_intercept(server, &request.head, &request.body).await,
        };

        // レスポンス側 chunked ストリーミング送信（イシュー #319）: `try_intercept` が
        // 委譲しなかった場合のみ、既定 `Handler` の `Handler::respond`（既定は opt-in 拡張点
        // `Handler::handle_streaming` → `handle`）を呼ぶ。ストリーミングを返した場合はこの
        // ループ反復の残り（レスポンス書き込み・`on_response` 呼び出し・
        // keep-alive 判定）を `write_streaming_response` に委ね、下の通常
        // 一括応答経路（`handler.handle`・`finalize_response`・
        // `response.serialize`）は使わない。`Interceptor::map_response`
        // （イシュー #420）は `write_streaming_response` 内でヘッド確定時に
        // 適用する（イシュー #434、`crate::interceptor` モジュール doc の
        // 「ストリーミング応答への適用」節を参照）。続けて
        // `crate::plugin::finalize_streaming_head` が CORS ヘッダを付け、HTTP/1.1 では
        // `crate::plugin::prepare_streaming_compression` がチャンク単位の圧縮を決める
        // （`docs/design/plugin-boundary.md` 5.9.7・5.10.6 節）。
        // `Handler::respond` は 1 回の呼び出しでストリーミングか通常の future かを決める（`Router` は
        // ルートの解決を 1 回で済ませる）。通常の future は下の一括応答経路で `.await` する。
        let mut buffered = None;
        let streaming = match &server.handler {
            Some(handler) if intercepted.is_none() && !preflight_exempt => {
                match handler.respond(&request.head, &request.body, &*server.diagnostics) {
                    HandlerResponse::Streaming(streaming) => Some(streaming),
                    HandlerResponse::Buffered(future) => {
                        buffered = Some(future);
                        None
                    }
                }
            }
            _ => None,
        };
        if let Some(streaming) = streaming {
            let keep_alive_after = write_streaming_response(
                DeadlineWriter::new(
                    &mut stream,
                    sleep.as_mut(),
                    conn.started_at,
                    server.max_connection_lifetime,
                    server.streaming_write_resets_on_progress,
                ),
                streaming,
                &request.head,
                keep_alive,
                &conn,
                &mut buf,
            )
            .await;
            // `on_response` は「応答が完走した場合にのみ呼ぶ」契約（通常応答経路の write_all
            // 失敗時と同じ）。`write_streaming_response` の `None`（タイムアウト・書き込みエラー・
            // producer 打ち切り）は応答未完走であり、タイムアウト・打ち切りを成功応答として
            // 観測させない（`crate::streaming` モジュール doc の「応答完全性」節と同じ fail-closed 方針）。
            match keep_alive_after {
                Some(StreamingCompletion {
                    keep_alive: keep_alive_after,
                    status,
                }) => {
                    for middleware in &server.middlewares {
                        middleware.on_response_with_status(
                            &request.head,
                            status,
                            started_at.elapsed(),
                        );
                    }
                    if keep_alive_after {
                        continue;
                    }
                    close_gracefully(&mut stream, sleep.as_mut(), &conn, buf, send_buf).await;
                    return;
                }
                None => return,
            }
        }

        let response = match intercepted {
            Some(response) => response,
            None if preflight_exempt => match server
                .handler
                .as_ref()
                .and_then(|handler| handler.handle_exempt_preflight(&request.head))
            {
                Some(response) => response.await,
                None => Response::empty(403),
            },
            None => match buffered {
                Some(future) => future.await,
                None => Response::empty(404),
            },
        };

        // ユーザー向けレスポンス改変拡張点（`Interceptor::map_response`、
        // イシュー #420）は `finalize_response`（CORS → 圧縮）より前に適用する。
        // CORS ヘッダ付与・gzip 圧縮は改変後の最終 body に対して行われるべき
        // ため（`crate::interceptor` モジュール doc を参照）。登録順に逐次
        // 適用し、`RequestGate` 拒否応答・パースエラー応答・Upgrade の 501・503
        // （本関数内の別の送出経路）は意図的に通さない（fail-closed、`finalize_response` と
        // 同一の設計判断）。
        let mut response = server
            .interceptors
            .iter()
            .fold(response, |acc, interceptor| {
                interceptor.map_response(&request.head, acc)
            });

        // 改変の結果も対象にするため `map_response` の後、500 にも CORS ヘッダを付けるため
        // `finalize_response` の前に判定する。
        ensure_final(server, &mut response);

        // レスポンス後処理型シーム（イシュー #305、CORS プラグイン）。
        // `Interceptor::intercept`・`try_intercept`・`Handler` のどれが応答を決めた場合でも
        // 同一の後処理を適用する（`crate::plugin::finalize_response` の doc を
        // 参照）。`RequestGate` 拒否応答・パースエラー応答・Upgrade の 501・503
        // （本関数内の別の送出経路）は意図的に通さない。
        crate::plugin::finalize_response(server, &request.head, &mut response).await;

        // 上の `keep_alive` は `on_request` 直後の経過時間で決まるため、`handle` が長引いて
        // `max_connection_lifetime` を超えても `true` のままになり得る。「生存期間超過時は
        // `Connection: close` を返す」契約（`Server::max_connection_lifetime` の doc）を守るため、
        // 送信直前に生存期間を再チェックする（`should_keep_alive` と `requests_served` の判定は
        // `handle` で変化しないため再評価不要）。
        //
        // `shutdown_flag` も同じ理由で再チェックする: `try_intercept` / `Handler::handle` の
        // 処理中に shutdown が入ると keep-alive を広告し続けるため、送信直前に再読み込みして
        // `Connection: close` へ倒す。
        let keep_alive = keep_alive && conn.may_continue();

        // 通常応答経路（イシュー #584）: 接続単位で保持する `send_buf` を
        // 再利用し、keep-alive 応答ごとの `Vec` 新規確保・`to_string()`
        // alloc（`Response::serialize_into` が手書き整数直列化で回避）を
        // なくす。`HEAD` の本文は、圧縮などで `GET` と同じヘッダを確定させた後の
        // ここで初めて落とす（`crate::send_buffer::omits_body`）。
        let date = crate::date::current();
        let wire = send_buf.serialize_response(&request.head, &response, keep_alive, Some(&date));
        let written = write_response(
            &mut stream,
            sleep.as_mut(),
            conn.started_at,
            server.max_connection_lifetime,
            None,
            wire,
        );
        if written.await.is_err() {
            return;
        }
        // 応答送信完了後に縮小（次リクエストの read 待ちの間、大容量を
        // 抱えない。`RecvBuffer::shrink_if_oversized` と同一ポリシー）。
        send_buf.shrink_if_oversized();
        for middleware in &server.middlewares {
            middleware.on_response_with_status(
                &request.head,
                response.status,
                started_at.elapsed(),
            );
        }

        if !keep_alive {
            close_gracefully(&mut stream, sleep.as_mut(), &conn, buf, send_buf).await;
            return;
        }
    }
}

/// 接続の寿命と停止の判断に使う、接続の間変わらない値。
///
/// 補助関数へは参照で渡す（値で渡すと、写しの分だけ接続 future が大きくなる）。
struct ConnScope<'a> {
    server: &'a Server,
    started_at: Instant,
    shutdown_flag: &'a AtomicBool,
}

impl ConnScope<'_> {
    /// 残り生存期間。過ぎていれば 0。
    fn remaining(&self) -> Duration {
        remaining_lifetime(self.started_at, self.server.max_connection_lifetime)
    }

    /// 次の要求を受けてよいか（生存期間内で、停止の合図がない）。
    /// 通常の応答で 2 回通るため、残り時間を引き算で求めずに経過時間のまま比べる。
    fn may_continue(&self) -> bool {
        self.started_at.elapsed() < self.server.max_connection_lifetime
            && !self.shutdown_flag.load(Ordering::Relaxed)
    }

    /// 読み捨ての時間の上限。`min(linger_timeout, read_timeout, 残り生存期間)`。
    fn linger_budget(&self) -> Duration {
        self.server
            .linger_timeout
            .min(self.server.read_timeout)
            .min(self.remaining())
    }
}

/// 要求を処理せずに返す、本文のないエラー応答と閉じ方。
struct Rejection {
    status: u16,
    /// `Some` なら、書き込みの期限を残り生存期間とは別にその時間までにする。
    write_cap: Option<Duration>,
    drain: Drain,
}

impl Rejection {
    /// 書き込みの期限を残り生存期間だけで決める応答。
    fn without_write_cap(status: u16, drain: Drain) -> Self {
        Self {
            status,
            write_cap: None,
            drain,
        }
    }

    /// 読み取りのエラーに返す応答。`None` なら応答を送らずに閉じる。
    fn for_error(err: &RequestError) -> Option<Self> {
        error_status(err).map(|status| Self::without_write_cap(status, Drain::Always))
    }

    /// 本文の期限切れに返す 408（`docs/design/body-read-timeout.md`）。
    ///
    /// 既定は枠を延ばさない（待たずに 1 回だけ書く・読み捨てなし）。猶予は本文の期限を設定したときだけ。
    fn body_timeout(server: &Server) -> Self {
        let (write_cap, drain) = match server.body_read_timeout {
            Some(_) => (TIMEOUT_RESPONSE_WRITE_CAP, Drain::Always),
            None => (Duration::ZERO, Drain::Skip),
        };
        Self {
            status: 408,
            write_cap: Some(write_cap),
            drain,
        }
    }
}

/// `fut` を待つ。`sleep` が先に鳴れば `None`。
///
/// `tokio::time::timeout` と同じく `fut` を先に poll し、Pending のときだけ `sleep` を poll する
/// （期限が 0 でも、すぐ終わる `fut` は終わる）。`tokio::select!` は使わず、コアの tokio feature 構成を増やさない。
///
/// 1 回の poll の中の順序は `crate::bounded_write` の待ち（`poll_until` を使う箇所）と同じだが、待つ前の扱いが違う。
/// こちらは期限を確かめずに `fut` を poll する。あちらの `DeadlineWriter` は、期限を過ぎていれば poll せずに終える。
///
/// tokio の協調予算が切れている間は `sleep` が鳴らない。予算を使い切り続けうる利用者の future には使わず、
/// `tokio::time::timeout_at` で待つ（`crate::request_check`）。コアの読み取りと切断は有界なので問題にならない。
pub(crate) fn before_timer<F: Future>(
    mut sleep: Pin<&mut tokio::time::Sleep>,
    mut fut: Pin<&mut F>,
) -> impl Future<Output = Option<F::Output>> {
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(output) = fut.as_mut().poll(cx) {
            return Poll::Ready(Some(output));
        }
        sleep.as_mut().poll(cx).map(|()| None)
    })
}

/// 次の要求を 1 つ、本文まで読む。`reused` は、この接続で既に要求を受けたか。
///
/// 読めた要求は `slot` に置いて返す（値で返すと、写しの分だけ通常の応答が遅くなる）。
/// `Err` は接続を閉じる。`Some` ならその応答を返してから、`None` なら何も送らずに閉じる。
async fn read_next_request<'r, S>(
    stream: &mut S,
    mut sleep: Pin<&mut tokio::time::Sleep>,
    buf: &mut RecvBuffer,
    conn: &ConnScope<'_>,
    reused: bool,
    slot: &'r mut Option<Request>,
) -> Result<&'r mut Request, Option<Rejection>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let server = conn.server;
    // read_timeout より短い間隔で送り続ける相手でも、総生存期間の上限を超えて permit を持ち続けない。
    let remaining = conn.remaining();
    if remaining.is_zero() {
        return Err(None);
    }
    // 1 回の読み取りの待ちで生存期間の上限を超えないよう、残り生存期間との短い方に丸める。
    // 前の要求の期限が残らないよう、読む前に必ず入れ直す。
    sleep
        .as_mut()
        .reset(deadline_after(server.read_timeout.min(remaining)));

    // opt-in 時のみ、待ったあとの最初のバイトで期限を 1 回取り直す（以後は延ばさない）。
    // 詳細は `Server::read_timeout_resets_at_first_byte` の doc 参照。
    if server.read_timeout_resets_at_first_byte && reused && buf.unread().is_empty() {
        let mut pended = false;
        let mut start = pin!(wait_for_request_start(stream, buf));
        let observed = pin!(std::future::poll_fn(|cx| {
            let polled = start.as_mut().poll(cx);
            pended |= polled.is_pending();
            polled
        }));
        // 期限切れ・I/O エラー・要求の前の EOF は、応答を送らず閉じる。
        if !matches!(before_timer(sleep.as_mut(), observed).await, Some(Ok(true))) {
            return Err(None);
        }
        if pended {
            sleep
                .as_mut()
                .reset(deadline_after(server.read_timeout.min(conn.remaining())));
        }
    }

    let head = match before_timer(sleep.as_mut(), pin!(read_request_head(stream, buf))).await {
        // 待機・ヘッドの期限切れと、要求の前の EOF: 応答を送らず閉じる。
        None | Some(Ok(None)) => return Err(None),
        Some(Err(err)) => return Err(Rejection::for_error(&err)),
        Some(Ok(Some(head))) => head,
    };

    // 本文の段階。期限はヘッドの完了から数え、届いたバイトでは延びない。
    // 本文なし・到着済みの本文は最初の poll で終わり、タイマーに触れない。
    let head_deadline = sleep.deadline();
    let progressed = AtomicBool::new(false);
    // `Expect: 100-continue`（RFC 9110 10.1.1）。本文が未着で、本文の長さの検査を通る
    // 要求にだけ、本文を読む前に 100 を 1 回返す。検査に落ちる要求は最終応答になる。
    let send_continue = buf.unread().is_empty()
        && expects_continue(&head)
        && matches!(
            body_length_with_limit(&head, server.max_body_bytes),
            Ok(BodyLength::Fixed(_) | BodyLength::Chunked)
        );
    let continue_done = AtomicBool::new(false);
    let body_result = {
        // 100 の書き込みも本文の期限の内側に置く（読まない相手で枠を延ばさない）。
        let mut body = pin!(async {
            if send_continue {
                stream
                    .write_all(CONTINUE_RESPONSE)
                    .await
                    .map_err(RequestError::Io)?;
                stream.flush().await.map_err(RequestError::Io)?;
                continue_done.store(true, Ordering::Relaxed);
            }
            let mut reader = ProgressReader::new(stream, &progressed);
            read_request_body(
                &mut reader,
                buf,
                &head,
                server.max_body_bytes,
                server.max_chunk_count,
            )
            .await
        });
        let mut body_deadline: Option<tokio::time::Instant> = None;
        std::future::poll_fn(|cx| {
            if let Poll::Ready(result) = body.as_mut().poll(cx) {
                return Poll::Ready(Some(result));
            }
            // 初回の Pending、または前回から 1 バイト以上進んだときだけ期限を更新する。
            let first = body_deadline.is_none();
            if first || progressed.swap(false, Ordering::Relaxed) {
                let remaining = conn.remaining();
                // 既定は、ヘッドの期限（待機・ヘッドの読み取りを数える `read_timeout`）をそのまま使う。
                let whole = *body_deadline.get_or_insert_with(|| match server.body_read_timeout {
                    Some(timeout) => deadline_after(timeout.min(remaining)),
                    None => head_deadline,
                });
                let idle = deadline_after(server.read_timeout.min(remaining));
                sleep.as_mut().reset(whole.min(idle));
                progressed.store(false, Ordering::Relaxed);
            }
            sleep.as_mut().poll(cx).map(|()| None)
        })
        .await
    };
    match body_result {
        Some(Ok(body)) => Ok(slot.insert(Request { head, body })),
        Some(Err(err)) => Err(Rejection::for_error(&err)),
        // 100 を書き終える前の期限切れ: 途中の 100 に 408 をつなげず、そのまま閉じる。
        None if send_continue && !continue_done.load(Ordering::Relaxed) => Err(None),
        None => Err(Some(Rejection::body_timeout(server))),
    }
}

/// [`write_streaming_response`] が正常終端時に運ぶ完了情報（内部専用型）。
///
/// `keep_alive` は呼び出し元がこの接続で次のリクエストを読みに行ってよいかを、
/// `status` はクライアントへ実際に送出した最終ステータスを表す。
struct StreamingCompletion {
    keep_alive: bool,
    status: u16,
}

/// [`Handler::handle_streaming`] が `Some` を返した場合のレスポンス書き込み専用経路。producer が
/// [`crate::streaming::BodyWriter`] 経由で送るチャンクを逐次ソケットへ書き出す。
///
/// - `map_response`: ヘッド確定時に `server.interceptors` を登録順に適用する。反映されるのは `status`・
///   `Content-Type`・追加ヘッダのみで body は破棄する（`crate::interceptor` モジュール doc の「ストリーミング応答への適用」節）
/// - HTTP/1.1: `crate::plugin::prepare_streaming_compression` で圧縮を確定させたのち、
///   `Transfer-Encoding: chunked` で書き出す（[`SendBuffer::frame_chunk`] / [`SendBuffer::frame_last_chunk`]）
/// - 200〜999 以外のステータス（[`ensure_final`] で空の 500 に変える）と 205: `Content-Length: 0` で送る。
///   チャンクは送らず、producer の送信は以後 `StreamClosed` になる。長さが決まるので、HTTP/1.0 でも
///   接続を保てる（RFC 9112 9.3）
/// - 本文を送らない応答（`HEAD` と、[`Response::omits_content`] が真のステータス。[`omits_body`]）: ヘッドだけで
///   完了とする。205 は上の項のとおり先に送る。チャンクは待たず、
///   受信側の drop により producer の送信は以後 `StreamClosed` になる
/// - HTTP/1.0（上の 2 項を除く）: フレーミングなしの生データを EOF（接続クローズ）で終端する。keep-alive は常に無効
/// - タイムアウト: `out` が持つ 1 つの期限を、全ての書き込みとチャンク待ち（[`StreamingResponse::recv`]）で
///   共有する。チャンクごとには延ばさない。期限は書き込みのたびに書き始める前に確かめ、HTTP/1.0 の終端でも確かめる。
///   1 回の待ちが `DEFAULT_WRITE_TIMEOUT` に達したとき（`out` の doc）も含め、超過・書き込みエラーは即クローズする
/// - 相手の切断: チャンクを待つ間、`buf` の未読が空なら読み取り側も見る。読み取りエラーはすぐ、EOF は
///   `PEER_CLOSED_GRACE` の間チャンクが来なければ打ち切る（`docs/design/streaming-peer-close.md`）。
///   届いたバイトは `buf` に残し、次の要求として読む。それが届いた後は、この応答の間は見ない
///
/// # 戻り値
///
/// - `Some(StreamingCompletion { keep_alive, status })`: 正常終端
///   （[`crate::streaming::BodyWriter::finish`]）。`keep_alive` は呼び出し元の判定・生存期間・
///   shutdown 状態がすべて継続を許す場合のみ `true`。`status` は実際に送出した最終ステータス
///   （[`Middleware::on_response_with_status`] へそのまま渡す）
/// - `None`: タイムアウト・書き込みエラー・相手の切断・producer が `finish` を呼ばず drop（打ち切り）。
///   追加の応答を送らず接続を即クローズする（応答完全性の fail-closed、`crate::streaming` の
///   モジュール doc を参照）
async fn write_streaming_response<S>(
    mut out: DeadlineWriter<'_, S>,
    mut streaming: StreamingResponse,
    head: &RequestHead,
    keep_alive: bool,
    conn: &ConnScope<'_>,
    buf: &mut RecvBuffer,
) -> Option<StreamingCompletion>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // 生存期間を過ぎていれば、ヘッドも送らずに閉じる（期限は残り生存期間そのもので、猶予を付けない）。
    if out.expired() {
        return None;
    }
    let server = conn.server;
    let mut watch = PeerWatch::new(buf);

    // ユーザー向け `Interceptor::map_response` をヘッド確定時に 1 回だけ登録順に適用する
    // （通常応答経路の `interceptors.iter().fold` と同じ）。続けて
    // `crate::plugin::finalize_streaming_head`（CORS ヘッダ付与のみ、圧縮は対象外）を適用する。
    //
    // 適用範囲はステータス・ヘッダのみ。body は producer が `BodyWriter` 経由で逐次供給し、
    // chunked framing は本関数が直接組み立てるため、返された `Response` の body は反映不能かつ
    // 反映してはならない（反映するとバックプレッシャ・応答完全性契約と両立せず、body 全体の
    // バッファリングが要る）。`serialize_chunked_head` / `serialize_streaming_head_http10` は
    // `debug_assert!(self.body.is_empty())` を持つため、直列化前に必ずクリアする
    // （`crate::interceptor` モジュール doc・`docs/design/interceptor-extension-point.md`）。
    // `StreamingResponse::with_header` のヘッダは `map_response` の前に入る（status は同期し直す）。
    let mut head_response =
        std::mem::replace(&mut streaming.head, Response::empty(streaming.status));
    head_response.status = streaming.status;
    if let Some(content_type) = streaming.content_type {
        head_response = head_response.with_content_type(content_type);
    }
    head_response = server
        .interceptors
        .iter()
        .fold(head_response, |acc, interceptor| {
            interceptor.map_response(head, acc)
        });
    let replaced = ensure_final(server, &mut head_response);

    // レスポンス後処理型シーム（`crate::plugin::finalize_streaming_head`、
    // イシュー #451）を `map_response` の直後・body クリアの前に適用する。
    // 通常応答経路の順序（`map_response` → `finalize_response`）と一致させ、
    // CORS ヘッダ付与は利用者インターセプタによる改変後の最終ヘッドに対して
    // 行う。CORS はステータス・body に触れないヘッダのみの後処理のため、
    // 直後の `is_bodyless_status` 判定・`debug_assert!(body.is_empty())`
    // 契約には影響しない（`finalize_streaming_head` の doc を参照）。
    // チャンク単位のストリーミング圧縮（`crate::plugin::
    // prepare_streaming_compression`、イシュー #461）は HTTP/1.1 chunked
    // 経路専用のため、ここではまだ適用せず HTTP バージョン分岐後に呼ぶ
    // （下の該当コメントを参照）。
    crate::plugin::finalize_streaming_head(server, head, &mut head_response);
    head_response.body = Vec::new();

    // クライアントへ実際に送出する最終ステータス（イシュー #721、
    // `Middleware::on_response_with_status` へ渡す値）。`map_response` /
    // `finalize_streaming_head` 適用後のここで確定し、以降の
    // `prepare_streaming_compression`（HTTP/1.1 chunked 経路専用、ヘッダの
    // みを変更し status には触れない）を経ても不変であるため、HTTP/1.0・
    // HTTP/1.1 どちらの終端点でもこの値をそのまま使う。
    let final_status = head_response.status;

    if replaced || final_status == 205 {
        // 500 と 205 は `Content-Length: 0` で送る。producer のチャンクが本文にならないよう、
        // 受信側を先に閉じる。
        drop(streaming);
        let keep_alive = keep_alive && conn.may_continue();
        let mut wire = Vec::new();
        head_response.serialize_into_for_version(
            head.version,
            keep_alive,
            Some(&crate::date::current()),
            &mut wire,
        );
        out.write(&wire).await.ok()?;
        return Some(StreamingCompletion {
            keep_alive,
            status: final_status,
        });
    }

    // HTTP/1.1 は chunked、HTTP/1.0 は枠なしの生データを接続の終わりで区切る（接続は続けない）。
    //
    // `keep_alive` 引数は処理の前の値なので、`Connection` を確定させる直前のここで、処理の間に生存期間が
    // 過ぎたか停止の合図が入ったかを見る（通常の応答の、送信直前の再判定と同じ）。
    let chunked = head.version != HttpVersion::Http10;
    let keep_alive = chunked && keep_alive && conn.may_continue();

    let (head_bytes, mut body_encoder) = if chunked {
        // 圧縮は CORS（`finalize_streaming_head`）の後・ヘッドの直列化の前に決める。HTTP/1.1 専用
        // （`begin_streaming_compression` の「呼び出し契約」節を参照）。
        let (head_response, encoder) =
            crate::plugin::prepare_streaming_compression(server, head, head_response);
        let date = crate::date::current();
        let bytes = head_response.serialize_chunked_head_with_date(keep_alive, Some(&date));
        (bytes, encoder)
    } else {
        let date = crate::date::current();
        let bytes = head_response.serialize_streaming_head_http10_with_date(Some(&date));
        (bytes, crate::plugin::StreamingBodyEncoder::default())
    };
    out.write(&head_bytes).await.ok()?;

    // 本文を送らない応答（`HEAD`・204・304）は、本文も終端チャンクも送らずに完了とする。ヘッドの後に
    // 終端チャンクを書くと、次の応答の先頭と誤読される。判定は `map_response` を適用した後のステータスで行う
    // （204・304 のヘッドが `Transfer-Encoding` を出さないのと対。`HEAD` のヘッドは `GET` と同じ）。
    if !omits_body(head, final_status) {
        // チャンクに枠を付けるバッファ。1 つの応答の間、使い回す。
        let mut chunk_buf = SendBuffer::new();
        loop {
            let outcome = out.wait_watching_peer(streaming.recv(), &mut watch).await?;
            let data = match outcome {
                RecvOutcome::Chunk(data) => data,
                RecvOutcome::End => break,
                // producer が `finish` を呼ばずに drop した（打ち切り）。終端を送らずに閉じる
                // （`crate::streaming` モジュール doc の「応答完全性」節）。HTTP/1.0 ではソケット上の挙動が
                // 正常終端と同じになるが、`on_response` を呼ばせないよう区別して返す。
                RecvOutcome::Aborted => return None,
            };
            // `None` はエンコーダの失敗。`Content-Encoding: gzip` を広告した後に無圧縮へは戻せないため、
            // 書き込みエラーと同じく打ち切る。
            let data = body_encoder.transform(data)?;
            // 空のチャンクは終端と同じ形になるため書かない。
            if data.is_empty() {
                continue;
            }
            let wire = if chunked {
                chunk_buf.frame_chunk(&data)
            } else {
                &data
            };
            out.write(wire).await.ok()?;
            // 次のチャンクを待つ間、大きな容量を抱えない。
            chunk_buf.release_if_oversized();
        }
        if chunked {
            // 圧縮の残り（gzip trailer を含む。無圧縮なら空で、何も書かない）を、終端と一緒に送る。
            let residual = body_encoder.finish()?;
            out.write(chunk_buf.frame_last_chunk(&residual))
                .await
                .ok()?;
        } else if out.expired() {
            // 終端を書かないため、書き込みの代わりに期限をここで確かめる。
            return None;
        }
    }

    // 本文の送信の間に生存期間が過ぎるか停止の合図が入れば、次の要求を受けない。ヘッドは送信済みのため、
    // keep-alive を広告した後に閉じることはある。
    Some(StreamingCompletion {
        keep_alive: keep_alive && conn.may_continue(),
        status: final_status,
    })
}

/// 200〜999 以外の `response` を空の 500 に変え、変えたときだけ診断へ 1 件報告して `true` を返す。
///
/// 利用側の実装が決めた応答を送る全経路が、送信の前に通す。コアが固定で返すエラー応答は対象外。
fn ensure_final(server: &Server, response: &mut Response) -> bool {
    let Some(status) = response.replace_non_final() else {
        return false;
    };
    crate::diagnostics::emit(
        &*server.diagnostics,
        crate::diagnostics::DiagnosticEvent::NonFinalResponseStatus { status },
    );
    true
}

/// 登録順に `gates` を評価し、最初の [`GateOutcome::Reject`] の応答を返す。全件 `Allow` なら `None`。
///
/// ゲートが値を入れる器は要求ごとに作る（接続単位に持つと、keep-alive の次の要求へ漏れる。
/// `docs/design/gate-request-extensions.md`）。全件 `Allow` のときだけ `head` へ移し、後段が読めるように
/// する。拒否なら器ごと捨てる。空の間はヒープを確保しない。
fn first_rejection(
    gates: &[Box<dyn RequestGate>],
    head: &mut RequestHead,
    ctx: &GateContext,
) -> Option<Response> {
    debug_assert!(head.extensions().is_empty());
    let mut extensions = RequestExtensions::new();
    for gate in gates {
        if let GateOutcome::Reject { response } = gate.check(head, ctx, &mut extensions) {
            return Some(response);
        }
    }
    if !extensions.is_empty() {
        *head.extensions_mut() = extensions;
    }
    None
}

/// 本文のない応答を `Connection: close` で書き、残りの入力を `rejection.drain` に従って読み捨てる。
///
/// 入力を読み切っていないため、すぐ閉じると RST で応答が失われうる。書き終えられなかったときは読み捨てない。
/// 直列化したバイト列は、読み捨ての await の前に手放す。
async fn reject_and_close<S>(
    stream: &mut S,
    mut sleep: Pin<&mut tokio::time::Sleep>,
    conn: &ConnScope<'_>,
    rejection: Rejection,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let bytes = serialize_close_with_date(rejection.status);
    let responded = write_response(
        stream,
        sleep.as_mut(),
        conn.started_at,
        conn.server.max_connection_lifetime,
        rejection.write_cap,
        &bytes,
    )
    .await
    .is_ok();
    drop(bytes);
    if responded {
        crate::linger::close_after_response(
            stream,
            sleep,
            conn.linger_budget(),
            conn.server.linger_max_bytes,
            rejection.drain,
        )
        .await;
    }
}

/// 正常応答を書き終えて閉じる接続の後始末。受信・送信バッファを値で受け取って先に解放し、
/// 読み捨て中に大きなバッファを抱えない。未読があるときだけ読み捨てる
/// （詳細は [`crate::linger::close_after_response`]）。
async fn close_gracefully<S>(
    stream: &mut S,
    sleep: Pin<&mut tokio::time::Sleep>,
    conn: &ConnScope<'_>,
    buf: RecvBuffer,
    send_buf: SendBuffer,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let drain = Drain::for_buffer(&buf);
    drop(buf);
    drop(send_buf);
    crate::linger::close_after_response(
        stream,
        sleep,
        conn.linger_budget(),
        conn.server.linger_max_bytes,
        drain,
    )
    .await;
}

/// `Connection: close` 付きの、本文のない一発応答（エラー・503・501）を `Date` 付きで直列化する。
///
/// 5xx にも `Date` を付ける方針（`Response` の doc を参照）。
///
/// 本文を受け取らないのは、要求を読み切れない場合（400・413 等）はメソッドが分からないことがあり、
/// `HEAD` を判定しないため（[`omits_body`] を通さない）。
fn serialize_close_with_date(status: u16) -> Vec<u8> {
    let mut out = Vec::new();
    Response::empty(status).serialize_into_with_date(
        false,
        Some(&crate::date::current()),
        &mut out,
    );
    out
}

/// [`RequestError`] を応答すべき HTTP ステータスへマッピングする。
///
/// `None` はエラー応答を送らず接続を閉じるべきケース（途中 EOF・I/O エラー）
/// を意味する。マッピング根拠は本モジュール冒頭の doc・実装計画のセキュリティ
/// 考慮（入力検証の全面依拠、フェイルセーフなクローズ）を参照。
///
/// chunked 関連（イシュー #181）: `Transfer-Encoding: chunked` 単独指定は
/// `fandhe_backend_http::body::body_length` が受理し `RequestError` にならないため、ここ
/// では現れない（200 系として通常どおり処理される）。`gzip` 等 chunked 以外の
/// coding・複数 TE ヘッダは従来どおり `TransferEncodingUnsupported` として
/// 501。`Content-Length` との共存は専用エラー `ContentLengthWithChunked` として
/// 400（RFC 9112 §6.3 のスマグリング対策の意味を明確化）。chunked デコード中の
/// DoS 上限超過・構文エラーは `RequestError::Chunked` 経由でここに到達し、
/// 総量超過は 413、それ以外（構文・チャンク総数・行長・trailer）は 400。
fn error_status(err: &RequestError) -> Option<u16> {
    match err {
        RequestError::Parse(ParseError::HeaderSectionTooLarge | ParseError::TooManyHeaders) => {
            Some(431)
        }
        RequestError::Parse(ParseError::InvalidRequestLine | ParseError::InvalidHeader) => {
            Some(400)
        }
        RequestError::Parse(ParseError::UnsupportedVersion) => Some(505),
        RequestError::Body(BodyError::BodyTooLarge) => Some(413),
        RequestError::Body(BodyError::TransferEncodingUnsupported) => Some(501),
        RequestError::Body(
            BodyError::DuplicateContentLength
            | BodyError::InvalidContentLength
            | BodyError::ContentLengthWithChunked,
        ) => Some(400),
        RequestError::Chunked(ChunkedError::BodyTooLarge) => Some(413),
        RequestError::Chunked(
            ChunkedError::InvalidChunkSize
            | ChunkedError::ChunkLineTooLong
            | ChunkedError::TooManyChunks
            | ChunkedError::TrailerUnsupported
            | ChunkedError::InvalidLineTerminator,
        ) => Some(400),
        RequestError::UnexpectedEof | RequestError::Io(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{GateContext, GateOutcome, Middleware, RequestGate, UpgradeHandler};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// accept 失敗の後始末は、permit を戻し、`AcceptFailed` を 1 回通知し、10 ms 待つ
    /// （既定経路と per-core が共有する 1 か所の実装。fd 枯渇は偽のエラーで代用する）。
    #[tokio::test(start_paused = true)]
    async fn accept_error_returns_permit_notifies_once_then_backs_off_10ms() {
        struct CountAcceptFailed(Arc<AtomicUsize>);
        impl crate::diagnostics::Diagnostics for CountAcceptFailed {
            fn report(&self, event: &crate::diagnostics::DiagnosticEvent<'_>) {
                if matches!(
                    event,
                    crate::diagnostics::DiagnosticEvent::AcceptFailed { .. }
                ) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        assert_eq!(ACCEPT_ERROR_BACKOFF, Duration::from_millis(10));
        let count = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(CountAcceptFailed(Arc::clone(&count)));
        let limit = Arc::new(Semaphore::new(1));
        let permit = Arc::clone(&limit).acquire_owned().await.unwrap();
        assert_eq!(limit.available_permits(), 0);
        // EMFILE 相当（24）。
        let err = io::Error::from_raw_os_error(24);
        let task = tokio::spawn(async move { on_accept_error(&err, permit, &*sink).await });
        // 実行されると permit は戻り、通知は 1 回で、まだ待機中。
        tokio::task::yield_now().await;
        assert_eq!(limit.available_permits(), 1);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(!task.is_finished());
        tokio::time::advance(Duration::from_millis(9)).await;
        tokio::task::yield_now().await;
        assert!(!task.is_finished(), "10 ms 経つまで終わらない");
        tokio::time::advance(Duration::from_millis(1)).await;
        task.await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    /// 応答テキストから `Date: <IMF-fixdate>\r\n` 行をちょうど `expected` 個取り除く。
    /// 各行の書式（29 バイト・末尾 ` GMT`）も検証する。時刻依存の完全一致比較用。
    fn strip_date_lines(text: &str, expected: usize) -> String {
        let mut out = String::new();
        let mut rest = text;
        let mut found = 0;
        while let Some(i) = rest.find("Date: ") {
            out.push_str(&rest[..i]);
            let line_end = rest[i..].find("\r\n").expect("行終端") + i + 2;
            let value = &rest[i + 6..line_end - 2];
            assert_eq!(value.len(), 29, "IMF-fixdate の長さ: {value:?}");
            assert!(value.ends_with(" GMT"), "{value:?}");
            found += 1;
            rest = &rest[line_end..];
        }
        out.push_str(rest);
        assert_eq!(found, expected, "Date 行の個数");
        out
    }

    /// 呼び出し順・回数を記録するトイ `Middleware`。
    struct RecordingMiddleware {
        events: Mutex<Vec<&'static str>>,
    }

    impl Middleware for RecordingMiddleware {
        fn name(&self) -> &'static str {
            "recording"
        }
        fn on_request(&self, _head: &RequestHead) {
            self.events.lock().unwrap().push("on_request");
        }
        fn on_response(&self, _head: &RequestHead, _elapsed: Duration) {
            self.events.lock().unwrap().push("on_response");
        }
    }

    /// 送出ステータスだけを記録するトイ `Middleware`（イシュー #721）。
    /// `on_response_with_status` のみを実装し、コアが新フックを正しく呼び
    /// 出すこと（受入基準 1）を検証する。
    struct StatusRecordingMiddleware {
        statuses: Mutex<Vec<u16>>,
    }

    impl Middleware for StatusRecordingMiddleware {
        fn name(&self) -> &'static str {
            "status-recording"
        }
        fn on_request(&self, _head: &RequestHead) {}
        fn on_response_with_status(&self, _head: &RequestHead, status: u16, _elapsed: Duration) {
            self.statuses.lock().unwrap().push(status);
        }
    }

    /// `Server::middleware` が所有権を取るため、共有 `Arc<StatusRecordingMiddleware>`
    /// をテストから観測し続けられるように委譲する薄いプロキシ。
    /// `middleware_observes_*` 系テストで共通利用し、同一定義の重複を避ける。
    struct StatusProxy(Arc<StatusRecordingMiddleware>);
    impl Middleware for StatusProxy {
        fn name(&self) -> &'static str {
            "status-proxy"
        }
        fn on_request(&self, _head: &RequestHead) {}
        fn on_response_with_status(&self, head: &RequestHead, status: u16, elapsed: Duration) {
            self.0.on_response_with_status(head, status, elapsed);
        }
    }

    /// `Authorization` ヘッダ必須のフェイルクローズ `RequestGate`。
    struct RequireAuthGate;
    impl RequestGate for RequireAuthGate {
        fn name(&self) -> &'static str {
            "require-auth"
        }
        fn check(
            &self,
            head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            match head.header("authorization") {
                Some(_) => GateOutcome::Allow,
                None => GateOutcome::reject(401, b"unauthorized".to_vec()),
            }
        }
    }

    /// 常に拒否する `RequestGate`（複数 gate の「最初の Reject」テスト用）。
    struct AlwaysRejectGate(u16);
    impl RequestGate for AlwaysRejectGate {
        fn name(&self) -> &'static str {
            "always-reject"
        }
        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            GateOutcome::reject(self.0, Vec::new())
        }
    }

    /// `429 + Retry-After` を返すトイ `RequestGate`（イシュー #424、ヘッダ付き
    /// 拒否応答がワイヤ上に正しく出力されることを確認するワイヤレベル統合
    /// テスト用）。
    struct RateLimitGate;
    impl RequestGate for RateLimitGate {
        fn name(&self) -> &'static str {
            "rate-limit"
        }
        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            let response = Response::new(429, b"{\"error\":\"rate limited\"}".to_vec())
                .with_content_type("application/json")
                .with_header("Retry-After", "30")
                .expect("リテラル値は構築時検証を通る");
            GateOutcome::Reject { response }
        }
    }

    struct AllowAllGate;
    impl RequestGate for AllowAllGate {
        fn name(&self) -> &'static str {
            "allow-all"
        }
        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            GateOutcome::Allow
        }
    }

    /// 観測した `GateContext::peer_addr()` を記録し、実 TCP accept 経路で
    /// 実 peer address が正しく伝搬することを検証する e2e テスト用ゲート
    /// （イシュー #486）。常に `Allow` を返し接続処理を妨げない。
    struct RecordingPeerAddrGate {
        observed: std::sync::Mutex<Vec<Option<std::net::SocketAddr>>>,
    }
    impl RequestGate for RecordingPeerAddrGate {
        fn name(&self) -> &'static str {
            "recording-peer-addr"
        }
        fn check(
            &self,
            _head: &RequestHead,
            ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            self.observed.lock().unwrap().push(ctx.peer_addr());
            GateOutcome::Allow
        }
    }
    // `Server::gate` は所有権を取って `Box<dyn RequestGate>` へ格納するため、
    // テスト側が観測結果を読み取れるよう `Arc` 越しに委譲実装する（トレイトは
    // 本クレート内のローカル trait のため orphan rule に抵触しない）。
    impl RequestGate for Arc<RecordingPeerAddrGate> {
        fn name(&self) -> &'static str {
            (**self).name()
        }
        fn check(
            &self,
            head: &RequestHead,
            ctx: &GateContext,
            extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            (**self).check(head, ctx, extensions)
        }
    }

    /// `Upgrade: websocket` ヘッダにマッチするトイ `UpgradeHandler`。
    struct WebSocketUpgrade;
    impl UpgradeHandler for WebSocketUpgrade {
        fn name(&self) -> &'static str {
            "websocket"
        }
        fn matches(&self, head: &RequestHead) -> bool {
            head.header("upgrade")
                .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
        }
    }

    /// 固定レスポンスを返すトイ `Handler`。
    struct FixedHandler {
        status: u16,
        body: &'static [u8],
        calls: AtomicUsize,
    }
    impl Handler for FixedHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready({
                self.calls.fetch_add(1, Ordering::Relaxed);
                Response::new(self.status, self.body.to_vec())
            }))
        }
    }

    async fn roundtrip(server: &Server, request: &[u8]) -> String {
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        client.write_all(request).await.unwrap();
        client.shutdown().await.unwrap();

        handle_connection(server, server_stream).await;

        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        String::from_utf8(out).unwrap()
    }

    /// [`roundtrip`] の shutdown_flag 版。`BoundServer::run_until` を経由せず
    /// `handle_connection_with_permit` を直接叩き、`shutdown_flag=true`
    /// （graceful shutdown シグナル受信後）の挙動を単体テストする。
    async fn roundtrip_with_shutdown_flag(server: &Server, request: &[u8]) -> String {
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        client.write_all(request).await.unwrap();
        client.shutdown().await.unwrap();

        let shutdown_flag = Arc::new(AtomicBool::new(true));
        handle_connection_with_permit(
            server,
            server_stream,
            None,
            &shutdown_flag,
            None,
            crate::plugin::UpgradeCancel::disabled(),
        )
        .await;

        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        String::from_utf8(out).unwrap()
    }

    #[tokio::test]
    async fn no_handler_registered_returns_404() {
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
    }

    #[tokio::test]
    async fn registered_handler_is_invoked() {
        let handler = FixedHandler {
            status: 200,
            body: b"hi",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("hi"));
    }

    /// TASK-1.5（#14）: `fandhe_backend_routes::Router` を `Server::handler` にそのまま登録できる
    /// （`impl Handler for fandhe_backend_routes::Router` の統合確認）。200・404・405 それぞれで
    /// ステータス行・`Content-Length`・body・`Connection: close` まで網羅的に検証する。
    #[tokio::test]
    async fn router_registered_as_handler_dispatches_by_method_and_target() {
        let router = fandhe_backend_routes::Router::new().route("GET", "/", |_head, _body| {
            Response::new(200, b"root".to_vec())
        });
        let server = Server::new().handler(router);

        let ok = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.contains("Content-Length: 4\r\n"));
        assert!(ok.contains("Connection: close\r\n"));
        assert!(ok.ends_with("root"));

        let missing = roundtrip(
            &server,
            b"GET /missing HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(missing.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(missing.contains("Content-Length: 0\r\n"));

        let wrong_method = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(wrong_method.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));
        assert!(wrong_method.contains("Content-Length: 0\r\n"));
        // TASK-177 / #177: 405 ワイヤ応答に登録済み method の Allow ヘッダが
        // コアループの直列化経路（fandhe_backend_routes::Router::dispatch → Response::serialize）
        // を通しても欠落しないことを確認する。
        assert!(wrong_method.contains("Allow: GET, HEAD\r\n"));
    }

    /// TASK-176（#176）: `Router::route_param` で登録した `{name}` パスパラメータ
    /// ルートも `Server` 経由（`impl Handler for fandhe_backend_routes::Router`）で解決できる
    /// ことを end-to-end で確認する。
    #[tokio::test]
    async fn router_registered_as_handler_dispatches_path_params() {
        let router = fandhe_backend_routes::Router::new()
            .route_param("GET", "/hello/{name}", |_head, params, _body| {
                let name = params.get("name").unwrap_or("world");
                Response::new(200, format!("hello, {name}").into_bytes())
            })
            .expect("valid pattern");
        let server = Server::new().handler(router);

        let ok = roundtrip(
            &server,
            b"GET /hello/alice HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.ends_with("hello, alice"));
    }

    #[tokio::test]
    async fn middleware_hooks_fire_in_order_with_positive_elapsed() {
        let mw = Arc::new(RecordingMiddleware {
            events: Mutex::new(Vec::new()),
        });
        struct MwProxy(Arc<RecordingMiddleware>);
        impl Middleware for MwProxy {
            fn name(&self) -> &'static str {
                "proxy"
            }
            fn on_request(&self, head: &RequestHead) {
                self.0.on_request(head);
            }
            fn on_response(&self, head: &RequestHead, elapsed: Duration) {
                self.0.on_response(head, elapsed);
            }
        }

        let server = Server::new().middleware(MwProxy(Arc::clone(&mw)));
        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        let events = mw.events.lock().unwrap();
        assert_eq!(*events, vec!["on_request", "on_response"]);
    }

    #[tokio::test]
    async fn gate_rejects_missing_authorization_with_401() {
        let server = Server::new().gate(RequireAuthGate);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 401 Unauthorized\r\n"));
        assert!(response.ends_with("unauthorized"));
    }

    #[tokio::test]
    async fn gate_allows_request_with_authorization_to_reach_handler() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().gate(RequireAuthGate).handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer x\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    #[tokio::test]
    async fn first_gate_rejection_wins_over_later_gates() {
        let server = Server::new()
            .gate(AlwaysRejectGate(403))
            .gate(AlwaysRejectGate(401));
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 403 Forbidden\r\n"));
    }

    #[tokio::test]
    async fn gate_reject_with_headers_reaches_the_wire() {
        // イシュー #424: `GateOutcome::Reject` が運ぶ `Response` の
        // `Retry-After` / `Content-Type` ヘッダがワイヤ上の応答へそのまま
        // 出力され、`Content-Length` / `Connection` はコア（`serialize`）
        // 管理のままであることを固定する。
        let server = Server::new().gate(RateLimitGate);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 429 Too Many Requests\r\n"));
        assert!(response.contains("Retry-After: 30\r\n"));
        assert!(response.contains("Content-Type: application/json\r\n"));
        assert!(response.contains("Content-Length: "));
        assert!(response.contains("Connection: close\r\n"));
        assert!(response.ends_with("{\"error\":\"rate limited\"}"));
    }

    #[tokio::test]
    async fn allow_all_gate_does_not_block_handler() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().gate(AllowAllGate).handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    #[tokio::test]
    async fn upgrade_match_returns_501_and_closes_without_invoking_handler() {
        let handler = FixedHandler {
            status: 200,
            body: b"should-not-be-called",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .upgrade_handler(WebSocketUpgrade)
            .handler(handler);
        let response = roundtrip(
            &server,
            b"GET /ws HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;
        // 5xx にも `Date` を付ける方針（RFC 9110 6.6.1）。Date を除いた応答全体が一致する。
        assert_eq!(
            strip_date_lines(&response, 1),
            "HTTP/1.1 501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }

    #[tokio::test]
    async fn non_matching_upgrade_handler_falls_through_to_handler() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .upgrade_handler(WebSocketUpgrade)
            .handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    /// graceful shutdown シグナル受信後（`shutdown_flag=true`）は `UpgradeHandler` が
    /// マッチしても Upgrade を許可せず、503 で明示的に拒否して接続を閉じることを確認する。
    #[tokio::test]
    async fn upgrade_match_returns_503_when_shutdown_flag_is_set() {
        let handler = FixedHandler {
            status: 200,
            body: b"should-not-be-called",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .upgrade_handler(WebSocketUpgrade)
            .handler(handler);
        let response = roundtrip_with_shutdown_flag(
            &server,
            b"GET /ws HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;
        assert_eq!(
            strip_date_lines(&response, 1),
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "shutdown 後の Upgrade は 503 で拒否されるはず"
        );
    }

    /// `on_request` 直後の `keep_alive` 算出時点では見えていなかった shutdown_flag を
    /// 送信直前に再チェックし、クライアントが `keep-alive` を要求していても応答に必ず
    /// `Connection: close` を付与することを確認する。
    #[tokio::test]
    async fn keep_alive_request_gets_connection_close_when_shutdown_flag_is_set() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().handler(handler);
        let response = roundtrip_with_shutdown_flag(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(
            response.to_lowercase().contains("connection: close"),
            "shutdown 後は keep-alive 要求でも Connection: close を返すはず\
             （実際: {response}）"
        );
    }

    #[tokio::test]
    async fn keep_alive_connection_serves_two_requests_sequentially() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let write_task = tokio::spawn(async move {
            client
                .write_all(b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            out
        });

        handle_connection(&server, server_stream).await;
        let out = write_task.await.unwrap();
        let text = String::from_utf8(out).unwrap();

        assert_eq!(text.matches("HTTP/1.1 200 OK").count(), 2);
    }

    #[tokio::test]
    async fn max_requests_per_connection_forces_close_after_limit() {
        // keep-alive を要求し続けるクライアントでも、
        // max_requests_per_connection に達した時点で `Connection: close` に
        // 切り替わり、以後は同じ接続で次のリクエストを待たないことを確認する
        // （keep-alive 中の総リクエスト数の上限）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .max_requests_per_connection(2)
            .handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let write_task = tokio::spawn(async move {
            // 3 リクエストとも keep-alive を要求するが、上限は 2 件。
            client
                .write_all(
                    b"GET /a HTTP/1.1\r\nHost: h\r\n\r\n\
GET /b HTTP/1.1\r\nHost: h\r\n\r\n\
GET /c HTTP/1.1\r\nHost: h\r\n\r\n",
                )
                .await
                .unwrap();
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            out
        });

        handle_connection(&server, server_stream).await;
        let out = write_task.await.unwrap();
        let text = String::from_utf8(out).unwrap();

        // 2 件のみ応答され、3 件目は送られる前に接続が閉じられる。
        assert_eq!(text.matches("HTTP/1.1 200 OK").count(), 2);
        // 上限に達した最後の応答は Connection: close を伴う。
        assert!(text.contains("Connection: close"));
    }

    #[tokio::test]
    async fn keep_alive_disabled_forces_close_after_first_request() {
        // `Server::keep_alive(false)` は `should_keep_alive` の判定結果に
        // かかわらず常に `Connection: close` で応答し、1 接続 1 リクエストで
        // 閉じることを確認する（受け入れ条件 3、`max_requests_per_connection`
        // の上限到達時と同じ「以後の接続では次のリクエストを待たない」挙動を
        // keep_alive 無効化そのもので再現する）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().keep_alive(false).handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let write_task = tokio::spawn(async move {
            // 2 リクエストとも keep-alive を要求するが、サーバ側で無効化済み。
            client
                .write_all(b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n")
                .await
                .unwrap();
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            out
        });

        handle_connection(&server, server_stream).await;
        let out = write_task.await.unwrap();
        let text = String::from_utf8(out).unwrap();

        // 1 件のみ応答され、2 件目は送られる前に接続が閉じられる。
        assert_eq!(text.matches("HTTP/1.1 200 OK").count(), 1);
        assert!(text.contains("Connection: close"));
    }

    #[tokio::test]
    async fn max_connection_lifetime_closes_before_next_read() {
        // 総生存期間の上限に達した接続は、次のリクエストの読み取り待ちに
        // 入る前に閉じられることを確認する（read_timeout では防げない、短い間隔で
        // 送信し続けるクライアントによる permit 占有を防ぐ）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .max_connection_lifetime(Duration::from_millis(0))
            .handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let write_task = tokio::spawn(async move {
            // 生存期間 0 のため handle_connection 側が読み取り前に接続を
            // 閉じている可能性があり、write が失敗しても構わない（無視する）。
            let _ = client.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").await;
            let mut out = Vec::new();
            let _ = client.read_to_end(&mut out).await;
            out
        });

        handle_connection(&server, server_stream).await;
        let out = write_task.await.unwrap();

        // 生存期間 0 のため、最初のリクエストすら読まれずに接続が閉じられる。
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn max_connection_lifetime_bounds_slow_read_below_read_timeout() {
        // read_request のタイムアウトが read_timeout（既定 30 秒）固定だと、直前の
        // 生存期間チェックを通過した直後に read をブロックさせるスロークライアントが、
        // 生存期間の上限（本テストでは 50ms）を大幅に超えて permit を握り続ける。
        // 残り生存期間で read タイムアウトを丸めるため、read がブロックしている接続も
        // 生存期間の上限近辺で閉じられることを確認する（30 秒を待たない）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .max_connection_lifetime(Duration::from_millis(50))
            .handler(handler);
        let (client, server_stream) = tokio::io::duplex(8192);

        // クライアントは何も送らず接続だけ張り続ける（スロークライアント）。
        // read_request は永久にブロックしうるが、生存期間に基づく短縮
        // タイムアウトにより DEFAULT_READ_TIMEOUT（30 秒）を待たずに閉じられるはず。
        let started = Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = started.elapsed();
        drop(client);

        // DEFAULT_READ_TIMEOUT（30 秒）よりも十分短い時間で接続が閉じられたことを
        // 確認する（CI 環境のスケジューリング遅延を許容しつつ、修正前の
        // 挙動（30 秒待ち）とは明確に区別できるしきい値）。
        assert!(
            elapsed < Duration::from_secs(5),
            "生存期間の上限近辺で閉じられるはずが {elapsed:?} かかった（read_timeout 固定に戻っていないか確認）"
        );
    }

    #[tokio::test]
    async fn read_timeout_closes_slow_client_at_configured_value() {
        // `Server::read_timeout` で設定した値がそのまま read 待ちタイムアウトに
        // 適用されることを確認する（受け入れ条件 2）。既定 30 秒のままでは
        // 本テストのしきい値内に収まらないため、設定が効いたことを判別できる。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .read_timeout(Duration::from_millis(50))
            .handler(handler);
        let (client, server_stream) = tokio::io::duplex(8192);

        // クライアントは何も送らず接続だけ張り続ける（スロークライアント）。
        let started = Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = started.elapsed();
        drop(client);

        assert!(
            elapsed < Duration::from_secs(5),
            "read_timeout(50ms) を設定したのに {elapsed:?} かかった（既定 30 秒のまま反映されていないか確認）"
        );
    }

    #[tokio::test]
    async fn read_timeout_zero_fails_closed() {
        // `Server::read_timeout(Duration::ZERO)` は最初のリクエストの読み取り
        // 待ちにも即座にタイムアウトし、応答を送らず接続を閉じることを確認する
        // （受け入れ条件 2 のゼロ検証。フェイルクローズ、`Server::read_timeout`
        // の doc を参照）。クライアントが何も送らない状態（`tokio::io::duplex`
        // に未読データなし）で検証する。deadline 方式（イシュー #585）は
        // `poll_fn` で read を先にポーリングし、内部の読み取り future
        // を先にポーリングする旧 `tokio::time::timeout` と同じ順序を保存
        // しているため、送信済みデータがバッファにあるとタイムアウトより
        // 先に読み取りが完了して即座には閉じない可能性がある（実測で確認
        // 済み）。データなしなら読み取り future は必ず Pending となり、
        // ZERO タイムアウトが確実に先勝ちする。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().read_timeout(Duration::ZERO).handler(handler);
        let (client, server_stream) = tokio::io::duplex(8192);

        let started = Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = started.elapsed();
        drop(client);

        // 既定 30 秒を待たず、即座（数秒未満）に接続が閉じられる。
        assert!(
            elapsed < Duration::from_secs(5),
            "read_timeout(ZERO) を設定したのに {elapsed:?} かかった（フェイルクローズできていない）"
        );
    }

    #[tokio::test]
    async fn extreme_read_timeout_is_bounded_by_connection_lifetime() {
        // `read_timeout` に極端に大きい値（86400 秒）を設定しても、実効
        // タイムアウトは `max_connection_lifetime`（本テストでは 50ms）との
        // 短い方に丸められるため、接続占有はあくまで総生存期間上限で必ず
        // 打ち切られることを確認する（受け入れ条件 2 の極端値検証。
        // `max_connection_lifetime_bounds_slow_read_below_read_timeout` と
        // 同じ構図を read_timeout 側の値を変えて再現する）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .read_timeout(Duration::from_secs(86_400))
            .max_connection_lifetime(Duration::from_millis(50))
            .handler(handler);
        let (client, server_stream) = tokio::io::duplex(8192);

        // クライアントは何も送らず接続だけ張り続ける（スロークライアント）。
        let started = Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = started.elapsed();
        drop(client);

        assert!(
            elapsed < Duration::from_secs(5),
            "read_timeout を極端に大きくしても max_connection_lifetime の上限で \
             閉じられるはずが {elapsed:?} かかった（read_timeout が生存期間で \
             丸められていないか確認）"
        );
    }

    #[tokio::test]
    async fn slow_client_partial_send_times_out_mid_read() {
        // deadline 方式（イシュー #585）の回帰テスト: リクエストの先頭バイトだけ
        // 送って停止するクライアントに対しても、`read_request_head` が
        // Pending のまま `read_timeout` 経過時点で確実にタイムアウトし応答なし
        // クローズされることを確認する（`poll_fn` が read を必ず先に
        // ポーリングし、Pending の間だけ `sleep` 側をポーリングする構造の
        // 検証、部分読み取り状態からの reset・タイムアウト発火の両立）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .read_timeout(Duration::from_millis(100))
            .handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        // リクエストラインの先頭だけ送信し、以降は送らずに接続を張り続ける。
        client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();

        let started = Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = started.elapsed();
        drop(client);

        assert!(
            elapsed < Duration::from_secs(5),
            "部分送信後に停止したクライアントが read_timeout(100ms) 近辺で \
             閉じられるはずが {elapsed:?} かかった（reset 後のタイムアウトが \
             発火していない可能性）"
        );
    }

    #[tokio::test]
    async fn keep_alive_reset_survives_multiple_requests_below_timeout() {
        // deadline 方式（イシュー #585）の中核回帰テスト: keep-alive 接続で
        // 「リクエスト間隔は read_timeout 未満だが、間隔の合計は read_timeout
        // 超」となる複数リクエストを送り、全リクエストが正常応答されることを
        // 確認する。接続単位で使い回す `sleep` の `reset()` が反復ごとに
        // 正しく行われていない（reset 漏れ）と、2 リクエスト目以降が
        // 「前回反復からの経過時間」ベースで誤タイムアウトしてしまう。
        //
        // read_timeout=1s、リクエスト間隔 700ms × 2 回（3 リクエスト目は
        // Connection: close）。個々の間隔（700ms）は read_timeout 未満で
        // reset が正しく行われれば余裕を持って通る一方、reset が 1 回でも
        // 漏れると「前回反復からの経過時間」ではなく最初のリクエスト起点の
        // 元デッドライン（1s）が基準のままになり、2 回目の間隔終了時点
        // （累計 1400ms）はそのデッドラインを 400ms 超過するため確実に
        // タイムアウトする（累計が read_timeout(1s) 未満だと reset 漏れを検出できない）。
        // 並列 CI 実行下のスケジューリング遅延を考慮しても両側に十分な余裕がある値。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .read_timeout(Duration::from_secs(1))
            .handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let client_task = tokio::spawn(async move {
            // keep-alive の 2 リクエストを read_timeout(1s) より短い
            // 700ms 間隔で送信する（累計 1400ms は read_timeout を超え、
            // reset 漏れを確実に検出する）。
            for _ in 0..2 {
                client
                    .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n")
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            // 3 リクエスト目は Connection: close で送り、サーバ側ループを
            // 正常終了させる。
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            client.shutdown().await.unwrap();

            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            String::from_utf8(out).unwrap()
        });

        handle_connection(&server, server_stream).await;
        let out = client_task.await.unwrap();

        assert_eq!(
            out.matches("HTTP/1.1 200").count(),
            3,
            "reset 漏れにより誤タイムアウトが起きた可能性（3 リクエストとも \
             200 応答されるはずが実際の応答: {out:?}）"
        );
    }

    /// 本文の期限のテスト用。`steps` の `(待ち, 送信バイト)` を順に送り、応答全体と
    /// `handle_connection` の所要時間（仮想時間）を返す。
    async fn serve_steps(server: Server, steps: Vec<(Duration, Vec<u8>)>) -> (String, Duration) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (mut client, server_stream) = tokio::io::duplex(8192);
        let client_task = tokio::spawn(async move {
            for (wait, bytes) in steps {
                tokio::time::sleep(wait).await;
                let _ = client.write_all(&bytes).await;
            }
            let mut out = Vec::new();
            let _ = client.read_to_end(&mut out).await;
            String::from_utf8(out).unwrap()
        });
        let start = tokio::time::Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        (client_task.await.unwrap(), elapsed)
    }

    const POST_HEAD: &[u8] =
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 10\r\nConnection: close\r\n\r\n";
    const POST_HEAD_CHUNKED: &[u8] =
        b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

    fn body_server() -> Server {
        Server::new().handler(FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        })
    }

    /// 応答 1 つを、ステータス・Content-Length・Content-Type（なし）・本文まで検証する。
    /// `FixedHandler` と 408 は Content-Type を付けない。`Connection` ヘッダの小文字の行を返す。
    fn check_response(part: &str, status: u16, body: &str) -> Vec<String> {
        let (head, got_body) = part.split_once("\r\n\r\n").expect("ヘッドの終端");
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap();
        assert!(
            status_line.starts_with(&format!("HTTP/1.1 {status}")),
            "{part:?}"
        );
        let headers: Vec<String> = lines.map(str::to_ascii_lowercase).collect();
        assert!(
            headers
                .iter()
                .any(|h| *h == format!("content-length: {}", body.len())),
            "{part:?}"
        );
        assert!(
            !headers.iter().any(|h| h.starts_with("content-type:")),
            "{part:?}"
        );
        assert_eq!(got_body, body, "{part:?}");
        headers
    }

    /// 応答の列を `HTTP/1.1 ` の位置で分ける（本文に現れない前提のテスト用）。
    fn split_responses(out: &str) -> Vec<String> {
        out.split("HTTP/1.1 ")
            .filter(|p| !p.is_empty())
            .map(|p| format!("HTTP/1.1 {p}"))
            .collect()
    }

    /// 応答が 408 の 1 件だけで、本文なし・`Connection: close`。
    fn assert_408_close(out: &str) {
        let parts = split_responses(out);
        assert_eq!(parts.len(), 1, "{out:?}");
        let headers = check_response(&parts[0], 408, "");
        assert!(headers.iter().any(|h| h == "connection: close"), "{out:?}");
    }

    /// 応答が `ok` の 200 の 1 件だけで、`Connection: close`。
    fn assert_200_close(out: &str) {
        let parts = split_responses(out);
        assert_eq!(parts.len(), 1, "{out:?}");
        let headers = check_response(&parts[0], 200, "ok");
        assert!(headers.iter().any(|h| h == "connection: close"), "{out:?}");
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[tokio::test(start_paused = true)]
    async fn body_stall_gets_408_after_default_body_timeout() {
        let mut first = POST_HEAD.to_vec();
        first.extend_from_slice(b"abc");
        let (out, elapsed) = serve_steps(body_server(), vec![(ms(0), first)]).await;
        assert_408_close(&out);
        // 既定: 通算 30 秒で、408 の分の猶予（書き込み・読み捨て）は足さない。
        assert!(elapsed >= Duration::from_secs(30), "{elapsed:?}");
        assert!(elapsed <= Duration::from_secs(31), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn default_body_shares_the_read_timeout_with_head() {
        // 既定ではヘッドと本文を通して `read_timeout` 1 つ。ヘッド 0.9 秒 + 本文 0.9 秒は 408。
        let server = body_server().read_timeout(Duration::from_secs(1));
        let steps = vec![
            (ms(900), POST_HEAD.to_vec()),
            (ms(900), b"0123456789".to_vec()),
        ];
        let (out, elapsed) = serve_steps(server, steps).await;
        assert_408_close(&out);
        assert!(elapsed <= Duration::from_secs(4), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn timeout_408_write_is_capped_when_client_does_not_read() {
        // 送信側が詰まって 408 を書き切れないときは、残り生存期間を待たず短い上限で閉じる。
        use tokio::io::AsyncWriteExt as _;
        let server = body_server().read_timeout(Duration::from_secs(1));
        let (mut client, server_stream) = tokio::io::duplex(4);
        let client_task = tokio::spawn(async move {
            let mut first = POST_HEAD.to_vec();
            first.extend_from_slice(b"abc");
            let _ = client.write_all(&first).await;
            // 読まずに保持する。
            tokio::time::sleep(Duration::from_secs(600)).await;
            drop(client);
        });
        let start = tokio::time::Instant::now();
        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        client_task.abort();
        assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
        assert!(
            elapsed <= Duration::from_secs(1) + TIMEOUT_RESPONSE_WRITE_CAP + ms(100),
            "{elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn body_deadline_starts_after_head() {
        // ヘッドに 0.9 秒、本文に 0.9 秒かかる。通算 1 つの期限（1 秒）なら閉じていた。
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(1));
        let steps = vec![
            (ms(900), POST_HEAD.to_vec()),
            (ms(900), b"0123456789".to_vec()),
        ];
        let (out, _) = serve_steps(server, steps).await;
        assert_200_close(&out);
    }

    #[tokio::test(start_paused = true)]
    async fn drip_feeding_body_does_not_extend_body_deadline() {
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(2));
        let mut steps = vec![(ms(0), POST_HEAD.to_vec())];
        steps.extend((0..9).map(|_| (ms(500), b"x".to_vec())));
        let (out, elapsed) = serve_steps(server, steps).await;
        assert_408_close(&out);
        // 2 秒 + 読み捨て（min(2 秒, read_timeout 1 秒)）。
        assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");
        assert!(elapsed <= ms(3500), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn body_without_progress_is_cut_by_read_timeout() {
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(10));
        let mut first = POST_HEAD.to_vec();
        first.extend_from_slice(b"abc");
        let (out, elapsed) = serve_steps(server, vec![(ms(0), first)]).await;
        assert_408_close(&out);
        assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
        assert!(elapsed <= Duration::from_secs(2) + ms(100), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn large_slow_body_within_body_timeout_succeeds() {
        // 1 バイトずつ 0.5 秒おきに 5 秒かけて送る（read_timeout 1 秒より短い間隔で進む）。
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(10));
        let mut steps = vec![(ms(0), POST_HEAD.to_vec())];
        steps.extend((0..10).map(|_| (ms(500), b"x".to_vec())));
        let (out, _) = serve_steps(server, steps).await;
        assert_200_close(&out);
    }

    #[tokio::test(start_paused = true)]
    async fn chunked_body_stall_gets_408() {
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(10));
        let mut first = POST_HEAD_CHUNKED.to_vec();
        first.extend_from_slice(b"3\r\nabc\r\n");
        let (out, elapsed) = serve_steps(server, vec![(ms(0), first)]).await;
        assert_408_close(&out);
        assert!(elapsed <= Duration::from_secs(2) + ms(100), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn body_deadline_is_bounded_by_connection_lifetime() {
        let server = body_server()
            .max_connection_lifetime(Duration::from_secs(1))
            .body_read_timeout(Duration::from_secs(60));
        let mut first = POST_HEAD.to_vec();
        first.extend_from_slice(b"abc");
        let (out, elapsed) = serve_steps(server, vec![(ms(0), first)]).await;
        assert_408_close(&out);
        assert!(elapsed <= Duration::from_secs(4), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn body_timeout_zero_accepts_arrived_body_and_rejects_missing_one() {
        let mut all = POST_HEAD.to_vec();
        all.extend_from_slice(b"0123456789");
        let server = body_server().body_read_timeout(Duration::ZERO);
        let (out, _) = serve_steps(server, vec![(ms(0), all)]).await;
        assert_200_close(&out);

        let server = body_server().body_read_timeout(Duration::ZERO);
        let steps = vec![
            (ms(0), POST_HEAD.to_vec()),
            (ms(100), b"0123456789".to_vec()),
        ];
        let (out, elapsed) = serve_steps(server, steps).await;
        assert_408_close(&out);
        assert!(elapsed <= Duration::from_secs(3), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn linger_zero_closes_right_after_408() {
        let server = body_server().linger_timeout(Duration::ZERO);
        let mut first = POST_HEAD.to_vec();
        first.extend_from_slice(b"abc");
        let (out, elapsed) = serve_steps(server, vec![(ms(0), first)]).await;
        assert_408_close(&out);
        assert!(elapsed <= Duration::from_secs(30) + ms(500), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn response_survives_client_still_sending_after_408() {
        // 408 の後も送り続ける相手の入力を読み捨て、応答が RST で失われない。
        let server = body_server().body_read_timeout(Duration::from_secs(1));
        let mut steps = vec![(ms(0), POST_HEAD.to_vec())];
        steps.extend((0..6).map(|_| (ms(400), b"x".to_vec())));
        let (out, _) = serve_steps(server, steps).await;
        assert_408_close(&out);
    }

    #[tokio::test(start_paused = true)]
    async fn body_timeout_is_independent_of_first_byte_reset() {
        let server = body_server()
            .read_timeout(Duration::from_secs(1))
            .read_timeout_resets_at_first_byte(true)
            .body_read_timeout(Duration::from_secs(2));
        let mut second = POST_HEAD.to_vec();
        second.extend_from_slice(b"abc");
        let steps = vec![(ms(0), KEEP_ALIVE_REQ.to_vec()), (ms(500), second)];
        let (out, _) = serve_steps(server, steps).await;
        let parts = split_responses(&out);
        assert_eq!(parts.len(), 2, "{out:?}");
        let first = check_response(&parts[0], 200, "ok");
        assert!(!first.iter().any(|h| h == "connection: close"), "{out:?}");
        let second = check_response(&parts[1], 408, "");
        assert!(second.iter().any(|h| h == "connection: close"), "{out:?}");
    }

    const KEEP_ALIVE_REQ: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n";

    fn ok_server(read_timeout: Duration) -> Server {
        Server::new()
            .read_timeout(read_timeout)
            .read_timeout_resets_at_first_byte(true)
            .handler(FixedHandler {
                status: 200,
                body: b"ok",
                calls: AtomicUsize::new(0),
            })
    }

    /// 2 つの応答を分けて、ステータス・Content-Type・Content-Length・本文を検証する。
    /// `FixedHandler` は Content-Type を付けないので、期待値は「Content-Type なし」。
    fn assert_two_ok_responses(out: &str) {
        let parts: Vec<&str> = out.split("HTTP/1.1 ").filter(|p| !p.is_empty()).collect();
        assert_eq!(parts.len(), 2, "{out:?}");
        for part in parts {
            let (head, body) = part.split_once("\r\n\r\n").expect("ヘッドの終端");
            let mut lines = head.split("\r\n");
            assert!(lines.next().unwrap().starts_with("200"), "{part:?}");
            let headers: Vec<String> = lines.map(str::to_ascii_lowercase).collect();
            assert!(headers.iter().any(|h| h == "content-length: 2"), "{part:?}");
            assert!(
                !headers.iter().any(|h| h.starts_with("content-type:")),
                "{part:?}"
            );
            assert_eq!(body, "ok", "{part:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn read_deadline_is_renewed_at_first_byte_of_reused_connection() {
        // 待機に 0.9T 使っても、最初のバイトの後にヘッドを読む時間が丸ごと T 残る。
        let server = ok_server(Duration::from_secs(1));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let client_task = tokio::spawn(async move {
            client.write_all(KEEP_ALIVE_REQ).await.unwrap();
            tokio::time::sleep(Duration::from_millis(900)).await;
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(900)).await;
            client
                .write_all(b"Connection: close\r\n\r\n")
                .await
                .unwrap();
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            String::from_utf8(out).unwrap()
        });

        handle_connection(&server, server_stream).await;
        let out = client_task.await.unwrap();
        assert_two_ok_responses(&out);
    }

    #[tokio::test(start_paused = true)]
    async fn drip_feeding_after_first_byte_does_not_extend_deadline() {
        // 取り直しは最初のバイトの 1 回だけ。1 バイトずつ送っても期限は最初のバイト + T。
        let server = ok_server(Duration::from_secs(1));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        let start = tokio::time::Instant::now();

        let client_task = tokio::spawn(async move {
            client.write_all(KEEP_ALIVE_REQ).await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
            for _ in 0..20 {
                if client.write_all(b"G").await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            client
        });

        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        let _client = client_task.await.unwrap();
        assert!(
            elapsed >= Duration::from_millis(1500) && elapsed < Duration::from_millis(1550),
            "最初のバイト(0.5s) + T(1s) で閉じるはずが {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn renewed_deadline_is_capped_by_remaining_lifetime() {
        // 取り直した期限も残り生存期間で丸める。丸めなければ 300ms + 2s で閉じるため、
        // 1.5s 未満なら丸めが効いている（実時間テストなので幅を広く取る）。
        let server = Server::new()
            .read_timeout(Duration::from_secs(2))
            .read_timeout_resets_at_first_byte(true)
            .max_connection_lifetime(Duration::from_millis(500))
            .handler(FixedHandler {
                status: 200,
                body: b"ok",
                calls: AtomicUsize::new(0),
            });
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        let start = Instant::now();

        let client_task = tokio::spawn(async move {
            client.write_all(KEEP_ALIVE_REQ).await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
            client
        });

        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        let _client = client_task.await.unwrap();
        assert!(
            elapsed >= Duration::from_millis(450) && elapsed < Duration::from_millis(1500),
            "生存期間 500ms で丸められて閉じるはずが {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn read_deadline_is_not_renewed_by_default() {
        // 既定は通算 1 つの期限。待機 0.9s の後、残り 0.1s で閉じる。
        let server = Server::new()
            .read_timeout(Duration::from_secs(1))
            .handler(FixedHandler {
                status: 200,
                body: b"ok",
                calls: AtomicUsize::new(0),
            });
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        let start = tokio::time::Instant::now();

        let client_task = tokio::spawn(async move {
            client.write_all(KEEP_ALIVE_REQ).await.unwrap();
            tokio::time::sleep(Duration::from_millis(900)).await;
            client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
            client
        });

        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        let _client = client_task.await.unwrap();
        assert!(
            elapsed < Duration::from_millis(1050),
            "既定では取り直さず 1s 付近で閉じるはずが {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn first_request_of_new_connection_is_not_renewed() {
        // 新しい接続の最初の要求は accept からの 1 つの期限（取り直さない）。
        let server = ok_server(Duration::from_secs(1));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        let start = tokio::time::Instant::now();

        let client_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
            client
        });

        handle_connection(&server, server_stream).await;
        let elapsed = start.elapsed();
        let _client = client_task.await.unwrap();
        assert!(
            elapsed >= Duration::from_secs(1) && elapsed < Duration::from_millis(1050),
            "accept から T で閉じるはずが {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pipelined_requests_are_both_served() {
        let server = ok_server(Duration::from_secs(1));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let client_task = tokio::spawn(async move {
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\nGET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            String::from_utf8(out).unwrap()
        });

        handle_connection(&server, server_stream).await;
        let out = client_task.await.unwrap();
        assert_two_ok_responses(&out);
    }

    #[tokio::test]
    async fn request_arriving_near_timeout_deadline_is_processed() {
        // deadline 方式（イシュー #585）の境界値テスト: read_timeout の
        // 6〜8 割経過後に送信されたリクエストが正常処理されることを確認する
        // （deadline 計算のずれ検出。`checked_add` によるオーバーフロー
        // フォールバックや丸め誤差でタイムアウトが早まっていないかの検証。
        // read_timeout=1s・遅延 700ms で 300ms のスラックを確保し、並列 CI
        // 実行下でもフレークしにくい値にした）。
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new()
            .read_timeout(Duration::from_secs(1))
            .handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;

        let client_task = tokio::spawn(async move {
            // read_timeout(1s) の 70% 経過後（700ms）に送信する。
            tokio::time::sleep(Duration::from_millis(700)).await;
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            client.shutdown().await.unwrap();

            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            String::from_utf8(out).unwrap()
        });

        handle_connection(&server, server_stream).await;
        let out = client_task.await.unwrap();

        assert!(
            out.starts_with("HTTP/1.1 200"),
            "read_timeout の 70% 経過後に届いたリクエストは正常応答される \
             はずが、タイムアウト扱いで応答なしクローズされた（実際の応答: {out:?}）"
        );
    }

    /// `Handler::handle` の処理中に指定時間だけスリープしてから固定レスポンスを
    /// 返すトイ `Handler`（生存期間超過タイミングを `handle` の中に作るための道具）。
    struct SlowHandler {
        sleep_for: Duration,
    }
    impl Handler for SlowHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready({
                // `Handler::handle` は async 契約（boxed-future）だが、この
                // `std::future::ready` は構築時点で中身を同期評価するため、
                // `std::thread::sleep` は poll ではなく `handle` 呼び出し内で
                // 即座に実行される（本体側 await ではないため
                // `.claude/rules/coding-rust.md` の「ブロッキング処理を await
                // スレッドで実行しない」に抵触しない。処理時間の長期化を
                // 模擬するテスト専用ヘルパーであり、単体テストのみで使用）。
                std::thread::sleep(self.sleep_for);
                Response::new(200, b"ok".to_vec())
            }))
        }
    }

    /// 評価の間に生存期間が過ぎた後に拒否する `RequestGate`。
    struct SlowRejectGate(Duration);
    impl RequestGate for SlowRejectGate {
        fn name(&self) -> &'static str {
            "slow-reject"
        }
        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            std::thread::sleep(self.0);
            GateOutcome::reject(401, Vec::new())
        }
    }

    /// 送信直前の再判定はハンドラの応答だけが対象で、拒否応答は `on_request` 直後の判定のまま送る。
    #[tokio::test]
    async fn gate_rejection_keeps_connection_header_decided_before_gates() {
        let lifetime = Duration::from_millis(500);
        let server = Server::new()
            .max_connection_lifetime(lifetime)
            .gate(SlowRejectGate(lifetime + Duration::from_millis(50)));
        let response = roundtrip(&server, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert_eq!(
            strip_date_lines(&response, 1),
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"
        );
    }

    #[tokio::test]
    async fn keep_alive_becomes_close_when_lifetime_expires_during_handle() {
        // keep_alive を `on_request` 直後の経過時間だけで決めると、`Handler::handle` が
        // 長引いて `max_connection_lifetime` を超えても keep-alive のままになる。
        // `handle` 完了後に生存期間を再チェックし、超過していれば応答に
        // `Connection: close` が付くことを確認する。
        let lifetime = Duration::from_millis(30);
        let handler = SlowHandler {
            // handle 呼び出しの前は生存期間内、handle 完了時には確実に
            // 超過しているように、生存期間よりわずかに長くスリープする。
            sleep_for: lifetime + Duration::from_millis(50),
        };
        let server = Server::new()
            .max_connection_lifetime(lifetime)
            .handler(handler);

        // keep-alive を要求する HTTP/1.1 リクエスト（Connection ヘッダなしは
        // HTTP/1.1 既定で keep-alive）。
        let response = roundtrip(&server, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(
            response.contains("Connection: close"),
            "handle 中に生存期間を超過したにもかかわらず keep-alive のまま応答した: {response:?}"
        );
    }

    #[tokio::test]
    async fn invalid_request_line_returns_400() {
        let server = Server::new();
        let response = roundtrip(&server, b"G@T / HTTP/1.1\r\nHost: h\r\n\r\n").await;
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    }

    #[tokio::test]
    async fn too_many_headers_returns_431() {
        let server = Server::new();
        let mut request = b"GET / HTTP/1.1\r\nHost: h\r\n".to_vec();
        for i in 0..200 {
            request.extend_from_slice(format!("X-{i}: v\r\n").as_bytes());
        }
        request.extend_from_slice(b"\r\n");
        let response = roundtrip(&server, &request).await;
        assert!(response.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"));
    }

    /// 生存期間を使い切るか停止の合図が立つと、次の要求を受けない。
    #[test]
    fn conn_scope_stops_at_lifetime_or_shutdown() {
        let flag = AtomicBool::new(false);
        let long = Server::new().max_connection_lifetime(Duration::from_secs(3600));
        let conn = |server| ConnScope {
            server,
            started_at: Instant::now(),
            shutdown_flag: &flag,
        };
        assert!(conn(&long).remaining() > Duration::from_secs(3500));
        assert!(conn(&long).may_continue());

        let none = Server::new().max_connection_lifetime(Duration::ZERO);
        assert_eq!(conn(&none).remaining(), Duration::ZERO);
        assert_eq!(conn(&none).linger_budget(), Duration::ZERO);
        assert!(!conn(&none).may_continue());

        flag.store(true, Ordering::Relaxed);
        assert!(!conn(&long).may_continue());
    }

    /// 期限が過ぎていても、すぐ終わる方が勝つ。終わらなければ `None`。
    #[tokio::test(start_paused = true)]
    async fn before_timer_prefers_ready_output_over_elapsed_timer() {
        let mut sleep = pin!(tokio::time::sleep(Duration::ZERO));
        let ready = pin!(std::future::ready(1));
        assert_eq!(before_timer(sleep.as_mut(), ready).await, Some(1));
        let never = pin!(std::future::pending::<()>());
        assert_eq!(before_timer(sleep.as_mut(), never).await, None);
    }

    /// `input` を渡した後は黙る相手（`eof` なら書き込み側を閉じる相手）から 1 件読む。
    /// 読めたらターゲットと本文、読めなければ応答の (ステータス, 書き込みの上限, 読み捨て) を返す。
    #[allow(clippy::type_complexity)]
    async fn read_one(
        server: &Server,
        input: &[u8],
        eof: bool,
    ) -> Result<(String, Vec<u8>), Option<(u16, Option<Duration>, Drain)>> {
        let (mut client, mut stream) = tokio::io::duplex(1024);
        client.write_all(input).await.unwrap();
        if eof {
            client.shutdown().await.unwrap();
        }
        let flag = AtomicBool::new(false);
        let conn = ConnScope {
            server,
            started_at: Instant::now(),
            shutdown_flag: &flag,
        };
        let mut sleep = pin!(tokio::time::sleep(Duration::ZERO));
        let (mut buf, mut slot) = (RecvBuffer::new(), None);
        read_next_request(
            &mut stream,
            sleep.as_mut(),
            &mut buf,
            &conn,
            false,
            &mut slot,
        )
        .await
        .map(|request| (request.head.target().to_owned(), request.body.clone()))
        .map_err(|rejection| rejection.map(|r| (r.status, r.write_cap, r.drain)))
    }

    /// 読み取りの結果ごとに、応答の有無・ステータス・閉じ方が決まる。
    #[tokio::test(start_paused = true)]
    async fn read_next_request_decides_rejection_per_outcome() {
        const PARTIAL_BODY: &[u8] = b"POST /p HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\na";
        let server = Server::new();
        let full = b"POST /p HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\nab";
        assert_eq!(
            read_one(&server, full, false).await,
            Ok(("/p".to_owned(), b"ab".to_vec()))
        );
        // 要求の前の EOF・ヘッドの途中の EOF・ヘッドの期限切れ・本文の途中の EOF は、何も送らない。
        for (input, eof) in [
            (&b""[..], true),
            (b"GET / HT", true),
            (b"GET / HT", false),
            (PARTIAL_BODY, true),
        ] {
            assert_eq!(read_one(&server, input, eof).await, Err(None), "{input:?}");
        }
        assert_eq!(
            read_one(&server, b"bad\r\n\r\n", false).await,
            Err(Some((400, None, Drain::Always)))
        );
        // 本文の期限切れは 408。猶予は `body_read_timeout` を設定したときだけ。
        assert_eq!(
            read_one(&server, PARTIAL_BODY, false).await,
            Err(Some((408, Some(Duration::ZERO), Drain::Skip)))
        );
        let with_body_timeout = Server::new().body_read_timeout(Duration::from_secs(1));
        assert_eq!(
            read_one(&with_body_timeout, PARTIAL_BODY, false).await,
            Err(Some((408, Some(TIMEOUT_RESPONSE_WRITE_CAP), Drain::Always)))
        );
        // 生存期間を過ぎた接続では、届いている要求も読まない。
        let expired = Server::new().max_connection_lifetime(Duration::ZERO);
        assert_eq!(read_one(&expired, full, false).await, Err(None));
    }

    /// エラー応答は、どのエラーでも本文が空で、接続を閉じる。
    #[test]
    fn every_error_response_is_empty_and_closes() {
        let cases = [
            (
                RequestError::Parse(ParseError::HeaderSectionTooLarge),
                "431 Request Header Fields Too Large",
            ),
            (
                RequestError::Parse(ParseError::TooManyHeaders),
                "431 Request Header Fields Too Large",
            ),
            (
                RequestError::Parse(ParseError::InvalidRequestLine),
                "400 Bad Request",
            ),
            (
                RequestError::Parse(ParseError::InvalidHeader),
                "400 Bad Request",
            ),
            (
                RequestError::Parse(ParseError::UnsupportedVersion),
                "505 HTTP Version Not Supported",
            ),
            (
                RequestError::Body(BodyError::BodyTooLarge),
                "413 Payload Too Large",
            ),
            (
                RequestError::Body(BodyError::TransferEncodingUnsupported),
                "501 Not Implemented",
            ),
            (
                RequestError::Body(BodyError::DuplicateContentLength),
                "400 Bad Request",
            ),
            (
                RequestError::Body(BodyError::InvalidContentLength),
                "400 Bad Request",
            ),
            (
                RequestError::Body(BodyError::ContentLengthWithChunked),
                "400 Bad Request",
            ),
            (
                RequestError::Chunked(ChunkedError::BodyTooLarge),
                "413 Payload Too Large",
            ),
            (
                RequestError::Chunked(ChunkedError::InvalidChunkSize),
                "400 Bad Request",
            ),
            (
                RequestError::Chunked(ChunkedError::ChunkLineTooLong),
                "400 Bad Request",
            ),
            (
                RequestError::Chunked(ChunkedError::TooManyChunks),
                "400 Bad Request",
            ),
            (
                RequestError::Chunked(ChunkedError::TrailerUnsupported),
                "400 Bad Request",
            ),
            (
                RequestError::Chunked(ChunkedError::InvalidLineTerminator),
                "400 Bad Request",
            ),
        ];
        for (err, status) in cases {
            let code = error_status(&err).expect("応答を送るエラー");
            let wire = String::from_utf8(serialize_close_with_date(code)).unwrap();
            assert_eq!(
                strip_date_lines(&wire, 1),
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn body_too_large_returns_413() {
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 999999999999\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));
    }

    #[tokio::test]
    async fn transfer_encoding_gzip_returns_501() {
        // イシュー #181: chunked 以外の coding は従来どおり 501 未実装拒否。
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: gzip\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 501 Not Implemented\r\n"));
    }

    #[tokio::test]
    async fn transfer_encoding_chunked_is_accepted_and_dispatched() {
        // イシュー #181: 単独 `chunked` は body フレーミングとして受理され、
        // 通常のリクエストと同じくハンドラ解決まで進む（未登録ハンドラの
        // 404 まで到達すること = chunked デコード自体はエラーにならないこと
        // を固定する。501/400/413 のいずれでもないことが確認したい観点）。
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n0\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
    }

    #[tokio::test]
    async fn content_length_with_chunked_returns_400() {
        // イシュー #181: RFC 9112 §6.3 のスマグリング対策として共存を拒否する。
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nContent-Length: 4\r\n\r\n4\r\nWiki\r\n0\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    }

    #[tokio::test]
    async fn chunked_invalid_size_returns_400() {
        let server = Server::new();
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\nZZZ\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    }

    #[tokio::test]
    async fn chunked_body_too_large_returns_413() {
        use fandhe_backend_http::body::MAX_BODY_BYTES;

        let server = Server::new();
        let request = format!(
            "POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n",
            MAX_BODY_BYTES + 1
        );
        let response = roundtrip(&server, request.as_bytes()).await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));
    }

    #[tokio::test]
    async fn max_body_bytes_custom_limit_rejects_over_boundary() {
        // イシュー #311: Server::max_body_bytes で上限を上書きした場合、
        // 上限を超える固定長 body は 413 で拒否される。
        let server = Server::new().max_body_bytes(4);
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nabcde",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));
    }

    #[tokio::test]
    async fn max_body_bytes_custom_limit_accepts_at_boundary() {
        // 上限ちょうどの body は受理され、通常どおりハンドラ解決（未登録
        // ハンドラの 404）まで進む（body_too_large_returns_413 との対で境界を
        // 固定する）。
        let server = Server::new().max_body_bytes(4);
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 4\r\n\r\nabcd",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
    }

    #[tokio::test]
    async fn max_body_bytes_custom_limit_propagates_to_chunked() {
        // カスタム上限が chunked 経路にも伝搬することを固定する
        // （chunked_body_too_large_returns_413 のカスタム上限版）。
        let server = Server::new().max_body_bytes(4);
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabcde\r\n0\r\n\r\n",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));
    }

    #[tokio::test]
    async fn max_body_bytes_zero_rejects_body_but_accepts_bodyless() {
        // `0` は「body を持つリクエストを一律拒否する」設定として許容される
        // （フェイルクローズ方向。doc comment の明記事項を固定する）。
        let server = Server::new().max_body_bytes(0);
        let response = roundtrip(
            &server,
            b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\n\r\nx",
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));

        let server = Server::new().max_body_bytes(0);
        let response = roundtrip(&server, b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
    }

    #[tokio::test]
    async fn max_body_bytes_default_matches_unmodified_server() {
        // ビルダー未呼び出し時は既定 MAX_BODY_BYTES のまま、既存の
        // body_too_large_returns_413 と同一境界であることを固定する
        // （後方互換の担保）。
        use fandhe_backend_http::body::MAX_BODY_BYTES;

        let server = Server::new();
        let request = format!(
            "POST / HTTP/1.1\r\nHost: h\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let response = roundtrip(&server, request.as_bytes()).await;
        assert!(response.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));
    }

    #[tokio::test]
    async fn immediate_eof_closes_without_response() {
        let server = Server::new();
        let (client, server_stream) = tokio::io::duplex(64);
        drop(client);
        // panic しないことのみを確認する（正常クローズであり応答は送らない）。
        handle_connection(&server, server_stream).await;
    }

    #[tokio::test]
    async fn max_connections_limits_concurrent_accept() {
        use tokio::time::timeout;

        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().max_connections(1).handler(handler);
        let bound = server.bind("127.0.0.1:0").await.unwrap();
        let addr = bound.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = bound.run().await;
        });

        // client1 は何も送らず接続を張ったままにし、唯一の permit を占有する
        // （handle_connection が read_request の最初の読み取りで待機し続ける）。
        let client1 = TcpStream::connect(addr).await.unwrap();

        // client2 はリクエストを送るが、permit が枯渇しているため run() の
        // accept ループがまだこの接続を受理していないはずで、応答は来ない。
        let mut client2 = TcpStream::connect(addr).await.unwrap();
        client2
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut probe = [0u8; 1];
        let no_response_yet = timeout(Duration::from_millis(200), client2.read(&mut probe)).await;
        assert!(
            no_response_yet.is_err(),
            "max_connections が守られていれば client2 はまだ応答を受け取らないはず"
        );

        // client1 を閉じて permit を解放する。
        drop(client1);

        // run() が permit を取得して client2 を受理・処理するのを待つ。
        let mut out = Vec::new();
        timeout(Duration::from_secs(2), client2.read_to_end(&mut out))
            .await
            .expect("permit 解放後は client2 が受理されるはず")
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    #[tokio::test]
    async fn request_gate_receives_real_peer_addr_over_tcp() {
        // 実 TCP accept 経路で `GateContext::peer_addr()` がクライアント側の
        // `local_addr()` と一致することを検証する e2e テスト（イシュー #486）。
        let gate = Arc::new(RecordingPeerAddrGate {
            observed: std::sync::Mutex::new(Vec::new()),
        });
        let server = Server::new().gate(Arc::clone(&gate));
        let bound = server.bind("127.0.0.1:0").await.unwrap();
        let addr = bound.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = bound.run().await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        let client_local_addr = client.local_addr().unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();

        let observed = gate.observed.lock().unwrap();
        assert_eq!(
            observed.as_slice(),
            &[Some(client_local_addr)],
            "gate が観測した peer_addr はクライアントの local_addr と一致するはず"
        );
    }

    #[tokio::test]
    async fn handle_connection_duplex_path_yields_none_peer_addr() {
        // `tokio::io::duplex`（非ソケット）経路では `GateContext::peer_addr()` が
        // 常に `None` であることを固定する（イシュー #486、`GateContext` の
        // doc「`peer_addr` が `None` になる経路」）。
        let gate = Arc::new(RecordingPeerAddrGate {
            observed: std::sync::Mutex::new(Vec::new()),
        });
        let server = Server::new().gate(Arc::clone(&gate));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        client.shutdown().await.unwrap();
        handle_connection(&server, server_stream).await;

        let observed = gate.observed.lock().unwrap();
        assert_eq!(observed.as_slice(), &[None]);
    }

    #[tokio::test]
    async fn handle_connection_with_peer_addr_injects_supplied_addr() {
        // `handle_connection_with_peer_addr`（公開 API、イシュー #486）が
        // 注入した `SocketAddr` を gate へ届けることを検証する。実ソケットの
        // 代わりに `tokio::io::duplex` を使い、注入経路そのもの
        // （`peer_addr: Some(..)` を明示指定した場合の伝搬）に焦点を絞る
        // （実 TCP accept 経路の検証は
        // `request_gate_receives_real_peer_addr_over_tcp` が別途担う）。
        let gate = Arc::new(RecordingPeerAddrGate {
            observed: std::sync::Mutex::new(Vec::new()),
        });
        let server = Server::new().gate(Arc::clone(&gate));
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::AsyncWriteExt as _;
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        client.shutdown().await.unwrap();

        let injected_addr: std::net::SocketAddr = "203.0.113.9:9999".parse().unwrap();
        handle_connection_with_peer_addr(&server, server_stream, injected_addr).await;

        let observed = gate.observed.lock().unwrap();
        assert_eq!(observed.as_slice(), &[Some(injected_addr)]);
    }

    #[test]
    fn bound_server_run_accepts_tcp_stream_type() {
        // `_type_check` がコンパイルできることが、`handle_connection` が実ソケット
        // （TcpStream）に対しても型解決できることの静的な証跡になる。
        fn _type_check(server: &Server, stream: TcpStream) -> impl Future + '_ {
            handle_connection(server, stream)
        }
    }

    // --- レスポンス側 chunked ストリーミング送信（イシュー #319） ---

    /// `handle_streaming` で複数チャンクを返すトイ `Handler`。`chunks` を順に
    /// `send` し、最後に `finish` する（正常終端）。
    struct StreamingHandler {
        status: u16,
        content_type: Option<&'static str>,
        chunks: Vec<&'static [u8]>,
    }
    impl Handler for StreamingHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            // handle_streaming が Some を返す限りこの経路は呼ばれないはず。
            // 呼ばれた場合は実装不備を検知できるよう識別可能な応答にする。
            Box::pin(std::future::ready(Response::empty(599)))
        }

        fn handle_streaming(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> Option<crate::streaming::StreamingResponse> {
            let (response, writer) =
                crate::streaming::StreamingResponse::channel(self.status, self.content_type, 4);
            let chunks: Vec<Vec<u8>> = self.chunks.iter().map(|c| c.to_vec()).collect();
            tokio::spawn(async move {
                for chunk in chunks {
                    if writer.send(chunk).await.is_err() {
                        return;
                    }
                }
                let _ = writer.finish().await;
            });
            Some(response)
        }
    }

    /// [`StreamingHandler`] の打ち切り（`finish` を呼ばない）版。producer は
    /// `chunks` を送った後、`finish` を呼ばずに `writer` を drop する。
    struct AbortingStreamingHandler {
        chunks: Vec<&'static [u8]>,
    }
    impl Handler for AbortingStreamingHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(Response::empty(599)))
        }

        fn handle_streaming(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> Option<crate::streaming::StreamingResponse> {
            let (response, writer) = crate::streaming::StreamingResponse::channel(200, None, 4);
            let chunks: Vec<Vec<u8>> = self.chunks.iter().map(|c| c.to_vec()).collect();
            tokio::spawn(async move {
                for chunk in chunks {
                    if writer.send(chunk).await.is_err() {
                        return;
                    }
                }
                // finish を呼ばずに drop（打ち切り）。
            });
            Some(response)
        }
    }

    #[tokio::test]
    async fn streaming_handler_sends_chunked_framing_and_terminator() {
        let handler = StreamingHandler {
            status: 200,
            content_type: Some("text/plain"),
            chunks: vec![b"foo", b"bar"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Transfer-Encoding: chunked\r\n"));
        assert!(response.contains("Content-Type: text/plain\r\n"));
        assert!(!response.contains("Content-Length"));
        // chunk framing（hex サイズ行 + データ + CRLF）+ 終端。
        assert!(response.contains("3\r\nfoo\r\n"));
        assert!(response.contains("3\r\nbar\r\n"));
        assert!(response.ends_with("0\r\n\r\n"));
    }

    #[tokio::test]
    async fn handler_without_streaming_override_keeps_content_length_response() {
        // 既存 Handler（handle_streaming を override しない）が無変更で
        // コンパイル・従来どおり Content-Length 応答を返すことの後方互換回帰
        // （受け入れ基準 2）。
        let handler = FixedHandler {
            status: 200,
            body: b"hi",
            calls: AtomicUsize::new(0),
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(response.contains("Content-Length: 2\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
    }

    #[tokio::test]
    async fn streaming_response_without_finish_closes_without_terminator() {
        // producer が finish を呼ばずに drop した場合、受信側は終端チャンク
        // なしで接続を閉じる（応答完全性の fail-closed）。
        let handler = AbortingStreamingHandler {
            chunks: vec![b"partial"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("7\r\npartial\r\n"));
        // 終端チャンク（0\r\n\r\n）を送らずに閉じる。
        assert!(!response.ends_with("0\r\n\r\n"));
    }

    #[tokio::test]
    async fn streaming_response_continues_keep_alive_for_pipelined_next_request() {
        // chunked 応答後の keep-alive 継続（パイプライン次リクエスト処理）。
        let handler = StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"ok"],
        };
        let server = Server::new().handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\nGET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();

        handle_connection(&server, server_stream).await;

        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8(out).unwrap();

        // 2 回分の応答（chunk framing + 終端）が両方含まれることを確認する
        // （1 本目の応答後に接続が閉じられていれば 2 回目の応答は来ない）。
        let occurrences = text.matches("0\r\n\r\n").count();
        assert_eq!(
            occurrences, 2,
            "keep-alive 継続によりパイプライン済み 2 リクエスト目にも応答するはず: {text:?}"
        );
    }

    #[tokio::test]
    async fn streaming_bodyless_status_omits_transfer_encoding_and_terminator() {
        // `handle_streaming` が 204 を返した場合、RFC 9112 §6.3 により body を持ち得ないため
        // `Transfer-Encoding: chunked` も終端チャンク（`0\r\n\r\n`）も
        // 出力してはならない。producer が誤って chunk を送信しようとしても
        // （`chunks` に非空データを積んでいる）、それがワイヤへ漏れないこと
        // も合わせて確認する。
        let handler = StreamingHandler {
            status: 204,
            content_type: None,
            chunks: vec![b"leaked"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 204 No Content\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
        assert!(!response.contains("Content-Length"));
        assert!(
            !response.contains("leaked"),
            "body を持ち得ないステータスでは producer が送った chunk が \
             ワイヤへ漏れてはならない: {response:?}"
        );
        // ヘッド送出のみで終わる: 空行の直後に何も続かない。
        assert!(response.ends_with("\r\n\r\n"));
    }

    #[tokio::test]
    async fn streaming_bodyless_status_keeps_keep_alive_without_desync() {
        // 204 応答後も keep-alive を継続でき、パイプライン済みの次リクエストが
        // 正しくパースできることを確認する（終端チャンクを送ると次リクエストの
        // 手前に `0\r\n\r\n` が混入し、応答分割・スマグリングを招く）。
        let handler = StreamingHandler {
            status: 204,
            content_type: None,
            chunks: vec![],
        };
        let server = Server::new().handler(handler);
        let (mut client, server_stream) = tokio::io::duplex(8192);
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\nGET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();

        handle_connection(&server, server_stream).await;

        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8(out).unwrap();

        // 2 回分の応答がそのまま連結され、いずれも 204 のステータス行から
        // 始まること（desync していれば 2 回目の応答が別のバイト列から
        // 始まり "HTTP/1.1 204" に一致しなくなる）。
        // `Date` は時刻依存のため、2 行とも IMF-fixdate 形式であることを確認して取り除く。
        let without_date = strip_date_lines(&text, 2);
        let expected =
            "HTTP/1.1 204 No Content\r\n\r\nHTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
        assert_eq!(
            without_date, expected,
            "204 応答 2 連続はヘッド 2 個のみで構成され、チャンク終端の \
             混入による desync があってはならない"
        );
    }

    #[tokio::test]
    async fn http10_streaming_bodyless_status_omits_body_and_framing_headers() {
        // HTTP/1.0 経路でも同様に body・フレーミングヘッダを出力しない。
        let handler = StreamingHandler {
            status: 304,
            content_type: None,
            chunks: vec![b"leaked"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(&server, b"GET / HTTP/1.0\r\n\r\n").await;

        assert!(response.starts_with("HTTP/1.1 304 Not Modified\r\n"));
        assert!(response.contains("Connection: close\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
        assert!(!response.contains("Content-Length"));
        assert!(
            !response.contains("leaked"),
            "body を持ち得ないステータスでは producer が送った chunk が \
             ワイヤへ漏れてはならない: {response:?}"
        );
        assert!(response.ends_with("\r\n\r\n"));
    }

    #[tokio::test]
    async fn streaming_backpressure_send_blocks_when_channel_is_full() {
        // バックプレッシャ: 容量超過時に send が pend することを確認する
        // （受け入れ基準 3。受信側がまだ何も読み出していない状態で容量を
        // 超えて送信を試みると `.await` で停止する）。
        let (_response, writer) = crate::streaming::StreamingResponse::channel(200, None, 1);
        writer.send(b"first".to_vec()).await.unwrap();

        let send_result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            writer.send(b"second".to_vec()),
        )
        .await;
        assert!(
            send_result.is_err(),
            "容量超過時、受信側が読み出さない限り send は完了しないはず"
        );
    }

    /// 空のチャンクはどちらの版でも何も書かず、枠と終端は HTTP/1.1 だけが書く。打ち切りでは終端を書かない。
    #[tokio::test]
    async fn streaming_framing_differs_only_by_version() {
        struct Chunks {
            finish: bool,
        }
        impl Handler for Chunks {
            fn handle(
                &self,
                _head: &RequestHead,
                _body: &[u8],
            ) -> fandhe_backend_routes::HandlerFuture {
                unreachable!("handle_streaming が常に応答する")
            }
            fn handle_streaming(
                &self,
                _head: &RequestHead,
                _body: &[u8],
            ) -> Option<StreamingResponse> {
                let (response, writer) = StreamingResponse::channel(200, None, 1);
                let finish = self.finish;
                tokio::spawn(async move {
                    for chunk in ["ab", "", "cde"] {
                        writer.send(chunk.into()).await.unwrap();
                    }
                    if finish {
                        writer.finish().await.unwrap();
                    }
                });
                Some(response)
            }
        }
        let chunked = "Transfer-Encoding: chunked\r\n";
        let close = "Connection: close\r\n";
        for (version, finish, headers, body) in [
            ("1.1", true, chunked, "2\r\nab\r\n3\r\ncde\r\n0\r\n\r\n"),
            ("1.1", false, chunked, "2\r\nab\r\n3\r\ncde\r\n"),
            ("1.0", true, close, "abcde"),
            ("1.0", false, close, "abcde"),
        ] {
            let server = Server::new().handler(Chunks { finish });
            let request = format!("GET / HTTP/{version}\r\nHost: x\r\n\r\n");
            let response = roundtrip(&server, request.as_bytes()).await;
            assert_eq!(
                strip_date_lines(&response, 1),
                format!("HTTP/1.1 200 OK\r\n{headers}\r\n{body}"),
                "HTTP/{version} finish={finish}"
            );
        }
    }

    #[tokio::test]
    async fn http10_streaming_request_gets_connection_close_and_eof_terminated_body() {
        // HTTP/1.0 リクエストへのストリーミング応答は chunked framing を
        // 使わず、Connection: close + EOF 終端。
        let handler = StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"hello"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(&server, b"GET / HTTP/1.0\r\n\r\n").await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Connection: close\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
        assert!(!response.contains("Content-Length"));
        // chunk framing を使わない生データがそのまま body として出力される。
        assert!(response.ends_with("hello"));
    }

    /// streaming 応答経路でも通常応答経路（`keep_alive_request_gets_connection_close_when_shutdown_flag_is_set`）
    /// と同様、`shutdown_flag=true`（graceful shutdown シグナル受信後）で
    /// あれば、クライアントが keep-alive を要求していても chunked ヘッドを
    /// `Connection: close` で送出することを確認する。
    #[tokio::test]
    async fn streaming_keep_alive_request_gets_connection_close_when_shutdown_flag_is_set() {
        let handler = StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"ok"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip_with_shutdown_flag(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(
            response.contains("Connection: close\r\n"),
            "shutdown_flag が立っていれば chunked ヘッドも Connection: close を \
             広告するはず（実際: {response:?}）"
        );
    }

    /// HTTP/1.0 のストリーミングは本文を接続の終わりで区切るため、`Connection: keep-alive` を
    /// 求められても閉じ、続けて届いている要求を受けない。
    #[tokio::test]
    async fn http10_streaming_closes_even_when_keep_alive_is_requested() {
        let server = Server::new().handler(StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"hello"],
        });
        let request = "GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n".repeat(2);
        let response = roundtrip(&server, request.as_bytes()).await;
        // 2 つ目の応答があれば、末尾に続いて一致しない。
        assert_eq!(
            strip_date_lines(&response, 1),
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello"
        );
    }

    /// 本文の送信中に停止の合図が入ったら、応答は最後まで送り、続けて届いている要求を受けない。
    #[tokio::test]
    async fn shutdown_during_streaming_body_stops_before_the_next_request() {
        /// 1 チャンク送り、合図を待ってから終える。
        struct Paused(std::sync::Mutex<Option<oneshot::Receiver<()>>>);
        impl Handler for Paused {
            fn handle(
                &self,
                _head: &RequestHead,
                _body: &[u8],
            ) -> fandhe_backend_routes::HandlerFuture {
                Box::pin(std::future::ready(Response::new(200, b"second".to_vec())))
            }
            fn handle_streaming(
                &self,
                _head: &RequestHead,
                _body: &[u8],
            ) -> Option<StreamingResponse> {
                let resume = self.0.lock().unwrap().take()?;
                let (response, writer) = StreamingResponse::channel(200, None, 1);
                tokio::spawn(async move {
                    writer.send(b"ab".to_vec()).await.unwrap();
                    resume.await.unwrap();
                    writer.finish().await.unwrap();
                });
                Some(response)
            }
        }

        let (resume_tx, resume_rx) = oneshot::channel();
        let server = Server::new().handler(Paused(std::sync::Mutex::new(Some(resume_rx))));
        let (mut client, stream) = tokio::io::duplex(4096);
        client
            .write_all("GET / HTTP/1.1\r\nHost: h\r\n\r\n".repeat(2).as_bytes())
            .await
            .unwrap();
        client.shutdown().await.unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::clone(&flag);
        let client = async move {
            let mut out = Vec::new();
            while !out.ends_with(b"2\r\nab\r\n") {
                assert_ne!(
                    client.read_buf(&mut out).await.unwrap(),
                    0,
                    "本文の前に閉じた"
                );
            }
            shutdown.store(true, Ordering::Relaxed);
            resume_tx.send(()).unwrap();
            client.read_to_end(&mut out).await.unwrap();
            String::from_utf8(out).unwrap()
        };
        let cancel = crate::plugin::UpgradeCancel::disabled();
        let (out, ()) = tokio::join!(
            client,
            handle_connection_with_permit(&server, stream, None, &flag, None, cancel)
        );
        // ヘッドは合図の前に送っているので、閉じる広告は無い。2 つ目の応答があれば、末尾に続いて一致しない。
        assert_eq!(
            strip_date_lines(&out, 1),
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n"
        );
    }

    /// `write_streaming_response` が `None`（producer が `finish` を呼ばずに drop、= 打ち切り）を
    /// 返した場合、通常応答経路の write_all 失敗時と同様に `on_response` を呼ばない
    /// ことを確認する（「on_response は完走した応答にのみ対応する」契約）。
    #[tokio::test]
    async fn streaming_abort_does_not_invoke_on_response() {
        let handler = AbortingStreamingHandler {
            chunks: vec![b"partial"],
        };
        let mw = Arc::new(RecordingMiddleware {
            events: Mutex::new(Vec::new()),
        });
        struct MwProxy(Arc<RecordingMiddleware>);
        impl Middleware for MwProxy {
            fn name(&self) -> &'static str {
                "proxy"
            }
            fn on_request(&self, head: &RequestHead) {
                self.0.on_request(head);
            }
            fn on_response(&self, head: &RequestHead, elapsed: Duration) {
                self.0.on_response(head, elapsed);
            }
        }
        let server = Server::new()
            .handler(handler)
            .middleware(MwProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;

        let events = mw.events.lock().unwrap();
        assert_eq!(
            *events,
            vec!["on_request"],
            "打ち切り（finish なし drop）では on_response を呼ばないはず: {events:?}"
        );
    }

    /// HTTP/1.0 経路でも HTTP/1.1 経路（`streaming_abort_does_not_invoke_on_response`）と同様、
    /// 打ち切り（producer が `finish` を呼ばずに drop）では `on_response` を
    /// 呼ばないことを確認する（「on_response は完走した応答にのみ対応する」契約）。
    #[tokio::test]
    async fn http10_streaming_abort_does_not_invoke_on_response() {
        let handler = AbortingStreamingHandler {
            chunks: vec![b"partial"],
        };
        let mw = Arc::new(RecordingMiddleware {
            events: Mutex::new(Vec::new()),
        });
        struct MwProxy(Arc<RecordingMiddleware>);
        impl Middleware for MwProxy {
            fn name(&self) -> &'static str {
                "proxy"
            }
            fn on_request(&self, head: &RequestHead) {
                self.0.on_request(head);
            }
            fn on_response(&self, head: &RequestHead, elapsed: Duration) {
                self.0.on_response(head, elapsed);
            }
        }
        let server = Server::new()
            .handler(handler)
            .middleware(MwProxy(Arc::clone(&mw)));

        let _ = roundtrip(&server, b"GET / HTTP/1.0\r\n\r\n").await;

        let events = mw.events.lock().unwrap();
        assert_eq!(
            *events,
            vec!["on_request"],
            "HTTP/1.0 でも打ち切り（finish なし drop）では on_response を \
             呼ばないはず: {events:?}"
        );
    }

    // --- ストリーミング応答への Interceptor::map_response 適用（イシュー #434） ---

    /// ストリーミング応答ヘッドへヘッダを追加する `Interceptor`。実際の
    /// CORS/認可プラグイン等が `map_response` でヘッダ付与する典型例を模す。
    struct AddHeaderInterceptor {
        name: &'static str,
        header: (&'static str, &'static str),
    }
    impl Interceptor for AddHeaderInterceptor {
        fn name(&self) -> &'static str {
            self.name
        }
        fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
            response
                .with_header(self.header.0.to_string(), self.header.1.to_string())
                .expect("test header は検証済み固定値")
        }
    }

    /// `map_response` が返した `Response` の body を差し替える `Interceptor`。
    /// ストリーミング応答では body が反映されず破棄されることを固定する
    /// ためのテスト専用実装。
    struct BodyInjectingInterceptor;
    impl Interceptor for BodyInjectingInterceptor {
        fn name(&self) -> &'static str {
            "body-injecting"
        }
        fn map_response(&self, _head: &RequestHead, mut response: Response) -> Response {
            response.body = b"INJECTED".to_vec();
            response
        }
    }

    /// ストリーミング応答のステータスを 204（bodyless）へ書き換える
    /// `Interceptor`。レスポンス分割回帰テスト用。
    struct RewriteToNoContentInterceptor;
    impl Interceptor for RewriteToNoContentInterceptor {
        fn name(&self) -> &'static str {
            "rewrite-to-204"
        }
        fn map_response(&self, _head: &RequestHead, mut response: Response) -> Response {
            response.status = 204;
            response
        }
    }

    /// `StreamingResponse::with_header` でヘッダを付けるテスト専用ハンドラ。
    struct HeaderStreamingHandler {
        status: u16,
        content_type: Option<&'static str>,
        headers: Vec<(&'static str, &'static str)>,
    }
    impl Handler for HeaderStreamingHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(Response::empty(599)))
        }

        fn handle_streaming(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> Option<crate::streaming::StreamingResponse> {
            let (mut response, writer) =
                crate::streaming::StreamingResponse::channel(self.status, self.content_type, 4);
            for (n, v) in &self.headers {
                response = response.with_header(*n, *v).ok()?;
            }
            tokio::spawn(async move {
                let _ = writer.send(b"foo".to_vec()).await;
                let _ = writer.finish().await;
            });
            Some(response)
        }
    }

    /// `map_response` で見えたハンドラ由来ヘッダを別ヘッダへ写す `Interceptor`。
    struct EchoSeenInterceptor;
    impl Interceptor for EchoSeenInterceptor {
        fn name(&self) -> &'static str {
            "echo-seen"
        }
        fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
            let seen = response.header("x-from-handler").is_some();
            response
                .with_header("X-Seen", if seen { "yes" } else { "no" })
                .expect("test header は検証済み固定値")
        }
    }

    const GET11: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";

    #[tokio::test]
    async fn streaming_with_header_appears_on_chunked_head() {
        let server = Server::new().handler(HeaderStreamingHandler {
            status: 200,
            content_type: Some("text/plain"),
            headers: vec![
                ("Cache-Control", "no-cache"),
                ("Set-Cookie", "a=1"),
                ("Set-Cookie", "b=2"),
                ("content-type", "text/html"),
                ("X-From-Handler", "1"),
            ],
        });
        let response = roundtrip(&server, GET11).await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.contains("Cache-Control: no-cache\r\n"));
        let a = response.find("Set-Cookie: a=1\r\n").unwrap();
        let b = response.find("Set-Cookie: b=2\r\n").unwrap();
        assert!(a < b);
        assert_eq!(
            response.matches("Transfer-Encoding: chunked\r\n").count(),
            1
        );
        assert!(!response.contains("Content-Length"));
        assert!(response.contains("Content-Type: text/plain\r\n"));
        assert!(!response.contains("text/html"));
        assert_eq!(response.matches("Content-Type:").count(), 1);
        assert!(response.contains("X-From-Handler: 1\r\n"));
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, "3\r\nfoo\r\n0\r\n\r\n");
    }

    #[tokio::test]
    async fn streaming_with_header_visible_to_map_response() {
        let server = Server::new()
            .handler(HeaderStreamingHandler {
                status: 200,
                content_type: None,
                headers: vec![("X-From-Handler", "1")],
            })
            .interceptor(EchoSeenInterceptor);
        let response = roundtrip(&server, GET11).await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.contains("X-From-Handler: 1\r\n"));
        assert!(response.contains("X-Seen: yes\r\n"));
        assert_eq!(
            response.matches("Transfer-Encoding: chunked\r\n").count(),
            1
        );
        assert!(!response.contains("Content-Length"));
        assert!(!response.contains("Content-Type"));
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, "3\r\nfoo\r\n0\r\n\r\n");
    }

    #[tokio::test]
    async fn streaming_with_header_applies_on_http10_head_and_head_request() {
        let server = Server::new().handler(HeaderStreamingHandler {
            status: 200,
            content_type: None,
            headers: vec![("Set-Cookie", "a=1")],
        });
        let r10 = roundtrip(&server, b"GET / HTTP/1.0\r\nHost: h\r\n\r\n").await;
        assert!(r10.starts_with("HTTP/1.1 200 OK\r\n"), "{r10}");
        assert!(r10.contains("Set-Cookie: a=1\r\n"));
        assert!(r10.contains("Connection: close\r\n"));
        assert!(!r10.contains("Transfer-Encoding"));
        assert!(!r10.contains("Content-Length"));
        assert!(!r10.contains("Content-Type"));
        let (_, body10) = r10.split_once("\r\n\r\n").unwrap();
        assert_eq!(body10, "foo");
        let rh = roundtrip(
            &server,
            b"HEAD / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(rh.starts_with("HTTP/1.1 200 OK\r\n"), "{rh}");
        assert!(rh.contains("Set-Cookie: a=1\r\n"));
        assert_eq!(rh.matches("Transfer-Encoding: chunked\r\n").count(), 1);
        assert!(!rh.contains("Content-Length"));
        assert!(!rh.contains("Content-Type"));
        let (_, bodyh) = rh.split_once("\r\n\r\n").unwrap();
        assert_eq!(bodyh, "");
    }

    #[tokio::test]
    async fn streaming_with_header_on_205_and_dropped_on_non_final_status() {
        let server205 = Server::new().handler(HeaderStreamingHandler {
            status: 205,
            content_type: None,
            headers: vec![("Set-Cookie", "a=1")],
        });
        let r = roundtrip(&server205, GET11).await;
        assert!(r.starts_with("HTTP/1.1 205"));
        assert!(r.contains("Set-Cookie: a=1\r\n"));
        assert!(r.contains("Content-Length: 0\r\n"));
        assert!(!r.contains("Transfer-Encoding"));
        assert!(!r.contains("Content-Type"));
        assert!(r.ends_with("\r\n\r\n"));
        assert_eq!(r.split_once("\r\n\r\n").unwrap().1, "");

        let server101 = Server::new().handler(HeaderStreamingHandler {
            status: 101,
            content_type: None,
            headers: vec![("Set-Cookie", "a=1")],
        });
        let r = roundtrip(&server101, GET11).await;
        assert!(r.starts_with("HTTP/1.1 500"));
        assert!(!r.contains("Set-Cookie"));
        assert!(!r.contains("Transfer-Encoding"));
        assert!(!r.contains("Content-Type"));
        assert!(r.contains("Content-Length: 0\r\n"));
        assert!(r.ends_with("\r\n\r\n"));
        assert_eq!(r.split_once("\r\n\r\n").unwrap().1, "");
    }

    #[tokio::test]
    async fn streaming_map_response_adds_header_to_chunked_head() {
        // `map_response` で追加したヘッダが chunked ヘッドに現れ、チャンク
        // framing・終端チャンクは既存の後方互換テストと同様に不変であること。
        let handler = StreamingHandler {
            status: 200,
            content_type: Some("text/plain"),
            chunks: vec![b"foo", b"bar"],
        };
        let server = Server::new()
            .handler(handler)
            .interceptor(AddHeaderInterceptor {
                name: "add-header",
                header: ("X-Mapped", "1"),
            });
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("X-Mapped: 1\r\n"));
        assert!(response.contains("Transfer-Encoding: chunked\r\n"));
        assert!(response.contains("3\r\nfoo\r\n"));
        assert!(response.contains("3\r\nbar\r\n"));
        assert!(response.ends_with("0\r\n\r\n"));
    }

    #[tokio::test]
    async fn streaming_map_response_body_is_discarded() {
        // `map_response` が非空 body の `Response` を返しても、ワイヤに
        // 現れるのは producer が送ったチャンクのみであること（body 破棄
        // 契約の固定、`crate::interceptor` モジュール doc を参照）。
        let handler = StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"real-chunk"],
        };
        let server = Server::new()
            .handler(handler)
            .interceptor(BodyInjectingInterceptor);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(!response.contains("INJECTED"));
        assert!(response.contains("a\r\nreal-chunk\r\n"));
        assert!(response.ends_with("0\r\n\r\n"));
    }

    #[tokio::test]
    async fn streaming_map_response_status_rewrite_to_bodyless_suppresses_framing() {
        // 200 → 204 書き換え時、ステータス行が 204・Transfer-Encoding なし・
        // 終端チャンクなしで応答が完結すること（レスポンス分割防止の回帰）。
        let handler = StreamingHandler {
            status: 200,
            content_type: None,
            chunks: vec![b"unreachable"],
        };
        let server = Server::new()
            .handler(handler)
            .interceptor(RewriteToNoContentInterceptor);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 204 No Content\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
        assert!(!response.contains("unreachable"));
        assert!(response.ends_with("\r\n\r\n"));
        assert!(!response.trim_end_matches("\r\n\r\n").ends_with('0'));
    }

    #[tokio::test]
    async fn streaming_map_response_applies_on_http10_head() {
        // HTTP/1.0 経路でも map_response のヘッダ改変が効くこと。
        let handler = StreamingHandler {
            status: 200,
            content_type: Some("text/plain"),
            chunks: vec![b"foo"],
        };
        let server = Server::new()
            .handler(handler)
            .interceptor(AddHeaderInterceptor {
                name: "add-header-http10",
                header: ("X-Mapped-10", "1"),
            });
        let response = roundtrip(&server, b"GET / HTTP/1.0\r\n\r\n").await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("X-Mapped-10: 1\r\n"));
        assert!(response.contains("Connection: close\r\n"));
        assert!(!response.contains("Transfer-Encoding"));
        // HTTP/1.0 は生データを EOF 終端するため chunk framing を持たない。
        assert!(response.ends_with("foo"));
    }

    #[tokio::test]
    async fn streaming_without_interceptor_is_unaffected_by_map_response_wiring() {
        // インターセプタ未登録時のストリーミング応答は従来と同一
        // （後方互換、`crate::interceptor` モジュール doc の
        // pay-for-what-you-use 節と対応）。
        let handler = StreamingHandler {
            status: 200,
            content_type: Some("text/plain"),
            chunks: vec![b"foo", b"bar"],
        };
        let server = Server::new().handler(handler);
        let response = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Transfer-Encoding: chunked\r\n"));
        assert!(response.contains("Content-Type: text/plain\r\n"));
        assert!(response.contains("3\r\nfoo\r\n"));
        assert!(response.contains("3\r\nbar\r\n"));
        assert!(response.ends_with("0\r\n\r\n"));
    }

    // `drain_listener_backlog`（イシュー #501）の単体テスト。実 `TcpListener`
    // を bind し、意図的に `accept()` を呼ばずにクライアント接続することで
    // kernel の accept backlog を決定的に作る。

    /// `TcpListener` を bind し、`n` 本のクライアント接続を確立して backlog に
    /// 滞留させる。テスト側は `accept()` を一切呼ばないため、返した listener
    /// の backlog には確実に `n` 件が滞留している。
    async fn listener_with_backlog(n: usize) -> TcpListener {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind は成功する");
        let addr = listener.local_addr().expect("local_addr は成功する");
        for _ in 0..n {
            // 接続確立後は何も送受信せず即座に drop してよい。3-way
            // handshake が完了した時点で kernel backlog に積まれる。
            let _ = TcpStream::connect(addr).await.expect("connect は成功する");
        }
        // backlog への到着は非同期のため、テストの決定性を保つ短い猶予を
        // 置く（`try_acquire`/`poll_accept` はここでは呼ばない）。
        tokio::time::sleep(Duration::from_millis(50)).await;
        listener
    }

    // イシュー #1260: listen backlog の設定。accept を呼ばずに接続を張り続け、accept キューが
    // あふれる（SYN が捨てられ connect が完了しなくなる）までに確立できた件数を数える。
    // Linux の accept キューは backlog + 1 件まで受ける。kernel は `net.core.somaxconn` で
    // 頭打ちにするため、期待値はそれとの小さい方。

    /// `/proc/sys/net/core/somaxconn`（読めなければ kernel 既定の 4096 とみなす）。
    #[cfg(target_os = "linux")]
    fn somaxconn() -> usize {
        std::fs::read_to_string("/proc/sys/net/core/somaxconn")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(4096)
    }

    /// `addr` へ、accept されないまま確立できる接続数を数える（最初の未完了で打ち切る）。
    /// 確立した接続はこの関数の中で保持し、戻る直前に閉じる（保持中は accept キューが埋まったまま）。
    #[cfg(target_os = "linux")]
    async fn count_unaccepted_connections(addr: SocketAddr, cap: usize) -> usize {
        let mut held = Vec::new();
        for _ in 0..cap {
            match tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(addr)).await {
                Ok(Ok(stream)) => held.push(stream),
                _ => break,
            }
        }
        held.len()
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn listen_backlog_is_configurable() {
        assert_eq!(DEFAULT_LISTEN_BACKLOG, 1024);
        assert_eq!(Server::new().limits().listen_backlog, 1024);

        let small = Server::new()
            .listen_backlog(64)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        let n = count_unaccepted_connections(small.local_addr().unwrap(), 400).await;
        let want = 64.min(somaxconn());
        assert!((want..=want + 2).contains(&n), "backlog=64 の確立数: {n}");

        let big = Server::new()
            .listen_backlog(256)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        let n = count_unaccepted_connections(big.local_addr().unwrap(), 400).await;
        let want = 256.min(somaxconn());
        assert!((want..=want + 2).contains(&n), "backlog=256 の確立数: {n}");
    }

    #[tokio::test]
    async fn bind_clamps_extreme_max_connections() {
        let bound = Server::new()
            .max_connections(usize::MAX)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        assert_eq!(
            bound.permit_total as usize,
            bound.connection_limit.available_permits()
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(bound.permit_total, u32::MAX);
        let zero = Server::new()
            .max_connections(0)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        assert_eq!(zero.permit_total, 1);
    }

    #[tokio::test]
    async fn listen_backlog_is_carried_to_rebind_handle() {
        // rebind 後の listener は accept ループが接続を消費するため、実効値ではなく、
        // `RebindHandle` が設定値を引き継ぐこと（`bind_listener` へ渡る値）を確かめる。
        let mut bound = Server::new()
            .listen_backlog(512)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        assert_eq!(bound.rebind_handle().backlog, 512);
        // 2 回目の取得（既存チャネルの再利用経路）でも同じ値を引き継ぐ。
        assert_eq!(bound.rebind_handle().backlog, 512);
        let mut default = Server::new().bind("127.0.0.1:0").await.unwrap();
        assert_eq!(default.rebind_handle().backlog, DEFAULT_LISTEN_BACKLOG);
    }

    #[test]
    fn listen_backlog_zero_is_clamped_to_one() {
        assert_eq!(Server::new().listen_backlog(0).limits().listen_backlog, 1);
        assert_eq!(
            Server::new().limits().listen_backlog,
            DEFAULT_LISTEN_BACKLOG
        );
    }

    #[tokio::test]
    async fn drain_backlog_collects_pending_connections() {
        let listener = listener_with_backlog(3).await;
        let connection_limit = Arc::new(Semaphore::new(10));

        let drained = drain_listener_backlog(
            &listener,
            &connection_limit,
            10,
            &crate::diagnostics::StderrDiagnostics,
        )
        .await;

        assert_eq!(drained.len(), 3);
        // 3 件分の permit が消費されたまま drained 側が保持している
        // （呼び出し元が回収した接続をサーブする前提、permit ゲートを
        // 迂回しないフェイルクローズ設計）。
        assert_eq!(connection_limit.available_permits(), 7);
        // イシュー #587: rebind backlog 経由で回収した接続にも TCP_NODELAY
        // が適用済みであること（`drain_listener_backlog` 内の
        // `configure_accepted_stream` 呼び出しの回帰確認）。
        for (stream, _, _) in &drained {
            assert!(
                stream.nodelay().expect("nodelay() は成功する"),
                "drain_listener_backlog が回収した接続は TCP_NODELAY が有効であるべき"
            );
        }
    }

    #[tokio::test]
    async fn drain_backlog_stops_at_permit_exhaustion() {
        let listener = listener_with_backlog(2).await;
        // permit を 1 個しか持たないセマフォ: 2 件目の drain 試行は
        // `try_acquire_owned` が失敗し、そこで即座に打ち切られる
        // （同時接続数上限を迂回しない fail-closed 契約）。
        let connection_limit = Arc::new(Semaphore::new(1));

        let drained = drain_listener_backlog(
            &listener,
            &connection_limit,
            10,
            &crate::diagnostics::StderrDiagnostics,
        )
        .await;

        assert_eq!(drained.len(), 1);
        assert_eq!(connection_limit.available_permits(), 0);
    }

    #[tokio::test]
    async fn drain_backlog_stops_at_max_cap() {
        let listener = listener_with_backlog(2).await;
        let connection_limit = Arc::new(Semaphore::new(10));

        // `max=1` により 2 件目の滞留接続は回収されない（件数上限による
        // 有界性、`BACKLOG_DRAIN_LIMIT` の doc を参照）。
        let drained = drain_listener_backlog(
            &listener,
            &connection_limit,
            1,
            &crate::diagnostics::StderrDiagnostics,
        )
        .await;

        assert_eq!(drained.len(), 1);
        assert_eq!(connection_limit.available_permits(), 9);
    }

    #[tokio::test]
    async fn drain_backlog_returns_empty_when_no_pending() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind は成功する");
        let connection_limit = Arc::new(Semaphore::new(10));

        // backlog が空の状態で await してもハングしない
        // （`poll_accept` の最初の `Pending` で即座に打ち切る非ブロッキング
        // 契約、`drain_listener_backlog` の doc「有界性」を参照）。
        let drained = tokio::time::timeout(
            Duration::from_millis(200),
            drain_listener_backlog(
                &listener,
                &connection_limit,
                10,
                &crate::diagnostics::StderrDiagnostics,
            ),
        )
        .await
        .expect("backlog 空でもタイムアウトせず即座に返る");

        assert!(drained.is_empty());
        assert_eq!(connection_limit.available_permits(), 10);
    }

    /// 接続がカーネルの accept キューにあるのに tokio の readiness が未反映（`poll_accept` が
    /// `Pending`）でも、drain は直接 accept で回収する。登録し直した直後の listener は readiness が
    /// 空で、current_thread で await を挟まなければリアクタも回らないので、その状態のまま drain を呼べる。
    #[cfg(unix)]
    #[tokio::test]
    async fn drain_backlog_collects_connection_not_yet_reflected_in_readiness() {
        let listener = listener_with_backlog(1).await;
        let std_listener = listener.into_std().expect("into_std は成功する");

        // 新しい登録の readiness は空なので、`poll_accept` は syscall を試さず `Pending` を返す。
        let listener = TcpListener::from_std(std_listener).expect("from_std は成功する");
        let connection_limit = Arc::new(Semaphore::new(10));
        let drained = drain_listener_backlog(
            &listener,
            &connection_limit,
            10,
            &crate::diagnostics::StderrDiagnostics,
        )
        .await;

        assert_eq!(drained.len(), 1, "readiness 未反映の接続も回収されるべき");
        assert_eq!(connection_limit.available_permits(), 9);
        assert!(drained[0].0.nodelay().expect("nodelay() は成功する"));
    }

    /// 差し替え時に旧 listener の accept キューに載っている接続は drain され 200 で応答される
    /// （#501 の契約）。rebind を `run()` 前に送り、ループの最初の反復で drain 経路を必ず通す。
    /// connect 完了をキュー到着とみなす前提は macOS で成り立たないため、統合テストではなくここで固定する。
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn rebind_serves_connection_queued_in_old_backlog() {
        use tokio::io::AsyncWriteExt as _;

        let server = Server::new().handler(FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        });
        let mut bound = server.bind("127.0.0.1:0").await.expect("bind は成功する");
        let old_addr = bound.local_addr().expect("local_addr は成功する");
        let _ = bound.rebind_handle();

        let mut client = TcpStream::connect(old_addr)
            .await
            .expect("connect は成功する");
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
            .await
            .expect("write は成功する");
        // accept キューへの到着を待つ（`listener_with_backlog` と同じ猶予。到着を非破壊に
        // 観測する safe な手段が無いため。drain は readiness に依らないので反映は待たなくてよい）。
        tokio::time::sleep(Duration::from_millis(50)).await;

        // ループの最初のポーリングで rebind が accept に勝つよう、`run()` の前に送っておく。
        let new_listener = bind_listener("127.0.0.1:0", DEFAULT_LISTEN_BACKLOG)
            .await
            .expect("新 listener の bind は成功する");
        let (reply, reply_rx) = oneshot::channel();
        bound
            .rebind
            .as_ref()
            .expect("rebind_handle で生成済み")
            .tx
            .send(RebindCommand {
                listener: new_listener,
                reply,
            })
            .await
            .expect("rebind コマンドの送信は成功する");

        let run_task = tokio::spawn(bound.run());
        tokio::time::timeout(Duration::from_secs(5), reply_rx)
            .await
            .expect("rebind はタイムアウトせず完了する")
            .expect("reply を受け取る");

        let mut response = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut response))
            .await
            .expect("応答の読み取りは有界時間で終わる");
        assert!(read.is_ok(), "応答を最後まで読めるべき（read: {read:?}）");
        let text = String::from_utf8_lossy(&response);
        // Date を除いた応答全体（ステータス行・ヘッダ・ボディ）が一致する。
        assert_eq!(
            strip_date_lines(&text, 1),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            "旧 listener のキューにあった接続は drain されて 200 になるべき"
        );
        run_task.abort();
    }

    /// クライアントを `n` 件 accept キューに積んだ `BoundServer` を作る。`send_request` が true なら各クライアントは要求も書く。
    #[cfg(unix)]
    async fn bound_with_queued_clients(
        server: Server,
        n: usize,
        send_request: bool,
    ) -> (BoundServer, Vec<TcpStream>) {
        use tokio::io::AsyncWriteExt as _;
        let bound = server.bind("127.0.0.1:0").await.expect("bind は成功する");
        let addr = bound.local_addr().expect("local_addr は成功する");
        let mut clients = Vec::new();
        for _ in 0..n {
            let mut c = TcpStream::connect(addr).await.expect("connect は成功する");
            if send_request {
                c.write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n")
                    .await
                    .expect("write は成功する");
            }
            clients.push(c);
        }
        // accept キューへの到着待ち（`listener_with_backlog` と同じ猶予）。
        tokio::time::sleep(Duration::from_millis(50)).await;
        (bound, clients)
    }

    #[cfg(unix)]
    fn fixed_ok_handler() -> FixedHandler {
        FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        }
    }

    /// 最終 shutdown 時に accept キューにあった接続は 200（`Connection: close`）で応答される（#1420）。
    /// 既に Ready の shutdown future で、最初のポーリングから shutdown が accept に勝つ。
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_serves_connection_queued_in_backlog() {
        let server = Server::new().handler(fixed_ok_handler());
        let (bound, mut clients) = bound_with_queued_clients(server, 1, true).await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            bound.run_loop_with(std::future::ready(()), SingleWorker::new()),
        )
        .await
        .expect("shutdown は有界時間で戻る");
        assert!(result.is_ok());

        let mut response = Vec::new();
        let read = tokio::time::timeout(
            Duration::from_secs(5),
            clients[0].read_to_end(&mut response),
        )
        .await
        .expect("応答の読み取りは有界時間で終わる");
        assert!(read.is_ok(), "read: {read:?}");
        assert_eq!(
            strip_date_lines(&String::from_utf8_lossy(&response), 1),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        );
    }

    /// 回収は `max_connections` を迂回しない。permit 1 に対し応答を受け取れるのは 1 件だけ。
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_backlog_drain_is_bounded_by_max_connections() {
        let server = Server::new().handler(fixed_ok_handler()).max_connections(1);
        let (bound, mut clients) = bound_with_queued_clients(server, 2, true).await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            bound.run_loop_with(std::future::ready(()), SingleWorker::new()),
        )
        .await
        .expect("shutdown は有界時間で戻る");
        assert!(result.is_ok());

        // 応答を受け取った接続は、応答全体（ステータス行・ヘッダ・ボディ）が一致する。
        // permit のない接続は何も受け取らない（途中までの応答も許さない）。
        let mut served = 0;
        for c in &mut clients {
            let mut response = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut response))
                .await
                .expect("読み取りは有界時間で終わる");
            if response.is_empty() {
                continue;
            }
            assert_eq!(
                strip_date_lines(&String::from_utf8_lossy(&response), 1),
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
            served += 1;
        }
        assert_eq!(served, 1);
    }

    /// 要求を送らない回収済み接続があっても、shutdown は grace を超えて待たず、
    /// `ShutdownGraceExceeded` を 1 回通知する。
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_with_silent_queued_connection_returns_within_grace() {
        let grace = Duration::from_millis(300);
        let exceeded = Arc::new(AtomicUsize::new(0));
        let sink_count = Arc::clone(&exceeded);
        let server = Server::new()
            .handler(fixed_ok_handler())
            .shutdown_grace_period(grace)
            .diagnostics(move |event: &crate::diagnostics::DiagnosticEvent<'_>| {
                if matches!(
                    event,
                    crate::diagnostics::DiagnosticEvent::ShutdownGraceExceeded { grace: g }
                        if *g == grace
                ) {
                    sink_count.fetch_add(1, Ordering::SeqCst);
                }
            });
        let (bound, _clients) = bound_with_queued_clients(server, 1, false).await;
        let started = std::time::Instant::now();
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            bound.run_loop_with(std::future::ready(()), SingleWorker::new()),
        )
        .await
        .expect("shutdown は有界時間で戻る");
        let elapsed = started.elapsed();
        assert!(result.is_ok());
        assert!(elapsed >= grace, "elapsed={elapsed:?}");
        assert!(elapsed < Duration::from_secs(2), "elapsed={elapsed:?}");
        // カスタムシンクへの通知は OS スレッドで行われ、戻った時点で届いている保証はない。
        // 有界時間だけ待つ（`tests/diagnostics.rs` と同じ形）。
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while exceeded.load(Ordering::SeqCst) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "ShutdownGraceExceeded は有界時間内に届く"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(exceeded.load(Ordering::SeqCst), 1);
    }

    // `configure_accepted_stream`（イシュー #587）の単体テスト。実
    // `TcpListener` で accept した実ソケットに対して TCP_NODELAY が
    // 有効化されることを確認する（`run_until` の主 accept ループが呼ぶ
    // ものと同一関数）。

    #[tokio::test]
    async fn configure_accepted_stream_enables_nodelay() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind は成功する");
        let addr = listener.local_addr().expect("local_addr は成功する");

        let accept_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept は成功する");
            configure_accepted_stream(&stream, &crate::diagnostics::StderrDiagnostics);
            assert!(
                stream.nodelay().expect("nodelay() は成功する"),
                "configure_accepted_stream 適用後は TCP_NODELAY が有効であるべき"
            );
        });

        let _client = TcpStream::connect(addr).await.expect("connect は成功する");
        accept_task.await.expect("accept task は panic しない");
    }

    // --- Middleware::on_response_with_status（イシュー #721） ---

    /// 通常応答経路（200）で送出ステータスがそのまま観測されること
    /// （受入基準 1）。
    #[tokio::test]
    async fn middleware_observes_status_for_normal_response() {
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![200]);
    }

    /// ハンドラ未登録（既定 404）でも送出ステータスがそのまま観測される
    /// こと。
    #[tokio::test]
    async fn middleware_observes_404_when_no_handler() {
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new().middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![404]);
    }

    /// `RequestGate` 拒否応答（401）のステータスが観測されること
    /// （ゲート拒否経路の呼び出し箇所の回帰防止）。
    #[tokio::test]
    async fn middleware_observes_gate_reject_status() {
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .gate(RequireAuthGate)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![401]);
    }

    /// `Interceptor::map_response` によるステータス書き換え（200 → 418）後、
    /// 送出した書き換え後の値が観測されること。
    #[tokio::test]
    async fn middleware_observes_status_after_interceptor_map_response() {
        struct RewriteTo418;
        impl Interceptor for RewriteTo418 {
            fn name(&self) -> &'static str {
                "rewrite-to-418"
            }
            fn map_response(&self, _head: &RequestHead, mut response: Response) -> Response {
                response.status = 418;
                response
            }
        }
        let handler = FixedHandler {
            status: 200,
            body: b"ok",
            calls: AtomicUsize::new(0),
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .interceptor(RewriteTo418)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![418]);
    }

    /// ストリーミング応答（HTTP/1.1 chunked、201 完走）で送出ステータスが
    /// 観測されること。
    #[tokio::test]
    async fn middleware_observes_streaming_status() {
        let handler = StreamingHandler {
            status: 201,
            content_type: None,
            chunks: vec![b"ok"],
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![201]);
    }

    /// ストリーミング応答の HTTP/1.0 経路でも送出ステータスが観測される
    /// こと。
    #[tokio::test]
    async fn middleware_observes_streaming_status_on_http10() {
        let handler = StreamingHandler {
            status: 201,
            content_type: None,
            chunks: vec![b"ok"],
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(&server, b"GET / HTTP/1.0\r\n\r\n").await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![201]);
    }

    /// ストリーミング応答の bodyless ステータス（204）完走経路でも送出
    /// ステータスが観測されること。
    #[tokio::test]
    async fn middleware_observes_streaming_bodyless_status() {
        let handler = StreamingHandler {
            status: 204,
            content_type: None,
            chunks: vec![],
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
        )
        .await;

        assert_eq!(*mw.statuses.lock().unwrap(), vec![204]);
    }

    /// 打ち切り（producer が `finish` を呼ばずに drop）では新フック
    /// `on_response_with_status` も呼ばれないこと（既存
    /// `streaming_abort_does_not_invoke_on_response` の対、「応答が完走した
    /// 場合にのみ呼ぶ」契約の新フックへの継承確認）。
    #[tokio::test]
    async fn streaming_abort_does_not_invoke_on_response_with_status() {
        let handler = AbortingStreamingHandler {
            chunks: vec![b"partial"],
        };
        let mw = Arc::new(StatusRecordingMiddleware {
            statuses: Mutex::new(Vec::new()),
        });
        let server = Server::new()
            .handler(handler)
            .middleware(StatusProxy(Arc::clone(&mw)));

        let _ = roundtrip(
            &server,
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;

        assert!(
            mw.statuses.lock().unwrap().is_empty(),
            "打ち切り（finish なし drop）では on_response_with_status を \
             呼ばないはず: {:?}",
            mw.statuses.lock().unwrap()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_on_worker_runs_loop_on_other_thread_and_relays_shutdown() {
        let caller = std::thread::current().id();
        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let result = run_on_worker_with_shutdown(std::future::ready(()), |stop| async move {
            tid_tx.send(std::thread::current()).unwrap();
            stop.await.unwrap();
            Ok(())
        })
        .await;
        assert!(result.is_ok());
        let worker = tid_rx.recv().unwrap();
        assert_ne!(worker.id(), caller);
        assert!(worker.name().unwrap_or("").contains("worker"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_on_worker_propagates_panic() {
        let handle = tokio::spawn(async {
            run_on_worker_with_shutdown(std::future::pending::<()>(), |_stop| async {
                panic!("boom");
                #[allow(unreachable_code)]
                Ok(())
            })
            .await
        });
        let err = handle.await.unwrap_err();
        assert!(err.is_panic());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_on_worker_aborts_task_when_outer_future_dropped() {
        struct Flag(Arc<AtomicBool>);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = Flag(Arc::clone(&dropped));
        let outer = run_on_worker_with_shutdown(std::future::pending::<()>(), |_stop| async move {
            let _guard = guard;
            std::future::pending::<io::Result<()>>().await
        });
        let _ = tokio::time::timeout(Duration::from_millis(100), outer).await;
        for _ in 0..100 {
            if dropped.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("ループタスクが abort されなかった");
    }
}

//! ユーザー定義 WebSocket メッセージハンドラ API。
//!
//! `crate::session` はこのモジュールが定義する [`WsMessageHandler`] を
//! Text/Binary メッセージ受信ごとに呼び出し、返り値（[`WsOutcome`]）に
//! 従って返信送出・セッション継続/終了を判断する。tokio-tungstenite の
//! `Message` 型を公開 API へ漏らさないよう、内部依存のバージョン更新から
//! 絶縁する独自表現 [`WsMessage`] を介する（`docs/design/plugin-boundary.md`
//! 5.2 節、依存方向はコア → 本クレートの単方向のみで、本クレートは
//! `fandhe-backend-core` に依存しない制約は不変）。
//!
//! `async fn` はトレイトオブジェクトと非互換のため、`crates/plugin-graphql`
//! の先例（`BoxExecuteFn`）に倣い型消去する。型消去先は本クレート独自の
//! [`BoxFuture`]（`futures_util::future::BoxFuture` と同一定義で、既存実装も
//! そのままコンパイルが通る）。本エイリアスを使えば `futures-util` を直接の依存に加えずに実装でき、
//! 外部クレートの型を再公開しないのは `futures-util` を利用者の公開依存にしない（pay-for-what-you-use）ため。

use std::error::Error as StdError;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use fandhe_backend_http::extensions::RequestExtensions;
use fandhe_backend_http::request::RequestHead;
use tokio::sync::{mpsc, watch};

/// [`WsMessageHandler::on_message`] 等が返す型消去済み非同期処理
/// （イシュー #723）。
///
/// `futures_util::future::BoxFuture<'a, T>` と完全に同一の型
/// （`Pin<Box<dyn Future<Output = T> + Send + 'a>>`）を本クレートが独自に
/// 定義したもの。同一の型であるため、既存実装が
/// `futures_util::future::BoxFuture` を書いていてもそのままコンパイルが
/// 通る（後方互換、型は区別されない）。利用者はどちらの名前で書いても
/// 構わないが、本エイリアス経由なら `futures-util` を直接の依存に加える
/// 必要がない（外部クレートの項目を再公開せず本クレートが型を定義して
/// いるため、`futures-util` のバージョン更新から利用者の公開 API を
/// 絶縁できる）。
///
/// `Send` 境界は、ハンドラの `Future` が tokio のマルチスレッドランタイム
/// 上でセッションタスクを越えて駆動されるために必要。`'a` は多くの場合
/// `&self`（またはそれを含むコンテキスト引数）の借用に結びつく。
///
/// # Examples
///
/// ```
/// use fandhe_backend_plugin_websocket::BoxFuture;
/// use fandhe_backend_plugin_websocket::handler::{
///     WsMessage, WsMessageHandler, WsOutcome, WsHandlerError,
/// };
///
/// // `futures-util` を一切 import せずにハンドラを実装できる。
/// struct Echo;
///
/// impl WsMessageHandler for Echo {
///     fn name(&self) -> &'static str {
///         "echo"
///     }
///
///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
///     }
/// }
///
/// let config = fandhe_backend_plugin_websocket::WebSocketConfig::default().with_handler(Echo);
/// assert_eq!(config.handler_name(), "echo");
/// ```
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// ユーザーコードとやり取りするメッセージ表現。
///
/// tokio-tungstenite の `Message` から変換して [`WsMessageHandler::on_message`]
/// へ渡される（`crate::session` が変換を担う）。Ping/Pong/Close は
/// tungstenite 側で既存どおり処理されるため、本 API には現れない
/// （ハンドラは Text/Binary のみを扱う契約）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    /// UTF-8 検証済みのテキストフレーム（結合済み）。
    Text(String),
    /// バイナリフレーム（結合済み）。
    Binary(Vec<u8>),
}

/// [`WsMessageHandler::on_message`] の処理結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsOutcome {
    /// 返信メッセージ群（0 件以上）を到着順に送出し、セッションを継続する。
    /// 空の `Vec` は「返信なしで継続」を表す。
    Reply(Vec<WsMessage>),
    /// サーバ側から Close ハンドシェイクを開始し、セッションを正常終了する。
    ///
    /// 送信キューの flush（イシュー #711）: `on_message`（`on_message_with_ctx`）
    /// 内で本 variant を返す前に [`WsSender::send`] で push したメッセージは、
    /// `WebSocketConfig::close_grace`（既定 10 秒）超過・世代キャンセル・送出
    /// 失敗で打ち切られない限り、Close フレームより先に送出される。Close 処理の
    /// 開始時点で送信キューは封鎖され（`crate::session::flush_outbound`）、以後の
    /// `WsSender::send` 呼び出しはすべて [`WsSendError`] で失敗する（同じ
    /// クローンを保持する別タスクからの送信も対象）。打ち切られた場合、残りの
    /// メッセージと Close フレームは送出されずにセッションが終了する（二次 DoS
    /// 対策。`crate::session::FlushOutcome::TimedOut` 参照）。
    Close,
}

/// `crate::channel` の既定容量（イシュー #671。`crate::lib::handle_upgrade_with_peer_addr`
/// が `on_open` 呼び出し前に毎接続 1 個生成する `WsSender`/`Receiver` ペアの
/// バッファサイズ）。
///
/// `crates/core/src/streaming.rs` の `DEFAULT_CHANNEL_CAPACITY = 8`（レスポンス
/// ストリーミング用 bounded mpsc の既定容量）と同じ値・同じ考え方を踏襲する
/// （無制限バッファ化による DoS を避ける、`.claude/rules/security.md`）。
/// `WebSocketConfig::with_outbound_capacity`（イシュー #709）未指定時の既定値。
pub(crate) const DEFAULT_OUTBOUND_CAPACITY: usize = 8;

/// ユーザーハンドラが返すエラーの型消去（`Box<dyn Error + Send + Sync>`）。
///
/// `Display` はユーザーが与えた文脈のみを表示する契約とし、受信メッセージの
/// ペイロードを本型自身が付加することはない（ログ・診断名にリクエスト内容を
/// 含めない、`.claude/rules/security.md`）。ペイロードを含めるかどうかの
/// 責務はユーザーハンドラ実装側にあり、本 API はそれを強制も検査もしない点に
/// 留意する。
#[derive(Debug)]
pub struct WsHandlerError(Box<dyn StdError + Send + Sync>);

impl WsHandlerError {
    /// 任意のエラーからハンドラエラーを構築する。
    pub fn new(err: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self(err.into())
    }
}

impl fmt::Display for WsHandlerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "websocket handler error: {}", self.0)
    }
}

impl StdError for WsHandlerError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self.0.as_ref())
    }
}

/// プロセス内で一意な WebSocket 接続識別子。
///
/// `on_open`（[`WsOpenContext::conn_id`]）・`on_message_with_ctx`
/// （[`WsConnContext::conn_id`]）の双方で同一接続なら同じ値が観測される。
/// `crate::lib::handle_upgrade_with_peer_addr` が 101 応答送出成功後に `Self::next`（`pub(crate)`）で
/// 1 回だけ発行し、同一セッションの生存期間中は変わらない（設計は
/// `docs/design/ws-connection-context-and-close.md` 3 節）。利用者は上記アクセサ経由でのみ
/// 取得する（本型自身に構築 API は公開しない）。
///
/// # 一意性の範囲・セキュリティ上の注意
///
/// 一意性は**単一プロセス内**（複数の `WebSocketConfig` 登録をまたいでも一意）に限り、
/// プロセス再起動・複数プロセス・分散環境をまたいだ一意性は保証しない。発行元は `AtomicU64`
/// （`unsafe` 不使用）のみで、クライアント入力からは一切導出されない。値は単調増加する連番であり**推測可能**
/// なため、認可トークンやセッションの秘密として使ってはならない（識別子であって資格情報では
/// ない、`.claude/rules/security.md`）。u64 を使い切ることは実用上の懸念にならない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WsConnId(u64);

/// [`WsConnId`] の発行カウンタ（イシュー #704）。プロセス起動時 1 から
/// 単調増加する（`0` を「未発行」の番兵として予約する意図はなく、単に
/// 開始値を 1 とする慣習に揃えただけ。`Relaxed` で十分な理由は、この
/// カウンタが「他のメモリ操作との happens-before 関係」を要求しない
/// 単純な一意値発行専用であるため）。
static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

impl WsConnId {
    /// 新しい一意な接続 ID を発行する（`pub(crate)`。`crate::handle_upgrade_with_peer_addr`
    /// が 101 応答送出成功後に 1 回だけ呼ぶ。クライアント入力から独立した
    /// サーバー側発行専用のため公開 API にはしない）。
    pub(crate) fn next() -> Self {
        Self(NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for WsConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// セッション（`crate::session::run_session`）がどの経路で終了したかを表す終了理由
/// （設計は `docs/design/ws-connection-context-and-close.md` 4 節）。
///
/// `crate::session::run_session_inner` が全終了経路（クライアントの Close・EOF・idle timeout・
/// shutdown/rebind キャンセル・受信上限超過・プロトコル/IO エラー・ハンドラの Close・ハンドラの
/// エラー）ごとに算出し、`crate::session::run_session`（既存の公開シグネチャを保つ薄いラッパー）
/// がこの値を [`WsMessageHandler::on_close`] へ渡してから `Result<(), WsError>` を返す
/// （`on_open` が呼ばれた接続についてのみちょうど 1 回呼ぶフェイルクローズ対称契約は
/// [`WsMessageHandler::on_close`] の doc を参照）。`#[non_exhaustive]` のため、下流の `match` は
/// ワイルドカード腕（`_ => ...`）を必要とする（variant の追加は非破壊変更、設計 7 節）。
///
/// # 情報露出の最小化（`.claude/rules/security.md`）
///
/// クライアントが送った Close reason 文字列・URL パラメータ等の payload を一切保持しない
/// `Copy` な種別値のみで構成する。`Debug` 出力にも機密は含まれない。
///
/// ```
/// use fandhe_backend_plugin_websocket::handler::{CloseReason, FailureKind};
///
/// fn describe(reason: CloseReason) -> &'static str {
///     match reason {
///         CloseReason::ClientClose => "client closed",
///         CloseReason::Eof => "eof",
///         CloseReason::IdleTimeout => "idle timeout",
///         CloseReason::Cancelled => "cancelled",
///         CloseReason::HandlerClose => "handler closed",
///         CloseReason::MessageTooLarge => "message too large",
///         CloseReason::Failed(FailureKind::Io) => "io failure",
///         // `#[non_exhaustive]` のため他の `Failed(_)` はワイルドカードで拾う。
///         _ => "other",
///     }
/// }
///
/// let reason = CloseReason::ClientClose;
/// assert_eq!(describe(reason), "client closed");
/// // `Copy` + `PartialEq` を持つため値のコピー・比較ができる。
/// let copied = reason;
/// assert_eq!(reason, copied);
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// クライアントが Close フレームを送出した（正常終了）。
    ClientClose,
    /// Close ハンドシェイクなしに接続が切断された（読み取り EOF）。
    ///
    /// 到達経路は 2 つある（`crate::session::SessionFailure::recv` が
    /// 分類）。(1) `ws.next()` が `None` を返す経路（`ConnectionClosed`/
    /// `AlreadyClosed` 到達後の fused 呼び出し等）で、この場合セッション
    /// 側の `Result` は `Ok(())`。(2) tokio-tungstenite 0.30 で Close
    /// フレームなしの TCP 切断が観測される主経路である
    /// `tungstenite::Error::Protocol(ProtocolError::
    /// ResetWithoutClosingHandshake)` で、この場合 `Result` は
    /// `Err(WsError::Protocol(_))`（読み取り自体は失敗している）。
    /// いずれも「Close ハンドシェイクなしの切断」という本 variant の
    /// 定義に一致する。
    Eof,
    /// `WebSocketConfig::idle_timeout` の期限内にクライアントからの
    /// フレームが届かず、アイドルと判定してサーバー側から切断した。
    IdleTimeout,
    /// コアの世代キャンセルシグナル（最終 graceful shutdown・rebind
    /// 世代 drain）発火によりサーバー側から切断した。
    Cancelled,
    /// ユーザーハンドラ（`WsMessageHandler`）が `WsOutcome::Close` を
    /// 返し、サーバー側から Close ハンドシェイクを開始した。
    HandlerClose,
    /// 受信メッセージが `max_message_size` / `max_frame_size` を超過した
    /// （tungstenite 側で強制、`tungstenite::Error::Capacity` 経由）。
    MessageTooLarge,
    /// 上記以外の失敗で終了した。詳細種別は [`FailureKind`] のみを運び、
    /// `WsError`（I/O・プロトコルエラーの詳細）自体はここには含まれない
    /// （`WsError` は `Clone` を実装しないため、また情報露出を最小化する
    /// ため。エラー詳細は `Result` 側（`crate::session::run_session_inner`
    /// の戻り値の第 2 要素）から取得する）。
    Failed(FailureKind),
    /// [`WsSender::close`] によるサーバー起点の Close ハンドシェイク
    /// （イシュー #710）。ハンドラの戻り値 `WsOutcome::Close`
    /// （[`Self::HandlerClose`]）とは呼び出し経路が異なり、`on_open` 等から
    /// 任意タイミングで（`on_message` の外からも）呼べる `WsSender::close`
    /// によって開始された終了を表す。close 時点でキュー済みだった
    /// [`WsSender::send`] の push は Close フレームより先に送出される（順序
    /// 保証）。ただし close の要求から `close_grace` 超過・送信の時間の上限・世代キャンセル・idle timeout・送出失敗で
    /// 打ち切られた場合は、残りの push と Close フレームを送らずに終了する
    /// （`close_grace` 超過のときも理由は本 variant。送信の時間の上限・世代キャンセル・idle timeout
    /// が先に発火したときはその理由になる。詳細は [`WsSender::close`] の doc）。
    SenderClose,
    /// `WebSocketConfig::with_ping_interval` の Ping keepalive（イシュー #713）で、
    /// サーバー側から切断した。
    ///
    /// `idle_timeout`（[`Self::IdleTimeout`]）とは独立した死活監視で、
    /// クライアントが受信専用（サーバー起点 push を受けているだけ）でも
    /// 発火しうる（Ping 送出自体は `idle_timeout` をリセットしない契約、
    /// `crate::session` モジュール doc を参照）。検出経路は次の 2 つ:
    ///
    /// - 送出済みの Ping から `pong_timeout` 以内に Pong が届かなかった
    ///   （期限後、受信待ちで読めるフレームがなくなった時点で判定する。
    ///   フレームが途切れず届いている間は発火しない）。
    /// - Ping・Pong・Reply・outbound push 等の 1 回の送出が、書き込みが最初に
    ///   待ちに入ってから `pong_timeout` の間に終わらなかった（相手の受信
    ///   バッファが詰まっている場合）。
    PongTimeout,
    /// セッション中の 1 回の送信（返信・push・相手の Ping への Pong）が、書き込みが
    /// 最初に待ちに入ってから `WebSocketConfig::with_send_timeout`（既定 120 秒）の間に終わらず、サーバー側から
    /// 切断した。Close フレームは送らない。`with_ping_interval` を設定した接続では、
    /// 代わりに [`Self::PongTimeout`] になる。
    SendTimeout,
}

/// [`CloseReason::Failed`] が運ぶ失敗の種別。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 送受信中の I/O エラー（`tungstenite::Error::Io`）。
    Io,
    /// プロトコル違反・容量超過以外の tungstenite エラー
    /// （`tungstenite::Error::Protocol` や `ConnectionClosed`/
    /// `AlreadyClosed` を伴う送信失敗等）。受信したフレームが原因なら、
    /// close code 1002（不正な UTF-8 は 1007）を送ってから閉じる。
    Protocol,
    /// ユーザーハンドラ（`WsMessageHandler::on_message_with_ctx`）が
    /// `Err` を返した（`WsHandlerError` 相当）。相手には close code 1011 と固定の
    /// 理由だけを送り、エラーの内容は送らない。送信キューの排出が `close_grace` までに
    /// 終わらない・送信に失敗した場合は、Close を送らずに閉じる。
    Handler,
}

/// Text/Binary メッセージ受信ごとに呼ばれるユーザー定義ハンドラ。
///
/// `crate::session::run_session` がメッセージごとに直列 `await` する（並び順の保証・
/// 自然なバックプレッシャのため。並行処理したい場合は実装側で `tokio::spawn` する）。
/// 実装は同期ブロッキング I/O を行わない契約（`.claude/rules/coding-rust.md` の「Tokio 上で
/// ブロッキング処理を await スレッドで実行しない」と同一原則。コンパイル時には強制できず、
/// 実装者が守る）。`WebSocketConfig::with_handler` で `Arc<dyn WsMessageHandler>` として
/// 登録するため、`Send + Sync + 'static` を要求する。
///
/// # 中断安全性の契約
///
/// `on_message` が返す `Future` は、コアの世代キャンセルシグナル（最終 graceful shutdown・
/// rebind 世代 drain）発火時に**任意の `await` 点で drop されうる**（`crate::session` が
/// `race_cancel` でキャンセルと race させるため）。実装は中断されても不変条件を壊さない
/// （drop-safe な）こと。完了保証が必要な処理（外部リソースへの書き込み確定等）は
/// `tokio::spawn` した独立タスクで実行する。中断された場合、返すはずだった
/// `WsOutcome::Reply` の返信は破棄され、送出されない。
pub trait WsMessageHandler: Send + Sync + 'static {
    /// 診断用のハンドラ名（`UpgradeHandler::name` と同じ流儀）。
    fn name(&self) -> &'static str;

    /// メッセージ受信時に呼ばれ、返信または Close の指示を返す。
    ///
    /// 既定では `crate::session` から直接ではなく、[`Self::on_message_with_ctx`]
    /// の既定実装経由で呼ばれる（イシュー #704。`on_message_with_ctx` を
    /// オーバーライドしたハンドラでは、実行時に本メソッドは呼ばれない）。
    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>>;

    /// [`Self::on_message`] に接続コンテキスト（[`WsConnContext`]）を付加した経路。
    ///
    /// 既定実装は `ctx` を無視して [`Self::on_message`] へ委譲するため、既存ハンドラは無変更で動く。
    /// 接続単位の状態を扱うハンドラは本メソッドをオーバーライドし、`ctx.conn_id()` をキーに自前の
    /// `Mutex<HashMap<WsConnId, _>>` 等で管理する（設計は
    /// `docs/design/ws-connection-context-and-close.md` 3 節）。オーバーライドしても trait 制約上
    /// [`Self::on_message`] の実装は必要で（実行時には呼ばれない）、両メソッドを互いの既定実装へ
    /// 委譲させる構成は未オーバーライドのハンドラで無限再帰になる。
    ///
    /// `&'a self` と `ctx: &'a WsConnContext` を同一の `'a` に統一している。戻り値に `'_` を使うと
    /// `self` の借用にのみ束縛され、`ctx` を捕捉する `Future` を返す実装がコンパイルできないため。
    ///
    /// 中断安全性の契約は [`Self::on_message`] と同じ。本メソッド実行中に `ctx.sender()` から送信
    /// キュー容量（`WebSocketConfig::outbound_capacity`、既定 8）を超えて `send(...).await` しても
    /// デッドロックしない（`crate::session::run_session` が `Future` を outbound 到着と race させて
    /// 都度消化する。設計 6 節）。排出開始時点で格納済みの push は、cancel・送出失敗・close 要求後の
    /// `close_grace` 超過で打ち切られない限り `WsOutcome::Reply`/`Close` より先に送出され、
    /// それ以外の相対順序は不定。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsConnContext, WsHandlerError, WsMessage, WsMessageHandler, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::{SinkExt, StreamExt};
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct EchoConnIdAndParam;
    ///
    /// impl WsMessageHandler for EchoConnIdAndParam {
    ///     fn name(&self) -> &'static str {
    ///         "echo-conn-id-and-param"
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         // on_message_with_ctx をオーバーライドしているため実行時には
    ///         // 呼ばれない（トレードオフ、上記 doc を参照）。
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    ///
    ///     fn on_message_with_ctx<'a>(
    ///         &'a self,
    ///         ctx: &'a WsConnContext,
    ///         _msg: WsMessage,
    ///     ) -> BoxFuture<'a, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move {
    ///             let id = ctx.param("id").unwrap_or("none");
    ///             let text = format!("{}:{}", ctx.conn_id(), id);
    ///             Ok(WsOutcome::Reply(vec![WsMessage::Text(text)]))
    ///         })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /devtools/page/ABC123 HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let config = WebSocketConfig::default()
    ///     .with_path_pattern("/devtools/page/{id}")
    ///     .unwrap()
    ///     .with_handler(EchoConnIdAndParam);
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// client.send(tokio_tungstenite::tungstenite::Message::Text("ping".into())).await.unwrap();
    ///
    /// let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
    ///     .await
    ///     .expect("reply should arrive within timeout")
    ///     .expect("stream should not end")
    ///     .expect("frame should not error");
    /// let text = msg.into_text().unwrap();
    /// let (conn_id_str, param) = text.split_once(':').expect("expected \"conn_id:param\"");
    /// assert!(conn_id_str.parse::<u64>().is_ok());
    /// assert_eq!(param, "ABC123");
    ///
    /// client.close(None).await.ok();
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    /// # }
    /// ```
    fn on_message_with_ctx<'a>(
        &'a self,
        ctx: &'a WsConnContext,
        msg: WsMessage,
    ) -> BoxFuture<'a, Result<WsOutcome, WsHandlerError>> {
        let _ = ctx;
        self.on_message(msg)
    }

    /// 接続確立直後（101 応答送出成功後・`WebSocketStream` 構築前）に一度だけ呼ばれるフック。
    ///
    /// 既定実装は no-op で、既存ハンドラは無変更で動く。`ctx.sender()` を `.clone()` して
    /// `tokio::spawn` したタスクへ move すれば、クライアントのメッセージ受信を待たず任意の
    /// タイミングで push できる。
    ///
    /// 本メソッドは**同期**（非 `async`）で、`crate::handle_upgrade_with_peer_addr` がセッションループに入る
    /// 前に一度だけ呼び、戻り値を待たず処理を進める。`.await` を要する処理は内部で
    /// `tokio::spawn` して切り離す（`.claude/rules/coding-rust.md` と同一原則。本フック自体は
    /// キャンセルと race しない）。ハンドシェイクが失敗した接続（400/426）や、101 応答送出前に
    /// 世代キャンセルが発火していた接続では呼ばれない（フェイルクローズ: 確立していない
    /// セッションへ `WsSender` を渡さない。`crate::handle_upgrade_with_peer_addr` の doc を参照）。
    ///
    /// spawn したタスクは、セッション終了後（`WsSender::send` が [`WsSendError`] を返した時点）に
    /// 自発的に終了すべきである。本フックは spawn 先のタスクを追跡・強制終了しない（世代
    /// キャンセル・graceful shutdown・rebind 世代 drain が打ち切るのは受信ループ・ハンドラ実行・
    /// 返信送出のみ。過大な保証をしない）。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::StreamExt;
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct PushOnOpen;
    ///
    /// impl WsMessageHandler for PushOnOpen {
    ///     fn name(&self) -> &'static str {
    ///         "push-on-open"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         let sender = ctx.sender().clone();
    ///         tokio::spawn(async move {
    ///             let _ = sender.send(WsMessage::Text("hello from server".to_string())).await;
    ///         });
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let config = WebSocketConfig::default().with_handler(PushOnOpen);
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
    ///     .await
    ///     .expect("push should arrive within timeout")
    ///     .expect("stream should not end")
    ///     .expect("frame should not error");
    /// assert_eq!(msg.into_text().unwrap(), "hello from server");
    ///
    /// client.close(None).await.ok();
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    /// # }
    /// ```
    fn on_open(&self, ctx: WsOpenContext) {
        let _ = ctx;
    }

    /// セッション終了時（[`Self::on_open`] を呼んだ接続についてのみ）にちょうど 1 回呼ばれる
    /// 切断通知フック（設計は `docs/design/ws-connection-context-and-close.md` 4 節・9 節）。
    ///
    /// 既定実装は no-op。接続単位の状態の後片付けや切断理由の診断ログ出力に使う。
    ///
    /// - 呼ぶ条件: [`Self::on_open`] が呼ばれた接続について、`crate::session::run_session` が終了時に
    ///   必ず 1 回呼ぶ（呼び出し箇所を 1 つに集約しているため、脱出点ごとにちょうど 1 回になる。
    ///   設計 4 節の脱出点対応表を参照）。ハンドシェイク失敗（400/426）・101 応答送出前の世代
    ///   キャンセルでは呼ばない（`on_open` と対称のフェイルクローズ）。
    /// - 保証外: [`Self::on_message_with_ctx`]・[`Self::on_open`] が panic した場合や、kill・ランタイムの
    ///   強制 drop でセッションタスクが継続できない場合は、呼ばれない、または呼ばれた後の状態を
    ///   保証しない（本メソッド自身が panic しないことは実装者の責務）。
    /// - `reason`: [`CloseReason`] は Close reason 文字列等の payload を含まない種別値のみを運ぶ
    ///   （情報露出の最小化、`.claude/rules/security.md`）。失敗の詳細（`WsError`）は渡らず、
    ///   `handle_upgrade_with_peer_addr` の戻り値（`Result`）側からのみ取得できる（設計 4 節・10 節）。
    /// - `ctx`: 呼ばれた時点で `WebSocketStream` も outbound チャネルの受信側も drop 済みのため、
    ///   `ctx.sender().send(..)` は常に [`WsSendError`] になる。
    /// - 実行環境: **同期**（非 `async`）で、セッションタスク内・コアの `max_connections` permit 保持中・
    ///   `close_grace` の外で呼ばれる。重い処理は permit の解放と graceful shutdown の完了を遅らせる
    ///   ため、非同期処理は `tokio::spawn` で切り離す（ライブラリ側はタイムアウトを設けない）。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     CloseReason, WsConnContext, WsHandlerError, WsMessage, WsMessageHandler, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::SinkExt;
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct RecordCloses(Arc<Mutex<Vec<CloseReason>>>);
    ///
    /// impl WsMessageHandler for RecordCloses {
    ///     fn name(&self) -> &'static str {
    ///         "record-closes"
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    ///
    ///     fn on_close(&self, _ctx: &WsConnContext, reason: CloseReason) {
    ///         self.0.lock().unwrap().push(reason);
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let closes = Arc::new(Mutex::new(Vec::new()));
    /// let config = WebSocketConfig::default().with_handler(RecordCloses(closes.clone()));
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// client.close(None).await.ok();
    ///
    /// // `on_close` はセッションタスク内で同期に呼ばれるため、タスクを
    /// // join し終えた時点で実行済みであることが保証される（`sleep` は使わない）。
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    ///
    /// let recorded = closes.lock().unwrap();
    /// assert_eq!(recorded.as_slice(), &[CloseReason::ClientClose]);
    /// # }
    /// ```
    fn on_close(&self, ctx: &WsConnContext, reason: CloseReason) {
        let _ = (ctx, reason);
    }
}

/// 接続コンテキストへ保持するヘッダ値 1 件あたりの上限バイト数
/// （イシュー #717、親 #715）。`Host` / `Origin` / `User-Agent` の
/// いずれにも適用する。上限超過の値は**切り詰めずに `None`** にする
/// （フェイルクローズ）。切り詰めた場合、後段で `Host` / `Origin` を
/// 許可リスト照合する利用者コードが部分一致でバイパスされうるため
/// （`docs/design/ws-connection-context-and-close.md` 16 節参照）。
///
/// 許可リスト（接続単位の付随情報が保持する固定 5 項目）と本上限の
/// 組み合わせにより、1 接続あたりの保持量は最大で本定数 3 個分 +
/// [`MAX_CONTEXT_QUERY_BYTES`] 程度（約 5 KiB）に有界化される。
/// `fandhe_backend_http::request::MAX_HEADER_BYTES`（ヘッダ全体のパーサ
/// 上限、16 KiB）より十分小さく、長寿命接続が多数あっても常駐メモリを
/// 有界に保つ。
pub const MAX_CONTEXT_HEADER_VALUE_BYTES: usize = 1024;

/// 接続コンテキストへ保持する query 文字列の上限バイト数（イシュー #717）。
/// 契約は [`MAX_CONTEXT_HEADER_VALUE_BYTES`] と同一（超過時は切り詰めず
/// `None`）。
pub const MAX_CONTEXT_QUERY_BYTES: usize = 2048;

/// `RequestHead` から抽出した接続単位の付随情報。
///
/// 固定の許可リスト方式で次の 5 項目のみを保持する。任意の名前でヘッダを引ける汎用アクセサは
/// 意図的に設けない（保持量の上限を構造で担保するため）。
///
/// - `peer_addr`: 接続元の実 peer address
/// - `host` / `origin` / `user_agent`: 対応するヘッダ値（大文字小文字を無視した
///   [`RequestHead::header`] と同一の検索意味論。重複ヘッダは先頭値のみを保持する）
/// - `query`: [`RequestHead::query`] の値をそのまま複製した非デコード文字列
/// - `extensions`: ゲートが入れた検証結果の器。上記 5 項目とは異なりクライアント由来ではなく、
///   byte 上限の対象外（件数はゲート数で決まる）
/// - `subprotocol`: 設定から選んだサーバー側の値（クライアントのバイト列ではない）。byte 上限の対象外
///
/// `crate::handle_upgrade_with_peer_addr` が 101 応答送出成功後に一度だけ [`Self::from_head`] で
/// 構築し、`Arc` として [`WsOpenContext`] / [`WsConnContext`] の双方へ共有する（2 回コピーしない）。
/// ハンドシェイク失敗・101 送出前キャンセルの経路では構築されない（`on_open` と同じ
/// フェイルクローズ対称性）。
///
/// `pub(crate)`: 接続コンテキストとハンドシェイク受理判定フックの双方から再利用する内部表現で、
/// 公開 API 面には出さない。利用者は [`WsOpenContext`] / [`WsConnContext`] のアクセサ経由でのみ
/// 値を参照する。
#[derive(Debug, Clone, Default)]
pub(crate) struct ConnRequestInfo {
    peer_addr: Option<SocketAddr>,
    host: Option<Box<str>>,
    origin: Option<Box<str>>,
    user_agent: Option<Box<str>>,
    query: Option<Box<str>>,
    /// 登録済みゲート（`RequestGate::check`）が入れた検証結果の器
    /// （イシュー #934）。クライアント由来のバイト列ではなく信頼コード
    /// （ゲート）だけが書く値で、clone は `Arc` の参照カウント増加のみ。
    /// 件数はゲート数で上限が決まり、保持量は byte 定数ではなくゲート実装が
    /// 入れる値の大きさに依存する（`docs/design/gate-request-extensions.md`
    /// 14.4）。ゲート未登録・未挿入なら空。
    extensions: RequestExtensions,
    /// 101 応答で選んだサブプロトコル（イシュー #1431）。クライアント由来ではなく設定から選んだ
    /// サーバー側の値の共有で、byte 上限の対象外。
    subprotocol: Option<Arc<str>>,
}

impl ConnRequestInfo {
    /// `head`・`peer_addr` から許可リスト 5 項目を抽出する。
    ///
    /// 上限（[`MAX_CONTEXT_HEADER_VALUE_BYTES`] / [`MAX_CONTEXT_QUERY_BYTES`]）
    /// を超える値は切り詰めずに `None` にする（フェイルクローズ、型 doc
    /// 参照）。ヘッダが存在しない・query が無い（`?` なし）場合も `None`。
    pub(crate) fn from_head(
        head: &RequestHead,
        peer_addr: Option<SocketAddr>,
        subprotocol: Option<Arc<str>>,
    ) -> Self {
        Self {
            peer_addr,
            subprotocol,
            host: bounded_header_value(head, "host"),
            origin: bounded_header_value(head, "origin"),
            user_agent: bounded_header_value(head, "user-agent"),
            query: head
                .query()
                .filter(|q| q.len() <= MAX_CONTEXT_QUERY_BYTES)
                .map(Box::from),
            // 参照カウントの増加のみ（値のコピーはしない）。
            extensions: head.extensions().clone(),
        }
    }
}

/// `name` ヘッダの値を [`MAX_CONTEXT_HEADER_VALUE_BYTES`] 以内でのみ複製する
/// （[`ConnRequestInfo::from_head`] の 3 項目（Host/Origin/User-Agent）で
/// 共有するヘルパ）。
fn bounded_header_value(head: &RequestHead, name: &str) -> Option<Box<str>> {
    head.header(name)
        .filter(|v| v.len() <= MAX_CONTEXT_HEADER_VALUE_BYTES)
        .map(Box::from)
}

/// `on_open` に渡す接続確立コンテキスト（イシュー #671、親 #669）。
///
/// 非公開フィールド + アクセサという構成（`crates/core/src/extension.rs` の
/// `GateContext` と同型）に加え `#[non_exhaustive]` を付け、将来のフィールド
/// 追加が破壊的変更にならないようにする。イシュー #676 で
/// [`WebSocketConfig::with_path_pattern`][crate::config::WebSocketConfig::with_path_pattern]
/// 由来のパスパラメータを保持する `params` フィールドを追加した
/// （[`Self::param`] / [`Self::params`] 参照）。イシュー #704（親 #702）で
/// [`Self::conn_id`] を追加し、`on_message_with_ctx`（[`WsConnContext::conn_id`]）
/// と同一の接続識別子を `on_open` の時点から観測できるようにした。イシュー
/// #728 で [`Self::peer_addr`] を追加し、コアが accept したソケットの実
/// peer address（`crate::handle_upgrade_with_peer_addr` 経由）を `on_open`
/// から観測できるようにした。イシュー #717 で `peer_addr` フィールドを
/// 接続単位の付随情報（内部型 `ConnRequestInfo`）へ展開し、
/// [`Self::host`] / [`Self::origin`] / [`Self::user_agent`] /
/// [`Self::query`] を追加した（[`WsConnContext`] と `Arc` 共有）。
#[non_exhaustive]
pub struct WsOpenContext {
    conn_id: WsConnId,
    sender: WsSender,
    /// マッチしたパスパラメータ（登録順）。パターン未登録の
    /// `WebSocketConfig`（完全一致パス）では常に空。
    ///
    /// `crate::handshake::match_config_path` が返す借用 `PathParams<'a>`
    /// は `head`（`crate::handle_upgrade_with_peer_addr` のスタックフレーム内で生存）に
    /// 依存しており `'static` にできないため、`handle_upgrade_with_peer_addr` が
    /// `on_open` 呼び出し時点で所有 `Vec` へコピーしたものを保持する
    /// （コピー量は `crate::pattern::MAX_PATTERN_SEGMENTS` ×
    /// `crate::pattern::MAX_SEGMENT_BYTES` で有界、新たな DoS 懸念には
    /// ならない）。
    params: Vec<(String, String)>,
    /// 接続元アドレス・主要リクエストヘッダ・query（イシュー #717）。
    /// `crate::handle_upgrade_with_peer_addr` が 101 応答送出成功後に
    /// 一度だけ構築し、[`WsConnContext`] と共有する。`tokio::io::duplex`
    /// 等の非ソケット経路など、呼び出し元が `None` を渡した場合は
    /// `None`（`crates/core/src/extension.rs` の `GateContext::
    /// peer_addr` と同じフェイルクローズ契約、`docs/design/
    /// gate-peer-addr.md` 参照）。
    info: Arc<ConnRequestInfo>,
}

impl WsOpenContext {
    /// `conn_id`・`sender`・抽出済みパスパラメータ・接続単位の付随情報を
    /// 包んだコンテキストを構築する（`pub(crate)`、`crate::handle_upgrade_with_peer_addr`
    /// からのみ呼ばれる）。`info` は [`WsConnContext`] と共有する同一の
    /// `Arc`（イシュー #717、2 回コピーしないための契約）。
    pub(crate) fn new(
        conn_id: WsConnId,
        sender: WsSender,
        params: Vec<(String, String)>,
        info: Arc<ConnRequestInfo>,
    ) -> Self {
        Self {
            conn_id,
            sender,
            params,
            info,
        }
    }

    /// この接続の一意な識別子を返す（イシュー #704）。同一接続であれば
    /// `on_message_with_ctx` 経由の [`WsConnContext::conn_id`] と常に
    /// 同じ値になる。
    #[must_use]
    pub fn conn_id(&self) -> WsConnId {
        self.conn_id
    }

    /// このセッションへ push するための `WsSender` への参照を返す。
    /// `tokio::spawn` するタスクへ渡すには `.clone()` する。
    #[must_use]
    pub fn sender(&self) -> &WsSender {
        &self.sender
    }

    /// `name` に対応するパスパラメータの値を返す（イシュー #676）。
    ///
    /// 値は % デコードしない生の文字列（`crate::pattern::PathParams` と
    /// 同じ非デコード契約。デコードが必要な場合は呼び出し側の責務）。
    /// `WebSocketConfig::with_path_pattern` 未登録（完全一致パス）の場合、
    /// あるいは `name` が登録パターンに存在しない場合は常に `None`。
    ///
    /// # Examples
    ///
    /// （`with_path_pattern` を登録した `WebSocketConfig` で実ハンドシェイクを
    /// 駆動し、`on_open` 内で `ctx.param("id")` を読み取った値をクライアントへ
    /// push する。CDP（Chrome DevTools Protocol）互換サーバーが
    /// `/devtools/page/{id}` の `id` からセッションを特定するユースケースの
    /// 最小形。）
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::StreamExt;
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct PushPageId;
    ///
    /// impl WsMessageHandler for PushPageId {
    ///     fn name(&self) -> &'static str {
    ///         "push-page-id"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         let id = ctx.param("id").unwrap_or("unknown").to_string();
    ///         let sender = ctx.sender().clone();
    ///         tokio::spawn(async move {
    ///             let _ = sender.send(WsMessage::Text(id)).await;
    ///         });
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /devtools/page/ABC123 HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let config = WebSocketConfig::default()
    ///     .with_path_pattern("/devtools/page/{id}")
    ///     .unwrap()
    ///     .with_handler(PushPageId);
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
    ///     .await
    ///     .expect("push should arrive within timeout")
    ///     .expect("stream should not end")
    ///     .expect("frame should not error");
    /// assert_eq!(msg.into_text().unwrap(), "ABC123");
    ///
    /// client.close(None).await.ok();
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    /// # }
    /// ```
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// マッチしたパスパラメータ全件を登録順（パターン上の出現順）に返す
    /// （イシュー #676）。単一パラメータの取得には [`Self::param`] の方が
    /// 簡潔。
    pub fn params(&self) -> impl Iterator<Item = (&str, &str)> {
        self.params.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// 接続元の実 peer address を返す（イシュー #728）。
    ///
    /// コアが `accept()` したソケットから取得した値であり、クライアントが
    /// 申告できる `X-Forwarded-For` 等のヘッダとは異なり偽装できない。
    /// リバースプロキシ・ロードバランサ配下では、プロキシ自身のアドレスに
    /// なる点に注意（TLS 終端はプロキシ前提の v1 スコープ、
    /// `docs/design/v1-scope-tls-multipart.md`）。
    ///
    /// `tokio::io::duplex` 等の非ソケット経路など、[`crate::handle_upgrade_with_peer_addr`] の
    /// 呼び出し元が `peer_addr` に `None` を渡した場合は `None`
    /// （フェイルクローズ契約。IP ベースの認可判定に使う場合は `None` を
    /// 拒否側に倒すこと）。
    #[must_use]
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.info.peer_addr
    }

    /// `Host` ヘッダの値を返す。
    ///
    /// 大文字小文字を無視した [`fandhe_backend_http::request::RequestHead::header`] と同一の
    /// 意味論で検索し、重複ヘッダは先頭値のみを返す。`Host` が重複した要求は
    /// HTTP パーサが 400 にするため、ここへは届かない。
    ///
    /// # セキュリティに関する注意
    ///
    /// `Host` はクライアントの申告値であり、ブラウザ以外のクライアントなら任意の値に偽装できる。
    /// 認可判定の唯一の根拠にしないこと。[`MAX_CONTEXT_HEADER_VALUE_BYTES`] 超過時・ヘッダ
    /// 非送信時は `None` になる（切り詰めない。フェイルクローズ側へ倒すこと）。
    ///
    /// # Examples
    ///
    /// （`on_open` から [`Self::host`] / [`Self::origin`] / [`Self::user_agent`] /
    /// [`Self::query`] を読み取って記録する最小形。）
    ///
    /// ```
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use std::sync::{Arc, Mutex};
    ///
    /// #[derive(Default)]
    /// struct Recorded {
    ///     host: Option<String>,
    ///     origin: Option<String>,
    ///     user_agent: Option<String>,
    ///     query: Option<String>,
    /// }
    ///
    /// struct RecordRequestInfo(Arc<Mutex<Recorded>>);
    ///
    /// impl WsMessageHandler for RecordRequestInfo {
    ///     fn name(&self) -> &'static str {
    ///         "record-request-info"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         let mut recorded = self.0.lock().unwrap();
    ///         recorded.host = ctx.host().map(str::to_owned);
    ///         recorded.origin = ctx.origin().map(str::to_owned);
    ///         recorded.user_agent = ctx.user_agent().map(str::to_owned);
    ///         recorded.query = ctx.query().map(str::to_owned);
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws?room=lobby HTTP/1.1\r\n\
    ///     Host: example.test\r\n\
    ///     Origin: https://example.test\r\n\
    ///     User-Agent: fandhe-doctest/1.0\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let recorded = Arc::new(Mutex::new(Recorded::default()));
    /// let config = WebSocketConfig::default().with_handler(RecordRequestInfo(recorded.clone()));
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// use tokio::io::AsyncWriteExt;
    /// tokio::spawn(async move {
    ///     // Close フレーム（マスク付き、payload なし）を送ってセッションを閉じる。
    ///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
    /// });
    ///
    /// let result = handle_upgrade_with_peer_addr(
    ///     server_side,
    ///     &head,
    ///     Vec::new(),
    ///     &config,
    ///     std::future::pending::<()>(),
    ///     None,
    /// )
    /// .await;
    /// assert!(result.is_ok());
    ///
    /// let recorded = recorded.lock().unwrap();
    /// assert_eq!(recorded.host.as_deref(), Some("example.test"));
    /// assert_eq!(recorded.origin.as_deref(), Some("https://example.test"));
    /// assert_eq!(recorded.user_agent.as_deref(), Some("fandhe-doctest/1.0"));
    /// assert_eq!(recorded.query.as_deref(), Some("room=lobby"));
    /// # }
    /// ```
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.info.host.as_deref()
    }

    /// `Origin` ヘッダの値を返す（イシュー #717）。検索意味論・上限・
    /// 切り詰めない契約は [`Self::host`] と同一（doc test も同所に集約、
    /// [`Self::host`] を参照）。
    ///
    /// # セキュリティに関する注意
    ///
    /// `Origin` はクライアントの申告値であり偽装できる。CORS 相当の
    /// 許可リスト照合に使う場合、値が `None` のときは拒否側に倒すこと。
    #[must_use]
    pub fn origin(&self) -> Option<&str> {
        self.info.origin.as_deref()
    }

    /// 101 応答で選ばれたサブプロトコルを返す（イシュー #1431）。
    ///
    /// `WebSocketConfig::with_subprotocols` の登録順で、クライアントの提示と最初に一致した値。
    /// 未設定・提示なし・一致なしのときは `None`（接続は確立する）。一致を必須にするなら、ここが
    /// `None` のとき `WsSender::close` で閉じる。クライアントが任意に提示できるため認可の根拠にしない。
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     BoxFuture, WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    ///
    /// struct H(Arc<Mutex<Option<String>>>);
    /// impl WsMessageHandler for H {
    ///     fn name(&self) -> &'static str { "h" }
    ///     fn on_message(&self, _m: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async { Ok(WsOutcome::Reply(Vec::new())) })
    ///     }
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         *self.0.lock().unwrap() = ctx.subprotocol().map(str::to_owned);
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let raw = b"GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
    ///     Sec-WebSocket-Protocol: chat.v1, chat.v2\r\n\r\n";
    /// let ParseOutcome::Complete { head, .. } = parse_request_head(raw).unwrap() else { panic!() };
    /// let seen = Arc::new(Mutex::new(None));
    /// let config = WebSocketConfig::default()
    ///     .with_subprotocols(["chat.v2", "chat.v1"])
    ///     .unwrap()
    ///     .with_handler(H(seen.clone()));
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// use tokio::io::AsyncWriteExt;
    /// tokio::spawn(async move {
    ///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
    /// });
    /// let _ = handle_upgrade_with_peer_addr(
    ///     server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None,
    /// )
    /// .await;
    /// assert_eq!(seen.lock().unwrap().as_deref(), Some("chat.v2"));
    /// # }
    /// ```
    #[must_use]
    pub fn subprotocol(&self) -> Option<&str> {
        self.info.subprotocol.as_deref()
    }

    /// `User-Agent` ヘッダの値を返す（イシュー #717）。検索意味論・上限・
    /// 切り詰めない契約は [`Self::host`] と同一（doc test も同所に集約、
    /// [`Self::host`] を参照）。クライアントの申告値であり偽装できるため、
    /// 認可判定の根拠にしないこと。
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.info.user_agent.as_deref()
    }

    /// リクエストの query 文字列を返す（イシュー #717）。
    ///
    /// [`fandhe_backend_http::request::RequestHead::query`] と同一の
    /// 非デコード契約（% デコード・key-value 分解を行わない生文字列）で、
    /// `?` が無ければ `None`、`?` のみ（値が空）なら `Some("")` を返す。
    /// [`MAX_CONTEXT_QUERY_BYTES`] 超過時は切り詰めず `None` になる。
    /// doc test は [`Self::host`] に集約する。
    ///
    /// query はトークン等の機密情報を含みうる。ログへ出力する場合は
    /// 利用者側でマスクすること（`.claude/rules/security.md`）。
    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.info.query.as_deref()
    }

    /// ゲート（`RequestGate::check`）が入れた検証結果の器を返す（イシュー
    /// #934）。読み取り専用で、書き込み口は無い。
    ///
    /// 同じリクエストの HTTP ハンドラと同様に、ゲートが
    /// `RequestExtensions` へ入れた値（Claims・テナント等）を型で引ける。
    /// ゲート未登録・未挿入なら空で、`get::<T>()` の `T` がゲートの入れた
    /// 型と一致しない場合も `None` になる。`None` は拒否側に倒すこと
    /// （fail-closed）。`TenantGate::verified` / `JwtGate::verified` は
    /// `&RequestHead` を取るため使えず、`get::<TenantVerified>()` /
    /// `get::<GateVerified<E>>()` のように型で読む。
    ///
    /// 値はセッション中ずっと保持される。JWT の `exp` 等はハンドシェイク
    /// 時点でしか検証されないため、長寿命接続では `on_open` で期限を読み
    /// `WsSender::close` を予約する、ping / idle timeout を併用する、などで
    /// 利用側が失効に備えること（設計 `docs/design/gate-request-extensions.md`
    /// 14.7）。`Debug` 出力には値を含めない。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use std::sync::{Arc, Mutex};
    ///
    /// // ゲートが入れる値の代わりのマーカー型。
    /// #[derive(Debug)]
    /// struct Principal(&'static str);
    ///
    /// struct ReadGateValue(Arc<Mutex<Option<&'static str>>>);
    ///
    /// impl WsMessageHandler for ReadGateValue {
    ///     fn name(&self) -> &'static str {
    ///         "read-gate-value"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         *self.0.lock().unwrap() = ctx.extensions().get::<Principal>().map(|p| p.0);
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\n\
    ///     Host: example.test\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let mut head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// // 実運用ではコアがゲート通過後に載せる。ここではゲート相当を直接入れる。
    /// head.extensions_mut().insert(Principal("alice")).unwrap();
    ///
    /// let seen = Arc::new(Mutex::new(None));
    /// let config = WebSocketConfig::default().with_handler(ReadGateValue(seen.clone()));
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// use tokio::io::AsyncWriteExt;
    /// tokio::spawn(async move {
    ///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
    /// });
    ///
    /// let result = handle_upgrade_with_peer_addr(
    ///     server_side,
    ///     &head,
    ///     Vec::new(),
    ///     &config,
    ///     std::future::pending::<()>(),
    ///     None,
    /// )
    /// .await;
    /// assert!(result.is_ok());
    /// assert_eq!(*seen.lock().unwrap(), Some("alice"));
    /// # }
    /// ```
    #[must_use]
    pub fn extensions(&self) -> &RequestExtensions {
        &self.info.extensions
    }
}

impl fmt::Debug for WsOpenContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // パスパラメータ・`info`（接続元アドレス・Host/Origin/User-Agent・
        // query・ゲートの検証結果 `extensions`）は Debug 出力に含めない（`.claude/rules/security.md`
        // 「ログに PII を出さない」）。パスパラメータ・Host・Origin・
        // User-Agent・query は攻撃者（クライアント）が自由に制御できる
        // 入力であり、接続元アドレスは偽装できないが PII に近い情報の
        // ため、いずれもログ・診断出力への機密混入防止の対象とする
        // （イシュー #728・#717。`crates/core/src/extension.rs` の
        // `GateContext`（`derive(Debug)` で peer_addr を出力）とは異なる
        // 判断だが、本型は用途がログ出力に近い診断目的のため安全側に倒す）。
        // conn_id はサーバー側の単調カウンタ発行でありクライアント入力に
        // 由来しないため出力する（イシュー #704）。
        f.debug_struct("WsOpenContext")
            .field("conn_id", &self.conn_id)
            .finish_non_exhaustive()
    }
}

/// `on_message_with_ctx` に渡す接続コンテキスト。
///
/// `WsOpenContext` と同じ設計パターン（`#[non_exhaustive]` + 非公開フィールド + アクセサ）を
/// 踏襲するが、意図的に別型とする。`WsOpenContext` は `on_open` で一度だけ消費される値、
/// `WsConnContext` は `on_message_with_ctx` の呼び出しごとに渡されセッション生存中繰り返し
/// 参照される値であり、型を分けて将来どちらかだけにフィールドを追加しても型が結合しないように
/// する（設計は `docs/design/ws-connection-context-and-close.md` 3 節）。
///
/// # `WsSender` を自身が保持する副作用
///
/// `crate::lib::handle_upgrade_with_peer_addr` が `on_open` 呼び出し前に構築し、`crate::session::run_session` へ
/// 貸し出してセッション生存期間中ずっと保持する。本型自身が `WsSender`（`mpsc::Sender` の
/// クローン）を 1 個保持し続けるため、全ハンドラ・呼び出し元が他のクローンを drop しても、
/// セッションが終了するまで outbound チャネルの送信側は閉じない（`crate::session` モジュール
/// doc・設計 5 節を参照）。
///
/// 接続元アドレス・主要リクエストヘッダ・query は `info: Arc<ConnRequestInfo>` を
/// [`WsOpenContext`] と共有して参照できる（同じ `Arc` を共有し、2 回コピーしない）。
#[non_exhaustive]
pub struct WsConnContext {
    conn_id: WsConnId,
    sender: WsSender,
    /// マッチしたパスパラメータ（登録順）。`WsOpenContext::params` と同じ
    /// 非デコード契約・DoS 上限（`crate::pattern::MAX_PATTERN_SEGMENTS` ×
    /// `crate::pattern::MAX_SEGMENT_BYTES`）を共有する。
    params: Vec<(String, String)>,
    /// 接続元アドレス・主要リクエストヘッダ・query（イシュー #717）。
    /// [`WsOpenContext`] と同一の `Arc<ConnRequestInfo>` を共有する。
    info: Arc<ConnRequestInfo>,
}

impl WsConnContext {
    /// `conn_id`・`sender`・抽出済みパスパラメータ・接続単位の付随情報を
    /// 包んだコンテキストを構築する（`pub(crate)`、`crate::handle_upgrade_with_peer_addr`
    /// からのみ呼ばれる）。`info` は [`WsOpenContext`] と共有する同一の
    /// `Arc`（イシュー #717）。
    pub(crate) fn new(
        conn_id: WsConnId,
        sender: WsSender,
        params: Vec<(String, String)>,
        info: Arc<ConnRequestInfo>,
    ) -> Self {
        Self {
            conn_id,
            sender,
            params,
            info,
        }
    }

    /// この接続の一意な識別子を返す（イシュー #704）。同一接続であれば
    /// `on_open` 経由の [`WsOpenContext::conn_id`] と常に同じ値になる。
    #[must_use]
    pub fn conn_id(&self) -> WsConnId {
        self.conn_id
    }

    /// このセッションへ push するための `WsSender` への参照を返す。
    /// `tokio::spawn` するタスクへ渡すには `.clone()` する。
    #[must_use]
    pub fn sender(&self) -> &WsSender {
        &self.sender
    }

    /// `name` に対応するパスパラメータの値を返す（[`WsOpenContext::param`]
    /// と同一の非デコード契約）。`WebSocketConfig::with_path_pattern`
    /// 未登録（完全一致パス）の場合、あるいは `name` が登録パターンに
    /// 存在しない場合は常に `None`。
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// マッチしたパスパラメータ全件を登録順に返す（[`WsOpenContext::params`]
    /// と同一の契約）。単一パラメータの取得には [`Self::param`] の方が簡潔。
    pub fn params(&self) -> impl Iterator<Item = (&str, &str)> {
        self.params.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// 接続元の実 peer address を返す（イシュー #717）。契約は
    /// [`WsOpenContext::peer_addr`] と同一（同じ `Arc` を共有するため常に
    /// 同じ値になる）。
    #[must_use]
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.info.peer_addr
    }

    /// `Host` ヘッダの値を返す（イシュー #717）。契約は
    /// [`WsOpenContext::host`] と同一。
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.info.host.as_deref()
    }

    /// `Origin` ヘッダの値を返す（イシュー #717）。契約は
    /// [`WsOpenContext::origin`] と同一。
    #[must_use]
    pub fn origin(&self) -> Option<&str> {
        self.info.origin.as_deref()
    }

    /// 101 応答で選ばれたサブプロトコルを返す（イシュー #1431）。契約は
    /// [`WsOpenContext::subprotocol`] と同一。
    #[must_use]
    pub fn subprotocol(&self) -> Option<&str> {
        self.info.subprotocol.as_deref()
    }

    /// `User-Agent` ヘッダの値を返す（イシュー #717）。契約は
    /// [`WsOpenContext::user_agent`] と同一。
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.info.user_agent.as_deref()
    }

    /// リクエストの query 文字列を返す（イシュー #717）。契約は
    /// [`WsOpenContext::query`] と同一。
    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.info.query.as_deref()
    }

    /// ゲートが入れた検証結果の器を返す（イシュー #934）。契約は
    /// [`WsOpenContext::extensions`] と同一で、同じ `Arc` を共有するため
    /// `on_open` と常に同じ値になる。`on_message_with_ctx` / `on_close` から
    /// 型で引ける。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     CloseReason, WsConnContext, WsHandlerError, WsMessage, WsMessageHandler, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use std::sync::{Arc, Mutex};
    ///
    /// #[derive(Debug)]
    /// struct Principal(&'static str);
    ///
    /// struct ReadAtClose(Arc<Mutex<Option<&'static str>>>);
    ///
    /// impl WsMessageHandler for ReadAtClose {
    ///     fn name(&self) -> &'static str {
    ///         "read-at-close"
    ///     }
    ///
    ///     fn on_close(&self, ctx: &WsConnContext, _reason: CloseReason) {
    ///         *self.0.lock().unwrap() = ctx.extensions().get::<Principal>().map(|p| p.0);
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\n\
    ///     Host: example.test\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let mut head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// head.extensions_mut().insert(Principal("alice")).unwrap();
    ///
    /// let seen = Arc::new(Mutex::new(None));
    /// let config = WebSocketConfig::default().with_handler(ReadAtClose(seen.clone()));
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// use tokio::io::AsyncWriteExt;
    /// tokio::spawn(async move {
    ///     client_side.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
    /// });
    ///
    /// let result = handle_upgrade_with_peer_addr(
    ///     server_side,
    ///     &head,
    ///     Vec::new(),
    ///     &config,
    ///     std::future::pending::<()>(),
    ///     None,
    /// )
    /// .await;
    /// assert!(result.is_ok());
    /// assert_eq!(*seen.lock().unwrap(), Some("alice"));
    /// # }
    /// ```
    #[must_use]
    pub fn extensions(&self) -> &RequestExtensions {
        &self.info.extensions
    }
}

impl fmt::Debug for WsConnContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // WsOpenContext::Debug と同一のセキュリティ根拠: パスパラメータ・
        // `info`（接続元アドレス・Host/Origin/User-Agent・query・ゲートの
        // 検証結果 `extensions`）は出力しない（イシュー #717・#934）。conn_id はサーバー側発行のため
        // 出力する。
        f.debug_struct("WsConnContext")
            .field("conn_id", &self.conn_id)
            .finish_non_exhaustive()
    }
}

/// 既定のエコーハンドラ（受信メッセージをそのまま返送する）。
///
/// `WebSocketConfig::default()` が使う実体であり、Issue #179 以前の
/// エコー専用挙動との後方互換を担保する。
///
/// # Examples
///
/// ```
/// use fandhe_backend_plugin_websocket::handler::{EchoHandler, WsMessage, WsMessageHandler, WsOutcome};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let handler = EchoHandler;
/// assert_eq!(handler.name(), "echo");
/// let outcome = handler
///     .on_message(WsMessage::Text("hello".to_string()))
///     .await
///     .unwrap();
/// assert_eq!(outcome, WsOutcome::Reply(vec![WsMessage::Text("hello".to_string())]));
/// # }
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct EchoHandler;

impl WsMessageHandler for EchoHandler {
    fn name(&self) -> &'static str {
        "echo"
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// `WebSocketConfig` が保持するハンドラの既定値を構築する（`pub(crate)`、
/// `config.rs` の `Default` 実装から呼ばれる）。
pub(crate) fn default_handler() -> Arc<dyn WsMessageHandler> {
    Arc::new(EchoHandler)
}

/// サーバー起点で任意タイミングに WebSocket メッセージを push するための送信ハンドル。
///
/// `crate::session::run_session` の受信ループへ bounded mpsc 経由で合流し、受信・ハンドラの返信
/// （[`WsOutcome::Reply`]）と同じ `WebSocketStream` を単一タスクが排他的に所有して直列に送出する
/// （フレームが混ざらないことを構造的に保証する。詳細は `crate::session` モジュールの doc）。
/// clone 可能で、複数タスクから同時に `send` してよい。`crate::handle_upgrade_with_peer_addr` が接続ごとに
/// [`WsOpenContext`] を通じてハンドラへ渡す。
///
/// # 送信キューを流れる内部表現
///
/// 内部の bounded mpsc（`tx`）はメッセージ（[`Self::send`]）と Close 指示（[`Self::close`]）を
/// 単一の `OutboundItem` として同一キューへ直列に流す。「close 時点でキュー済みだった push は
/// Close より前に送出される（打ち切り条件は [`Self::close`] の doc）」という順序保証は、
/// mpsc の FIFO 特性だけで成り立つ。
///
/// `closing`（`Arc<Mutex<CloseState>>`、全 clone で共有）は「以後の enqueue を拒否するか」
/// （[`Self::close`] の確定済み、またはセッションが送信キューを封鎖済み）の単一の真実源。
/// `Self::commit_with` が enqueue 判定と同一ロック区間で読み書きするため、「フラグ確認 →
/// enqueue」の間に別タスクの `close` が割り込んで Close の後ろへメッセージが積まれる TOCTOU は
/// 起きない。ロック保持中は `.await` しないため、ロックの前に `reserve()`/`try_reserve()` で
/// `Permit` を確保し、ロック内では同期的な `Permit::send` のみを行う。
///
/// # close 確定・封鎖を待機中の呼び出しへ即時伝える仕組み
///
/// `reserve()` は満杯だと Ready にならず、そのままでは別 clone の [`Self::close`] の確定や
/// セッションの封鎖後も、保留中の `send`/`close` はキューの実ドレインまで `Err` を返せない
/// （無関係な push の配送速度に応答時間が従属する。`.claude/rules/security.md` のリソース枯渇
/// 対策上望ましくない）。そこで `Self::commit_with`・`Self::seal_for_session` が `closing` を
/// true にした直後に `closed_signal`（`watch`）へ送り、`Self::reserve_or_closed` が `reserve()`
/// とこの信号を手動 race させて、キューの実ドレインを待たず即座に解放する。
#[derive(Clone)]
pub struct WsSender {
    tx: mpsc::Sender<OutboundItem>,
    /// close 状態（全 clone で共有）。`closing` は以後の enqueue を拒否する
    /// かどうかの単一の真実源で、[`Self::close`] の確定時、またはセッションが
    /// 終了経路で送信キューを封鎖した時（`Self::seal_for_session`）に true に
    /// なる（`Self::commit_with` の doc を参照）。`pending_close_requests` は確定前の
    /// close 要求の数（`CloseRequest` を参照）。
    closing: Arc<Mutex<CloseState>>,
    /// close 要求（確定前を含む）の有無を `crate::session::CloseBound` へ伝える
    /// watch シグナル。値は「確定前の要求がある、
    /// または `closing`」で、`closing` と同じロック区間で計算してから送る。
    /// `send_replace` で送るため受信側の生存を要しない。
    close_request_signal: Arc<watch::Sender<bool>>,
    /// close 確定・セッションの封鎖を待機中の呼び出しへ伝える watch シグナル
    /// （[`Self`] の doc を参照）。`watch::Sender::send` は `&self` で呼べるため
    /// `Arc` 越しに全 clone から共有できる。
    closed_signal: Arc<watch::Sender<bool>>,
    /// `closed_signal` の受信側を最低 1 個生存させ続けるための保持専用
    /// clone（watch チャネルは全 `Receiver` が drop されると `send` が
    /// 更新を伝えられなくなる。実際の待機は各呼び出しが
    /// `closed_signal.subscribe()` で作る一時 `Receiver` が担うため、
    /// 本フィールド自身の値は読まない）。
    _closed_signal_anchor: watch::Receiver<bool>,
}

/// [`WsSender`] の close 状態（`closing` の `Mutex` で保護する）。
#[derive(Debug, Default)]
struct CloseState {
    /// 以後の enqueue を拒否する（close 確定済み、またはセッションが封鎖済み）。
    closing: bool,
    /// `reserve` 待ちなど、確定前の [`WsSender::close`] 呼び出しの数。
    pending_close_requests: usize,
}

/// [`WsSender::close`] の要求を、確定するまで（または呼び出しの future が
/// drop されるまで）記録する RAII ガード。
///
/// 送信キューが満杯だと `close()` は空きを待って確定できず、受信を止めた
/// クライアント相手ではその間セッションが先行 push の送出で止まる。セッションが
/// `close_grace` を数え始められるよう、`reserve` の前に要求を記録して
/// `close_request_signal` を送る。drop 時に要求を取り下げ、「確定前の要求が
/// 残っている、または `closing`」を送り直す（確定済みなら true のまま）。
struct CloseRequest<'a>(&'a WsSender);

// `close_request_signal` の送信は、要求数の更新と同じ `closing` のロック区間で
// 行う。ロック解放後に送ると、並行する取り下げ
// （false を計算 → 解放 → 遅れて送信）と新規要求（true）の送信順が逆転し、
// 要求が残っているのに最終値が false になって期限が解除されうる。ロック区間内
// なら送信順は要求数の更新順と一致する。受信側（`crate::session::CloseBound`）は
// watch の `borrow`/`changed` だけを使い `closing` のロックを取らず、送信側も
// watch の内部ロックを持ったまま `closing` のロックを取らないため、
// デッドロックしない。
impl<'a> CloseRequest<'a> {
    fn new(sender: &'a WsSender) -> Self {
        let mut state = sender
            .closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.pending_close_requests += 1;
        sender.close_request_signal.send_replace(true);
        drop(state);
        Self(sender)
    }
}

impl Drop for CloseRequest<'_> {
    fn drop(&mut self) {
        let mut state = self
            .0
            .closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.pending_close_requests = state.pending_close_requests.saturating_sub(1);
        let active = state.pending_close_requests > 0 || state.closing;
        self.0.close_request_signal.send_replace(active);
    }
}

/// [`WsSender`] の送信キューを流れる内部アイテム（`pub(crate)`、イシュー
/// #710）。[`WsMessageHandler`] 等の公開 API には出さず、`crate::session`
/// からのみ分岐・消費される。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OutboundItem {
    /// [`WsSender::send`] が enqueue したユーザー起点の push メッセージ。
    Message(WsMessage),
    /// [`WsSender::close`] が enqueue したサーバー起点の Close 指示。
    /// `code`/`reason` は [`WsSender::close`] の呼び出し時点で検証済み
    /// （RFC 6455 で送信が許される code・123 バイト以内の reason）。
    Close {
        /// close code（検証済み）。
        code: u16,
        /// close reason（検証済み、123 バイト以内）。
        reason: String,
    },
}

/// [`WsSender::close`] で送信を許す close code か（RFC 6455 7.4 節・IANA
/// WebSocket Close Code Number Registry）。
///
/// 許可するのは登録済みの `1000..=1003`・`1007..=1009`・`1011..=1014` と、
/// ライブラリ・フレームワーク用の `3000..=3999`・私用の `4000..=4999`。
/// `1004`（予約）・`1005`/`1006`/`1015`（フレームに載せてはならない）・`1010`
/// （Mandatory Extension。クライアント専用で、サーバーは送らない。RFC 6455
/// 7.4.1 節）・未割り当ての `1016..=2999`・範囲外（`<1000`・`>=5000`）は拒否する。tungstenite の
/// `CloseCode::is_allowed()` は `1014`（Bad Gateway）を知らず拒否するため使わない
/// （なお tungstenite 0.30 のクライアントは受信した `1014` に 1002 で応答する。
/// 相手側の実装の制限）。
fn is_sendable_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1009 | 1011..=1014 | 3000..=4999)
}

/// [`WsSender::close`] が受け付ける close reason の最大バイト長（イシュー
/// #710）。制御フレームの payload 上限（125 バイト）から close code 分の
/// 2 バイトを引いた値（RFC 6455 5.5 節）。
const MAX_CLOSE_REASON_BYTES: usize = 123;

impl WsSender {
    /// `msg` をセッションの送信キューへ入れる。
    ///
    /// チャネルが満杯の場合、受信側（`crate::session::run_session`）がキューを消費するまで
    /// `.await` で待機する（`crates/core/src/streaming.rs` の `BodyWriter::send` と同型の
    /// バックプレッシャ。無制限バッファ化を防ぐ DoS 対策、`.claude/rules/security.md`）。
    ///
    /// セッションが既に終了している場合（受信側が drop 済み）、または既に [`Self::close`] が
    /// 呼ばれている場合は [`WsSendError`] を返す（close 後の送信を一貫して拒否するフェイル
    /// クローズ契約）。キュー満杯の `reserve()` 待ちの間でも、別 clone の [`Self::close`] の確定・
    /// 送信キューの封鎖・世代キャンセル（最終 graceful shutdown・rebind 世代 drain）があれば、
    /// キューの実ドレインや `WebSocketConfig::close_grace` の満了を待たず即座に同エラーで解放
    /// される（`Self::reserve_or_closed` の doc。世代キャンセルは `crate::session` が受信側
    /// `Receiver` を明示的に drop するため）。
    ///
    /// `WsOutcome::Close`: ハンドラが `WsOutcome::Close`（または `Err`）を返した時点で
    /// `crate::session::flush_outbound` が送信キューを封鎖し、受信側を drop ではなく `close()`
    /// する。応答を読まないクライアント相手では `ws.close()` の送出が長時間ブロックしうるが、
    /// その完了を待たずに、ブロック中の本メソッド呼び出しも即座にこのエラーで解放される。
    /// 封鎖前に `Ok` を返したメッセージは、`close_grace`（既定 10 秒）超過・世代キャンセル・
    /// 排出中の送信失敗で打ち切られない限り、セッション終了前に送出される（`WsOutcome::Close`
    /// なら Close フレームより先。ハンドラ `Err` の場合の Close（1011）も同じ）。
    /// 打ち切られた場合、残りのメッセージと Close フレームは送出されない（二次 DoS 対策。
    /// `crate::session::FlushOutcome::TimedOut` を参照）。
    pub async fn send(&self, msg: WsMessage) -> Result<(), WsSendError> {
        let permit = self.reserve_or_closed().await.map_err(|()| WsSendError)?;
        self.commit_with(permit, msg, OutboundItem::Message, false)
            .map_err(|_msg| WsSendError)
    }

    /// `msg` をセッションの送信キューへ待たずに入れようとする。
    ///
    /// [`Self::send`] との違いは、チャネルが満杯でも `.await` で待機せず、即座に「満杯
    /// （[`WsTrySendError::Full`]）」と「セッション終了済み（[`WsTrySendError::Closed`]）」を
    /// 区別して返す点のみ。順序保証は [`Self::send`] と同じ（[`Self`] の「送信キューを流れる
    /// 内部表現」節）。エラー時は送れなかった `msg` をそのまま返すため、呼び出し側で再試行・
    /// 破棄を選べる。
    ///
    /// # 満杯と終了の判定順
    ///
    /// 1. `try_reserve()` を試みる。`Closed`（受信側 drop 済み）ならそのまま
    ///    [`WsTrySendError::Closed`] を返す。
    /// 2. `Full` の場合、`close_committed`（非公開）を確認する。close が確定していて、かつ
    ///    キューも満杯のとき（別 clone の `close()` が最後の空き枠を埋めて確定した場合を含む）は
    ///    [`WsTrySendError::Closed`] へ変換する（切断済みを「後で空くかもしれない満杯」と
    ///    誤って伝えない）。確定していなければそのまま [`WsTrySendError::Full`] を返す。
    /// 3. `Ok`（permit 取得）の場合は `commit_with`（非公開）で確定する。permit を取得した後に
    ///    別 clone の `close()` が確定した場合も、同じロック区間の判定で `Closed` に変換される
    ///    （`send` と同一のフェイルクローズ判定を共有する）。
    ///
    /// [`Self::idle_timeout`][`crate::config::WebSocketConfig::idle_timeout`]
    /// は延長しない（[`Self::send`] と同じ push 契約。idle timeout の DoS 対策を後退させない）。
    /// 同期関数のため、`on_open` のようなハンドラの同期コンテキストから `tokio::spawn` なしで
    /// 直接呼べる。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::StreamExt;
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct PushOnOpen;
    ///
    /// impl WsMessageHandler for PushOnOpen {
    ///     fn name(&self) -> &'static str {
    ///         "push-on-open"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         // ハンドラ呼び出し中でも同期的に呼べる（`.await` 不要）。
    ///         ctx.sender()
    ///             .try_send(WsMessage::Text("hello".to_string()))
    ///             .expect("queue should have room right after open");
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let config = WebSocketConfig::default().with_handler(PushOnOpen);
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// let msg = client.next().await.unwrap().unwrap();
    /// assert_eq!(msg.into_text().unwrap(), "hello");
    ///
    /// client.close(None).await.ok();
    /// let _ = server_task.await;
    /// # }
    /// ```
    pub fn try_send(&self, msg: WsMessage) -> Result<(), WsTrySendError> {
        let permit = match self.tx.try_reserve() {
            Ok(permit) => permit,
            // キューが満杯（`Full`）でも、別 clone の `close()` が最後の空き枠で permit を
            // 確保して確定済みの可能性がある（TOCTOU）。`close_committed()` は `commit_with` と
            // 同じ `closing` ロックを経由するため、切断済みを「後で空くかもしれない満杯」と
            // 誤って伝えない。`Full` のときだけ確認することで、「確認 → `try_reserve` の間」の
            // 窓自体をなくしている。
            Err(mpsc::error::TrySendError::Full(())) => {
                return if self.close_committed() {
                    Err(WsTrySendError::Closed(msg))
                } else {
                    Err(WsTrySendError::Full(msg))
                };
            }
            Err(mpsc::error::TrySendError::Closed(())) => {
                return Err(WsTrySendError::Closed(msg));
            }
        };
        self.commit_with(permit, msg, OutboundItem::Message, false)
            .map_err(WsTrySendError::Closed)
    }

    /// サーバー起点で Close ハンドシェイクを開始する（設計は
    /// `docs/design/ws-connection-context-and-close.md` 12 節）。
    ///
    /// `WsOutcome::Close`（[`CloseReason::HandlerClose`]）と異なり、`on_open` から `spawn`
    /// したタスク等、ハンドラの外からも任意のタイミングで呼べる。
    ///
    /// # 順序保証
    ///
    /// 本呼び出しより前に [`Self::send`] が `Ok` を返した push は Close フレームより先に送出される
    /// （[`Self`] の「送信キューを流れる内部表現」節）。close が確定した**後**に enqueue しようと
    /// した `send` は必ず `Err` になり（`Self::commit_with` が同一ロック区間で判定する）、Close の
    /// 後ろへ積まれて破棄される静かなデータ欠落は起こらない。セッションによる送信キューの封鎖
    /// （ハンドラの `Err`/`WsOutcome::Close`）と競合した場合は、封鎖より前に確定すれば `Ok`、
    /// 後なら [`WsCloseError::Closed`] を返す（`crate::session::flush_outbound` の doc を参照）。
    ///
    /// # 検証とエラー
    ///
    /// `code` は `is_sendable_close_code`（RFC 6455 7.4 節）の許可範囲のみ、`reason` は
    /// `MAX_CLOSE_REASON_BYTES`（123 バイト）以内のみ受け付け、違反は
    /// [`WsCloseError::InvalidCode`]/[`WsCloseError::ReasonTooLong`] を返す（close 済みフラグは
    /// 立てず、以後の `send`/`close` は通常どおり成功しうる。`.claude/rules/security.md`）。
    /// 検証後に既に close 済み、またはセッションが終了済みなら [`WsCloseError::Closed`] を返す
    /// （フェイルクローズ。[`Self::send`] の close 後の挙動と一貫）。
    ///
    /// # 完了タイミング
    ///
    /// `.await` から戻るのは Close 指示を enqueue した時点で、ワイヤ上の送出完了は待たない。
    /// 検証後に close の要求が記録され（確定待ちの間も含む）、セッションは要求の観測から
    /// `WebSocketConfig::close_grace`（既定 10 秒）以内に Close ハンドシェイクを終えるか接続を
    /// 打ち切る（クライアントが受信を止めていても有界。終了理由は `CloseReason::SenderClose`。
    /// 世代キャンセル・idle timeout・pong timeout・送信の時間の上限が先に発火したときは、その経路の契約と終了理由
    /// `Cancelled`/`IdleTimeout`/`PongTimeout`/`SendTimeout` に従う。排出中の送信失敗でも打ち切られる）。打ち切られると残りの push と Close は
    /// 送出されず、確定前なら待機中の本メソッドは [`WsCloseError::Closed`] を返す。確定前に
    /// future を drop すると要求は取り下げられる（ほかに要求がなければ期限も解除される）。
    /// ワイヤ上の完了待ちの代替 [`Self::closed`] は、`SenderClose` 経路では Close フレームの
    /// 書き込み前に受信側が drop されるため、セッション終了より早く完了しうる。
    ///
    /// # ハンドラ実行中に呼ぶ場合
    ///
    /// [`Self::closed`] と異なり、ハンドラ内でインライン `await` してもデッドロックしない
    /// （`crate::session::run_handler_with_outbound_drain` がハンドラ実行中も outbound を消化する）。
    /// ただし、セッションがハンドラの戻り値の送出前に行う close 確定の判定より前に本メソッドが
    /// 確定していれば、その戻り値は**破棄され送出されない**（RFC 6455 5.5.1 節: Close の後に
    /// データフレームを送れない）。判定より後に確定した場合、`Reply` は Close より先に送出されうる
    /// （close 要求の観測から `close_grace` で打ち切る）。戻り値に意味を持たせたい場合は、`on_open` 等から
    /// `tokio::spawn` した別タスクから呼ぶ。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::{SinkExt, StreamExt};
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct PushThenClose;
    ///
    /// impl WsMessageHandler for PushThenClose {
    ///     fn name(&self) -> &'static str {
    ///         "push-then-close"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         let sender = ctx.sender().clone();
    ///         tokio::spawn(async move {
    ///             for i in 0..3 {
    ///                 let _ = sender.send(WsMessage::Text(format!("push-{i}"))).await;
    ///             }
    ///             let _ = sender.close(4000, "bye").await;
    ///         });
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let config = WebSocketConfig::default().with_handler(PushThenClose);
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    ///
    /// for i in 0..3 {
    ///     let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
    ///         .await
    ///         .expect("push should arrive within timeout")
    ///         .expect("stream should not end")
    ///         .expect("frame should not error");
    ///     assert_eq!(msg.into_text().unwrap(), format!("push-{i}"));
    /// }
    ///
    /// let close_frame = tokio::time::timeout(Duration::from_secs(2), client.next())
    ///     .await
    ///     .expect("close frame should arrive within timeout")
    ///     .expect("stream should not end")
    ///     .expect("frame should not error");
    /// match close_frame {
    ///     tokio_tungstenite::tungstenite::Message::Close(Some(frame)) => {
    ///         assert_eq!(u16::from(frame.code), 4000);
    ///         assert_eq!(frame.reason.as_str(), "bye");
    ///     }
    ///     other => panic!("expected a close frame, got {other:?}"),
    /// }
    ///
    /// client.close(None).await.ok();
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    /// # }
    /// ```
    pub async fn close(&self, code: u16, reason: &str) -> Result<(), WsCloseError> {
        if !is_sendable_close_code(code) {
            return Err(WsCloseError::InvalidCode);
        }
        if reason.len() > MAX_CLOSE_REASON_BYTES {
            return Err(WsCloseError::ReasonTooLong);
        }
        // 検証を通った要求を `reserve` の前に記録する（確定まで、または本
        // future が drop されるまで。`CloseRequest` の doc を参照）。
        let _request = CloseRequest::new(self);
        let permit = self
            .reserve_or_closed()
            .await
            .map_err(|()| WsCloseError::Closed)?;
        self.commit_with(
            permit,
            (),
            |()| OutboundItem::Close {
                code,
                reason: reason.to_string(),
            },
            true,
        )
        .map_err(|()| WsCloseError::Closed)
    }

    /// `permit` を使って `value` を `OutboundItem` へ変換・確定送出する共通ヘルパー。
    ///
    /// close 済みフラグの確認 → （`closing_after` なら）フラグを立てる → `into_item(value)` の変換
    /// → `permit.send`（同期）を [`Self::closing`] の同一ロック区間で行い、「フラグ確認と enqueue
    /// の間に別タスクの [`Self::close`] が割り込んで Close の後ろへメッセージが積まれる」TOCTOU を
    /// 構造的に排除する（[`Self`] の doc を参照。ロック保持中は `.await` しない、
    /// `.claude/rules/coding-rust.md`）。
    ///
    /// 既に close 済みの場合は `permit` を drop して `Err(value)` を返し（呼び出し元が
    /// [`WsSendError`]/[`WsCloseError::Closed`]/[`WsTrySendError::Closed`] へ変換する）、
    /// `into_item` は呼ばない。`value` は呼び出し元へそのまま返る（[`Self::try_send`] 用）。
    ///
    /// **セッション側の封鎖との関係**: `crate::session::flush_outbound` は
    /// [`Self::seal_for_session`] で同じ `closing` ロックの区間内に封鎖状態を立てる。封鎖より前に
    /// 本メソッドが `Ok` を返した項目は封鎖時点でキューに入っており、封鎖より後の呼び出しは `Err`
    /// になる。このため同関数は permit 保持者の確定を待たず、`try_recv()` だけで排出を終えられる
    /// （tokio の受信側の起床挙動に依存しない）。
    ///
    /// `closing_after` で close 済みへ遷移させた場合は、ロック解放後に `closed_signal` へ送り、
    /// 満杯で `Self::reserve_or_closed` に保留中の他 clone を即時に解放する（`closed_signal` への送信はロック外）。
    fn commit_with<T>(
        &self,
        permit: mpsc::Permit<'_, OutboundItem>,
        value: T,
        into_item: impl FnOnce(T) -> OutboundItem,
        closing_after: bool,
    ) -> Result<(), T> {
        {
            let mut state = self.closing.lock().unwrap_or_else(PoisonError::into_inner);
            if state.closing {
                drop(permit);
                return Err(value);
            }
            if closing_after {
                state.closing = true;
            }
            permit.send(into_item(value));
        }
        if closing_after {
            // 受信側は `_closed_signal_anchor` が最低 1 個生存を保証するため
            // 送信は必ず成功する（戻り値は無視してよい）。`closed_signal` は
            // true にしか変わらない単調な値なので、ロック解放後に送って他の
            // 送信と順序が入れ替わっても最終値は変わらない（無害）。
            let _ = self.closed_signal.send(true);
        }
        Ok(())
    }

    /// セッションの終了処理で送信キューを封鎖する（`pub(crate)`、
    /// `crate::session` 専用）。`crate::session` は
    /// 受信側を閉じる・drop する前に必ず本メソッドを呼ぶ（受信側を所有する
    /// `OutboundGuard` の `seal`/`release`/`Drop` が呼ぶ）。
    ///
    /// `closing` を [`Self::commit_with`] と同じロック区間で true にし、以後の
    /// [`Self::send`]/[`Self::close`] を `Err` にする。ロック解放後に
    /// `closed_signal` を送り、送信キュー満杯で待機中の呼び出しを解放する。
    /// ロック保持中は `.await` せず、ほかのロックも取らない（デッドロックの
    /// 余地がない）。何度呼んでもよい。
    pub(crate) fn seal_for_session(&self) {
        self.closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closing = true;
        // 受信側は `_closed_signal_anchor` が最低 1 個生存を保証するため
        // 送信は必ず成功する（戻り値は無視してよい）。`closed_signal` は単調
        // （true のみ）なので、ロック外で送っても順序の入れ替わりは無害。
        let _ = self.closed_signal.send(true);
    }

    /// `closing` を [`Self::commit_with`] と同じロックで読み、[`Self::close`] の確定
    /// （またはセッションの封鎖）の有無を返す（`pub(crate)`、`crate::session`
    /// 専用）。
    ///
    /// セッションは Reply の送出を始める直前（間に `.await` を挟まない）に本
    /// メソッドで判定し、`true` なら Reply を破棄して Close 指示の処理へ進む。
    /// ロックの前後関係から、`true` を返したときは `close()` の Close 指示が
    /// すでにキューにある。Reply を送る継続経路ではセッションは封鎖しない
    /// （封鎖する防御分岐では受信側を無効化する）ため、`true` は `close()` の
    /// 確定と判定してよい。
    pub(crate) fn close_committed(&self) -> bool {
        self.closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closing
    }

    /// close 要求（確定前を含む）の有無を観測する watch 受信側を返す
    /// （`pub(crate)`、`crate::session` 専用）。
    /// セッションは要求を観測した時点から `close_grace` 以内に Close
    /// ハンドシェイクを終えるか接続を打ち切る（`crate::session::CloseBound`）。
    /// 確定前の要求がすべて取り下げられる（`close()` の future が drop される）と
    /// `false` に戻る。返り値は購読時点の値を既読扱いにするため、呼び出し側は
    /// `borrow()` で現在値を確かめてから `changed()` を待つこと。
    pub(crate) fn subscribe_close_request(&self) -> watch::Receiver<bool> {
        self.close_request_signal.subscribe()
    }

    /// [`Self::send`]/[`Self::close`] が使う共通の `reserve()` ラッパー
    /// （`crate::session::race2` と同型の手動
    /// race で、`tokio::select!`（`tokio` の `macros` feature を要求する）
    /// は使わない）。
    ///
    /// `self.tx.reserve()` を `closed_signal` の変化と race させ、送信
    /// キューが満杯で `reserve()` が保留中でも、別 clone の [`Self::close`]
    /// が確定した時点、またはセッションが送信キューを封鎖した時点
    /// （`Self::seal_for_session`）で（キューの実ドレイン・受信側 `Receiver`
    /// の drop を待たず）即座に `Err(())` を返す。
    ///
    /// close 確定シグナルを `reserve()` より先にポーリングする bias を持つ
    /// （fail-closed。両方が同時に Ready でも close 側を勝たせる。逆でも
    /// `Self::commit_with` が同一ロック区間で再判定するため安全性上の実害はない）。
    ///
    /// `closed_signal.subscribe()` は `watch` のバージョン管理に基づくため、
    /// subscribe から本メソッドの `.await` 完了までの間に `Self::commit_with` が
    /// 値を更新しても見逃さない（`borrow()` は常に最新値を返し、
    /// `changed()` は subscribe 時点のバージョンより新しい更新を必ず捉える。
    /// `Self` の doc も参照）。
    async fn reserve_or_closed(&self) -> Result<mpsc::Permit<'_, OutboundItem>, ()> {
        let mut closed_rx = self.closed_signal.subscribe();
        if *closed_rx.borrow() {
            return Err(());
        }
        let mut reserve = std::pin::pin!(self.tx.reserve());
        let mut changed = std::pin::pin!(closed_rx.changed());
        std::future::poll_fn(|cx| {
            if changed.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(()));
            }
            if let Poll::Ready(result) = reserve.as_mut().poll(cx) {
                return Poll::Ready(result.map_err(|_| ()));
            }
            Poll::Pending
        })
        .await
    }

    /// セッションが outbound push を受け付けなくなるまで待つ（切断待ちの表現）。
    ///
    /// 完了する時点は [`WsSender::send`] が [`WsSendError`] を返し始める時点と同じ（受信側
    /// `mpsc::Receiver` の `close()` または drop）。`crate::session` のすべての終了経路でこの
    /// `Receiver` は最終的に drop される。cancel・idle timeout・Ping keepalive の pong timeout
    /// 経路では Close ハンドシェイクのドレインより**前**に drop されるため、`closed()` はその
    /// 時点で完了する（[`WsSender::send`] の doc にある「`close_grace` の満了を待たず解放」と
    /// 同じ時点）。`WsOutcome::Close` 経路・ハンドラ `Err` 経路では `ws.close()` の送出・
    /// セッション終了の**前**に受信側が `close()` される（drop ではないが `Sender::closed()` は
    /// 同様に完了する）ため、`ws.close()` の完了を待たずに完了する。どの clone から呼んでも同じ
    /// 時点で完了し（[`mpsc::Sender::closed`] への薄い委譲）、cancel-safe なので `select!` や
    /// `timeout` と組み合わせて打ち切ってよい。ランタイムがタスクを強制終了した場合の完了通知は
    /// 保証しない。
    ///
    /// # デッドロックに関する注意
    ///
    /// `on_message` / `on_message_with_ctx` の中でこの `Future` をインラインで `await` しては
    /// ならない。ハンドラの `Future` が実行中は `crate::session::run_handler_with_outbound_drain`
    /// がクライアントの受信ストリームを読まず、受信側 `Receiver` もハンドラが返るまで drop
    /// されないため、自己デッドロックになる（世代キャンセル発火時のみ解除される）。`closed()` は
    /// `on_open` / `on_message_with_ctx` から `tokio::spawn` した別タスクでのみ使うこと。
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome, WsSender,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::{SinkExt, StreamExt};
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct CaptureHandler {
    ///     captured: Arc<Mutex<Option<WsSender>>>,
    /// }
    ///
    /// impl WsMessageHandler for CaptureHandler {
    ///     fn name(&self) -> &'static str {
    ///         "capture"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         *self.captured.lock().unwrap() = Some(ctx.sender().clone());
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let captured = Arc::new(Mutex::new(None));
    /// let config = WebSocketConfig::default().with_handler(CaptureHandler { captured: captured.clone() });
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    ///
    /// // on_open の実行を保証するため 1 往復エコーする（101 応答を読めた
    /// // だけでは on_open 実行を保証しない）。
    /// client.send(tokio_tungstenite::tungstenite::Message::Text("hi".into())).await.unwrap();
    /// let _ = client.next().await;
    ///
    /// let sender = captured.lock().unwrap().clone().unwrap();
    /// assert!(!sender.is_closed());
    ///
    /// client.close(None).await.unwrap();
    /// while client.next().await.is_some() {}
    /// let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    ///
    /// tokio::time::timeout(Duration::from_secs(2), sender.closed())
    ///     .await
    ///     .expect("closed() は有界時間内に完了する");
    /// assert!(sender.is_closed());
    /// # }
    /// ```
    pub async fn closed(&self) {
        self.tx.closed().await
    }

    /// セッションが outbound push を受け付けなくなっているかを判定する
    /// （イシュー #727）。
    ///
    /// [`WsSender::closed`] と同じ時点（受信側 `Receiver` の drop）、
    /// [`WsSender::close`] が確定した時点（イシュー #710 で追加）、または
    /// セッションの終了処理が送信キューを封鎖した時点のいずれか早い方で
    /// `false` から `true` へ変わる。後 2 者の後は「outbound push を受け
    /// 付けなくなっている」（[`Self::send`] が [`WsSendError`] を返す）状態に
    /// 既に入っているため、[`Self::closed`]（受信側 drop まで完了しない）より
    /// 先に `true` を返しうる。
    ///
    /// # 参考値であること（TOCTOU）
    ///
    /// この判定は呼び出し直後の [`WsSender::send`] の成否を保証しない
    /// （`false` を見た直後にセッションが終了しうる）。フェイルクローズな
    /// 正の判定基準は引き続き `send` が返す [`Result`] であり、`is_closed`
    /// は事前フィルタとしてのみ使う（`.claude/rules/security.md`）。
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use std::time::Duration;
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
    /// use fandhe_backend_plugin_websocket::handler::{
    ///     WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome, WsSender,
    /// };
    /// use fandhe_backend_plugin_websocket::BoxFuture;
    /// use futures_util::{SinkExt, StreamExt};
    /// use tokio::io::AsyncReadExt;
    /// use tokio_tungstenite::WebSocketStream;
    /// use tokio_tungstenite::tungstenite::protocol::Role;
    ///
    /// struct CaptureHandler {
    ///     captured: Arc<Mutex<Option<WsSender>>>,
    /// }
    ///
    /// impl WsMessageHandler for CaptureHandler {
    ///     fn name(&self) -> &'static str {
    ///         "capture-is-closed"
    ///     }
    ///
    ///     fn on_open(&self, ctx: WsOpenContext) {
    ///         *self.captured.lock().unwrap() = Some(ctx.sender().clone());
    ///     }
    ///
    ///     fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
    ///         Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    ///     }
    /// }
    ///
    /// # async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    /// #     let mut buf = Vec::new();
    /// #     let mut byte = [0u8; 1];
    /// #     loop {
    /// #         let n = stream.read(&mut byte).await.unwrap();
    /// #         assert_ne!(n, 0);
    /// #         buf.push(byte[0]);
    /// #         if buf.ends_with(b"\r\n\r\n") { break; }
    /// #     }
    /// #     String::from_utf8(buf).unwrap()
    /// # }
    /// #
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
    ///     Upgrade: websocket\r\n\
    ///     Connection: Upgrade\r\n\
    ///     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    ///     Sec-WebSocket-Version: 13\r\n\
    ///     \r\n";
    /// let head = match parse_request_head(buf).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let captured = Arc::new(Mutex::new(None));
    /// let config = WebSocketConfig::default().with_handler(CaptureHandler { captured: captured.clone() });
    ///
    /// let (server_side, mut client_side) = tokio::io::duplex(4096);
    /// let server_task = tokio::spawn(async move {
    ///     handle_upgrade_with_peer_addr(server_side, &head, Vec::new(), &config, std::future::pending::<()>(), None).await
    /// });
    ///
    /// let response = read_http_response_line(&mut client_side).await;
    /// assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    ///
    /// let mut client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    /// client.send(tokio_tungstenite::tungstenite::Message::Text("hi".into())).await.unwrap();
    /// let _ = client.next().await;
    ///
    /// let sender = captured.lock().unwrap().clone().unwrap();
    /// assert!(!sender.is_closed());
    ///
    /// client.close(None).await.unwrap();
    /// while client.next().await.is_some() {}
    /// tokio::time::timeout(Duration::from_secs(2), server_task)
    ///     .await
    ///     .expect("session should end within timeout")
    ///     .unwrap();
    ///
    /// assert!(sender.is_closed());
    /// # }
    /// ```
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closing
            || self.tx.is_closed()
    }

    /// テスト専用: 送信キューの現在の空き容量（`mpsc::Sender::capacity`）。
    #[cfg(test)]
    pub(crate) fn capacity_for_test(&self) -> usize {
        self.tx.capacity()
    }

    /// テスト専用: [`Self::close`] の permit 確保だけを行い、確定（`commit`）を
    /// 呼び出し元へ委ねる。
    ///
    /// 本番の [`Self::close`] は permit 確保から `commit` までを同期的に
    /// （間に `.await` を挟まず）行うが、マルチスレッドランタイムでは
    /// その同期区間の最中に別スレッドのセッションが受信側を `close()`
    /// しうる。本ヘルパーと [`Self::commit_close_for_test`] の 2 段に分けることで、
    /// 「permit 保持中に受信側が閉じられ、その後に Close が確定する」
    /// 順序を単一スレッドのテストで決定的に再現する。
    #[cfg(test)]
    pub(crate) async fn reserve_close_for_test(
        &self,
    ) -> Result<mpsc::Permit<'_, OutboundItem>, WsCloseError> {
        self.reserve_or_closed()
            .await
            .map_err(|()| WsCloseError::Closed)
    }

    /// テスト専用: [`Self::reserve_close_for_test`] で確保した permit で
    /// Close 指示を確定する（[`Self::close`] の後半と同一の処理）。
    #[cfg(test)]
    pub(crate) fn commit_close_for_test(
        &self,
        permit: mpsc::Permit<'_, OutboundItem>,
        code: u16,
        reason: &str,
    ) -> Result<(), WsCloseError> {
        self.commit_with(
            permit,
            (),
            |()| OutboundItem::Close {
                code,
                reason: reason.to_string(),
            },
            true,
        )
        .map_err(|()| WsCloseError::Closed)
    }
}

/// [`WsSender::send`] が返すエラー（セッションの終了処理（送信キューの封鎖）
/// 開始後、または [`WsSender::close`] 確定後の送信試行）。
///
/// `Display` はペイロード・内部状態を含まない固定文言とする（ログ・診断
/// 名に送信内容や内部状態を含めない、`.claude/rules/security.md`。既存
/// `crates/core/src/streaming.rs` の `StreamClosed` と同型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsSendError;

impl fmt::Display for WsSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "websocket session already closed")
    }
}

impl StdError for WsSendError {}

/// [`WsSender::close`] が返すエラー（イシュー #710）。
///
/// `Display` はペイロード・内部状態を含まない固定文言とする（[`WsSendError`]
/// と同一の情報露出最小化方針、`.claude/rules/security.md`）。将来
/// variant を追加してもこれは非破壊変更として扱う（0.4.2 以降のバージョン
/// 方針）ため `#[non_exhaustive]` を付ける。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsCloseError {
    /// `code` が RFC 6455 7.4 節・IANA WebSocket Close Code Number Registry の
    /// 意味でサーバーが送信を許されない値だった（`<1000`・`1004`・`1005`・
    /// `1006`・`1010`（クライアント専用）・`1015`・予約域 `1016..=2999`・`>=5000`）。
    /// この検証は不正な Close フレームを実際には送出しないための入力検証
    /// であり（`.claude/rules/security.md`）、[`WsSender::close`] は
    /// close 済みフラグを立てずに拒否する。
    InvalidCode,
    /// `reason` のバイト長が制御フレームの payload 上限（125 バイト）から
    /// close code 分の 2 バイトを引いた 123 バイトを超えていた。
    /// [`InvalidCode`](Self::InvalidCode) と同様、close 済みフラグは
    /// 立たない。
    ReasonTooLong,
    /// 検証済みの `close` 呼び出しが、既に close 済み（2 回目以降の
    /// 呼び出し）、またはセッションの終了処理（送信キューの封鎖）が既に
    /// 始まっているために失敗した（フェイルクローズ、[`WsSendError`] の
    /// close 後の挙動と一貫させる）。
    Closed,
}

impl fmt::Display for WsCloseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::InvalidCode => "invalid websocket close code",
            Self::ReasonTooLong => "websocket close reason too long",
            Self::Closed => "websocket session already closed",
        };
        write!(f, "{msg}")
    }
}

impl StdError for WsCloseError {}

/// [`WsSender::try_send`] が返すエラー（イシュー #709）。送れなかった
/// [`WsMessage`] をそのまま保持し、呼び出し側が再試行・破棄を選べるようにする
/// （`tokio::sync::mpsc::error::TrySendError` と同じ考え方）。
///
/// `Debug` は手実装し、送信内容（ペイロード）を出力しない
/// （[`WsSendError`]・[`WsOpenContext`] と同一の情報露出最小化方針、
/// `.claude/rules/security.md`。ログ・診断出力に送信内容を含めない）。
/// `Display` も固定文言のみで、ペイロード・内部状態は含めない。
///
/// 将来 variant を追加しても非破壊変更として扱うため `#[non_exhaustive]`
/// を付ける。
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq)]
pub enum WsTrySendError {
    /// 送信キューが満杯だった（`.claude/rules/security.md` のリソース枯渇
    /// DoS 対策として有界のまま。空くまで待ちたい場合は [`WsSender::send`]
    /// を使う）。
    Full(WsMessage),
    /// セッションが既に終了している（受信側 drop 済み）、または既に
    /// [`WsSender::close`] が確定している（フェイルクローズ、[`WsSendError`]
    /// の close 後の挙動と一貫させる）。
    Closed(WsMessage),
}

impl WsTrySendError {
    /// 送れなかった [`WsMessage`] を取り出す。
    #[must_use]
    pub fn into_inner(self) -> WsMessage {
        match self {
            Self::Full(msg) | Self::Closed(msg) => msg,
        }
    }

    /// 送信キューが満杯だったために失敗したか。
    #[must_use]
    pub fn is_full(&self) -> bool {
        matches!(self, Self::Full(_))
    }

    /// セッション終了・close 確定のために失敗したか。
    #[must_use]
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Closed(_))
    }
}

impl fmt::Debug for WsTrySendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full(_) => f.debug_tuple("Full").field(&"..").finish(),
            Self::Closed(_) => f.debug_tuple("Closed").field(&"..").finish(),
        }
    }
}

impl fmt::Display for WsTrySendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Full(_) => "websocket outbound queue is full",
            Self::Closed(_) => "websocket session already closed",
        };
        write!(f, "{msg}")
    }
}

impl StdError for WsTrySendError {}

/// [`WsSender`] と、`crate::session::run_session` が受け取る側の
/// `mpsc::Receiver<OutboundItem>` のペアを構築する（`pub(crate)`、内部配線
/// 専用）。
///
/// 外部へは [`WsSender::send`]/[`WsSender::close`] のみを公開する非対称
/// API とし、受信側（`Receiver`）はクレート内部（`run_session`）にのみ渡す。
///
/// `capacity` は `1` に切り上げる（`mpsc::channel(0)` は panic するため、
/// `crates/core/src/streaming.rs` の `StreamingResponse::channel` と同一の
/// 防御）。
///
/// `crate::handle_upgrade_with_peer_addr` から呼ばれる（イシュー #671。101 応答送出成功後・
/// `on_open` 呼び出し直前に毎接続 1 回呼ばれる）。
pub(crate) fn channel(capacity: usize) -> (WsSender, mpsc::Receiver<OutboundItem>) {
    let (tx, rx) = mpsc::channel(capacity.max(1));
    let (closed_tx, closed_rx) = watch::channel(false);
    (
        WsSender {
            tx,
            closing: Arc::new(Mutex::new(CloseState::default())),
            close_request_signal: Arc::new(watch::channel(false).0),
            closed_signal: Arc::new(closed_tx),
            _closed_signal_anchor: closed_rx,
        },
        rx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 大文字化して返すトイハンドラ。カスタムハンドラ委譲の基本形を
    /// 単体テストで確認する（統合テストは `tests/handler_e2e.rs`）。
    struct UppercaseHandler;

    impl WsMessageHandler for UppercaseHandler {
        fn name(&self) -> &'static str {
            "uppercase"
        }

        fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
            Box::pin(async move {
                let reply = match msg {
                    WsMessage::Text(t) => WsMessage::Text(t.to_uppercase()),
                    WsMessage::Binary(b) => WsMessage::Binary(b),
                };
                Ok(WsOutcome::Reply(vec![reply]))
            })
        }
    }

    #[tokio::test]
    async fn custom_handler_transforms_text() {
        let handler = UppercaseHandler;
        let outcome = handler
            .on_message(WsMessage::Text("hi".to_string()))
            .await
            .unwrap();
        assert_eq!(
            outcome,
            WsOutcome::Reply(vec![WsMessage::Text("HI".to_string())])
        );
    }

    #[tokio::test]
    async fn handler_error_display_does_not_require_payload() {
        let err = WsHandlerError::new("boom");
        assert_eq!(err.to_string(), "websocket handler error: boom");
    }

    /// 既定 `on_open` が no-op（`ctx` を無視するのみ）であることを確認する
    /// （イシュー #671、受け入れ基準 1「既定は no-op で後方互換」）。
    #[tokio::test]
    async fn default_on_open_is_noop() {
        let handler = UppercaseHandler;
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        // no-op であることの確認は「panic しないこと」のみで、戻り値もない。
        handler.on_open(WsOpenContext::new(
            WsConnId::next(),
            sender,
            Vec::new(),
            Arc::new(ConnRequestInfo::default()),
        ));
    }

    /// 既定 `on_close` が no-op（`ctx`・`reason` を無視するのみ）であることを
    /// 確認する（イシュー #729、受け入れ基準 4「既存ハンドラは無変更のまま
    /// コンパイル・動作する」の単体レベルの裏取り。実ハンドシェイク経由の
    /// 全終了経路の確認は `tests/on_close_e2e.rs`）。
    #[tokio::test]
    async fn default_on_close_is_noop() {
        let handler = UppercaseHandler;
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let ctx = WsConnContext::new(
            WsConnId::next(),
            sender,
            Vec::new(),
            Arc::new(ConnRequestInfo::default()),
        );
        // no-op であることの確認は「panic しないこと」のみで、戻り値もない。
        handler.on_close(&ctx, CloseReason::ClientClose);
    }

    /// `WsOpenContext::sender()` が返す参照を `.clone()` して送信すると、
    /// `channel()` の受信側へ届くことを確認する（`on_open` 実装がクローンして
    /// `tokio::spawn` するパターンの前提を検証する）。
    #[tokio::test]
    async fn open_context_sender_clone_delivers_message() {
        let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let ctx = WsOpenContext::new(
            WsConnId::next(),
            sender,
            Vec::new(),
            Arc::new(ConnRequestInfo::default()),
        );
        let cloned = ctx.sender().clone();
        cloned
            .send(WsMessage::Text("hi".to_string()))
            .await
            .unwrap();
        let received = rx.recv().await.unwrap();
        assert_eq!(
            received,
            OutboundItem::Message(WsMessage::Text("hi".to_string()))
        );
    }

    /// パラメータ未登録（`Vec::new()`）の `WsOpenContext` は `param`/`params`
    /// が常に空を返すことを確認する（イシュー #676、受け入れ基準 2 の単体
    /// レベルの裏取り。実ハンドシェイク経由の確認は `tests/handler_e2e.rs`）。
    #[tokio::test]
    async fn open_context_without_params_returns_none_and_empty_iter() {
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let ctx = WsOpenContext::new(
            WsConnId::next(),
            sender,
            Vec::new(),
            Arc::new(ConnRequestInfo::default()),
        );
        assert_eq!(ctx.param("id"), None);
        assert_eq!(ctx.params().count(), 0);
    }

    /// 複数パラメータを保持する `WsOpenContext` から `param`/`params` の
    /// 両方で取得できることを確認する（イシュー #676）。
    #[tokio::test]
    async fn open_context_with_params_exposes_param_and_params() {
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let params = vec![
            ("id".to_string(), "XYZ".to_string()),
            ("post_id".to_string(), "42".to_string()),
        ];
        let ctx = WsOpenContext::new(
            WsConnId::next(),
            sender,
            params,
            Arc::new(ConnRequestInfo::default()),
        );
        assert_eq!(ctx.param("id"), Some("XYZ"));
        assert_eq!(ctx.param("post_id"), Some("42"));
        assert_eq!(ctx.param("missing"), None);
        let collected: Vec<(&str, &str)> = ctx.params().collect();
        assert_eq!(collected, vec![("id", "XYZ"), ("post_id", "42")]);
    }

    /// 受け入れ基準 2: `WsConnId::next()` を並行に多数回呼んでも、発行される
    /// 値がすべて異なること（プロセス内一意性、イシュー #704）。
    #[tokio::test]
    async fn conn_id_next_is_unique_across_concurrent_callers() {
        const N: usize = 200;
        let mut handles = Vec::with_capacity(N);
        for _ in 0..N {
            handles.push(tokio::spawn(async { WsConnId::next() }));
        }
        let mut ids = std::collections::HashSet::with_capacity(N);
        for handle in handles {
            let id = handle.await.expect("task should not panic");
            assert!(
                ids.insert(id),
                "WsConnId::next() produced a duplicate: {id}"
            );
        }
        assert_eq!(ids.len(), N);
    }

    /// `WsConnId` の `Display` が内部値をそのまま 10 進表示することを確認する。
    #[tokio::test]
    async fn conn_id_display_shows_decimal_value() {
        let a = WsConnId::next();
        let b = WsConnId::next();
        // 単調増加のカウンタなので、後続の発行は必ず先行より大きい。
        assert!(a.to_string().parse::<u64>().unwrap() < b.to_string().parse::<u64>().unwrap());
    }

    /// 受け入れ基準 1: `WsConnContext` の各アクセサ（`conn_id`/`sender`/
    /// `param`/`params`）が構築時に渡した値をそのまま返すこと。
    #[tokio::test]
    async fn conn_context_accessors_return_constructed_values() {
        let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let conn_id = WsConnId::next();
        let params = vec![("id".to_string(), "XYZ".to_string())];
        let ctx = WsConnContext::new(
            conn_id,
            sender,
            params,
            Arc::new(ConnRequestInfo::default()),
        );

        assert_eq!(ctx.conn_id(), conn_id);
        assert_eq!(ctx.param("id"), Some("XYZ"));
        assert_eq!(ctx.param("missing"), None);
        assert_eq!(ctx.params().collect::<Vec<_>>(), vec![("id", "XYZ")]);

        // `sender()` から送った値が対応する受信側へ届くこと。
        ctx.sender()
            .clone()
            .send(WsMessage::Text("via-ctx".to_string()))
            .await
            .unwrap();
        let received = rx.recv().await.unwrap();
        assert_eq!(
            received,
            OutboundItem::Message(WsMessage::Text("via-ctx".to_string()))
        );
    }

    /// 受け入れ基準（`Debug` の機密混入防止）: `WsConnContext`/`WsOpenContext`
    /// の `Debug` 出力にパスパラメータの値が含まれないこと（攻撃者制御下の
    /// URL セグメントのため、`.claude/rules/security.md`）。
    #[tokio::test]
    async fn conn_context_and_open_context_debug_redact_params() {
        const SECRET: &str = "SECRET-XYZ";

        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let conn_ctx = WsConnContext::new(
            WsConnId::next(),
            sender,
            vec![("token".to_string(), SECRET.to_string())],
            Arc::new(ConnRequestInfo::default()),
        );
        let conn_debug = format!("{conn_ctx:?}");
        assert!(
            !conn_debug.contains(SECRET),
            "WsConnContext::Debug leaked a path parameter value: {conn_debug}"
        );

        let (sender2, _rx2) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let open_ctx = WsOpenContext::new(
            WsConnId::next(),
            sender2,
            vec![("token".to_string(), SECRET.to_string())],
            Arc::new(ConnRequestInfo::default()),
        );
        let open_debug = format!("{open_ctx:?}");
        assert!(
            !open_debug.contains(SECRET),
            "WsOpenContext::Debug leaked a path parameter value: {open_debug}"
        );
    }

    /// 受け入れ基準（イシュー #728、T7）: `WsOpenContext` の `Debug` 出力に
    /// 接続元アドレスの値が含まれないこと（PII に近い情報のログ混入防止、
    /// `.claude/rules/security.md`）。
    #[tokio::test]
    async fn open_context_debug_redacts_peer_addr() {
        let addr: SocketAddr = "127.0.0.1:12345".parse().unwrap();
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let info = Arc::new(ConnRequestInfo {
            peer_addr: Some(addr),
            ..Default::default()
        });
        let open_ctx = WsOpenContext::new(WsConnId::next(), sender, Vec::new(), info);
        let open_debug = format!("{open_ctx:?}");
        assert!(
            !open_debug.contains("12345"),
            "WsOpenContext::Debug leaked peer_addr: {open_debug}"
        );
    }

    /// 受け入れ基準 3（後方互換）: `on_message` のみを実装したハンドラで
    /// 既定の `on_message_with_ctx` を呼ぶと、`on_message` を直接呼んだ
    /// 場合と同じ結果になること。
    #[tokio::test]
    async fn default_on_message_with_ctx_delegates_to_on_message() {
        let handler = UppercaseHandler;
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let ctx = WsConnContext::new(
            WsConnId::next(),
            sender,
            Vec::new(),
            Arc::new(ConnRequestInfo::default()),
        );

        let via_ctx = handler
            .on_message_with_ctx(&ctx, WsMessage::Text("hi".to_string()))
            .await
            .unwrap();
        let direct = handler
            .on_message(WsMessage::Text("hi".to_string()))
            .await
            .unwrap();
        assert_eq!(via_ctx, direct);
        assert_eq!(
            via_ctx,
            WsOutcome::Reply(vec![WsMessage::Text("HI".to_string())])
        );
    }

    /// 受け入れ基準 2（イシュー #727）: 受信側 `Receiver` の生存中は
    /// `is_closed() == false` であり、`closed()` はまだ完了しない
    /// （短い `timeout` 内で `Err` を返す）。
    #[tokio::test]
    async fn sender_is_not_closed_while_receiver_alive() {
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);

        assert!(!sender.is_closed());
        let result =
            tokio::time::timeout(std::time::Duration::from_millis(50), sender.closed()).await;
        assert!(
            result.is_err(),
            "closed() should not complete while the receiver is alive"
        );
    }

    /// 受け入れ基準 1・2（イシュー #727）: 受信側を drop すると
    /// `is_closed() == true` になり、`closed()` が有界時間内に完了する。
    #[tokio::test]
    async fn sender_closed_completes_after_receiver_drop() {
        let (sender, rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        drop(rx);

        assert!(sender.is_closed());
        tokio::time::timeout(std::time::Duration::from_secs(2), sender.closed())
            .await
            .expect("closed() should complete once the receiver is dropped");
    }

    /// 受け入れ基準 3（イシュー #727）: clone した `WsSender` でも、drop 前は
    /// `false`、drop 後は `true` になり、`closed()` が両方で完了する。
    #[tokio::test]
    async fn cloned_sender_observes_same_close() {
        let (sender, rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let cloned = sender.clone();

        assert!(!sender.is_closed());
        assert!(!cloned.is_closed());

        drop(rx);

        assert!(sender.is_closed());
        assert!(cloned.is_closed());
        tokio::time::timeout(std::time::Duration::from_secs(2), sender.closed())
            .await
            .expect("original sender's closed() should complete");
        tokio::time::timeout(std::time::Duration::from_secs(2), cloned.closed())
            .await
            .expect("cloned sender's closed() should complete");
    }

    /// 受け入れ基準 1（イシュー #727）: 先に `closed()` を待つタスクを
    /// spawn しておき、後から受信側を drop すると、その待機タスクが
    /// 有界時間内に起こされること（「後から終了」の順序を確認する）。
    #[tokio::test]
    async fn closed_wakes_pending_waiter_on_receiver_drop() {
        let (sender, rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let waiter_sender = sender.clone();
        let waiter = tokio::spawn(async move {
            waiter_sender.closed().await;
        });

        // waiter が `closed()` の poll に到達する猶予を与える（`yield_now`
        // で十分。実行順序を厳密に保証する必要はなく、drop 前に waiter が
        // pending であることを確認できれば良い）。
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        drop(rx);

        tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("waiter should be woken within timeout")
            .unwrap();
    }

    /// `close()` は `reserve` の前に要求を記録し
    /// （満杯キューで確定を待っている間も要求シグナルは true）、確定前に future が
    /// drop されると要求を取り下げる。確定後は true のまま。
    #[tokio::test]
    async fn close_request_is_recorded_before_reserve_and_withdrawn_on_drop() {
        use futures_util::FutureExt;

        let (sender, mut rx) = channel(1);
        let requested = sender.subscribe_close_request();
        sender
            .send(WsMessage::Text("fill".to_string()))
            .await
            .expect("send within capacity should succeed");
        assert!(!*requested.borrow(), "no close has been requested yet");

        {
            let mut pending = Box::pin(sender.close(4000, "bye"));
            assert!(
                (&mut pending).now_or_never().is_none(),
                "close() must wait for a free slot while the queue is full"
            );
            assert!(
                *requested.borrow(),
                "the request must be visible before close() is committed"
            );
        }
        assert!(
            !*requested.borrow(),
            "dropping close() before it commits must withdraw the request"
        );
        assert!(
            !sender.close_committed(),
            "the withdrawn close must not commit"
        );

        rx.recv().await.expect("the queued push should be received");
        sender
            .close(4000, "bye")
            .await
            .expect("close should succeed");
        assert!(
            *requested.borrow(),
            "a committed close keeps the request signal set"
        );
    }

    /// 受け入れ基準（イシュー #710）: RFC 6455 7.4 節・IANA 登録でサーバーが
    /// 送信を許される close code（`1014` Bad Gateway と各範囲の境界値を含む）は
    /// `Ok`、許されない code（`<1000`・`1004`・`1005`・`1006`・`1010`（クライアント
    /// 専用）・`1015`・予約域 `1016..=2999`・`>=5000`）は `InvalidCode` を返す。
    /// 検証エラー後も
    /// close 済みフラグが立たないこと（`send` が引き続き成功すること）も
    /// 確認する。
    #[tokio::test]
    async fn close_validates_code_per_rfc6455() {
        for code in [
            1000u16, 1001, 1002, 1003, 1007, 1009, 1011, 1012, 1013, 1014, 3000, 3999, 4000, 4999,
        ] {
            let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
            sender.close(code, "").await.unwrap_or_else(|err| {
                panic!("code {code} should be accepted, got {err}");
            });
            assert_eq!(
                rx.recv().await.unwrap(),
                OutboundItem::Close {
                    code,
                    reason: String::new(),
                }
            );
        }

        for code in [
            0u16, 999, 1004, 1005, 1006, 1010, 1015, 1016, 2999, 5000, 65535,
        ] {
            let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
            assert_eq!(
                sender.close(code, "").await,
                Err(WsCloseError::InvalidCode),
                "code {code} should be rejected"
            );
            // 検証エラーは close 済みフラグを立てない: 直後の send が
            // 成功すること。
            assert!(!sender.is_closed());
            sender
                .send(WsMessage::Text("still open".to_string()))
                .await
                .expect("send should still succeed after a rejected close() call");
        }
    }

    /// 受け入れ基準（イシュー #710）: reason は 123 バイト（制御フレーム
    /// payload 上限 125 バイトから close code 2 バイトを引いた値）まで
    /// 許容し、超過は `ReasonTooLong`。マルチバイト文字の境界も確認する。
    #[tokio::test]
    async fn close_validates_reason_length() {
        let ascii_123 = "a".repeat(123);
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        sender.close(1000, &ascii_123).await.unwrap();

        let ascii_124 = "a".repeat(124);
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        assert_eq!(
            sender.close(1000, &ascii_124).await,
            Err(WsCloseError::ReasonTooLong)
        );

        // "あ" は UTF-8 で 3 バイト。41 個 = 123 バイトはちょうど境界で許容。
        let multibyte_123 = "あ".repeat(41);
        assert_eq!(multibyte_123.len(), 123);
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        sender.close(1000, &multibyte_123).await.unwrap();

        // 123 バイトの境界に ASCII 1 文字を足すと 124 バイトになり拒否される。
        let multibyte_124 = format!("{multibyte_123}a");
        assert_eq!(multibyte_124.len(), 124);
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        assert_eq!(
            sender.close(1000, &multibyte_124).await,
            Err(WsCloseError::ReasonTooLong)
        );
    }

    /// 受け入れ基準 1・2（イシュー #710）: close 後の `send` は
    /// `WsSendError`、2 回目の `close` は `WsCloseError::Closed` を返し、
    /// `is_closed()` は `true` になる。clone した別の `WsSender` からも
    /// 同じ結果になること。
    #[tokio::test]
    async fn close_then_send_and_second_close_are_rejected() {
        let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let cloned = sender.clone();

        sender.close(1000, "bye").await.unwrap();
        assert_eq!(
            rx.recv().await.unwrap(),
            OutboundItem::Close {
                code: 1000,
                reason: "bye".to_string(),
            }
        );

        assert!(sender.is_closed());
        assert!(cloned.is_closed());

        assert_eq!(
            sender.send(WsMessage::Text("late".to_string())).await,
            Err(WsSendError)
        );
        assert_eq!(cloned.close(1001, "again").await, Err(WsCloseError::Closed));
        assert_eq!(sender.close(1001, "again").await, Err(WsCloseError::Closed));
    }

    /// 受け入れ基準（イシュー #710）: セッション終了後（受信側 drop 済み）の
    /// `close` は `WsCloseError::Closed` を返す。
    #[tokio::test]
    async fn close_after_receiver_dropped_is_rejected() {
        let (sender, rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        drop(rx);
        assert_eq!(sender.close(1000, "bye").await, Err(WsCloseError::Closed));
    }

    /// AC2（イシュー #709）: 容量ちょうどまでは `Ok`、超えると `Full` を返し、
    /// 送れなかったメッセージをそのまま `into_inner()` で取り出せる。
    #[tokio::test]
    async fn try_send_succeeds_until_capacity_then_full() {
        let (sender, mut rx) = channel(3);
        for i in 0..3 {
            sender
                .try_send(WsMessage::Text(format!("msg-{i}")))
                .unwrap();
        }
        let msg = WsMessage::Text("overflow".to_string());
        let err = sender.try_send(msg.clone()).unwrap_err();
        assert!(err.is_full());
        assert!(!err.is_closed());
        assert_eq!(err.into_inner(), msg);

        for i in 0..3 {
            assert_eq!(
                rx.recv().await.unwrap(),
                OutboundItem::Message(WsMessage::Text(format!("msg-{i}")))
            );
        }
    }

    /// 満杯後に受信側が 1 件消費すると、再び `try_send` が `Ok` になる。
    #[tokio::test]
    async fn try_send_full_then_ok_after_recv() {
        let (sender, mut rx) = channel(1);
        sender.try_send(WsMessage::Text("a".to_string())).unwrap();
        assert!(
            sender
                .try_send(WsMessage::Text("b".to_string()))
                .unwrap_err()
                .is_full()
        );
        rx.recv().await.unwrap();
        sender.try_send(WsMessage::Text("c".to_string())).unwrap();
    }

    /// AC2: 受信側が drop されたセッションでは `Closed` を返す。
    #[tokio::test]
    async fn try_send_returns_closed_after_receiver_dropped() {
        let (sender, rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        drop(rx);
        let err = sender
            .try_send(WsMessage::Text("late".to_string()))
            .unwrap_err();
        assert!(err.is_closed());
        assert!(!err.is_full());
    }

    /// AC2: `close()` が確定した後は `Closed` を返す。
    #[tokio::test]
    async fn try_send_returns_closed_after_close_committed() {
        let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        sender.close(1000, "bye").await.unwrap();
        rx.recv().await.unwrap();
        let err = sender
            .try_send(WsMessage::Text("late".to_string()))
            .unwrap_err();
        assert!(err.is_closed());
    }

    /// TOCTOU 回帰テスト: キューが満杯の状態で `seal_for_session`（`close()` 確定と同じ
    /// `closing` ロックを共有する）が先に立つと `try_reserve` は `Full` を返すが、`try_send` は
    /// `close_committed()` の再確認で `Closed` へ変換しなければならない。
    #[tokio::test]
    async fn try_send_returns_closed_when_full_and_sealed_concurrently() {
        let (sender, _rx) = channel(1);
        sender
            .try_send(WsMessage::Text("fills-the-only-slot".to_string()))
            .unwrap();
        // セッション終了処理（`crate::session`）が受信側を drop する前に
        // 呼ぶ封鎖処理を模す。`close()` の `commit_with` 確定と同じ
        // `closing` ロックを立てるため、実際の競合（別 clone の `close()`
        // が確定と同時に最後の空き枠を埋める）と等価な状態を作れる。
        sender.seal_for_session();

        let msg = WsMessage::Text("after-seal".to_string());
        let err = sender.try_send(msg.clone()).unwrap_err();
        assert!(err.is_closed(), "expected Closed, got {err:?}");
        assert!(!err.is_full());
        assert_eq!(err.into_inner(), msg);
    }

    /// `crate::session` がセッション終了時に呼ぶ `seal_for_session` の後も
    /// `Closed` を返す（`send`/`close` と同一のフェイルクローズ契約）。
    #[tokio::test]
    async fn try_send_returns_closed_after_seal_for_session() {
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        sender.seal_for_session();
        let err = sender
            .try_send(WsMessage::Text("late".to_string()))
            .unwrap_err();
        assert!(err.is_closed());
    }

    /// AC2 の境界: 満杯かつ `close()` 確定済みの場合、`try_reserve` 単体では
    /// `Full` になりうる状態でも `Closed` を優先して返す（フェイルクローズ。
    /// 切断済みを「後で空くかもしれない満杯」と誤って伝えない）。
    #[tokio::test]
    async fn try_send_prefers_closed_over_full() {
        const CAPACITY: usize = 3;
        let (sender, mut rx) = channel(CAPACITY);
        // 残り 1 枠まで埋める。
        for i in 0..CAPACITY - 1 {
            sender
                .try_send(WsMessage::Text(format!("msg-{i}")))
                .unwrap();
        }
        // 残り 1 枠を close が使い切り、close 済みを確定させる（キューは
        // これでちょうど満杯になる）。
        sender.close(1000, "bye").await.unwrap();

        let msg = WsMessage::Text("after-close".to_string());
        let err = sender.try_send(msg.clone()).unwrap_err();
        assert!(err.is_closed(), "expected Closed, got {err:?}");
        assert!(!err.is_full());
        assert_eq!(err.into_inner(), msg);

        // キューの内容（メッセージ → Close）自体は不変であることも確認する。
        for i in 0..CAPACITY - 1 {
            assert_eq!(
                rx.recv().await.unwrap(),
                OutboundItem::Message(WsMessage::Text(format!("msg-{i}")))
            );
        }
        assert_eq!(
            rx.recv().await.unwrap(),
            OutboundItem::Close {
                code: 1000,
                reason: "bye".to_string(),
            }
        );
    }

    /// `send`（async）と `try_send`（同期）を交互に使っても FIFO 順が保たれる。
    #[tokio::test]
    async fn try_send_preserves_fifo_with_send() {
        let (sender, mut rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        sender
            .send(WsMessage::Text("via-send-1".to_string()))
            .await
            .unwrap();
        sender
            .try_send(WsMessage::Text("via-try-send".to_string()))
            .unwrap();
        sender
            .send(WsMessage::Text("via-send-2".to_string()))
            .await
            .unwrap();

        for expected in ["via-send-1", "via-try-send", "via-send-2"] {
            assert_eq!(
                rx.recv().await.unwrap(),
                OutboundItem::Message(WsMessage::Text(expected.to_string()))
            );
        }
    }

    /// [`WsTrySendError`] の `Debug`/`Display` に送信ペイロードが含まれない
    /// こと（`.claude/rules/security.md` の情報露出最小化方針）。
    #[tokio::test]
    async fn try_send_error_debug_and_display_omit_payload() {
        let (sender, _rx) = channel(1);
        sender
            .try_send(WsMessage::Text("secret-payload".to_string()))
            .unwrap();
        let err = sender
            .try_send(WsMessage::Text("secret-payload".to_string()))
            .unwrap_err();
        assert!(!format!("{err:?}").contains("secret-payload"));
        assert!(!err.to_string().contains("secret-payload"));
        assert_eq!(err.to_string(), "websocket outbound queue is full");
    }

    /// 受け入れ基準（イシュー #710、順序保証）: 複数タスクが `send` を
    /// 連打する中で 1 回 `close` を呼んだとき、`Ok` を返した全メッセージが
    /// Close より前に並び、Close の後ろには何も積まれないこと。
    #[tokio::test]
    async fn concurrent_send_and_close_preserve_order() {
        const CAPACITY: usize = 2;
        const SENDERS: usize = 20;

        let (sender, mut rx) = channel(CAPACITY);

        let mut handles = Vec::with_capacity(SENDERS);
        for i in 0..SENDERS {
            let s = sender.clone();
            handles.push(tokio::spawn(async move {
                s.send(WsMessage::Text(format!("msg-{i}"))).await
            }));
        }
        // close する側も同じキューを競合させる。
        let closer = sender.clone();
        let close_handle = tokio::spawn(async move { closer.close(1000, "done").await });
        // テスト関数自身が持つ `sender` を明示的に drop する。生かしたままだと
        // 送信側（`mpsc::Sender`）のクローンが 1 個残り続け、下の `rx.recv()`
        // ループが `None` を観測できず無期限に `.await` してしまう
        // （全 clone が drop されて初めてチャネルが閉じる mpsc の契約）。
        drop(sender);

        // 受信側は最後まで読み切る（送信側が有界回数で解放されるよう、
        // 受信を並行して進める）。
        let mut items = Vec::new();
        while let Some(item) = rx.recv().await {
            items.push(item);
        }

        let send_results: Vec<Result<(), WsSendError>> = {
            let mut results = Vec::with_capacity(SENDERS);
            for h in handles {
                results.push(h.await.unwrap());
            }
            results
        };
        close_handle.await.unwrap().unwrap();

        let ok_count = send_results.iter().filter(|r| r.is_ok()).count();
        let close_pos = items
            .iter()
            .position(|item| matches!(item, OutboundItem::Close { .. }))
            .expect("close item should be present");

        // Close の後ろには何も積まれていない。
        assert_eq!(close_pos, items.len() - 1);
        // Close より前にある Message の件数と、Ok を返した send の件数が
        // 一致する（Ok を返したメッセージはすべて Close より前にある）。
        let messages_before_close = items[..close_pos]
            .iter()
            .filter(|item| matches!(item, OutboundItem::Message(_)))
            .count();
        assert_eq!(messages_before_close, ok_count);
    }

    /// 受け入れ基準（イシュー #710）: 容量を満杯にして `send` を待機させた
    /// 状態で `close` を enqueue すると、受信側が消費を進めた時点で待機中の
    /// `send` が有界時間内に解放される（無期限にブロックしない）。
    #[tokio::test]
    async fn close_releases_blocked_waiting_sender() {
        let (sender, mut rx) = channel(1);
        // 容量 1 を先に埋める。
        sender
            .send(WsMessage::Text("first".to_string()))
            .await
            .unwrap();

        let blocked_sender = sender.clone();
        let blocked = tokio::spawn(async move {
            blocked_sender
                .send(WsMessage::Text("blocked".to_string()))
                .await
        });
        tokio::task::yield_now().await;
        assert!(!blocked.is_finished());

        let closer = sender.clone();
        let close_handle = tokio::spawn(async move { closer.close(1000, "bye").await });

        // 受信側を消費して、待機中の send/close が有界時間内に進むことを
        // 確認する。
        let mut items = Vec::new();
        for _ in 0..3 {
            match tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await {
                Ok(Some(item)) => items.push(item),
                Ok(None) => break,
                Err(_) => break,
            }
        }

        tokio::time::timeout(std::time::Duration::from_secs(2), close_handle)
            .await
            .expect("close() should complete within timeout")
            .unwrap()
            .unwrap();

        // 待機していた blocked send は、Close より先に permit を得られれば
        // Ok、後であれば Err になる。いずれにせよ有界時間内に解放される。
        tokio::time::timeout(std::time::Duration::from_secs(2), blocked)
            .await
            .expect("blocked send should be released within timeout")
            .unwrap()
            .ok();
    }

    /// `close` が確定したあと、送信キューが満杯のまま**受信側が二度と消費しない**（実セッションで
    /// 言えば、Close より手前の項目を書き出すソケット I/O が停止したまま応答が返らない状況を模す）
    /// 場合でも、`send` はキューの実ドレインを待たず即座に `WsSendError` を返す。
    ///
    /// [`close_releases_blocked_waiting_sender`] は受信側が `rx.recv()` を呼び続けて解放される
    /// ケースを検証するが、それだけでは「確定後にキューが満杯かつ二度と消費されない」危険
    /// シナリオを再現できない。本テストは受信側の消費を `close` の Close 項目が積まれた直後で
    /// 完全に止め、`closing` の確定を `reserve()` の実完了より先に検知できることを確認する。
    #[tokio::test]
    async fn send_after_close_on_permanently_full_queue_fails_fast() {
        const CAPACITY: usize = 3;

        let (sender, mut rx) = channel(CAPACITY);

        // 1 件送って即座に受信側が引き取る（実セッションで言えば、ソケット
        // I/O が停止する直前に消費済みの 1 件を模す）。以降 `rx` は一切
        // 消費しない（ソケット書き込みが永久に完了しない状況を模す）。
        sender
            .send(WsMessage::Text("in-flight".to_string()))
            .await
            .unwrap();
        rx.recv().await.unwrap();

        // 残り容量（CAPACITY 件）のうち 1 件分を空けたまま埋める。
        for i in 0..CAPACITY - 1 {
            sender
                .send(WsMessage::Text(format!("queued-{i}")))
                .await
                .unwrap();
        }

        // 空いている最後の 1 枠を `close` が取り、`closing` を確定させる。
        // 受信側は以降呼ばないため、Close 項目はキューに残り続ける。
        let closer = sender.clone();
        tokio::time::timeout(std::time::Duration::from_secs(2), closer.close(1000, "bye"))
            .await
            .expect("close should acquire the last free slot promptly")
            .unwrap();
        assert!(sender.is_closed());

        // キューは満杯（CAPACITY/CAPACITY）で、`rx` は二度と消費されない。`reserve().await` の
        // 完了を待つと無期限にブロックするため、`closing` の確定だけで即座に `Err` が返ることを
        // 十分に短い時間内の完了で確かめる。
        let outcome = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            sender.send(WsMessage::Text("after-close".to_string())),
        )
        .await
        .expect(
            "send after close on a permanently-full, never-drained queue must not block \
             indefinitely (PR #736 review finding)",
        );
        assert_eq!(outcome, Err(WsSendError));
    }

    // --- イシュー #717: ConnRequestInfo / 接続コンテキストへのリクエスト
    // --- 情報展開のユニットテスト ---

    /// テスト用に `RequestHead` を構築する（`buf` は完全なリクエストヘッド
    /// である前提。`parse_request_head` は `ParseOutcome::Complete` を返す
    /// 前提で `unreachable!()` する）。
    fn head_from(buf: &[u8]) -> RequestHead {
        use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
        match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!("test fixture must be a complete head"),
        }
    }

    /// 受け入れ基準 1: Host / Origin / User-Agent / query がすべて揃った
    /// リクエストから正しく抽出できること。
    #[tokio::test]
    async fn from_head_extracts_all_present_fields() {
        let head = head_from(
            b"GET /ws?token=abc HTTP/1.1\r\n\
              Host: example.com\r\n\
              Origin: https://example.com\r\n\
              User-Agent: test-agent/1.0\r\n\
              \r\n",
        );
        let addr: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        let info = ConnRequestInfo::from_head(&head, Some(addr), None);
        assert_eq!(info.peer_addr, Some(addr));
        assert_eq!(info.host.as_deref(), Some("example.com"));
        assert_eq!(info.origin.as_deref(), Some("https://example.com"));
        assert_eq!(info.user_agent.as_deref(), Some("test-agent/1.0"));
        assert_eq!(info.query.as_deref(), Some("token=abc"));
    }

    /// `Host` 以外のヘッダ・query が無いリクエストでは、`host` 以外が `None` になること。
    #[tokio::test]
    async fn from_head_returns_none_for_absent_fields() {
        let head = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        let info = ConnRequestInfo::from_head(&head, None, None);
        assert!(info.extensions.is_empty());
        assert_eq!(info.peer_addr, None);
        assert_eq!(info.host.as_deref(), Some("h"));
        assert_eq!(info.origin, None);
        assert_eq!(info.user_agent, None);
        assert_eq!(info.query, None);
    }

    /// `?` のみ（値が空）の query は `Some("")` になり、`?` が無い場合の
    /// `None` と区別できること（`RequestHead::query` と同一契約）。
    #[tokio::test]
    async fn from_head_query_only_separator_is_some_empty() {
        let head = head_from(b"GET /ws? HTTP/1.1\r\nHost: h\r\n\r\n");
        let info = ConnRequestInfo::from_head(&head, None, None);
        assert_eq!(info.query.as_deref(), Some(""));
    }

    /// ヘッダ検索は大文字小文字を無視すること（`RequestHead::header` と
    /// 同一意味論）。
    #[tokio::test]
    async fn from_head_header_lookup_is_case_insensitive() {
        let head =
            head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\norigin: https://lower.example\r\n\r\n");
        let info = ConnRequestInfo::from_head(&head, None, None);
        assert_eq!(info.origin.as_deref(), Some("https://lower.example"));
    }

    /// 重複ヘッダでは先頭値のみを保持すること（`RequestHead::header` と
    /// 同一契約。受理・拒否判定は #716 の責務であり、本抽出は観測用の値を
    /// 返すのみ）。
    #[tokio::test]
    async fn from_head_duplicate_header_returns_first_value() {
        let head = head_from(
            b"GET /ws HTTP/1.1\r\nHost: h\r\nOrigin: http://a.example\r\nOrigin: http://b.example\r\n\r\n",
        );
        let info = ConnRequestInfo::from_head(&head, None, None);
        assert_eq!(info.origin.as_deref(), Some("http://a.example"));
    }

    /// 上限ちょうど（`MAX_CONTEXT_HEADER_VALUE_BYTES`）は保持され、
    /// 上限 + 1 バイトは切り詰めずに `None` になること（フェイルクローズ、
    /// 型 doc の契約）。
    #[tokio::test]
    async fn from_head_header_value_at_limit_is_kept_over_limit_is_none() {
        let at_limit = "a".repeat(MAX_CONTEXT_HEADER_VALUE_BYTES);
        let over_limit = "a".repeat(MAX_CONTEXT_HEADER_VALUE_BYTES + 1);

        let buf_at_limit = format!("GET /ws HTTP/1.1\r\nHost: h\r\nOrigin: {at_limit}\r\n\r\n");
        let head_at_limit = head_from(buf_at_limit.as_bytes());
        let info_at_limit = ConnRequestInfo::from_head(&head_at_limit, None, None);
        assert_eq!(info_at_limit.origin.as_deref(), Some(at_limit.as_str()));

        let buf_over_limit = format!("GET /ws HTTP/1.1\r\nHost: h\r\nOrigin: {over_limit}\r\n\r\n");
        let head_over_limit = head_from(buf_over_limit.as_bytes());
        let info_over_limit = ConnRequestInfo::from_head(&head_over_limit, None, None);
        assert_eq!(
            info_over_limit.origin, None,
            "over-limit header value must become None, not be truncated"
        );
    }

    /// query についても同一の上限・非切り詰め契約（`MAX_CONTEXT_QUERY_BYTES`）
    /// が成立すること。
    #[tokio::test]
    async fn from_head_query_at_limit_is_kept_over_limit_is_none() {
        let at_limit = "a".repeat(MAX_CONTEXT_QUERY_BYTES);
        let over_limit = "a".repeat(MAX_CONTEXT_QUERY_BYTES + 1);

        let buf_at_limit = format!("GET /ws?{at_limit} HTTP/1.1\r\nHost: h\r\n\r\n");
        let head_at_limit = head_from(buf_at_limit.as_bytes());
        let info_at_limit = ConnRequestInfo::from_head(&head_at_limit, None, None);
        assert_eq!(info_at_limit.query.as_deref(), Some(at_limit.as_str()));

        let buf_over_limit = format!("GET /ws?{over_limit} HTTP/1.1\r\nHost: h\r\n\r\n");
        let head_over_limit = head_from(buf_over_limit.as_bytes());
        let info_over_limit = ConnRequestInfo::from_head(&head_over_limit, None, None);
        assert_eq!(
            info_over_limit.query, None,
            "over-limit query must become None, not be truncated"
        );
    }

    /// 受け入れ基準 2（保持するヘッダの量に上限がある）: 許可リスト外の
    /// ヘッダ（`Cookie` / `Authorization` / 多数の `X-Custom-*`）を大量に
    /// 送っても、`ConnRequestInfo` の保持量は許可リスト 5 項目分にしか
    /// 増えないこと。型に汎用アクセサが無いこと自体が構造的な保証だが、
    /// ここでは実際に多数の余剰ヘッダを送って挙動面でも確認する。
    #[tokio::test]
    async fn from_head_ignores_headers_outside_allowlist() {
        let mut buf = String::from(
            "GET /ws HTTP/1.1\r\n\
             Host: example.com\r\n\
             Cookie: session=SECRET-COOKIE\r\n\
             Authorization: Bearer SECRET-TOKEN\r\n",
        );
        for i in 0..50 {
            buf.push_str(&format!("X-Custom-{i}: value-{i}\r\n"));
        }
        buf.push_str("\r\n");
        let head = head_from(buf.as_bytes());
        let info = ConnRequestInfo::from_head(&head, None, None);

        // 許可リストの Host のみ観測できる。
        assert_eq!(info.host.as_deref(), Some("example.com"));
        assert_eq!(info.origin, None);
        assert_eq!(info.user_agent, None);

        // `RequestHead::header` を直接叩けば `Cookie`/`Authorization`/
        // `X-Custom-*` は取得できてしまう（パーサ自体は全ヘッダを保持
        // する）が、`ConnRequestInfo` にはそれらを取得する経路が存在
        // しない（コンパイル時に保証される構造的な上限）。
        assert_eq!(head.header("cookie"), Some("session=SECRET-COOKIE"));
    }

    /// 両コンテキストのアクセサが同一の `Arc<ConnRequestInfo>` を共有し、
    /// 同じ値を返すこと（受け入れ基準 1、2 回コピーしない設計の裏取り）。
    #[tokio::test]
    async fn open_and_conn_context_share_same_info_values() {
        let head = head_from(
            b"GET /ws?x=1 HTTP/1.1\r\n\
              Host: shared.example\r\n\
              Origin: https://shared.example\r\n\
              User-Agent: shared-agent\r\n\
              \r\n",
        );
        let addr: SocketAddr = "203.0.113.7:4000".parse().unwrap();
        let info = Arc::new(ConnRequestInfo::from_head(&head, Some(addr), None));

        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let conn_id = WsConnId::next();
        let open_ctx = WsOpenContext::new(conn_id, sender.clone(), Vec::new(), info.clone());
        let conn_ctx = WsConnContext::new(conn_id, sender, Vec::new(), info);

        assert_eq!(open_ctx.peer_addr(), conn_ctx.peer_addr());
        assert_eq!(open_ctx.peer_addr(), Some(addr));
        assert_eq!(open_ctx.host(), conn_ctx.host());
        assert_eq!(open_ctx.host(), Some("shared.example"));
        assert_eq!(open_ctx.origin(), conn_ctx.origin());
        assert_eq!(open_ctx.user_agent(), conn_ctx.user_agent());
        assert_eq!(open_ctx.query(), conn_ctx.query());
        assert_eq!(open_ctx.query(), Some("x=1"));
    }

    /// 受け入れ基準（`Debug` の機密混入防止）: `WsConnContext` の `Debug`
    /// 出力に Host / Origin / User-Agent / query / peer_addr のいずれも
    /// 含まれないこと（`WsOpenContext` 側は既存の
    /// `open_context_debug_redacts_peer_addr` 等で検証済み。イシュー #717
    /// で `WsConnContext` に追加された `info` フィールドについても同じ
    /// 保証を取る）。
    #[tokio::test]
    async fn conn_context_debug_redacts_request_info() {
        let head = head_from(
            b"GET /ws?token=SECRET-QUERY HTTP/1.1\r\n\
              Host: secret-host.example\r\n\
              Origin: https://secret-origin.example\r\n\
              User-Agent: secret-agent\r\n\
              \r\n",
        );
        let addr: SocketAddr = "198.51.100.9:5555".parse().unwrap();
        let info = Arc::new(ConnRequestInfo::from_head(&head, Some(addr), None));
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let ctx = WsConnContext::new(WsConnId::next(), sender, Vec::new(), info);

        let debug = format!("{ctx:?}");
        for leaked in [
            "secret-host.example",
            "secret-origin.example",
            "secret-agent",
            "SECRET-QUERY",
            "5555",
        ] {
            assert!(
                !debug.contains(leaked),
                "WsConnContext::Debug leaked {leaked:?}: {debug}"
            );
        }
    }

    // --- イシュー #934: ゲートの検証結果（extensions）の中継 ---

    /// ゲート相当の値（`Debug` に番兵文字列が出る型）。
    #[derive(Debug)]
    struct GateMarker(&'static str);

    fn contexts_from(info: ConnRequestInfo) -> (WsOpenContext, WsConnContext) {
        let info = Arc::new(info);
        let (sender, _rx) = channel(DEFAULT_OUTBOUND_CAPACITY);
        let conn_id = WsConnId::next();
        (
            WsOpenContext::new(conn_id, sender.clone(), Vec::new(), info.clone()),
            WsConnContext::new(conn_id, sender, Vec::new(), info),
        )
    }

    #[tokio::test]
    async fn from_head_keeps_gate_extensions() {
        let mut head = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        head.extensions_mut()
            .insert(GateMarker("tenant-a"))
            .unwrap();
        let info = ConnRequestInfo::from_head(&head, None, None);
        assert_eq!(
            info.extensions.get::<GateMarker>().map(|m| m.0),
            Some("tenant-a")
        );
    }

    #[tokio::test]
    async fn separate_connections_do_not_share_extensions() {
        let mut head_a = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        head_a.extensions_mut().insert(GateMarker("a")).unwrap();
        let head_b = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        let (open_a, _) = contexts_from(ConnRequestInfo::from_head(&head_a, None, None));
        let (open_b, conn_b) = contexts_from(ConnRequestInfo::from_head(&head_b, None, None));
        assert_eq!(
            open_a.extensions().get::<GateMarker>().map(|m| m.0),
            Some("a")
        );
        assert!(open_b.extensions().get::<GateMarker>().is_none());
        assert!(conn_b.extensions().is_empty());
    }

    #[tokio::test]
    async fn open_and_conn_context_share_same_extensions() {
        let mut head = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        head.extensions_mut().insert(GateMarker("shared")).unwrap();
        let (open_ctx, conn_ctx) = contexts_from(ConnRequestInfo::from_head(&head, None, None));
        let a = open_ctx.extensions().get_shared::<GateMarker>().unwrap();
        let b = conn_ctx.extensions().get_shared::<GateMarker>().unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(a.0, "shared");
    }

    /// 値が `Debug` 出力に漏れないこと（コンテキスト自身と器の 2 層）。
    #[tokio::test]
    async fn debug_redacts_gate_extensions() {
        let mut head = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\n\r\n");
        head.extensions_mut()
            .insert(GateMarker("SECRET-CLAIM"))
            .unwrap();
        let (open_ctx, conn_ctx) = contexts_from(ConnRequestInfo::from_head(&head, None, None));
        for dbg in [
            format!("{open_ctx:?}"),
            format!("{conn_ctx:?}"),
            format!("{:?}", open_ctx.extensions()),
            format!("{:?}", conn_ctx.extensions()),
        ] {
            assert!(!dbg.contains("SECRET-CLAIM"), "leaked: {dbg}");
        }
    }

    /// [`BoxFuture`] が `futures_util::future::BoxFuture` と同一の型で
    /// あることをコンパイル時に確かめる（イシュー #723）。相互に代入できる
    /// なら同一の型である証拠になる（Rust の型システム上、別の型なら
    /// このコードはコンパイルが通らない）。実行時には両方向の値を
    /// `.await` し、値そのものも入れ替え可能であることまで確認する。
    #[tokio::test]
    async fn box_future_is_identical_to_futures_util_box_future() {
        let ours: BoxFuture<'static, u8> = Box::pin(async { 1u8 });
        // `super::BoxFuture` の値を `futures_util::future::BoxFuture` 型の
        // 変数へ代入できる（型が同一であることの検査）。
        let as_futures_util: futures_util::future::BoxFuture<'static, u8> = ours;
        assert_eq!(as_futures_util.await, 1u8);

        let theirs: futures_util::future::BoxFuture<'static, u8> = Box::pin(async { 2u8 });
        // 逆方向の代入も同様に通る。
        let as_ours: BoxFuture<'static, u8> = theirs;
        assert_eq!(as_ours.await, 2u8);
    }
}

//! WebSocket プラグインの静的設定。
//!
//! コア側（`crates/core/src/server.rs` の `Server::websocket`、`websocket`
//! feature 限定 API）がビルダーを通じてこの型を組み立て、
//! `crate::matches` / `crate::handle_upgrade_with_peer_addr` へ渡す。設定はビルド時・起動時
//! の静的値のみで構成し、リクエスト内容からは導出しない。

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::handler::{WsMessageHandler, default_handler};

/// アイドルタイムアウトの既定値（60 秒）。
///
/// 一般的なリバースプロキシの読み取りタイムアウト既定
/// （例: nginx `proxy_read_timeout` 60s）と同水準に揃え、正当なクライアントは
/// 通常の通信または Ping で容易に接続を維持できる一方、無通信のまま接続
/// （fd・タスク・メモリ）を無期限に保持させない（リソース枯渇 DoS 対策、
/// `.claude/rules/security.md`。Issue #175）。
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Close handshake ドレイン猶予の既定値（10 秒）。
///
/// アイドルタイムアウト切断（Issue #175）・コアからのキャンセル切断
/// （イシュー #492）の両経路が共有する `crate::session::close_and_drain` の
/// 上限。Close フレーム送出からクライアント応答（または EOF）待ちまでの
/// 全体をこの値で有界化し、Close 応答を返さないクライアントが接続を
/// 無期限保持する二次的な DoS の抜け道を塞ぐ（`.claude/rules/security.md`）。
/// イシュー #500 でこの値を利用者が調整できるビルダー
/// （[`WebSocketConfig::with_close_grace`]）へ切り出した。
const DEFAULT_CLOSE_GRACE: Duration = Duration::from_secs(10);
/// セッション中の 1 回の送信にかける時間の上限の既定値（120 秒）。
///
/// 「1 回の送信が終わるまでに相手が受け取る必要のある量 ÷ 遅い回線の速度」から決めた。
///
/// - 量: 約 1.4 MB。既定で受信できる最大（`max_message_size` = 1 MiB。[`crate::handler::EchoHandler`] が返す最大でもある）を
///   送るとき、送信バッファが先行する送信で埋まっていると、空きができるまで書き込みは進まない。Linux は送信バッファ
///   （自動調整の上限は既定 4 MiB）の約 1/3 が空くまで書き込み可能を通知しないため、1 MiB より少し多くなる。
/// - 速度: 128 kbit/s（16 KB/s）。
///
/// 1.4 MB ÷ 16 KB/s ≒ 87 秒に余裕を足して 120 秒とする。同じ理由で、受信を続けている相手でも 30 秒以上
/// 書き込みが進まないことがあるため、ハンドシェイクの応答（数百バイト）の 30 秒とはそろえない。
const DEFAULT_SEND_TIMEOUT: Duration = Duration::from_secs(120);

/// [`WebSocketConfig::with_outbound_capacity`] が受け付ける送信キュー容量の
/// 上限（イシュー #709）。
///
/// `tokio::sync::mpsc::channel` は内部の `Semaphore::MAX_PERMITS`
/// （`usize::MAX >> 3` 相当）を超える容量で panic するため、`crate::handler::channel`
/// が接続ごとに呼ぶ `mpsc::channel(capacity)` がライブラリ境界で panic しない
/// よう、構築時（本モジュール）に有限の上限で弾く（`.claude/rules/coding-rust.md`
/// の「panic はライブラリ境界を越えさせない」）。
///
/// 値は既定値（8）の 512 倍。送信キューは接続ごとに保持するため、実質的な
/// メモリ上限は「本値 × メッセージサイズ × 同時接続数」で決まり、この上限を
/// 有界に保つことは接続数に対するリソース枯渇 DoS 対策でもある
/// （`.claude/rules/security.md`）。CDP 互換サーバーのような短時間バーストの
/// 吸収には十分な余裕を持たせつつ、無制限に近い値は許可しない。将来値を
/// 引き上げる場合は非破壊変更で行える。
pub const MAX_OUTBOUND_CAPACITY: usize = 4096;

/// 受信バッファの既定値（128 KiB）。
///
/// tungstenite の既定と同じ値。依存の更新で黙って変わらないように自前で持つ。
const DEFAULT_READ_BUFFER_SIZE: usize = 128 * 1024;

/// [`WebSocketConfig::with_read_buffer_size`] が受け付ける下限（1 KiB）。
pub const MIN_READ_BUFFER_SIZE: usize = 1024;

/// [`WebSocketConfig::with_read_buffer_size`] が受け付ける上限（1 MiB）。
///
/// 受信バッファは接続ごとに全量を確保するため、接続数に応じたメモリ枯渇を防ぐ上限を置く。
pub const MAX_READ_BUFFER_SIZE: usize = 1024 * 1024;

/// [`WebSocketConfig::with_subprotocols`] が受け付ける候補数の上限（32）。
pub const MAX_SUBPROTOCOLS: usize = 32;

/// [`WebSocketConfig::with_subprotocols`] が受け付ける 1 要素の最大バイト数（256）。
pub const MAX_SUBPROTOCOL_BYTES: usize = 256;

/// サーバー起点 Ping keepalive の設定（イシュー #713）。
///
/// `WebSocketConfig::ping` に保持し、`crate::session::run_session_inner` が
/// `interval` ごとに Ping を送出し `pong_timeout` 以内に Pong が届かない
/// 接続を切断する死活監視の入力になる。`outbound_capacity` と同じ理由
/// （直接代入による構築時検証の迂回防止）で `WebSocketConfig::ping` 自体も
/// `pub(crate)` にとどめ、`with_ping_interval` 経由でのみ設定させる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PingKeepalive {
    pub(crate) interval: Duration,
    pub(crate) pong_timeout: Duration,
}

/// WebSocket アップグレードを受け付けるパス・DoS 安全側のフレーム制限。
///
/// `Default` はアップグレード対象パスを `/ws` とし、`max_message_size` /
/// `max_frame_size` を安全側の既定値に設定する
/// （`.claude/rules/security.md` のリソース枯渇対策）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_plugin_websocket::WebSocketConfig;
///
/// let config = WebSocketConfig::default();
/// assert_eq!(config.path, "/ws");
/// assert_eq!(config.max_message_size, 1024 * 1024);
/// ```
#[derive(Clone)]
pub struct WebSocketConfig {
    /// WebSocket アップグレードを受け付ける request-target（既定 `/ws`）。
    ///
    /// [`with_path_pattern`][Self::with_path_pattern] でパターンを登録した
    /// 場合、実際の照合（`crate::handshake::matches`）はパターン側が優先
    /// され、この `path` フィールドを直接読み替えても判定には反映されない
    /// （診断・`Debug` 用の文字列表現にとどまる。パターン登録時は
    /// `with_path_pattern` に渡した元の文字列をそのまま保持する）。
    pub path: String,
    /// 受信メッセージ（フレーム結合後）の最大バイト数（既定 1 MiB）。
    /// 超過した接続は tokio-tungstenite 側がプロトコルエラーとして
    /// クローズする（メモリ枯渇 DoS 対策）。
    pub max_message_size: usize,
    /// 受信する単一フレームの最大バイト数（既定 256 KiB）。
    pub max_frame_size: usize,
    /// クライアントからのフレーム受信が一定時間ないアイドル状態を検知し
    /// 切断するまでの猶予（既定 `Some(60 秒)`、fail-safe: 既定で有効）。
    ///
    /// `crate::session::run_session` がこの値でフレーム受信を `tokio::time::timeout` し、発火時は正常な Close ハンドシェイクで切断する。
    /// `None` で無効化できるが、[`without_idle_timeout`][Self::without_idle_timeout] による明示操作に限る。
    ///
    /// # リセット条件
    ///
    /// 期限は Text / Binary / Ping / Pong のどれでもクライアントから 1 フレーム受信するたびに延長される
    /// （更新はハンドラ処理・返信送出の完了後なので処理時間は算入しない）。**サーバー起点の送出では延長されない**:
    /// push（`WsSender::send` / `try_send`）・サーバー起点 Ping・`WsOutcome::Reply` のいずれもリセットしない。
    /// そのため push するだけの受信専用クライアントは、このフィールドだけでは生存していても切断される。
    ///
    /// # 送信を待つ間
    ///
    /// 送信（Ping への Pong・`WsOutcome::Reply`・push）の書き込みを待つ間は、この期限を判定しない。
    /// その間の上限は [`with_send_timeout`][Self::with_send_timeout] の値
    /// （[`with_ping_interval`][Self::with_ping_interval] を設定していれば `pong_timeout`）で、
    /// 超えると `CloseReason::SendTimeout`（または `PongTimeout`）で切断する。
    /// 受信したフレームへの Pong・返信を送り終えた時点で、上の「リセット条件」どおり期限を延長する。
    ///
    /// 相手の Close への応答を送る間も判定しない。ただし上限は `send_timeout`・`pong_timeout` ではなく
    /// [`close_grace`][Self::close_grace] で、Pong の送信とは異なる。`WsSender::close` を要求済みなら要求からの `close_grace` になる。
    /// 期限を過ぎても終了理由は `CloseReason::ClientClose` のままである。
    ///
    /// # Ping keepalive との併用
    ///
    /// 受信専用クライアントも死活監視するなら [`with_ping_interval`][Self::with_ping_interval] を併用し、
    /// **`interval + pong_timeout` を本フィールドより小さく**する（例: 既定 60 秒に `with_ping_interval(30s, 10s)`）。
    /// Pong の受信が期限を延長し、Pong を返さない対向は `CloseReason::PongTimeout` で先に切断される
    /// （`docs/design/ws-connection-context-and-close.md` 13 節）。`interval` が本フィールド以上だと最初の Ping の
    /// 前に切断される。本フィールドは無効化しないことを推奨する。
    pub idle_timeout: Option<Duration>,
    /// Close handshake（サーバ側からの Close フレーム送出 → クライアント
    /// 応答またはEOF待ち）を打ち切るまでの猶予（既定 10 秒）。
    ///
    /// アイドルタイムアウト発火時・コアからのキャンセル発火時の両経路で共有される
    /// `crate::session::close_and_drain` がこの値で `tokio::time::timeout` する。
    /// 相手の Close への応答と、エラーで終えるときの Close（1002・1007・1009・1011）の送信も、この値が上限になる。
    ///
    /// **`Option<Duration>` にしていない（無効化不可）**: この上限は
    /// 「Close 応答を返さないクライアントが接続を無期限保持する」二次的な
    /// DoS を防ぐ安全性の下限そのものであり、`idle_timeout` のような明示的
    /// 無効化手段は提供しない（fail-closed、`.claude/rules/security.md`）。
    ///
    /// - `Duration::ZERO` を設定すると Close 送出後すぐにドレインを打ち切り
    ///   即座に接続を終端する。Close フレームの配送は保証されなくなるが、
    ///   接続自体は即終端されるため安全側に倒れる。下限のクランプはしない。
    /// - 既定 10 秒より大幅に大きい値を設定すると、Close 応答を返さない
    ///   クライアントがその時間だけ接続（fd・タスク・メモリ）を保持し続け、
    ///   二次 DoS の猶予窓が拡大する。利用者の明示 opt-in であることを
    ///   前提に上限のクランプはしないが、既定値（10 秒）からの大幅な
    ///   引き上げは推奨しない。
    pub close_grace: Duration,
    /// Text/Binary メッセージ受信ごとに呼ばれるユーザー定義ハンドラ
    /// （Issue #179）。既定は [`crate::handler::EchoHandler`]（後方互換）。
    ///
    /// `dyn WsMessageHandler` の直接構築を許すと将来の表現変更（例:
    /// 複数ハンドラの合成）の余地を狭めるため、`pub(crate)` にとどめ
    /// [`with_handler`][Self::with_handler] 経由でのみ差し替えを許す。
    pub(crate) handler: Arc<dyn WsMessageHandler>,
    /// [`with_path_pattern`][Self::with_path_pattern] で登録されたパス
    /// パターン（イシュー #675）。`None`（既定）のときは `path` との完全
    /// 一致で照合する（`crate::handshake::matches` を参照）。
    pub(crate) pattern: Option<crate::pattern::PathPattern>,
    /// サーバー起点送信キュー（`crate::handler::WsSender`）の容量（イシュー
    /// #709、既定 [`crate::handler::DEFAULT_OUTBOUND_CAPACITY`] = 8）。
    ///
    /// `pub` にせず [`with_outbound_capacity`][Self::with_outbound_capacity]
    /// 経由でのみ設定させる（直接代入だと 0・`MAX_OUTBOUND_CAPACITY` 超の
    /// 検証を迂回でき、`crate::handler::channel` の `mpsc::channel` 呼び出しで
    /// panic する余地が残るため。`handler`/`pattern` と同じ非公開フィールド +
    /// アクセサの方針）。
    pub(crate) outbound_capacity: usize,
    /// 受信バッファの大きさ（バイト、既定 128 KiB）。範囲の検証を迂回させないため `pub` にせず、
    /// [`with_read_buffer_size`][Self::with_read_buffer_size] 経由でのみ設定させる。
    pub(crate) read_buffer_size: usize,
    /// セッション中の 1 回の送信にかける時間の上限（既定 120 秒）。`ping` が `Some` なら
    /// 使わず、`pong_timeout` を上限にする（[`with_send_timeout`][Self::with_send_timeout]）。
    pub(crate) send_timeout: Duration,
    /// サーバー起点 Ping keepalive（イシュー #713）。`None`（既定）は無効
    /// （後方互換。既存の `idle_timeout` のみによる死活監視から挙動を
    /// 変えない）。[`with_ping_interval`][Self::with_ping_interval] で
    /// 有効化する。
    pub(crate) ping: Option<PingKeepalive>,
    /// ハンドシェイクの受理判定フック（イシュー #716）。`None`（既定）は
    /// 無効で、RFC 6455 検証（`crate::handshake::validate`）を通過した
    /// 要求はそのまま 101 応答を送出する（後方互換、既存の挙動は変わらない）。
    ///
    /// `dyn WsHandshakeCheck` の直接構築を許すと将来の表現変更の余地を
    /// 狭めるため、`handler`/`pattern` と同じく `pub(crate)` にとどめ
    /// [`with_handshake_check`][Self::with_handshake_check] 経由でのみ
    /// 設定させる。
    pub(crate) handshake_check: Option<Arc<dyn crate::handshake::WsHandshakeCheck>>,
    /// サーバーが受け付けるサブプロトコルの候補（登録順 = 優先順、イシュー #1431）。
    /// `None`（既定）は未設定で、`Sec-WebSocket-Protocol` を 101 に付けない。
    /// 検証を迂回させないため [`with_subprotocols`][Self::with_subprotocols] 経由でのみ設定させる。
    pub(crate) subprotocols: Option<Arc<[Arc<str>]>>,
}

impl fmt::Debug for WebSocketConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocketConfig")
            .field("path", &self.path)
            .field("max_message_size", &self.max_message_size)
            .field("max_frame_size", &self.max_frame_size)
            .field("idle_timeout", &self.idle_timeout)
            .field("close_grace", &self.close_grace)
            .field("handler", &self.handler.name())
            .field("pattern", &self.pattern)
            .field("outbound_capacity", &self.outbound_capacity)
            .field("read_buffer_size", &self.read_buffer_size)
            .field("send_timeout", &self.send_timeout)
            .field("ping", &self.ping)
            // クロージャ本体・キャプチャした値は出力せず、登録有無のみを
            // 示す（`.claude/rules/security.md`「ログに機密を出さない」。
            // `handler` フィールドと同型の判断）。
            .field("handshake_check", &self.handshake_check.is_some())
            // 設定由来の token 一覧で機密ではない。
            .field("subprotocols", &self.subprotocols)
            .finish()
    }
}

impl Default for WebSocketConfig {
    fn default() -> Self {
        Self {
            path: "/ws".to_string(),
            max_message_size: 1024 * 1024,
            max_frame_size: 256 * 1024,
            idle_timeout: Some(DEFAULT_IDLE_TIMEOUT),
            close_grace: DEFAULT_CLOSE_GRACE,
            handler: default_handler(),
            pattern: None,
            outbound_capacity: crate::handler::DEFAULT_OUTBOUND_CAPACITY,
            read_buffer_size: DEFAULT_READ_BUFFER_SIZE,
            send_timeout: DEFAULT_SEND_TIMEOUT,
            ping: None,
            handshake_check: None,
            subprotocols: None,
        }
    }
}

/// [`WebSocketConfig::with_outbound_capacity`] が返す構築時検証エラー
/// （イシュー #709）。
///
/// 将来 variant を追加しても非破壊変更として扱うため
/// `#[non_exhaustive]` を付ける（`crate::handler::WsCloseError` と同一方針）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboundCapacityError {
    /// 容量に 0 を指定した（`tokio::sync::mpsc::channel(0)` は panic するため
    /// 構築時に拒否する）。
    Zero,
    /// 容量が [`MAX_OUTBOUND_CAPACITY`] を超えている。
    TooLarge,
}

impl fmt::Display for OutboundCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Zero => "websocket outbound capacity must be at least 1",
            Self::TooLarge => "websocket outbound capacity exceeds maximum",
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for OutboundCapacityError {}

/// [`WebSocketConfig::with_subprotocols`] が返す構築時検証エラー（イシュー #1431）。
///
/// 将来 variant を追加しても非破壊変更として扱うため `#[non_exhaustive]` を付ける。
/// `Display` は固定文言で、入力値を含めない。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubprotocolError {
    /// 候補が 0 件。
    Empty,
    /// 空文字列、または RFC 9110 の token 文字以外（カンマ・空白・制御文字・非 ASCII 等）を含む。
    InvalidToken,
    /// 1 要素が [`MAX_SUBPROTOCOL_BYTES`] を超えている。
    TooLong,
    /// 件数が [`MAX_SUBPROTOCOLS`] を超えている。
    TooMany,
    /// 同じ値が 2 回現れる（RFC 6455 4.1 は要素の一意性を求める）。
    Duplicate,
}

impl fmt::Display for SubprotocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Empty => "websocket subprotocol list is empty",
            Self::InvalidToken => "websocket subprotocol is not a valid token",
            Self::TooLong => "websocket subprotocol exceeds maximum length",
            Self::TooMany => "websocket subprotocol list exceeds maximum count",
            Self::Duplicate => "websocket subprotocol list contains a duplicate",
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for SubprotocolError {}

/// RFC 9110 5.6.2 の tchar か。
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// [`WebSocketConfig::with_read_buffer_size`] が返す構築時検証エラー。
///
/// 将来 variant を追加しても非破壊変更として扱うため `#[non_exhaustive]` を付ける。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBufferSizeError {
    /// [`MIN_READ_BUFFER_SIZE`] を下回っている（0 を含む）。
    TooSmall,
    /// [`MAX_READ_BUFFER_SIZE`] を超えている。
    TooLarge,
}

impl fmt::Display for ReadBufferSizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::TooSmall => "websocket read buffer size is below minimum",
            Self::TooLarge => "websocket read buffer size exceeds maximum",
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for ReadBufferSizeError {}

/// [`WebSocketConfig::with_ping_interval`] が返す構築時検証エラー
/// （イシュー #713）。`OutboundCapacityError` と同一方針（`#[non_exhaustive]`・
/// panic しない fail-closed 契約）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingIntervalError {
    /// `interval` に `Duration::ZERO` を指定した。Ping を送り続けるビジー
    /// ループ（サーバー自身への DoS）になるため構築時に拒否する。
    ZeroInterval,
    /// `pong_timeout` に `Duration::ZERO` を指定した。最初に送出した Ping の
    /// 応答を待つ間もなく即座に全接続が切断される誤設定になるため構築時に
    /// 拒否する。
    ZeroPongTimeout,
}

impl fmt::Display for PingIntervalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::ZeroInterval => "websocket ping interval must not be zero",
            Self::ZeroPongTimeout => "websocket pong timeout must not be zero",
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for PingIntervalError {}

/// [`WebSocketConfig::with_send_timeout`] が返す構築時検証エラー（イシュー #1454）。
/// `PingIntervalError` と同一方針（`#[non_exhaustive]`・panic しない fail-closed 契約）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendTimeoutError {
    /// `send_timeout` に `Duration::ZERO` を指定した。書き込みが待ちに入った瞬間に
    /// 全接続が切断される誤設定になるため構築時に拒否する。
    Zero,
}

impl fmt::Display for SendTimeoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Zero => "websocket send timeout must not be zero",
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for SendTimeoutError {}

impl WebSocketConfig {
    /// アップグレード対象パスを指定した設定を作る（他フィールドは既定値）。
    ///
    /// 以前 [`with_path_pattern`][Self::with_path_pattern] で登録された
    /// パターンがあれば破棄し、完全一致契約へ確実に戻す（イシュー #675。
    /// 呼び出し順に関わらず「最後に呼ばれた方が有効」という直感的な契約を
    /// 保つ）。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self.pattern = None;
        self
    }

    /// アップグレード対象パスを `{name}` パラメータ付きパターンとして登録する。
    ///
    /// `{`/`}` を含まない文字列は完全一致で、[`with_path`][Self::with_path] と同じ挙動になる
    /// （[`crate::pattern::PathPattern::parse`] の契約）。`{name}` を含む場合は構築時に検証した
    /// [`crate::pattern::PathPattern`] を保持し、`crate::handshake::matches` は完全一致より優先して照合する。
    /// 複数の設定をコア側 `Server::websocket`（`fandhe-backend-core`、`websocket` feature）へ登録すると
    /// 複数パターンを扱える。**登録順に最初に一致した設定を使う**契約はコア側（`crates/core/src/plugin.rs`
    /// の `try_handle_upgrade`）が担う。後から [`with_path`][Self::with_path] を呼ぶとパターンは破棄される。
    ///
    /// # Errors
    ///
    /// `pattern` が [`crate::pattern::PathPattern::parse`] の検証（先頭スラッシュ・名前の文字集合・重複・
    /// セグメント数上限）に違反すると [`crate::pattern::PathPatternError`] を返す（panic しない fail-closed）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_path_pattern("/devtools/page/{id}")
    ///     .unwrap();
    /// assert_eq!(config.path, "/devtools/page/{id}");
    /// ```
    ///
    /// 不正なパターンは `Err` になる（先頭スラッシュなし）:
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let result = WebSocketConfig::default().with_path_pattern("devtools/{id}");
    /// assert!(result.is_err());
    /// ```
    pub fn with_path_pattern(
        mut self,
        pattern: impl Into<String>,
    ) -> Result<Self, crate::pattern::PathPatternError> {
        let pattern = pattern.into();
        let parsed = crate::pattern::PathPattern::parse(&pattern)?;
        self.path = pattern;
        self.pattern = Some(parsed);
        Ok(self)
    }

    /// 受信メッセージの最大バイト数を指定する。
    #[must_use]
    pub fn with_max_message_size(mut self, max_message_size: usize) -> Self {
        self.max_message_size = max_message_size;
        self
    }

    /// 受信フレームの最大バイト数を指定する。
    #[must_use]
    pub fn with_max_frame_size(mut self, max_frame_size: usize) -> Self {
        self.max_frame_size = max_frame_size;
        self
    }

    /// アイドルタイムアウトを指定した値に変更する。
    ///
    /// クライアントからのフレーム受信でのみリセットされ、サーバー起点の
    /// push・Ping 送出では延長されない（[`idle_timeout`][Self::idle_timeout]
    /// フィールドの doc「リセット条件」節を参照）。
    /// [`with_ping_interval`][Self::with_ping_interval] と併用する場合の
    /// 推奨設定・誤設定時の挙動も同節を参照。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default().with_idle_timeout(Duration::from_secs(30));
    /// assert_eq!(config.idle_timeout, Some(Duration::from_secs(30)));
    /// ```
    ///
    /// 推奨設定（`interval + pong_timeout < idle_timeout`）で
    /// `with_ping_interval` と組み合わせる例（イシュー #714）:
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_idle_timeout(Duration::from_secs(60))
    ///     .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
    ///     .unwrap();
    /// assert!(
    ///     config.ping_interval().unwrap() + config.pong_timeout().unwrap()
    ///         < config.idle_timeout.unwrap()
    /// );
    /// ```
    #[must_use]
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = Some(idle_timeout);
        self
    }

    /// アイドルタイムアウトを無効化する（明示操作でのみ許可、既定は有効）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default().without_idle_timeout();
    /// assert_eq!(config.idle_timeout, None);
    /// ```
    #[must_use]
    pub fn without_idle_timeout(mut self) -> Self {
        self.idle_timeout = None;
        self
    }

    /// Close handshake ドレイン猶予（[`close_grace`][Self::close_grace]）を
    /// 指定した値に変更する（イシュー #500）。
    ///
    /// `Duration::ZERO` や既定値（10 秒）より大幅に大きい値も受け付ける
    /// （クランプなし）。それぞれの挙動・DoS 観点の考慮は
    /// [`close_grace`][Self::close_grace] フィールドの doc を参照。
    ///
    /// # キャンセルとの関係
    ///
    /// 終了処理（Close の送信・応答待ち・残りの入力の読み捨て）に入った後は、コアのキャンセルを見ずに
    /// `close_grace` の期限まで待つ。キャンセルで期限が早まることはない。`WsOutcome::Close` の送信中だけは
    /// キャンセルで Close（1001）の終了処理へ移り、そこから改めて `close_grace` を数える。
    /// そのため `Duration::MAX` を指定すると、受信しない相手の接続はキャンセルの後も残る。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default().with_close_grace(Duration::from_secs(3));
    /// assert_eq!(config.close_grace, Duration::from_secs(3));
    /// ```
    #[must_use]
    pub fn with_close_grace(mut self, close_grace: Duration) -> Self {
        self.close_grace = close_grace;
        self
    }

    /// Text/Binary メッセージ受信ごとに呼ばれるユーザー定義ハンドラを登録する
    /// （Issue #179）。既定（未呼び出し時）は
    /// [`EchoHandler`][crate::handler::EchoHandler] のまま（後方互換）。
    ///
    /// # Examples
    ///
    /// `futures-util` を一切 import せずに実装できる（イシュー #723。
    /// [`BoxFuture`][crate::BoxFuture] は `futures_util::future::BoxFuture`
    /// と同一の型を持つ本クレート独自の型エイリアス）。
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::{BoxFuture, WebSocketConfig};
    /// use fandhe_backend_plugin_websocket::handler::{WsMessage, WsMessageHandler, WsOutcome};
    ///
    /// struct Uppercase;
    ///
    /// impl WsMessageHandler for Uppercase {
    ///     fn name(&self) -> &'static str {
    ///         "uppercase"
    ///     }
    ///
    ///     fn on_message(
    ///         &self,
    ///         msg: WsMessage,
    ///     ) -> BoxFuture<'_, Result<WsOutcome, fandhe_backend_plugin_websocket::handler::WsHandlerError>> {
    ///         Box::pin(async move {
    ///             let reply = match msg {
    ///                 WsMessage::Text(t) => WsMessage::Text(t.to_uppercase()),
    ///                 other => other,
    ///             };
    ///             Ok(WsOutcome::Reply(vec![reply]))
    ///         })
    ///     }
    /// }
    ///
    /// let config = WebSocketConfig::default().with_handler(Uppercase);
    /// assert_eq!(config.handler_name(), "uppercase");
    /// ```
    #[must_use]
    pub fn with_handler<H: WsMessageHandler>(mut self, handler: H) -> Self {
        self.handler = Arc::new(handler);
        self
    }

    /// 現在登録されているハンドラの診断名（[`WsMessageHandler::name`]）。
    /// `handler` フィールドは `pub(crate)` のため、外部から確認する手段として
    /// 公開する。
    #[must_use]
    pub fn handler_name(&self) -> &'static str {
        self.handler.name()
    }

    /// サーバー起点送信キュー（[`crate::handler::WsSender`]）の容量を指定する（既定 8）。
    ///
    /// 満杯時、[`WsSender::send`][crate::handler::WsSender::send] は空くまで待ち、
    /// [`WsSender::try_send`][crate::handler::WsSender::try_send] は待たずに `Full` エラーを返す。
    /// キューは接続ごとに保持するため、メモリ上限の目安は「本値 × メッセージサイズ × 同時接続数」
    /// （`.claude/rules/security.md`）。
    ///
    /// # Errors
    ///
    /// 0 は [`OutboundCapacityError::Zero`]、[`MAX_OUTBOUND_CAPACITY`] 超は
    /// [`OutboundCapacityError::TooLarge`] を返す（panic しない fail-closed 契約）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_outbound_capacity(64)
    ///     .unwrap();
    /// assert_eq!(config.outbound_capacity(), 64);
    /// ```
    ///
    /// 0 は拒否される:
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::{OutboundCapacityError, WebSocketConfig};
    ///
    /// let err = WebSocketConfig::default().with_outbound_capacity(0).unwrap_err();
    /// assert_eq!(err, OutboundCapacityError::Zero);
    /// ```
    ///
    /// 上限超も拒否される:
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::{
    ///     MAX_OUTBOUND_CAPACITY, OutboundCapacityError, WebSocketConfig,
    /// };
    ///
    /// let err = WebSocketConfig::default()
    ///     .with_outbound_capacity(MAX_OUTBOUND_CAPACITY + 1)
    ///     .unwrap_err();
    /// assert_eq!(err, OutboundCapacityError::TooLarge);
    /// ```
    pub fn with_outbound_capacity(
        mut self,
        capacity: usize,
    ) -> Result<Self, OutboundCapacityError> {
        if capacity == 0 {
            return Err(OutboundCapacityError::Zero);
        }
        if capacity > MAX_OUTBOUND_CAPACITY {
            return Err(OutboundCapacityError::TooLarge);
        }
        self.outbound_capacity = capacity;
        Ok(self)
    }

    /// 現在設定されている送信キュー容量（[`with_outbound_capacity`][Self::with_outbound_capacity]）。
    /// `outbound_capacity` フィールドは
    /// `pub(crate)` のため、外部から確認する手段として公開する。
    #[must_use]
    pub fn outbound_capacity(&self) -> usize {
        self.outbound_capacity
    }

    /// 受信バッファの大きさをバイトで指定する（既定 128 KiB）。
    ///
    /// バッファは接続ごとに全量を確保する。小さいメッセージが中心で接続数が多いなら、
    /// 16 KiB にすると 1 接続あたりのメモリが減る。代わりに、大きいメッセージは読み取りの回数が
    /// 増えて遅くなる。受信できるメッセージの上限は変わらない（上限は
    /// [`max_message_size`][Self::max_message_size] と [`max_frame_size`][Self::max_frame_size]）。
    ///
    /// # Errors
    ///
    /// [`MIN_READ_BUFFER_SIZE`] 未満は [`ReadBufferSizeError::TooSmall`]、[`MAX_READ_BUFFER_SIZE`]
    /// 超は [`ReadBufferSizeError::TooLarge`] を返す（両端の値は使える）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::{ReadBufferSizeError, WebSocketConfig};
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_read_buffer_size(16 * 1024)
    ///     .unwrap();
    /// assert_eq!(config.read_buffer_size(), 16 * 1024);
    ///
    /// let err = WebSocketConfig::default().with_read_buffer_size(0).unwrap_err();
    /// assert_eq!(err, ReadBufferSizeError::TooSmall);
    /// ```
    pub fn with_read_buffer_size(mut self, size: usize) -> Result<Self, ReadBufferSizeError> {
        if size < MIN_READ_BUFFER_SIZE {
            return Err(ReadBufferSizeError::TooSmall);
        }
        if size > MAX_READ_BUFFER_SIZE {
            return Err(ReadBufferSizeError::TooLarge);
        }
        self.read_buffer_size = size;
        Ok(self)
    }

    /// サーバーが受け付けるサブプロトコルを登録する（優先順、イシュー #1431）。
    ///
    /// クライアントが `Sec-WebSocket-Protocol` で提示した値のうち、ここに登録した並びの先頭から見て最初に
    /// 一致したもの 1 つだけを 101 応答に入れる（RFC 6455 4.2.2）。比較はバイト単位の完全一致（大小を区別）。
    /// 一致しないとき、クライアントが提示しないとき、未設定のときはヘッダを付けず、接続は確立する。
    /// 一致を必須にするなら `on_open` で [`WsOpenContext::subprotocol`][crate::handler::WsOpenContext::subprotocol]
    /// が `None` のとき close する。応答へ書くのは本メソッドで検証済みの値だけで、クライアントのバイト列は書かない。
    /// クライアントが自由に提示できる値なので、認可判定の根拠にしない。最後に呼んだものが有効。
    ///
    /// # Errors
    ///
    /// 0 件は [`SubprotocolError::Empty`]、[`MAX_SUBPROTOCOLS`] 超は [`SubprotocolError::TooMany`]、
    /// 1 要素が [`MAX_SUBPROTOCOL_BYTES`] 超は [`SubprotocolError::TooLong`]、空・token 以外を含む要素は
    /// [`SubprotocolError::InvalidToken`]、重複は [`SubprotocolError::Duplicate`]。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::{SubprotocolError, WebSocketConfig};
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_subprotocols(["chat.v2", "chat.v1"])
    ///     .unwrap();
    /// assert_eq!(config.subprotocols().collect::<Vec<_>>(), ["chat.v2", "chat.v1"]);
    ///
    /// let err = WebSocketConfig::default().with_subprotocols(["a b"]).unwrap_err();
    /// assert_eq!(err, SubprotocolError::InvalidToken);
    /// let err = WebSocketConfig::default().with_subprotocols(["a", "a"]).unwrap_err();
    /// assert_eq!(err, SubprotocolError::Duplicate);
    /// let err = WebSocketConfig::default()
    ///     .with_subprotocols(std::iter::empty::<&str>())
    ///     .unwrap_err();
    /// assert_eq!(err, SubprotocolError::Empty);
    /// ```
    pub fn with_subprotocols<I, S>(mut self, protocols: I) -> Result<Self, SubprotocolError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut list: Vec<Arc<str>> = Vec::new();
        for p in protocols {
            // 件数超過は要素を溜め込む前に打ち切る。
            if list.len() >= MAX_SUBPROTOCOLS {
                return Err(SubprotocolError::TooMany);
            }
            let p: String = p.into();
            if p.len() > MAX_SUBPROTOCOL_BYTES {
                return Err(SubprotocolError::TooLong);
            }
            if p.is_empty() || !p.bytes().all(is_tchar) {
                return Err(SubprotocolError::InvalidToken);
            }
            if list.iter().any(|q| **q == *p) {
                return Err(SubprotocolError::Duplicate);
            }
            list.push(Arc::from(p));
        }
        if list.is_empty() {
            return Err(SubprotocolError::Empty);
        }
        self.subprotocols = Some(list.into());
        Ok(self)
    }

    /// サブプロトコルの登録を外す（既定）。以後 `Sec-WebSocket-Protocol` は 101 に付かない。
    ///
    /// ```
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_subprotocols(["chat.v1"])
    ///     .unwrap();
    /// assert_eq!(config.subprotocols().count(), 1);
    /// let config = config.without_subprotocols();
    /// assert_eq!(config.subprotocols().count(), 0);
    /// ```
    #[must_use]
    pub fn without_subprotocols(mut self) -> Self {
        self.subprotocols = None;
        self
    }

    /// 登録済みのサブプロトコルを登録順（優先順）に返す。未設定なら空。
    pub fn subprotocols(&self) -> impl Iterator<Item = &str> {
        self.subprotocols
            .iter()
            .flat_map(|l| l.iter().map(|s| &**s))
    }

    /// 現在設定されている受信バッファの大きさ（[`with_read_buffer_size`][Self::with_read_buffer_size]）。
    #[must_use]
    pub fn read_buffer_size(&self) -> usize {
        self.read_buffer_size
    }

    /// セッション中の 1 回の送信にかける時間の上限を指定する（既定 120 秒）。
    ///
    /// 返信（`WsOutcome::Reply` の 1 件ごと）・push（[`crate::handler::WsSender`]）・相手の Ping への Pong の
    /// それぞれについて、書き込みが最初に待ちに入ってからの経過時間を測る。達したら Close フレームを送らずに接続を
    /// 閉じ、`on_close` を [`crate::handler::CloseReason::SendTimeout`] で呼ぶ。すぐに書き終わる送信では
    /// タイマーを作らない。
    ///
    /// # 上限は 1 回の送信の全体で測る
    ///
    /// 途中まで送れていても、上限までに全体が終わらなければ打ち切る。**大きなメッセージを遅い回線へ送るなら
    /// 上限を延ばす必要がある**。
    ///
    /// # 値の決め方
    ///
    /// 「送る最大のメッセージ ÷ 想定する最も遅い回線の速度」に余裕を足す。既定値は、1 MiB（既定の
    /// `max_message_size`）に送信バッファの空き待ちを加えた約 1.4 MB を 128 kbit/s で送る約 87 秒から決めた。
    /// 送信できるメッセージの大きさに上限はないので、1 MiB を超えるメッセージを送るときは見直す。
    ///
    /// # ほかの上限との関係
    ///
    /// - [`with_ping_interval`][Self::with_ping_interval] を設定すると、本設定ではなく `pong_timeout` が上限になる
    ///   （終了理由は [`crate::handler::CloseReason::PongTimeout`]）。呼び出しの順序は問わない。
    /// - `WsSender::close` の前に積んだ push の送信は、本設定（または `pong_timeout`）と、要求からの
    ///   [`close_grace`][Self::close_grace] のうち、早い方で打ち切る。本設定が先なら Close フレームは送らず、
    ///   終了理由は `SendTimeout`（`close_grace` が先なら `SenderClose`）になる。
    /// - Close フレーム自体の送信・相手の Close への応答と、ハンドラが `WsOutcome::Close`・`Err` を返した後の送信キューの排出には、
    ///   本設定を使わない。上限は [`close_grace`][Self::close_grace] だけになる。
    ///
    /// `Duration::MAX` は「事実上の無制限」になる。
    ///
    /// # Errors
    ///
    /// `send_timeout` が `Duration::ZERO` なら [`SendTimeoutError::Zero`] を返す（fail-closed）。
    /// 書き込みが待ちに入った瞬間に全接続が切れる誤設定を防ぐ。
    /// [`with_ping_interval`][Self::with_ping_interval] の 0 の拒否と同じ方針。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::{SendTimeoutError, WebSocketConfig};
    ///
    /// assert_eq!(WebSocketConfig::default().send_timeout(), Duration::from_secs(120));
    ///
    /// // 16 MiB のメッセージを 1 Mbit/s の回線へ送る（約 134 秒）。
    /// let config = WebSocketConfig::default().with_send_timeout(Duration::from_secs(180)).unwrap();
    /// assert_eq!(config.send_timeout(), Duration::from_secs(180));
    ///
    /// // 0 は構築時に拒否する。
    /// let err = WebSocketConfig::default().with_send_timeout(Duration::ZERO).unwrap_err();
    /// assert_eq!(err, SendTimeoutError::Zero);
    /// ```
    pub fn with_send_timeout(mut self, send_timeout: Duration) -> Result<Self, SendTimeoutError> {
        if send_timeout == Duration::ZERO {
            return Err(SendTimeoutError::Zero);
        }
        self.send_timeout = send_timeout;
        Ok(self)
    }

    /// [`with_send_timeout`][Self::with_send_timeout] の現在の設定値。
    ///
    /// [`with_ping_interval`][Self::with_ping_interval] を設定しているときに実際に使う上限は
    /// [`pong_timeout`][Self::pong_timeout] で、この値ではない。
    #[must_use]
    pub fn send_timeout(&self) -> Duration {
        self.send_timeout
    }

    /// サーバー起点 Ping による死活監視を有効化する（既定は無効）。
    ///
    /// `interval` ごとに Ping を送り、`pong_timeout` 以内に Pong が届かなければ正常な Close ハンドシェイクで
    /// 切断する（[`crate::handler::CloseReason::PongTimeout`]）。Ping の 8 バイト big-endian 単調増加番号と
    /// 一致する Pong だけが期限を解除し、不一致の Pong は無視する。期限切れは受信待ちで読めるフレームが尽きた
    /// 時点で判定し（未応答の Ping が続いても期限は延長されない）、1 回の送出が、書き込みが
    /// 最初に待ちに入ってから `pong_timeout` の間に終わらない場合も同じ理由で終了する。受信専用クライアントの死活監視は本設定が担う（[`idle_timeout`][Self::idle_timeout]）。
    ///
    /// # Errors
    ///
    /// `interval` が 0 なら [`PingIntervalError::ZeroInterval`]（ビジーループ防止）、`pong_timeout` が 0 なら
    /// [`PingIntervalError::ZeroPongTimeout`]（最初の Ping で全接続が切れる誤設定の防止）を返す（fail-closed）。
    /// `pong_timeout >= interval` は拒否しない。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
    ///     .unwrap();
    /// assert_eq!(config.ping_interval(), Some(Duration::from_secs(30)));
    /// assert_eq!(config.pong_timeout(), Some(Duration::from_secs(10)));
    /// ```
    ///
    /// `interval` に 0 を指定すると拒否される:
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::{PingIntervalError, WebSocketConfig};
    ///
    /// let err = WebSocketConfig::default()
    ///     .with_ping_interval(Duration::ZERO, Duration::from_secs(10))
    ///     .unwrap_err();
    /// assert_eq!(err, PingIntervalError::ZeroInterval);
    /// ```
    ///
    /// `pong_timeout` に 0 を指定すると拒否される:
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::{PingIntervalError, WebSocketConfig};
    ///
    /// let err = WebSocketConfig::default()
    ///     .with_ping_interval(Duration::from_secs(30), Duration::ZERO)
    ///     .unwrap_err();
    /// assert_eq!(err, PingIntervalError::ZeroPongTimeout);
    /// ```
    pub fn with_ping_interval(
        mut self,
        interval: Duration,
        pong_timeout: Duration,
    ) -> Result<Self, PingIntervalError> {
        if interval == Duration::ZERO {
            return Err(PingIntervalError::ZeroInterval);
        }
        if pong_timeout == Duration::ZERO {
            return Err(PingIntervalError::ZeroPongTimeout);
        }
        self.ping = Some(PingKeepalive {
            interval,
            pong_timeout,
        });
        Ok(self)
    }

    /// サーバー起点 Ping による死活監視を明示的に無効化する
    /// （[`without_idle_timeout`][Self::without_idle_timeout] と対称、
    /// イシュー #713）。既定も無効のため通常は呼ぶ必要はない。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_plugin_websocket::WebSocketConfig;
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
    ///     .unwrap()
    ///     .without_ping_interval();
    /// assert_eq!(config.ping_interval(), None);
    /// ```
    #[must_use]
    pub fn without_ping_interval(mut self) -> Self {
        self.ping = None;
        self
    }

    /// 現在設定されている Ping keepalive の送出間隔
    /// （[`with_ping_interval`][Self::with_ping_interval]）。`ping` フィールドは
    /// `pub(crate)` のため、外部から確認する手段として公開する。
    #[must_use]
    pub fn ping_interval(&self) -> Option<Duration> {
        self.ping.map(|p| p.interval)
    }

    /// 現在設定されている Ping keepalive の Pong 待機上限
    /// （[`with_ping_interval`][Self::with_ping_interval]）。
    #[must_use]
    pub fn pong_timeout(&self) -> Option<Duration> {
        self.ping.map(|p| p.pong_timeout)
    }

    /// ハンドシェイクの受理判定フックを登録する（イシュー #716）。
    ///
    /// `check` は RFC 6455 検証（`crate::handshake::validate`）を通過した
    /// upgrade 要求について、101 応答を送出する直前に一度だけ同期で呼ばれる。
    /// `Err(response)` を返すと `response` を（`crate::handshake::normalize_rejection`
    /// による正規化を経て）クライアントへ送出し、upgrade しない。
    /// [`crate::handshake::WsHandshakeCheck`] の doc に契約（同期・
    /// 非ブロッキング・panic しない）を記載しているので必ず確認すること。
    ///
    /// 後から呼んだものが有効（複数回呼ぶと最後の登録のみが残る）。
    ///
    /// # Examples
    ///
    /// `Origin` ヘッダを検査し、許可されていない場合は `403` で拒否する例:
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, WsHandshakeContext};
    ///
    /// let config = WebSocketConfig::default().with_handshake_check(
    ///     |ctx: &WsHandshakeContext<'_>| match ctx.header("origin") {
    ///         Some("https://example.com") => Ok(()),
    ///         _ => Err(Response::empty(403)),
    ///     },
    /// );
    /// assert!(config.has_handshake_check());
    /// ```
    #[must_use]
    pub fn with_handshake_check<C>(mut self, check: C) -> Self
    where
        C: crate::handshake::WsHandshakeCheck,
    {
        self.handshake_check = Some(Arc::new(check));
        self
    }

    /// ハンドシェイクの受理判定フックが登録済みかを返す（診断・テスト用）。
    #[must_use]
    pub fn has_handshake_check(&self) -> bool {
        self.handshake_check.is_some()
    }

    /// ハンドシェイクの受理判定フックの登録を解除する（既定の状態に戻す）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    /// use fandhe_backend_plugin_websocket::{WebSocketConfig, WsHandshakeContext};
    ///
    /// let config = WebSocketConfig::default()
    ///     .with_handshake_check(|_ctx: &WsHandshakeContext<'_>| Err(Response::empty(403)))
    ///     .without_handshake_check();
    /// assert!(!config.has_handshake_check());
    /// ```
    #[must_use]
    pub fn without_handshake_check(mut self) -> Self {
        self.handshake_check = None;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_path_pattern_accepts_valid_pattern_and_updates_path() {
        let config = WebSocketConfig::default()
            .with_path_pattern("/devtools/page/{id}")
            .unwrap();
        assert_eq!(config.path, "/devtools/page/{id}");
        assert!(config.pattern.is_some());
    }

    #[test]
    fn with_path_pattern_rejects_invalid_pattern() {
        let err = WebSocketConfig::default()
            .with_path_pattern("devtools/{id}")
            .unwrap_err();
        assert_eq!(err, crate::pattern::PathPatternError::MissingLeadingSlash);
    }

    #[test]
    fn with_path_after_with_path_pattern_resets_to_exact_match() {
        let config = WebSocketConfig::default()
            .with_path_pattern("/devtools/page/{id}")
            .unwrap()
            .with_path("/ws");
        assert!(config.pattern.is_none());
        assert_eq!(config.path, "/ws");
    }

    #[test]
    fn default_outbound_capacity_is_8() {
        assert_eq!(
            WebSocketConfig::default().outbound_capacity(),
            crate::handler::DEFAULT_OUTBOUND_CAPACITY
        );
        assert_eq!(WebSocketConfig::default().outbound_capacity(), 8);
    }

    #[test]
    fn with_outbound_capacity_accepts_valid_values() {
        for capacity in [1, 16, MAX_OUTBOUND_CAPACITY] {
            let config = WebSocketConfig::default()
                .with_outbound_capacity(capacity)
                .unwrap();
            assert_eq!(config.outbound_capacity(), capacity);
        }
    }

    #[test]
    fn with_outbound_capacity_rejects_zero() {
        let err = WebSocketConfig::default()
            .with_outbound_capacity(0)
            .unwrap_err();
        assert_eq!(err, OutboundCapacityError::Zero);
    }

    #[test]
    fn with_outbound_capacity_rejects_over_max() {
        let err = WebSocketConfig::default()
            .with_outbound_capacity(MAX_OUTBOUND_CAPACITY + 1)
            .unwrap_err();
        assert_eq!(err, OutboundCapacityError::TooLarge);

        let err = WebSocketConfig::default()
            .with_outbound_capacity(usize::MAX)
            .unwrap_err();
        assert_eq!(err, OutboundCapacityError::TooLarge);
    }

    #[test]
    fn debug_includes_outbound_capacity() {
        let config = WebSocketConfig::default()
            .with_outbound_capacity(32)
            .unwrap();
        assert!(format!("{config:?}").contains("outbound_capacity: 32"));
    }

    #[test]
    fn outbound_capacity_error_display_is_fixed_text() {
        assert_eq!(
            OutboundCapacityError::Zero.to_string(),
            "websocket outbound capacity must be at least 1"
        );
        assert_eq!(
            OutboundCapacityError::TooLarge.to_string(),
            "websocket outbound capacity exceeds maximum"
        );
    }

    #[test]
    fn default_read_buffer_size_is_128_kib() {
        assert_eq!(WebSocketConfig::default().read_buffer_size(), 128 * 1024);
    }

    #[test]
    fn with_read_buffer_size_accepts_both_ends() {
        for size in [1024, 16 * 1024, 1024 * 1024] {
            let config = WebSocketConfig::default()
                .with_read_buffer_size(size)
                .unwrap();
            assert_eq!(config.read_buffer_size(), size);
        }
    }

    #[test]
    fn with_read_buffer_size_rejects_out_of_range() {
        for (size, expected) in [
            (0, ReadBufferSizeError::TooSmall),
            (1023, ReadBufferSizeError::TooSmall),
            (1024 * 1024 + 1, ReadBufferSizeError::TooLarge),
            (usize::MAX, ReadBufferSizeError::TooLarge),
        ] {
            let err = WebSocketConfig::default()
                .with_read_buffer_size(size)
                .unwrap_err();
            assert_eq!(err, expected, "size {size}");
        }
    }

    #[test]
    fn debug_includes_read_buffer_size() {
        let config = WebSocketConfig::default()
            .with_read_buffer_size(4096)
            .unwrap();
        assert!(format!("{config:?}").contains("read_buffer_size: 4096"));
    }

    #[test]
    fn read_buffer_size_error_display_is_fixed_text() {
        assert_eq!(
            ReadBufferSizeError::TooSmall.to_string(),
            "websocket read buffer size is below minimum"
        );
        assert_eq!(
            ReadBufferSizeError::TooLarge.to_string(),
            "websocket read buffer size exceeds maximum"
        );
    }

    #[test]
    fn debug_includes_send_timeout() {
        let config = WebSocketConfig::default()
            .with_send_timeout(Duration::from_secs(7))
            .unwrap();
        assert!(format!("{config:?}").contains("send_timeout: 7s"));
    }

    #[test]
    fn with_send_timeout_rejects_zero() {
        let err = WebSocketConfig::default()
            .with_send_timeout(Duration::ZERO)
            .unwrap_err();
        assert_eq!(err, SendTimeoutError::Zero);
    }

    #[test]
    fn with_send_timeout_accepts_nonzero() {
        for d in [
            Duration::from_nanos(1),
            Duration::from_secs(180),
            Duration::MAX,
        ] {
            let config = WebSocketConfig::default().with_send_timeout(d).unwrap();
            assert_eq!(config.send_timeout(), d);
        }
    }

    #[test]
    fn send_timeout_error_display_is_fixed_text() {
        assert_eq!(
            SendTimeoutError::Zero.to_string(),
            "websocket send timeout must not be zero"
        );
    }

    #[test]
    fn default_ping_interval_is_disabled() {
        let config = WebSocketConfig::default();
        assert_eq!(config.ping_interval(), None);
        assert_eq!(config.pong_timeout(), None);
    }

    #[test]
    fn with_ping_interval_accepts_valid_values() {
        let config = WebSocketConfig::default()
            .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
            .unwrap();
        assert_eq!(config.ping_interval(), Some(Duration::from_secs(30)));
        assert_eq!(config.pong_timeout(), Some(Duration::from_secs(10)));
    }

    #[test]
    fn with_ping_interval_rejects_zero_interval() {
        let err = WebSocketConfig::default()
            .with_ping_interval(Duration::ZERO, Duration::from_secs(10))
            .unwrap_err();
        assert_eq!(err, PingIntervalError::ZeroInterval);
    }

    #[test]
    fn with_ping_interval_rejects_zero_pong_timeout() {
        let err = WebSocketConfig::default()
            .with_ping_interval(Duration::from_secs(30), Duration::ZERO)
            .unwrap_err();
        assert_eq!(err, PingIntervalError::ZeroPongTimeout);
    }

    #[test]
    fn with_ping_interval_allows_pong_timeout_ge_interval() {
        // pong_timeout >= interval は拒否しない（設計上「延長しない」で意味を
        // 定める。構築時検証としては値の大小関係を制約しない）。
        let config = WebSocketConfig::default()
            .with_ping_interval(Duration::from_secs(5), Duration::from_secs(30))
            .unwrap();
        assert_eq!(config.ping_interval(), Some(Duration::from_secs(5)));
        assert_eq!(config.pong_timeout(), Some(Duration::from_secs(30)));
    }

    #[test]
    fn without_ping_interval_resets_to_disabled() {
        let config = WebSocketConfig::default()
            .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
            .unwrap()
            .without_ping_interval();
        assert_eq!(config.ping_interval(), None);
    }

    #[test]
    fn debug_includes_ping() {
        let config = WebSocketConfig::default()
            .with_ping_interval(Duration::from_secs(30), Duration::from_secs(10))
            .unwrap();
        let debug = format!("{config:?}");
        assert!(debug.contains("ping"));
    }

    #[test]
    fn ping_interval_error_display_is_fixed_text() {
        assert_eq!(
            PingIntervalError::ZeroInterval.to_string(),
            "websocket ping interval must not be zero"
        );
        assert_eq!(
            PingIntervalError::ZeroPongTimeout.to_string(),
            "websocket pong timeout must not be zero"
        );
    }

    #[test]
    fn has_handshake_check_defaults_to_false() {
        // 未登録時は既存の挙動（RFC 6455 検証通過で無条件 101）を変えない
        // （イシュー #716、後方互換）。
        assert!(!WebSocketConfig::default().has_handshake_check());
    }

    #[test]
    fn with_handshake_check_registers_hook() {
        let config = WebSocketConfig::default()
            .with_handshake_check(|_ctx: &crate::handshake::WsHandshakeContext<'_>| Ok(()));
        assert!(config.has_handshake_check());
    }

    #[test]
    fn without_handshake_check_clears_hook() {
        let config = WebSocketConfig::default()
            .with_handshake_check(|_ctx: &crate::handshake::WsHandshakeContext<'_>| Ok(()))
            .without_handshake_check();
        assert!(!config.has_handshake_check());
    }

    #[test]
    fn clone_shares_handshake_check() {
        // `Arc` 経由の共有のため、clone 後も同じフックが有効であること
        // （`handler`/`pattern` と同型の契約）。
        let config = WebSocketConfig::default()
            .with_handshake_check(|_ctx: &crate::handshake::WsHandshakeContext<'_>| Ok(()));
        let cloned = config.clone();
        assert!(cloned.has_handshake_check());
    }

    #[test]
    fn debug_does_not_leak_handshake_check_closure_and_shows_registration_bool() {
        let config = WebSocketConfig::default().with_handshake_check(
            |_ctx: &crate::handshake::WsHandshakeContext<'_>| -> Result<(), fandhe_backend_http::response::Response> {
                unreachable!()
            },
        );
        let debug = format!("{config:?}");
        assert!(debug.contains("handshake_check: true"));
    }

    // --- イシュー #1431: サブプロトコル ---

    #[test]
    fn subprotocols_default_empty_and_keep_order() {
        assert_eq!(WebSocketConfig::default().subprotocols().count(), 0);
        let c = WebSocketConfig::default()
            .with_subprotocols(["chat.v2", "chat.v1"])
            .unwrap();
        assert_eq!(c.subprotocols().collect::<Vec<_>>(), ["chat.v2", "chat.v1"]);
        assert!(format!("{c:?}").contains("chat.v2"));
    }

    #[test]
    fn subprotocols_boundaries() {
        let ok = "a".repeat(MAX_SUBPROTOCOL_BYTES);
        assert!(WebSocketConfig::default().with_subprotocols([ok]).is_ok());
        let long = "a".repeat(MAX_SUBPROTOCOL_BYTES + 1);
        assert_eq!(
            WebSocketConfig::default()
                .with_subprotocols([long])
                .unwrap_err(),
            SubprotocolError::TooLong
        );
        let many = |n: usize| (0..n).map(|i| format!("p{i}"));
        assert!(
            WebSocketConfig::default()
                .with_subprotocols(many(MAX_SUBPROTOCOLS))
                .is_ok()
        );
        assert_eq!(
            WebSocketConfig::default()
                .with_subprotocols(many(MAX_SUBPROTOCOLS + 1))
                .unwrap_err(),
            SubprotocolError::TooMany
        );
    }

    #[test]
    fn subprotocols_rejects_invalid() {
        for bad in [
            "",
            "a,b",
            "a b",
            "a\tb",
            "a\r\nX: y",
            "\u{e4}",
            "\u{7f}",
            "a\"b",
            "a/b",
        ] {
            assert_eq!(
                WebSocketConfig::default()
                    .with_subprotocols([bad])
                    .unwrap_err(),
                SubprotocolError::InvalidToken,
                "{bad:?}"
            );
        }
        assert_eq!(
            WebSocketConfig::default()
                .with_subprotocols(["a", "a"])
                .unwrap_err(),
            SubprotocolError::Duplicate
        );
        assert_eq!(
            WebSocketConfig::default()
                .with_subprotocols(Vec::<String>::new())
                .unwrap_err(),
            SubprotocolError::Empty
        );
    }

    #[test]
    fn subprotocols_last_call_wins_and_can_be_cleared() {
        let c = WebSocketConfig::default()
            .with_subprotocols(["a"])
            .unwrap()
            .with_subprotocols(["b"])
            .unwrap();
        assert_eq!(c.subprotocols().collect::<Vec<_>>(), ["b"]);
        assert_eq!(c.without_subprotocols().subprotocols().count(), 0);
    }

    #[test]
    fn subprotocol_error_display_has_no_input() {
        let e = WebSocketConfig::default()
            .with_subprotocols(["secret value"])
            .unwrap_err();
        assert!(!e.to_string().contains("secret"));
    }
}

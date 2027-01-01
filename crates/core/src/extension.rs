//! コアが公開する 3 種の拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`）。
//!
//! `docs/spec/archive/04-requirements.pre-behavior.md` REQ-1 の実体。
//! `crates/plugin-*` はこれらの trait を実装する側で、
//! 本モジュールはプラグイン固有のシンボル（JWT・`org_id`・WebSocket フレーミング等）に依存しない
//! （依存方向は `server → routes → http::*` の一方向）。trait 定義のみを提供し、呼び出すコアループは
//! [`crate::server`] にある。実装がゼロなら実行時コストもゼロ（pay-for-what-you-use）。
//!
//! - [`Middleware`][]: 観測専用フック。ロギング・計測等の横断的関心事向け
//! - [`UpgradeHandler`][]: 長時間接続（WebSocket 等）への**委譲判定のみ**。フレーミング・
//!   接続奪取後の処理はプラグイン側に閉じる
//! - [`RequestGate`][]: 早期拒否（認証・認可・同意ゲート等）。[`GateOutcome`][] は許可/拒否の
//!   判定結果のみを運び、クレーム等の hub 固有データを持ち込まない。判定根拠データ（検証済み
//!   Claims 等）をハンドラへ渡す場合は、リクエスト単位の [`RequestExtensions`] へ型付きで入れる
//!   （`docs/design/gate-request-extensions.md`）
//!
//! # 非同期・I/O に関する規約
//!
//! 3 trait とも dyn 互換のため同期 API とする（`async fn` では `Box<dyn Middleware>` 等で保持できない）。
//! 要求を通すかを I/O を待って決めるなら、`RequestGate` の後に走る [`crate::AsyncRequestCheck`] を使う。
//! ただし [`Middleware::on_request`] / [`Middleware::on_response`] /
//! [`Middleware::on_response_with_status`] の実装は同期ブロッキング I/O を行ってはならない
//! （PoC-3 実測でスループットが最大 25% 劣化）。I/O が必要なら非同期チャネルへ送り、
//! 実際の I/O は別タスクで行う（`AGENTS.md`）。

pub use fandhe_backend_http::extensions::RequestExtensions;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use std::net::SocketAddr;
use std::time::Duration;

/// リクエスト/レスポンスを**観測するだけ**のフック。
///
/// ロギング・メトリクス計測等の横断的関心事向けの拡張点であり、実装は
/// `head` の内容を変更してはならない契約とする（コアはこの契約を型では
/// 強制しないため、実装者が守る規約として doc に明記する）。
///
/// 同期 API だが、実装内で同期ブロッキング I/O を行ってはならない
/// （本モジュールの doc を参照）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::extension::Middleware;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
/// use std::time::Duration;
///
/// /// 呼び出し回数を数えるだけのトイ実装。
/// struct CountingMiddleware {
///     requests: std::sync::atomic::AtomicUsize,
/// }
///
/// impl Middleware for CountingMiddleware {
///     fn name(&self) -> &'static str {
///         "counting-middleware"
///     }
///
///     fn on_request(&self, _head: &fandhe_backend_http::request::RequestHead) {
///         self.requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
///     }
///
///     fn on_response(&self, _head: &fandhe_backend_http::request::RequestHead, _elapsed: Duration) {}
/// }
///
/// let mw = CountingMiddleware { requests: std::sync::atomic::AtomicUsize::new(0) };
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// mw.on_request(&head);
/// assert_eq!(mw.requests.load(std::sync::atomic::Ordering::Relaxed), 1);
/// ```
///
/// # ステータス付きアクセスログの例
///
/// `on_response` はステータスを受け取らないため、ステータス付きの
/// アクセスログ（`GET /path 200 3ms` 等）が必要な実装は
/// [`Middleware::on_response_with_status`] を override する。`on_response`
/// 自体を実装する必要はない（既定実装が no-op のため）。
///
/// ```
/// use fandhe_backend_core::extension::Middleware;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
/// use std::sync::Mutex;
/// use std::time::Duration;
///
/// /// 送出ステータスだけを記録するトイ実装。
/// struct StatusLoggingMiddleware {
///     statuses: Mutex<Vec<u16>>,
/// }
///
/// impl Middleware for StatusLoggingMiddleware {
///     fn name(&self) -> &'static str {
///         "status-logging-middleware"
///     }
///
///     fn on_request(&self, _head: &fandhe_backend_http::request::RequestHead) {}
///
///     fn on_response_with_status(
///         &self,
///         _head: &fandhe_backend_http::request::RequestHead,
///         status: u16,
///         _elapsed: Duration,
///     ) {
///         self.statuses.lock().unwrap().push(status);
///     }
/// }
///
/// let mw = StatusLoggingMiddleware { statuses: Mutex::new(Vec::new()) };
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// mw.on_response_with_status(&head, 200, Duration::from_millis(3));
/// assert_eq!(*mw.statuses.lock().unwrap(), vec![200]);
/// ```
pub trait Middleware: Send + Sync {
    /// 診断・ログ表示用の静的識別名。リクエスト内容（トークン・PII）を
    /// 含めてはならない。
    fn name(&self) -> &'static str;

    /// リクエストヘッド受理後、ルーティング前に呼ばれる観測フック。
    fn on_request(&self, head: &RequestHead);

    /// レスポンス送出後に呼ばれる観測フック。`elapsed` はリクエスト受理から
    /// レスポンス送出までの経過時間。
    ///
    /// 既定実装は no-op。コアは [`Middleware::on_response_with_status`] のみを呼び、
    /// その既定実装が本メソッドへ委譲するため、`on_response` だけを実装した実装も呼ばれる。
    fn on_response(&self, head: &RequestHead, elapsed: Duration) {
        let _ = (head, elapsed);
    }

    /// レスポンス送出後に呼ばれる観測フック（送出ステータス付き）。`status` は
    /// クライアントへ**実際に送出した**ステータスコード
    /// （[`crate::interceptor::Interceptor::map_response`] 等のレスポンス改変シームを
    /// 適用した後の最終値）。`elapsed` は [`Middleware::on_response`] と同じ。
    ///
    /// コアはこのフックのみを呼ぶ。既定実装は `status` を無視して
    /// [`Middleware::on_response`] へ委譲するため、`on_response` だけを実装した実装は
    /// override 不要で動く。両方を override した実装では `on_response` はコアから呼ばれない。
    ///
    /// 呼ばれるのは応答が完走した場合に限る。Upgrade 委譲・委譲失敗時の 501・write 失敗・
    /// ストリーミング打ち切り/タイムアウト・パースエラー応答では呼ばれない。
    fn on_response_with_status(&self, head: &RequestHead, status: u16, elapsed: Duration) {
        let _ = status;
        self.on_response(head, elapsed);
    }
}

/// 長時間接続（WebSocket・WebRTC シグナリング等）への**委譲判定のみ**を
/// コアに公開する拡張点。
///
/// [`UpgradeHandler::matches`] が `true` を返した場合、コアは
/// 当該接続の以降の処理をプラグイン側に委譲する契約とする。フレーミング・
/// プロトコルアップグレード後の読み書きは本 trait の責務外であり、
/// プラグイン側（`crates/plugin-websocket` 等）に閉じる。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::extension::UpgradeHandler;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// /// `Upgrade: websocket` ヘッダの有無だけを見るトイ実装。
/// struct WebSocketUpgrade;
///
/// impl UpgradeHandler for WebSocketUpgrade {
///     fn name(&self) -> &'static str {
///         "websocket-upgrade"
///     }
///
///     fn matches(&self, head: &fandhe_backend_http::request::RequestHead) -> bool {
///         head.header("upgrade")
///             .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
///     }
/// }
///
/// let handler = WebSocketUpgrade;
/// let buf = b"GET /ws HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert!(handler.matches(&head));
/// ```
pub trait UpgradeHandler: Send + Sync {
    /// 診断・ログ表示用の静的識別名。
    fn name(&self) -> &'static str;

    /// このリクエストが自分の担当するアップグレードプロトコルに該当するかを
    /// 判定する。`true` を返した場合、以降の接続処理はこの実装（プラグイン）
    /// に委譲される契約とする。
    fn matches(&self, head: &RequestHead) -> bool;
}

/// [`RequestGate::check`] の判定結果。
///
/// 許可/拒否の判定結果のみを運び、JWT クレーム・`org_id` 等の hub 固有データ
/// をコアに持ち込まない（PoC-6 の設計判断）。`Reject` は検証済み [`Response`] を
/// そのまま運ぶ。任意文字列を無検証でステータス行・ヘッダへ書き出す経路は無い。
/// `Response` の構築 API（[`Response::new`] / [`Response::with_header`] /
/// [`Response::with_content_type`] 等）が CR/LF/NUL・予約ヘッダ名（`Content-Length` /
/// `Connection` / `Transfer-Encoding`）を構築時に拒否するため、レスポンス分割・
/// ヘッダインジェクションを型レベルで排除したまま `429 + Retry-After` 等のヘッダ付き
/// 拒否応答を返せる。`Content-Length` / `Connection` はコア側（`serialize`）が keep-alive
/// 判定に応じて最終決定するため、ゲート実装からは上書きできない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateOutcome {
    /// リクエストを許可する。以降の処理（ルーティング等）を続行する。
    Allow,
    /// リクエストを拒否する。`response` をクライアントへそのまま返す
    /// （`Content-Length` / `Connection` はコア側で上書きされる）。200〜999 以外のステータスは
    /// 最終応答に使えないため、空の 500 に変えて返す。
    Reject {
        /// クライアントへ返す検証済みレスポンス。
        response: Response,
    },
}

impl GateOutcome {
    /// `status` と `body` のみを運ぶ最小の [`GateOutcome::Reject`] を組み立てる。
    ///
    /// ヘッダを付与しない従来相当の拒否応答を簡潔に書くためのヘルパ。
    /// ヘッダ（`Retry-After` 等）を付与したい場合は
    /// `GateOutcome::Reject { response: Response::new(status, body).with_header(...)? }`
    /// のように [`Response`] の検証済み構築 API を直接使う。
    ///
    /// ```
    /// use fandhe_backend_core::extension::GateOutcome;
    ///
    /// let outcome = GateOutcome::reject(401, Vec::new());
    /// assert_eq!(outcome, GateOutcome::Reject { response: fandhe_backend_http::response::Response::new(401, Vec::new()) });
    /// ```
    #[must_use]
    pub fn reject(status: u16, body: Vec<u8>) -> Self {
        Self::Reject {
            response: Response::new(status, body),
        }
    }
}

/// [`RequestGate::check`] へ渡す接続コンテキスト。
///
/// accept したソケットの実 peer address を gate 実装から参照可能にする。`RequestHead`
/// （sans-IO 型）へ接続層の情報を混ぜると依存方向（`server → routes → http`）が崩れるため、
/// `check` の引数として別途渡す（`docs/design/gate-peer-addr.md` 3.1 節）。
///
/// フィールドは非公開で、将来の項目追加（`local_addr` 等）を非破壊にする。`Copy` でヒープ割当は
/// 無く、接続あたりの追加コストは実質ゼロ。
///
/// # `peer_addr` が `None` になる経路
///
/// [`crate::handle_connection`]（`tokio::io::duplex` 等の非ソケット統合テスト経由を含む）は
/// 実 peer が無いため `None` を渡す。**peer addr を判定に必要とする gate 実装は、`None` の場合は
/// 必ず [`GateOutcome::Reject`] を返すこと**（フェイルクローズ、`RequestGate` の doc を参照）。
///
/// # プロキシ配下の意味論
///
/// リバースプロキシ・ロードバランサ配下では `peer_addr` はプロキシ自身のアドレスになる
/// （TLS 終端はリバースプロキシに委ねる方針、`docs/design/v1-scope-tls-multipart.md`）。
/// `X-Forwarded-For` / `Forwarded`（クライアント申告値で偽装可能）とは別物で、IP ベースの
/// 認可判定では偽装不能な `peer_addr` を用いること。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::extension::GateContext;
/// use std::net::SocketAddr;
///
/// let addr: SocketAddr = "127.0.0.1:12345".parse().unwrap();
/// let ctx = GateContext::new(Some(addr));
/// assert_eq!(ctx.peer_addr(), Some(addr));
///
/// let ctx_none = GateContext::new(None);
/// assert_eq!(ctx_none.peer_addr(), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateContext {
    peer_addr: Option<SocketAddr>,
}

impl GateContext {
    /// peer addr 付きコンテキストを構築する。
    ///
    /// 実ソケット経路（[`crate::handle_connection_with_peer_addr`]）だけでなく、
    /// gate 実装の単体テストからも直接構築できるよう公開コンストラクタとする。
    #[must_use]
    pub fn new(peer_addr: Option<SocketAddr>) -> Self {
        Self { peer_addr }
    }

    /// accept したソケットの実 peer address を返す。
    ///
    /// 実ソケットを経由しない経路（`tokio::io::duplex` 等）では `None`。
    /// `None` の意味論は本型の doc「`peer_addr` が `None` になる経路」を参照。
    #[must_use]
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }
}

/// 早期拒否可能な拡張点。認証・認可・同意ゲート等、ルーティング前に
/// リクエストを弾く判断をコアに提供する。
///
/// 実装は**フェイルクローズ**を契約とする: 判定に必要な情報が欠落・不正・判定不能な
/// 場合は必ず [`GateOutcome::Reject`] を返し、疑わしきは通過させない
/// （`docs/spec/archive/04-requirements.pre-behavior.md` REQ-9・`.claude/rules/security.md` の認可既定拒否）。
/// peer address に基づく判定（CIDR 照合等）を行う実装は、`ctx.peer_addr()` が `None` の
/// 場合も必ず [`GateOutcome::Reject`] を返すこと（[`GateContext`] の doc を参照）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// /// `Authorization` ヘッダの有無だけを見るトイ実装（フェイルクローズ）。
/// struct RequireAuthHeader;
///
/// impl RequestGate for RequireAuthHeader {
///     fn name(&self) -> &'static str {
///         "require-auth-header"
///     }
///
///     fn check(&self, head: &fandhe_backend_http::request::RequestHead, _ctx: &GateContext, _extensions: &mut RequestExtensions) -> GateOutcome {
///         match head.header("authorization") {
///             Some(_) => GateOutcome::Allow,
///             None => GateOutcome::reject(401, Vec::new()),
///         }
///     }
/// }
///
/// let gate = RequireAuthHeader;
/// let ctx = GateContext::new(None);
/// let mut ext = RequestExtensions::new();
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer x\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert_eq!(gate.check(&head, &ctx, &mut ext), GateOutcome::Allow);
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert_eq!(gate.check(&head, &ctx, &mut ext), GateOutcome::reject(401, Vec::new()));
/// ```
///
/// # ヘッダ付き拒否応答の例（`429 Retry-After`）
///
/// レート制限のように `Retry-After` ヘッダを伴う拒否応答を返す実装は、
/// [`Response`] の検証済み構築 API（[`Response::with_header`]）を使って
/// `GateOutcome::Reject` を組み立てる。
///
/// ```
/// use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
/// use fandhe_backend_http::request::{RequestHead, parse_request_head, ParseOutcome};
/// use fandhe_backend_http::response::Response;
///
/// /// 常に拒否し、`429 + Retry-After` を返すトイのレート制限ゲート。
/// struct AlwaysRateLimited;
///
/// impl RequestGate for AlwaysRateLimited {
///     fn name(&self) -> &'static str {
///         "always-rate-limited"
///     }
///
///     fn check(&self, _head: &RequestHead, _ctx: &GateContext, _extensions: &mut RequestExtensions) -> GateOutcome {
///         let response = Response::new(429, b"{\"error\":\"rate limited\"}".to_vec())
///             .with_content_type("application/json")
///             .with_header("Retry-After", "30")
///             .expect("Retry-After はリテラル値のため構築時検証を通る");
///         GateOutcome::Reject { response }
///     }
/// }
///
/// let gate = AlwaysRateLimited;
/// let ctx = GateContext::new(None);
/// let mut ext = RequestExtensions::new();
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// let GateOutcome::Reject { response } = gate.check(&head, &ctx, &mut ext) else {
///     unreachable!("AlwaysRateLimited は常に Reject を返す");
/// };
/// let wire = response.serialize(false);
/// let text = String::from_utf8(wire).unwrap();
/// assert!(text.starts_with("HTTP/1.1 429"));
/// assert!(text.contains("Retry-After: 30\r\n"));
/// assert!(text.contains("Content-Type: application/json\r\n"));
/// ```
///
/// # 検証結果をハンドラへ渡す例
///
/// ```
/// use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome, RequestHead};
///
/// /// ゲートが検証して得た値（外部から勝手に作られない型にするのが望ましい）。
/// struct Principal(String);
///
/// struct Authenticate;
///
/// impl RequestGate for Authenticate {
///     fn name(&self) -> &'static str {
///         "authenticate"
///     }
///
///     fn check(&self, head: &RequestHead, _ctx: &GateContext, extensions: &mut RequestExtensions) -> GateOutcome {
///         let Some(user) = head.header("x-user") else {
///             return GateOutcome::reject(401, Vec::new());
///         };
///         // 同じ型が既にあれば拒否する（fail-closed）。
///         match extensions.insert(Principal(user.to_string())) {
///             Ok(()) => GateOutcome::Allow,
///             Err(_) => GateOutcome::reject(500, Vec::new()),
///         }
///     }
/// }
///
/// let ParseOutcome::Complete { mut head, .. } =
///     parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\nX-User: alice\r\n\r\n").unwrap()
/// else { unreachable!() };
/// let mut ext = RequestExtensions::new();
/// assert_eq!(Authenticate.check(&head, &GateContext::new(None), &mut ext), GateOutcome::Allow);
/// // コアは全ゲート通過後に器を head へ移す。ハンドラは head から読む。
/// *head.extensions_mut() = ext;
/// assert_eq!(head.extensions().get::<Principal>().map(|p| p.0.as_str()), Some("alice"));
/// ```
pub trait RequestGate: Send + Sync {
    /// 診断・ログ表示用の静的識別名。
    fn name(&self) -> &'static str;

    /// リクエストヘッドを検査し、許可/拒否を判定する。判定不能・情報欠落時は
    /// 必ず [`GateOutcome::Reject`] を返すこと（フェイルクローズ）。`ctx` は
    /// accept したソケットの実 peer address を運ぶ（[`GateContext`] の doc を参照）。
    ///
    /// `extensions` は**このリクエスト専用**の器で、先に評価されたゲートが入れた
    /// 値も読める。全ゲートが [`GateOutcome::Allow`] を返したときだけ、コアが
    /// 器を `RequestHead::extensions` へ移し、[`crate::AsyncRequestCheck`] とハンドラが読めるようになる
    /// （いずれかが `Reject` なら破棄される）。`insert` が `Err` を返した場合
    /// （同じ型を別のゲートが先に入れた）は、検証結果の差し替えを避けるため
    /// 拒否を返すこと。
    fn check(
        &self,
        head: &RequestHead,
        ctx: &GateContext,
        extensions: &mut RequestExtensions,
    ) -> GateOutcome;
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    /// 3 trait すべてが object safe（dyn 互換）であることをコンパイル時に検証する。
    ///
    /// コアループは `Box<dyn Middleware>` 等の trait object として拡張点を
    /// 保持する前提であるため、この性質が壊れると設計そのものが成立しない。
    fn _assert_object_safe(
        _mw: &dyn Middleware,
        _uh: &dyn UpgradeHandler,
        _gate: &dyn RequestGate,
    ) {
    }

    /// `Send + Sync` 境界が 3 trait すべてに付与されていることを静的に検証する。
    ///
    /// コアはマルチスレッド実行が前提であり、拡張点の実装は複数ワーカースレッド
    /// から共有参照される（`Arc<dyn Middleware>` 等）ため、この境界を欠くと
    /// ビルドが通らない設計にしている。
    fn _assert_send_sync<T: Send + Sync + ?Sized>() {}
    fn _assert_bounds() {
        _assert_send_sync::<dyn Middleware>();
        _assert_send_sync::<dyn UpgradeHandler>();
        _assert_send_sync::<dyn RequestGate>();
    }

    fn head_from(buf: &[u8]) -> RequestHead {
        match parse_request_head(buf).expect("parse should succeed") {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("expected Complete"),
        }
    }

    /// フック呼び出し順（`on_request` → `on_response`）を記録するトイ実装。
    struct RecordingMiddleware {
        calls: std::sync::Mutex<Vec<&'static str>>,
    }

    impl Middleware for RecordingMiddleware {
        fn name(&self) -> &'static str {
            "recording-middleware"
        }

        fn on_request(&self, _head: &RequestHead) {
            self.calls.lock().unwrap().push("on_request");
        }

        fn on_response(&self, _head: &RequestHead, _elapsed: Duration) {
            self.calls.lock().unwrap().push("on_response");
        }
    }

    #[test]
    fn middleware_hooks_are_called_in_order() {
        let mw = RecordingMiddleware {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");

        mw.on_request(&head);
        mw.on_response(&head, Duration::from_millis(1));

        assert_eq!(*mw.calls.lock().unwrap(), vec!["on_request", "on_response"]);
        assert_eq!(mw.name(), "recording-middleware");
    }

    /// `on_response` だけを実装する既存スタイルの実装で、コアが新フック
    /// `on_response_with_status` のみを呼び出しても `on_response` がこれまで
    /// どおり呼ばれることを固定する（非破壊性）。
    #[test]
    fn on_response_with_status_default_delegates_to_on_response() {
        let mw = RecordingMiddleware {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");

        mw.on_response_with_status(&head, 404, Duration::from_millis(1));

        assert_eq!(*mw.calls.lock().unwrap(), vec!["on_response"]);
    }

    /// `name` と `on_request` だけを実装する最小実装がコンパイルでき、
    /// `on_response` / `on_response_with_status` の既定実装（no-op /
    /// `on_response` への委譲）を呼んでも panic しないことを固定する。
    struct MinimalMiddleware;

    impl Middleware for MinimalMiddleware {
        fn name(&self) -> &'static str {
            "minimal-middleware"
        }

        fn on_request(&self, _head: &RequestHead) {}
    }

    #[test]
    fn on_response_default_is_noop() {
        let mw = MinimalMiddleware;
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");

        mw.on_response(&head, Duration::from_millis(1));
        mw.on_response_with_status(&head, 200, Duration::from_millis(1));
    }

    struct AlwaysMatchUpgrade;

    impl UpgradeHandler for AlwaysMatchUpgrade {
        fn name(&self) -> &'static str {
            "always-match"
        }

        fn matches(&self, _head: &RequestHead) -> bool {
            true
        }
    }

    struct NeverMatchUpgrade;

    impl UpgradeHandler for NeverMatchUpgrade {
        fn name(&self) -> &'static str {
            "never-match"
        }

        fn matches(&self, _head: &RequestHead) -> bool {
            false
        }
    }

    #[test]
    fn upgrade_handler_matches_decision() {
        let head = head_from(b"GET /ws HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\n\r\n");
        assert!(AlwaysMatchUpgrade.matches(&head));
        assert!(!NeverMatchUpgrade.matches(&head));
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

    /// 情報欠落時は必ず拒否する契約（フェイルクローズ）を検証するトイ実装。
    struct FailClosedGate;

    impl RequestGate for FailClosedGate {
        fn name(&self) -> &'static str {
            "fail-closed"
        }

        fn check(
            &self,
            head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            match head.header("authorization") {
                Some(_) => GateOutcome::Allow,
                None => GateOutcome::reject(401, Vec::new()),
            }
        }
    }

    /// `ctx.peer_addr()` が `None` の場合に必ず拒否する契約（フェイルクローズ規約）を
    /// 検証するトイ実装。
    struct PeerRequiredGate;

    impl RequestGate for PeerRequiredGate {
        fn name(&self) -> &'static str {
            "peer-required"
        }

        fn check(
            &self,
            _head: &RequestHead,
            ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            match ctx.peer_addr() {
                Some(_) => GateOutcome::Allow,
                None => GateOutcome::reject(403, Vec::new()),
            }
        }
    }

    #[test]
    fn request_gate_allow_outcome() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let ctx = GateContext::new(None);
        assert_eq!(
            AllowAllGate.check(&head, &ctx, &mut RequestExtensions::new()),
            GateOutcome::Allow
        );
    }

    #[test]
    fn request_gate_fail_closed_rejects_missing_authorization() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let ctx = GateContext::new(None);
        assert_eq!(
            FailClosedGate.check(&head, &ctx, &mut RequestExtensions::new()),
            GateOutcome::reject(401, Vec::new())
        );
    }

    #[test]
    fn request_gate_fail_closed_allows_with_authorization() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer x\r\n\r\n");
        let ctx = GateContext::new(None);
        assert_eq!(
            FailClosedGate.check(&head, &ctx, &mut RequestExtensions::new()),
            GateOutcome::Allow
        );
    }

    #[test]
    fn gate_context_new_and_peer_addr_roundtrip() {
        let addr: std::net::SocketAddr = "192.0.2.1:8080".parse().unwrap();
        let ctx = GateContext::new(Some(addr));
        assert_eq!(ctx.peer_addr(), Some(addr));

        let ctx_none = GateContext::new(None);
        assert_eq!(ctx_none.peer_addr(), None);
    }

    #[test]
    fn request_gate_peer_required_rejects_when_peer_addr_missing() {
        // peer addr 必須の gate が `None`（duplex 等の非ソケット経路）で
        // フェイルクローズすることを固定する。
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let ctx = GateContext::new(None);
        assert_eq!(
            PeerRequiredGate.check(&head, &ctx, &mut RequestExtensions::new()),
            GateOutcome::reject(403, Vec::new())
        );
    }

    #[test]
    fn request_gate_peer_required_allows_when_peer_addr_present() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let addr: std::net::SocketAddr = "203.0.113.5:54321".parse().unwrap();
        let ctx = GateContext::new(Some(addr));
        assert_eq!(
            PeerRequiredGate.check(&head, &ctx, &mut RequestExtensions::new()),
            GateOutcome::Allow
        );
    }

    #[test]
    fn gate_outcome_reject_carries_status_and_body() {
        // `Reject` が運ぶ `response` の status/body が正しく保持されることを
        // 固定する。コア側はこの `Response` をそのまま `serialize` する
        // 契約であり、値の欠落・破損は直接クライアント応答に波及する。
        let outcome = GateOutcome::Reject {
            response: Response::new(403, b"forbidden".to_vec()),
        };
        match outcome {
            GateOutcome::Reject { response } => {
                assert_eq!(response.status, 403);
                assert_eq!(response.body, b"forbidden");
            }
            GateOutcome::Allow => panic!("expected Reject"),
        }
    }

    #[test]
    fn gate_outcome_reject_carries_headers() {
        // `Reject` がヘッダ（`Retry-After` 等）を運べることを固定する。
        let response = Response::new(429, Vec::new())
            .with_header("Retry-After", "30")
            .expect("リテラル値は構築時検証を通る");
        let outcome = GateOutcome::Reject { response };
        let GateOutcome::Reject { response } = outcome else {
            panic!("expected Reject");
        };
        let wire = response.serialize(false);
        let text = String::from_utf8(wire).unwrap();
        assert!(text.starts_with("HTTP/1.1 429"));
        assert!(text.contains("Retry-After: 30\r\n"));
    }

    #[test]
    fn gate_outcome_reject_helper_matches_manual_construction() {
        // `GateOutcome::reject` ヘルパが `Response::new` 直接呼び出しと
        // 同一の `Reject` を組み立てることを固定する。
        assert_eq!(
            GateOutcome::reject(401, b"denied".to_vec()),
            GateOutcome::Reject {
                response: Response::new(401, b"denied".to_vec())
            }
        );
    }

    #[test]
    fn gate_outcome_allow_and_reject_are_not_equal() {
        // `PartialEq` 導出が variant を跨いで誤って等しいと判定しないことを固定する。
        let allow = GateOutcome::Allow;
        let reject = GateOutcome::reject(401, Vec::new());
        assert_ne!(allow, reject);
    }

    #[test]
    fn gate_outcome_reject_with_different_status_are_not_equal() {
        let a = GateOutcome::reject(401, Vec::new());
        let b = GateOutcome::reject(403, Vec::new());
        assert_ne!(a, b);
    }
}

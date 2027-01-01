//! [`AsyncRequestCheck`] の統合テスト（実 TCP。契約は `docs/design/async-request-check.md`）。
//!
//! - 待つ間もほかの接続が進む、同期のゲートの後・アップグレードの判定の前に走る
//! - 拒否の応答がそのまま届き、後段（`Interceptor`・プラグイン・`Handler`・アップグレード）へ進まない
//! - 値の受け渡しと要求ごとの分離、複数の検査の順序
//! - 時間切れ・切断・graceful shutdown・プリフライトの免除・panic と、時間切れ・panic の診断への報告
//!
//! WebSocket の実際の委譲先での確認は、末尾の `websocket` モジュール（feature 有効時だけ）に置く。

use std::future::pending;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::{
    AsyncRequestCheck, DiagnosticEvent, GateContext, GateOutcome, Handler, Interceptor, Middleware,
    RequestCheckContext, RequestCheckFuture, RequestExtensions, RequestGate, Server,
    UpgradeHandler,
};
use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);

type CheckFn = dyn for<'a> Fn(RequestCheckContext<'a>) -> RequestCheckFuture<'a> + Send + Sync;

/// クロージャを検査にする。
struct FnCheck {
    name: &'static str,
    run: Box<CheckFn>,
}

impl AsyncRequestCheck for FnCheck {
    fn name(&self) -> &'static str {
        self.name
    }
    fn check<'a>(&'a self, ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a> {
        (self.run)(ctx)
    }
}

fn check<F>(f: F) -> FnCheck
where
    F: for<'a> Fn(RequestCheckContext<'a>) -> RequestCheckFuture<'a> + Send + Sync + 'static,
{
    named("fn-check", f)
}

fn named<F>(name: &'static str, f: F) -> FnCheck
where
    F: for<'a> Fn(RequestCheckContext<'a>) -> RequestCheckFuture<'a> + Send + Sync + 'static,
{
    FnCheck {
        name,
        run: Box::new(f),
    }
}

/// 常に許可する検査。
fn allowing(name: &'static str) -> FnCheck {
    named(name, |_ctx| Box::pin(async { GateOutcome::Allow }))
}

/// 同期のゲートが検証して入れる値。
struct Principal(String);

/// 検査が足す値。
struct Permissions(String);

/// 公開のゲートの補助関数と同じ形（`&RequestHead` だけを受け取る）で、検証済みの値を読む。
fn verified(head: &RequestHead) -> Option<&str> {
    head.extensions().get::<Principal>().map(|p| p.0.as_str())
}

/// `X-Deny` があれば拒否、プリフライトなら免除、`X-User` があれば `Principal` を入れて通す。
struct AuthGate;

impl RequestGate for AuthGate {
    fn name(&self) -> &'static str {
        "auth"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        if head.header("x-deny").is_some() {
            return GateOutcome::reject(401, b"gate".to_vec());
        }
        if let Some(preflight) = CorsPreflight::detect(head) {
            extensions.insert(preflight).unwrap();
        } else if let Some(user) = head.header("x-user") {
            extensions.insert(Principal(user.to_string())).ok().unwrap();
        }
        GateOutcome::Allow
    }
}

/// 後段に届いた印を順に記録する。
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.lock().unwrap().push(entry.into());
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
    /// 届いた診断の `Debug` と `Display` を 1 件 1 行で残すシンク。
    fn sink(&self) -> impl Fn(&DiagnosticEvent<'_>) + Send + Sync + 'static {
        let log = self.clone();
        move |event: &DiagnosticEvent<'_>| log.push(format!("{event:?} {event}"))
    }
}

/// `Log::sink` が残す、時間切れの報告の全文。
fn timed_out(name: &str) -> String {
    format!(
        "RequestCheckTimedOut {{ name: \"{name}\" }} \
         検査 {name} が上限までに終わらなかったため 503 で拒否します"
    )
}

/// `Log::sink` が残す、panic の報告の全文。
fn panicked(name: &str) -> String {
    format!(
        "RequestCheckPanicked {{ name: \"{name}\" }} \
         検査 {name} が panic したため応答せずに接続を閉じます"
    )
}

/// 後段の拡張点と `Handler` を兼ね、呼ばれたことを `Log` に残す。
struct Spy(Log);

impl UpgradeHandler for Spy {
    fn name(&self) -> &'static str {
        "spy"
    }
    /// `Upgrade` があれば真。委譲先のプラグインがないため、コアは 501 を返す。
    fn matches(&self, head: &RequestHead) -> bool {
        self.0.push("upgrade");
        head.header("upgrade").is_some()
    }
}

impl Interceptor for Spy {
    fn name(&self) -> &'static str {
        "spy"
    }
    fn intercept(&self, _head: &RequestHead, _body: &[u8]) -> Option<Response> {
        self.0.push("intercept");
        None
    }
    fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
        self.0.push("map_response");
        response
    }
}

impl Handler for Spy {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        self.0.push("handle");
        let permissions = head
            .extensions()
            .get::<Permissions>()
            .map_or("none", |p| p.0.as_str());
        let body = format!("{}:{permissions}", verified(head).unwrap_or("none"));
        Box::pin(std::future::ready(Response::new(200, body.into_bytes())))
    }
    fn handle_exempt_preflight(&self, _head: &RequestHead) -> Option<HandlerFuture> {
        self.0.push("exempt");
        Some(Box::pin(std::future::ready(Response::empty(204))))
    }
}

/// 応答後の観測フックから見えるステータスと値。
struct Observer(Log);

impl Middleware for Observer {
    fn name(&self) -> &'static str {
        "observer"
    }
    fn on_request(&self, _head: &RequestHead) {}
    fn on_response_with_status(&self, head: &RequestHead, status: u16, _elapsed: Duration) {
        let values = head.extensions().len();
        self.0.push(format!("response {status} values={values}"));
    }
}

/// `AuthGate` と全ての後段を登録したサーバ。検査はテストごとに足す。
fn server(log: &Log) -> Server {
    Server::new()
        .gate(AuthGate)
        .upgrade_handler(Spy(log.clone()))
        .interceptor(Spy(log.clone()))
        .handler(Spy(log.clone()))
        .middleware(Observer(log.clone()))
}

async fn spawn(server: Server) -> SocketAddr {
    let bound = server.bind("127.0.0.1:0").await.unwrap();
    let addr = bound.local_addr().unwrap();
    tokio::spawn(async move { bound.run().await });
    addr
}

/// 停止の合図を送れるサーバ。`shut_down` は、停止が始まった（新しい接続を拒む）ことまで待つ。
struct Stoppable {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    run: JoinHandle<std::io::Result<()>>,
}

impl Stoppable {
    async fn spawn(server: Server) -> Self {
        let bound = server.bind("127.0.0.1:0").await.unwrap();
        let addr = bound.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let run = tokio::spawn(bound.run_until(async move {
            let _ = stopped.await;
        }));
        Self { addr, stop, run }
    }

    async fn shut_down(self) -> JoinHandle<std::io::Result<()>> {
        self.stop.send(()).unwrap();
        timeout(LIMIT, async {
            while TcpStream::connect(self.addr).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("停止が始まらない");
        self.run
    }
}

/// 外から進める検査の待ち。`entered` は検査が待ちに入ったこと、`release` は再開の合図。
#[derive(Clone)]
struct Hold {
    entered: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl Hold {
    fn new() -> Self {
        Self {
            entered: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
        }
    }
    async fn wait(&self) {
        self.entered.add_permits(1);
        self.release.acquire().await.unwrap().forget();
    }
    async fn entered(&self) {
        let permit = timeout(LIMIT, self.entered.acquire()).await;
        permit.expect("検査が始まらない").unwrap().forget();
    }
}

/// future が終わる前に drop されたら印を付ける。
struct DropFlag {
    dropped: Arc<AtomicBool>,
    finished: bool,
}

impl Drop for DropFlag {
    fn drop(&mut self) {
        if !self.finished {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }
}

fn request(path: &str, headers: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: h\r\n{headers}\r\n").into_bytes()
}

const UPGRADE: &str = "Upgrade: websocket\r\nConnection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n";

async fn send(addr: SocketAddr, bytes: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    stream
}

/// 接続を続ける応答（コアは `Connection` を付けない）と、閉じる応答の `Connection` の値。
const KEEP: Option<&str> = None;
const CLOSE: Option<&str> = Some("close");

#[derive(Debug)]
struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(": ")?;
            key.eq_ignore_ascii_case(name).then_some(value)
        })
    }

    /// ステータス・`Content-Length`・`Connection`・本文を確かめる（`Content-Type` は既定で付かない）。
    #[track_caller]
    fn assert_is(&self, status: u16, body: &str, connection: Option<&str>) {
        assert_eq!(self.status, status, "{self:?}");
        assert_eq!(self.body, body, "{self:?}");
        let length = body.len().to_string();
        assert_eq!(
            self.header("content-length"),
            Some(length.as_str()),
            "{self:?}"
        );
        assert_eq!(self.header("connection"), connection, "{self:?}");
        assert_eq!(self.header("content-type"), None, "{self:?}");
    }
}

/// 1 応答を `Content-Length` ちょうどまで読む。
async fn read_response(stream: &mut TcpStream) -> Resp {
    timeout(LIMIT, async {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.expect("応答の前に接続が閉じた"));
        }
        let mut resp = Resp {
            status: std::str::from_utf8(&head[9..12]).unwrap().parse().unwrap(),
            head: String::from_utf8(head).unwrap(),
            body: String::new(),
        };
        let length = resp
            .header("content-length")
            .map_or(0, |v| v.parse().unwrap());
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        resp.body = String::from_utf8(body).unwrap();
        resp
    })
    .await
    .expect("応答が時間内に届かない")
}

/// 接続が閉じるまで読み、届いたバイト列を返す（RST で閉じた場合も同じ）。
async fn read_to_close(stream: &mut TcpStream) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = timeout(LIMIT, stream.read_to_end(&mut out))
        .await
        .expect("接続が閉じない");
    out
}

// --- 待ち・順序・拒否 ---

/// 検査が待つ間も、同じワーカー（単一スレッドのランタイム）のほかの接続が進む。
#[tokio::test(flavor = "current_thread")]
async fn other_connections_progress_while_a_check_awaits() {
    let log = Log::default();
    let hold = Hold::new();
    let held = hold.clone();
    let addr = spawn(server(&log).async_check(check(move |ctx| {
        let hold = held.clone();
        Box::pin(async move {
            if ctx.head().path() == "/slow" {
                hold.wait().await;
            }
            GateOutcome::Allow
        })
    })))
    .await;

    let mut slow = send(addr, &request("/slow", "X-User: a\r\n")).await;
    hold.entered().await;
    for _ in 0..3 {
        let mut fast = send(addr, &request("/fast", "X-User: b\r\n")).await;
        read_response(&mut fast)
            .await
            .assert_is(200, "b:none", KEEP);
    }
    hold.release.add_permits(1);
    read_response(&mut slow)
        .await
        .assert_is(200, "a:none", KEEP);
}

/// 同期のゲートが 1 つでも拒否した要求では、検査が走らない（後に登録したゲートの拒否でも）。
#[tokio::test]
async fn gate_rejection_skips_checks() {
    struct DenyPath;
    impl RequestGate for DenyPath {
        fn name(&self) -> &'static str {
            "deny-path"
        }
        fn check(
            &self,
            head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            match head.path() {
                "/denied" => GateOutcome::reject(403, b"second gate".to_vec()),
                _ => GateOutcome::Allow,
            }
        }
    }

    let log = Log::default();
    let calls = log.clone();
    let checking = check(move |_ctx| {
        calls.push("check");
        Box::pin(async { GateOutcome::Allow })
    });
    // 検査を先に登録しても、ゲートが先に走る。
    let addr = spawn(server(&log).async_check(checking).gate(DenyPath)).await;

    let mut stream = send(addr, &request("/", "X-Deny: 1\r\n")).await;
    read_response(&mut stream)
        .await
        .assert_is(401, "gate", KEEP);
    stream
        .write_all(&request("/denied", "X-User: a\r\n"))
        .await
        .unwrap();
    read_response(&mut stream)
        .await
        .assert_is(403, "second gate", KEEP);
    stream
        .write_all(&request("/", "X-User: a\r\n"))
        .await
        .unwrap();
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", KEEP);
    assert_eq!(
        log.take(),
        [
            "response 401 values=0",
            "response 403 values=0",
            "check",
            "upgrade",
            "intercept",
            "handle",
            "map_response",
            "response 200 values=1",
        ]
    );
}

fn rate_limited() -> GateOutcome {
    GateOutcome::Reject {
        response: Response::new(429, b"{\"error\":\"limited\"}".to_vec())
            .with_content_type("application/json")
            .with_header("Retry-After", "30")
            .unwrap(),
    }
}

/// 拒否した HTTP の要求は後段へ進まず、検査が返した応答がそのまま届く。接続は続けて使える。
#[tokio::test]
async fn rejected_request_gets_the_check_response_and_stops() {
    let log = Log::default();
    let addr = spawn(server(&log).async_check(check(|ctx| {
        Box::pin(async move {
            tokio::task::yield_now().await;
            match ctx.head().path() {
                "/limited" => rate_limited(),
                _ => GateOutcome::Allow,
            }
        })
    })))
    .await;

    let mut stream = send(addr, &request("/limited", "X-User: a\r\n")).await;
    let resp = read_response(&mut stream).await;
    assert_eq!(resp.status, 429);
    assert_eq!(resp.body, "{\"error\":\"limited\"}");
    assert_eq!(resp.header("content-type"), Some("application/json"));
    assert_eq!(resp.header("content-length"), Some("19"));
    assert_eq!(resp.header("retry-after"), Some("30"));
    assert_eq!(resp.header("connection"), KEEP);

    stream
        .write_all(&request("/", "X-User: a\r\n"))
        .await
        .unwrap();
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", KEEP);
    // 応答後の観測フックだけは、ゲートの拒否と同じく呼ばれる。
    assert_eq!(
        log.take(),
        [
            "response 429 values=0",
            "upgrade",
            "intercept",
            "handle",
            "map_response",
            "response 200 values=1",
        ]
    );
}

/// パスを横取りするプラグインの応答も、検査の拒否の後には返らない。
#[cfg(feature = "openapi")]
#[tokio::test]
async fn rejected_request_does_not_reach_intercepting_plugin() {
    use fandhe_backend_plugin_openapi::OPENAPI_JSON;

    let allowed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&allowed);
    let addr = spawn(Server::new().openapi().async_check(check(move |_ctx| {
        let allow = flag.load(Ordering::SeqCst);
        Box::pin(async move {
            if allow {
                GateOutcome::Allow
            } else {
                GateOutcome::reject(403, b"denied".to_vec())
            }
        })
    })))
    .await;

    let mut stream = send(addr, &request("/openapi.json", "")).await;
    read_response(&mut stream)
        .await
        .assert_is(403, "denied", KEEP);
    // 対照: 許可すれば同じ要求にプラグインが応える。
    allowed.store(true, Ordering::SeqCst);
    stream
        .write_all(&request("/openapi.json", ""))
        .await
        .unwrap();
    let resp = read_response(&mut stream).await;
    let length = OPENAPI_JSON.len().to_string();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("content-type"), Some("application/json"));
    assert_eq!(resp.header("content-length"), Some(length.as_str()));
    assert_eq!(resp.header("connection"), KEEP);
    assert_eq!(resp.body, OPENAPI_JSON);
}

/// 拒否したアップグレードは、委譲の判定（`UpgradeHandler::matches`）にも届かない。
#[tokio::test]
async fn rejected_upgrade_never_reaches_the_upgrade_handler() {
    let log = Log::default();
    let addr = spawn(server(&log).async_check(check(|ctx| {
        Box::pin(async move {
            match verified(ctx.head()) {
                Some("revoked") => GateOutcome::reject(401, b"revoked".to_vec()),
                _ => GateOutcome::Allow,
            }
        })
    })))
    .await;

    let upgrade = format!("X-User: revoked\r\n{UPGRADE}");
    let mut stream = send(addr, &request("/ws", &upgrade)).await;
    read_response(&mut stream)
        .await
        .assert_is(401, "revoked", KEEP);
    assert_eq!(log.take(), ["response 401 values=0"]);

    // 対照: 許可すれば委譲の判定へ進む（委譲先がないので 501）。
    let upgrade = format!("X-User: a\r\n{UPGRADE}");
    let mut stream = send(addr, &request("/ws", &upgrade)).await;
    read_response(&mut stream).await.assert_is(501, "", CLOSE);
    assert_eq!(log.take(), ["upgrade"]);
}

/// 複数の検査は登録した順に 1 つずつ走り、最初の拒否で止まる。
#[tokio::test]
async fn checks_run_in_order_and_stop_at_the_first_rejection() {
    let log = Log::default();
    let step = |name: &'static str| {
        let log = log.clone();
        check(move |ctx| {
            let log = log.clone();
            Box::pin(async move {
                log.push(format!("{name}:start"));
                tokio::time::sleep(Duration::from_millis(5)).await;
                log.push(format!("{name}:end"));
                if ctx.head().header("x-reject-at") == Some(name) {
                    GateOutcome::reject(403, name.as_bytes().to_vec())
                } else {
                    GateOutcome::Allow
                }
            })
        })
    };
    let server = Server::new()
        .async_check(step("one"))
        .async_check(step("two"))
        .async_check(step("three"));
    let addr = spawn(server).await;

    let mut stream = send(addr, &request("/", "X-Reject-At: two\r\n")).await;
    read_response(&mut stream).await.assert_is(403, "two", KEEP);
    assert_eq!(log.take(), ["one:start", "one:end", "two:start", "two:end"]);

    stream.write_all(&request("/", "")).await.unwrap();
    read_response(&mut stream).await.assert_is(404, "", KEEP);
    assert_eq!(
        log.take(),
        [
            "one:start",
            "one:end",
            "two:start",
            "two:end",
            "three:start",
            "three:end"
        ]
    );
}

/// 最終応答に使えないステータスの拒否は、ゲートと同じく空の 500 に変わり、診断へ届く。
#[tokio::test]
async fn non_final_rejection_becomes_500_and_is_reported() {
    let log = Log::default();
    let reported = log.clone();
    let server = server(&log)
        .diagnostics(move |event: &DiagnosticEvent<'_>| reported.push(format!("{event:?}")))
        .async_check(check(|_ctx| {
            Box::pin(async { GateOutcome::reject(101, Vec::new()) })
        }));
    let addr = spawn(server).await;
    let mut stream = send(addr, &request("/", "")).await;
    read_response(&mut stream).await.assert_is(500, "", KEEP);
    assert_eq!(log.take()[0], "NonFinalResponseStatus { status: 101 }");
}

// --- 値の受け渡し ---

/// 検査は同期のゲートの値を読み、足した値を `Handler` が読める。値は次の要求へ残らない。
#[tokio::test]
async fn values_flow_to_the_handler_and_stay_within_the_request() {
    let log = Log::default();
    let seen = log.clone();
    let server = server(&log)
        .async_check(check(|mut ctx| {
            Box::pin(async move {
                tokio::task::yield_now().await;
                if let Some(user) = verified(ctx.head()).map(str::to_string) {
                    ctx.insert(Permissions(format!("{user}-may-read")))
                        .ok()
                        .unwrap();
                }
                if ctx.head().path() == "/reject" {
                    return GateOutcome::reject(403, Vec::new());
                }
                GateOutcome::Allow
            })
        }))
        // 後の検査は、先の検査が足した値も読める。
        .async_check(check(move |ctx| {
            seen.push(format!("second sees {}", ctx.head().extensions().len()));
            Box::pin(async { GateOutcome::Allow })
        }));
    let addr = spawn(server).await;

    let mut stream = send(addr, &request("/", "X-User: alice\r\n")).await;
    read_response(&mut stream)
        .await
        .assert_is(200, "alice:alice-may-read", KEEP);
    assert_eq!(log.take()[0], "second sees 2");

    // 値を足さない要求には、前の要求の値が見えない。
    stream.write_all(&request("/", "")).await.unwrap();
    read_response(&mut stream)
        .await
        .assert_is(200, "none:none", KEEP);
    assert!(log.take().contains(&"second sees 0".to_string()));

    // 値を足してから拒否した要求の値は、応答後の観測フックにも次の要求にも見えない。
    stream
        .write_all(&request("/reject", "X-User: bob\r\n"))
        .await
        .unwrap();
    read_response(&mut stream).await.assert_is(403, "", KEEP);
    stream.write_all(&request("/", "")).await.unwrap();
    read_response(&mut stream)
        .await
        .assert_is(200, "none:none", KEEP);
    let log = log.take();
    assert!(
        log.contains(&"response 403 values=0".to_string()),
        "{log:?}"
    );
    assert!(log.contains(&"second sees 0".to_string()), "{log:?}");
}

/// 並行する接続の値は混ざらない。
#[tokio::test]
async fn concurrent_requests_do_not_share_values() {
    let addr = spawn(server(&Log::default()).async_check(check(|mut ctx| {
        Box::pin(async move {
            let user = verified(ctx.head()).unwrap().to_string();
            tokio::time::sleep(Duration::from_millis(2)).await;
            ctx.insert(Permissions(user)).ok().unwrap();
            GateOutcome::Allow
        })
    })))
    .await;
    let clients: Vec<_> = (0..16)
        .map(|i| {
            tokio::spawn(async move {
                let mut stream = TcpStream::connect(addr).await.unwrap();
                for n in 0..5 {
                    let user = format!("u{i}-{n}");
                    let headers = format!("X-User: {user}\r\n");
                    stream.write_all(&request("/", &headers)).await.unwrap();
                    read_response(&mut stream).await.assert_is(
                        200,
                        &format!("{user}:{user}"),
                        KEEP,
                    );
                }
            })
        })
        .collect();
    for client in clients {
        client.await.unwrap();
    }
}

/// ゲートの検証済みの値は差し替えられない。接続元のアドレスも読める。
#[tokio::test]
async fn insert_refuses_duplicates_and_peer_addr_is_visible() {
    let peer = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&peer);
    let addr = spawn(server(&Log::default()).async_check(check(move |mut ctx| {
        *seen.lock().unwrap() = ctx.peer_addr();
        Box::pin(async move {
            match ctx.insert(Principal("forged".to_string())) {
                Ok(()) => GateOutcome::Allow,
                Err(_) => GateOutcome::reject(500, verified(ctx.head()).unwrap().into()),
            }
        })
    })))
    .await;
    let mut stream = send(addr, &request("/", "X-User: alice\r\n")).await;
    read_response(&mut stream)
        .await
        .assert_is(500, "alice", KEEP);
    assert_eq!(*peer.lock().unwrap(), Some(stream.local_addr().unwrap()));
}

// --- 時間切れ ---

/// 検査がコアの上限まで終わらなければ、drop して 503 で拒否し、接続を閉じる。
#[tokio::test]
async fn check_exceeding_the_deadline_is_dropped_and_rejected() {
    for upgrade in ["", UPGRADE] {
        let log = Log::default();
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        let after = log.clone();
        let lifetime = Duration::from_millis(500);
        let server = server(&log)
            .max_connection_lifetime(lifetime)
            .async_check(check(move |_ctx| {
                let guard = DropFlag {
                    dropped: Arc::clone(&flag),
                    finished: false,
                };
                Box::pin(async move {
                    let _guard = guard;
                    pending::<GateOutcome>().await
                })
            }))
            .async_check(check(move |_ctx| {
                after.push("second check");
                Box::pin(async { GateOutcome::Allow })
            }));
        let addr = spawn(server).await;

        let started = Instant::now();
        let mut stream = send(addr, &request("/", upgrade)).await;
        read_response(&mut stream).await.assert_is(503, "", CLOSE);
        assert!(started.elapsed() >= lifetime / 2);
        assert!(read_to_close(&mut stream).await.is_empty());
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(log.take(), ["response 503 values=0"]);
    }
}

/// tokio の協調予算を使い切り続ける検査も、コアの上限で drop して 503 で拒否し、接続の枠を返す。
#[tokio::test]
async fn check_exhausting_the_coop_budget_still_hits_the_deadline() {
    for upgrade in ["", UPGRADE] {
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        let server = server(&Log::default())
            .max_connections(1)
            .max_connection_lifetime(Duration::from_millis(300))
            .async_check(check(move |ctx| {
                let guard = DropFlag {
                    dropped: Arc::clone(&flag),
                    finished: false,
                };
                Box::pin(async move {
                    let mut guard = guard;
                    while ctx.head().path() == "/busy" {
                        tokio::task::coop::consume_budget().await;
                    }
                    guard.finished = true;
                    GateOutcome::Allow
                })
            }));
        let addr = spawn(server).await;

        let mut stream = send(addr, &request("/busy", upgrade)).await;
        read_response(&mut stream).await.assert_is(503, "", CLOSE);
        assert!(read_to_close(&mut stream).await.is_empty());
        assert!(dropped.load(Ordering::SeqCst));
        // 枠は 1 つなので、返っていなければ次の接続は応答を受け取れない。
        // 短い生存期間の残りで `Connection` が変わらないよう、要求の側で閉じる。
        let mut next = send(addr, &request("/", "X-User: a\r\nConnection: close\r\n")).await;
        read_response(&mut next)
            .await
            .assert_is(200, "a:none", CLOSE);
    }
}

/// 時間切れの 503 は、接続の経過時間の判定によらず接続を閉じる。
///
/// 止めた時計で tokio の期限だけを進め、実時間で測る生存期間が残る状態を作る。
#[tokio::test(start_paused = true)]
async fn deadline_closes_the_connection_regardless_of_elapsed_lifetime() {
    let (mut client, stream) = tokio::io::duplex(1024);
    client.write_all(&request("/", "")).await.unwrap();
    let server = Server::new().async_check(check(|_ctx| Box::pin(pending())));
    fandhe_backend_core::handle_connection(&server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let out = String::from_utf8(out).unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap();
    let resp = Resp {
        status: head[9..12].parse().unwrap(),
        head: head.to_string(),
        body: body.to_string(),
    };
    resp.assert_is(503, "", CLOSE);
}

/// 生存期間の終わり近くに届いた要求でも、検査には `min(30 秒, 生存期間)` が残る。
#[tokio::test]
async fn check_keeps_a_minimum_budget_near_the_end_of_the_lifetime() {
    let log = Log::default();
    let server = server(&log)
        .max_connection_lifetime(Duration::from_secs(2))
        .async_check(check(|ctx| {
            Box::pin(async move {
                if ctx.head().path() == "/late" {
                    tokio::time::sleep(Duration::from_millis(1300)).await;
                }
                GateOutcome::Allow
            })
        }));
    let addr = spawn(server).await;
    let mut stream = send(addr, &request("/", "X-User: a\r\n")).await;
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", KEEP);
    tokio::time::sleep(Duration::from_secs(1)).await;
    stream
        .write_all(&request("/late", "X-User: a\r\n"))
        .await
        .unwrap();
    // 残り約 1 秒より長く待ったが拒否されない。生存期間は過ぎたので接続は閉じる。
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", CLOSE);
}

// --- 切断 ---

/// 待つ間に相手が切断しても、検査は途中で drop されず最後まで走る。
#[tokio::test]
async fn check_runs_to_completion_after_the_peer_disconnects() {
    let hold = Hold::new();
    let dropped = Arc::new(AtomicBool::new(false));
    let completed = Arc::new(Semaphore::new(0));
    let (held, flag, done) = (hold.clone(), Arc::clone(&dropped), Arc::clone(&completed));
    let events = Log::default();
    let server = server(&Log::default())
        .diagnostics(events.sink())
        .async_check(check(move |_ctx| {
            let (hold, done) = (held.clone(), Arc::clone(&done));
            let guard = DropFlag {
                dropped: Arc::clone(&flag),
                finished: false,
            };
            Box::pin(async move {
                let mut guard = guard;
                hold.wait().await;
                guard.finished = true;
                done.add_permits(1);
                GateOutcome::Allow
            })
        }));
    let addr = spawn(server).await;

    let stream = send(addr, &request("/", "")).await;
    hold.entered().await;
    // `SO_LINGER` 0 で閉じ、RST を送る（読み取りも書き込みも失敗する、確実な切断）。
    stream.set_zero_linger().unwrap();
    drop(stream);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!dropped.load(Ordering::SeqCst));
    hold.release.add_permits(1);
    let _permit = timeout(LIMIT, completed.acquire())
        .await
        .expect("検査が最後まで走らない")
        .unwrap();
    assert!(!dropped.load(Ordering::SeqCst));
    assert!(events.take().is_empty());
}

/// 要求を送って送信側だけを閉じた相手も、検査の後の応答を受け取れる。
#[tokio::test]
async fn half_closed_peer_still_gets_the_response() {
    let hold = Hold::new();
    let held = hold.clone();
    let addr = spawn(server(&Log::default()).async_check(check(move |_ctx| {
        let hold = held.clone();
        Box::pin(async move {
            hold.wait().await;
            GateOutcome::Allow
        })
    })))
    .await;
    let mut stream = send(addr, &request("/", "X-User: a\r\n")).await;
    stream.shutdown().await.unwrap();
    hold.entered().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    hold.release.add_permits(1);
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", KEEP);
}

// --- graceful shutdown ---

/// 待つ間に停止が始まったら、許可した要求は最後まで処理し、拒否も含めて接続を閉じる。
/// アップグレードは許可しても 503 で拒む。
#[tokio::test]
async fn shutdown_during_a_check_closes_requests_and_refuses_upgrades() {
    let log = Log::default();
    let hold = Hold::new();
    let held = hold.clone();
    let server = Stoppable::spawn(server(&log).async_check(check(move |ctx| {
        let hold = held.clone();
        Box::pin(async move {
            hold.wait().await;
            match ctx.head().path() {
                "/rejected" => GateOutcome::reject(403, b"no".to_vec()),
                _ => GateOutcome::Allow,
            }
        })
    })))
    .await;
    let mut allowed = send(server.addr, &request("/", "X-User: a\r\n")).await;
    let mut rejected = send(server.addr, &request("/rejected", "")).await;
    let mut upgrade = send(server.addr, &request("/ws", UPGRADE)).await;
    for _ in 0..3 {
        hold.entered().await;
    }
    let run = server.shut_down().await;
    hold.release.add_permits(3);

    read_response(&mut allowed)
        .await
        .assert_is(200, "a:none", CLOSE);
    read_response(&mut rejected)
        .await
        .assert_is(403, "no", CLOSE);
    read_response(&mut upgrade).await.assert_is(503, "", CLOSE);
    timeout(LIMIT, run).await.unwrap().unwrap().unwrap();
}

/// `rebind` で旧世代になった接続も停止と同じ扱い。許可した要求は処理して閉じ、アップグレードは 503 で拒む。
#[tokio::test]
async fn rebind_during_a_check_closes_requests_and_refuses_upgrades() {
    let hold = Hold::new();
    let held = hold.clone();
    let server = server(&Log::default()).async_check(check(move |_ctx| {
        let hold = held.clone();
        Box::pin(async move {
            hold.wait().await;
            GateOutcome::Allow
        })
    }));
    let mut bound = server.bind("127.0.0.1:0").await.unwrap();
    let addr = bound.local_addr().unwrap();
    let handle = bound.rebind_handle();
    tokio::spawn(bound.run());

    let mut allowed = send(addr, &request("/", "X-User: a\r\n")).await;
    let mut upgrade = send(addr, &request("/ws", UPGRADE)).await;
    for _ in 0..2 {
        hold.entered().await;
    }
    timeout(LIMIT, handle.rebind("127.0.0.1:0"))
        .await
        .expect("rebind が終わらない")
        .unwrap();
    hold.release.add_permits(2);
    read_response(&mut allowed)
        .await
        .assert_is(200, "a:none", CLOSE);
    read_response(&mut upgrade).await.assert_is(503, "", CLOSE);
}

/// 停止の猶予を超えた検査は drop され、要求は通らず応答もない。
#[tokio::test]
async fn check_exceeding_the_shutdown_grace_is_dropped() {
    let log = Log::default();
    let hold = Hold::new();
    let dropped = Arc::new(AtomicBool::new(false));
    let (held, flag) = (hold.clone(), Arc::clone(&dropped));
    let events = Log::default();
    let server = server(&log)
        .shutdown_grace_period(Duration::from_millis(50))
        .diagnostics(events.sink())
        .async_check(check(move |_ctx| {
            let hold = held.clone();
            let guard = DropFlag {
                dropped: Arc::clone(&flag),
                finished: false,
            };
            Box::pin(async move {
                let _guard = guard;
                hold.wait().await;
                GateOutcome::Allow
            })
        }));
    let server = Stoppable::spawn(server).await;
    let mut stream = send(server.addr, &request("/", "")).await;
    hold.entered().await;
    let run = server.shut_down().await;
    timeout(LIMIT, run).await.unwrap().unwrap().unwrap();
    assert!(read_to_close(&mut stream).await.is_empty());
    assert!(dropped.load(Ordering::SeqCst));
    assert!(log.take().is_empty());
    // 猶予の超過そのものは別のイベントで届く。検査の時間切れ・panic としては報告しない。
    let events = events.take();
    assert!(
        !events.iter().any(|event| event.contains("RequestCheck")),
        "{events:?}"
    );
}

// --- プリフライトの免除 ---

fn preflight() -> Vec<u8> {
    b"OPTIONS / HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example\r\n\
        Access-Control-Request-Method: PUT\r\n\r\n"
        .to_vec()
}

/// 免除されたプリフライトにも検査は走り、見分けて許可すれば専用の受け口だけへ届く。
#[tokio::test]
async fn exempt_preflight_is_checked_and_distinguishable() {
    let log = Log::default();
    let calls = log.clone();
    let addr = spawn(server(&log).async_check(check(move |ctx| {
        calls.push(format!("check exempt={}", ctx.is_exempt_preflight()));
        Box::pin(async move {
            if ctx.is_exempt_preflight() || verified(ctx.head()).is_some() {
                GateOutcome::Allow
            } else {
                GateOutcome::reject(401, Vec::new())
            }
        })
    })))
    .await;
    let mut stream = send(addr, &preflight()).await;
    let resp = read_response(&mut stream).await;
    assert_eq!((resp.status, resp.body.as_str()), (204, ""));
    // 204 には `Content-Length` を付けない（RFC 9110 8.6）。
    assert_eq!(resp.header("content-length"), None);
    assert_eq!(resp.header("content-type"), None);
    assert_eq!(resp.header("connection"), KEEP);
    // 対照: 印のない要求は、値がなければ拒否される。
    stream.write_all(&request("/", "")).await.unwrap();
    read_response(&mut stream).await.assert_is(401, "", KEEP);
    assert_eq!(
        log.take(),
        [
            "check exempt=true",
            "exempt",
            "map_response",
            "response 204 values=1",
            "check exempt=false",
            "response 401 values=0",
        ]
    );
}

/// 見分けずに値を必須とした検査は、プリフライトも拒否する（通す側には倒れない）。
#[tokio::test]
async fn preflight_without_special_handling_is_rejected() {
    let log = Log::default();
    let addr = spawn(server(&log).async_check(check(|ctx| {
        Box::pin(async move {
            match verified(ctx.head()) {
                Some(_) => GateOutcome::Allow,
                None => GateOutcome::reject(401, Vec::new()),
            }
        })
    })))
    .await;
    let mut stream = send(addr, &preflight()).await;
    read_response(&mut stream).await.assert_is(401, "", KEEP);
    assert_eq!(log.take(), ["response 401 values=0"]);
}

// --- panic ---

/// 検査が panic した要求は通らず、応答なしで閉じる。サーバはほかの接続を処理し続ける。
#[tokio::test]
async fn panicking_check_never_lets_the_request_through() {
    let log = Log::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let addr = spawn(server(&log).async_check(check(move |ctx| {
        count.fetch_add(1, Ordering::SeqCst);
        // future を作る前の panic。
        assert!(ctx.head().path() != "/sync", "意図した panic");
        Box::pin(async move {
            tokio::task::yield_now().await;
            // 待ちをまたいだ後の panic。
            assert!(ctx.head().path() != "/async", "意図した panic");
            GateOutcome::Allow
        })
    })))
    .await;
    for path in ["/sync", "/async"] {
        for upgrade in ["", UPGRADE] {
            let mut stream = send(addr, &request(path, upgrade)).await;
            assert!(read_to_close(&mut stream).await.is_empty());
        }
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(log.take().is_empty());

    let mut stream = send(addr, &request("/", "X-User: a\r\n")).await;
    read_response(&mut stream)
        .await
        .assert_is(200, "a:none", KEEP);
}

// --- 診断への報告 ---

/// 要求と panic のメッセージに入れる目印。報告の全文を照合し、混ざらないことを確かめる。
const SECRET: &str = "secret-marker";

/// 時間切れは、止まっていた検査の名前で 1 件だけ届く。要求の内容は入らない。
#[tokio::test]
async fn timed_out_check_is_reported_once_by_name() {
    for upgrade in ["", UPGRADE] {
        let (log, events) = (Log::default(), Log::default());
        let server = server(&log)
            .max_connection_lifetime(Duration::from_millis(300))
            .diagnostics(events.sink())
            .async_check(allowing("first"))
            .async_check(named("second", |_ctx| Box::pin(pending())))
            .async_check(allowing("third"));
        let addr = spawn(server).await;
        let headers = format!("X-User: {SECRET}\r\n{upgrade}");
        let mut stream = send(addr, &request(&format!("/{SECRET}"), &headers)).await;
        read_response(&mut stream).await.assert_is(503, "", CLOSE);
        assert!(read_to_close(&mut stream).await.is_empty());
        assert_eq!(events.take(), [timed_out("second")]);
        assert_eq!(log.take(), ["response 503 values=0"]);
    }
}

/// panic は、起こした検査の名前で 1 件だけ届く。要求の内容も panic のメッセージも入らない。
/// 要求は通らず、先に開いていた接続は続けて使える。
#[tokio::test]
async fn panicking_check_is_reported_once_by_name() {
    let (log, events) = (Log::default(), Log::default());
    let server = server(&log)
        .diagnostics(events.sink())
        .async_check(allowing("first"))
        .async_check(named("second", |ctx| {
            // future を作る前の panic。
            assert!(ctx.head().header("x-at") != Some("sync"), "{SECRET}");
            Box::pin(async move {
                tokio::task::yield_now().await;
                // 待ちをまたいだ後の panic。
                assert!(ctx.head().header("x-at") != Some("async"), "{SECRET}");
                GateOutcome::Allow
            })
        }))
        .async_check(allowing("third"));
    let addr = spawn(server).await;
    let ok = request("/", "X-User: a\r\n");
    let mut opened = send(addr, &ok).await;
    read_response(&mut opened)
        .await
        .assert_is(200, "a:none", KEEP);
    log.take();

    for at in ["sync", "async"] {
        for upgrade in ["", UPGRADE] {
            let headers = format!("X-At: {at}\r\nX-User: {SECRET}\r\n{upgrade}");
            let mut stream = send(addr, &request(&format!("/{SECRET}"), &headers)).await;
            assert!(read_to_close(&mut stream).await.is_empty());
            assert_eq!(events.take(), [panicked("second")], "{at} {upgrade}");
            assert!(log.take().is_empty());
        }
    }

    opened.write_all(&ok).await.unwrap();
    read_response(&mut opened)
        .await
        .assert_is(200, "a:none", KEEP);
    let mut fresh = send(addr, &ok).await;
    read_response(&mut fresh)
        .await
        .assert_is(200, "a:none", KEEP);
    assert!(events.take().is_empty());
}

/// 許可・拒否・検査自身が返した 503 は報告しない。
#[tokio::test]
async fn decided_checks_are_not_reported() {
    let events = Log::default();
    let server = server(&Log::default())
        .diagnostics(events.sink())
        .async_check(check(|ctx| {
            Box::pin(async move {
                tokio::task::yield_now().await;
                match ctx.head().path() {
                    "/denied" => GateOutcome::reject(403, b"denied".to_vec()),
                    "/unavailable" => GateOutcome::reject(503, b"unavailable".to_vec()),
                    _ => GateOutcome::Allow,
                }
            })
        }));
    let addr = spawn(server).await;
    let mut stream = TcpStream::connect(addr).await.unwrap();
    for (path, status, body) in [
        ("/", 200, "none:none"),
        ("/denied", 403, "denied"),
        ("/unavailable", 503, "unavailable"),
    ] {
        stream.write_all(&request(path, "")).await.unwrap();
        read_response(&mut stream)
            .await
            .assert_is(status, body, KEEP);
    }
    assert!(events.take().is_empty());
}

/// 同じタスクの別の処理の panic で巻き戻され、drop されただけの検査は報告しない。
#[tokio::test]
async fn check_dropped_by_an_unrelated_panic_is_not_reported() {
    let events = Log::default();
    let hold = Hold::new();
    let dropped = Arc::new(AtomicBool::new(false));
    let (held, flag) = (hold.clone(), Arc::clone(&dropped));
    let server = Server::new()
        .diagnostics(events.sink())
        .async_check(check(move |_ctx| {
            let hold = held.clone();
            let guard = DropFlag {
                dropped: Arc::clone(&flag),
                finished: false,
            };
            Box::pin(async move {
                let _guard = guard;
                hold.wait().await;
                GateOutcome::Allow
            })
        }));
    let (mut client, stream) = tokio::io::duplex(1024);
    client.write_all(&request("/", "")).await.unwrap();
    let task = tokio::spawn(async move {
        let unrelated = async {
            hold.entered().await;
            panic!("意図した panic");
        };
        tokio::join!(
            fandhe_backend_core::handle_connection(&server, stream),
            unrelated
        );
    });
    assert!(task.await.unwrap_err().is_panic());
    assert!(dropped.load(Ordering::SeqCst));
    assert!(events.take().is_empty());
}

/// シンクが panic しても拒否の動作は変わらず、要求は通らない。接続の枠も戻る。
#[tokio::test]
async fn panicking_sink_does_not_change_the_rejection() {
    let (log, events) = (Log::default(), Log::default());
    let record = events.sink();
    let server = server(&log)
        .max_connections(1)
        .max_connection_lifetime(Duration::from_millis(300))
        .diagnostics(move |event: &DiagnosticEvent<'_>| {
            record(event);
            panic!("意図したシンクの panic");
        })
        .async_check(check(|ctx| {
            Box::pin(async move {
                match ctx.head().path() {
                    "/hang" => pending().await,
                    "/panic" => panic!("意図した panic"),
                    _ => GateOutcome::Allow,
                }
            })
        }));
    let addr = spawn(server).await;
    for upgrade in ["", UPGRADE] {
        let mut stream = send(addr, &request("/hang", upgrade)).await;
        read_response(&mut stream).await.assert_is(503, "", CLOSE);
        assert!(read_to_close(&mut stream).await.is_empty());
        assert_eq!(events.take(), [timed_out("fn-check")]);
        assert_eq!(log.take(), ["response 503 values=0"]);

        let mut stream = send(addr, &request("/panic", upgrade)).await;
        assert!(read_to_close(&mut stream).await.is_empty());
        assert_eq!(events.take(), [panicked("fn-check")]);
        assert!(log.take().is_empty());
    }
    let mut next = send(addr, &request("/", "X-User: a\r\nConnection: close\r\n")).await;
    read_response(&mut next)
        .await
        .assert_is(200, "a:none", CLOSE);
}

/// 期限で drop した検査の `Drop` が panic したら、panic だけを報告し、503 は返らない。
#[tokio::test]
async fn panic_while_dropping_a_timed_out_check_is_reported_as_panic() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("意図した panic");
        }
    }
    let (log, events) = (Log::default(), Log::default());
    let server = server(&log)
        .max_connection_lifetime(Duration::from_millis(300))
        .diagnostics(events.sink())
        .async_check(check(|_ctx| {
            Box::pin(async {
                let _guard = PanicOnDrop;
                pending().await
            })
        }));
    let addr = spawn(server).await;
    let mut stream = send(addr, &request("/", "")).await;
    assert!(read_to_close(&mut stream).await.is_empty());
    assert_eq!(events.take(), [panicked("fn-check")]);
    assert!(log.take().is_empty());
}

/// `handle_connection` を直接呼んだときは、元の payload のまま呼び出し側へ伝わる。
#[tokio::test]
async fn panic_payload_reaches_the_direct_caller_unchanged() {
    #[derive(Debug, PartialEq)]
    struct Payload(u32);
    let server = Server::new()
        .diagnostics(|_event: &DiagnosticEvent<'_>| {})
        .async_check(check(|_ctx| {
            Box::pin(async { std::panic::panic_any(Payload(7)) })
        }));
    let (mut client, stream) = tokio::io::duplex(1024);
    client.write_all(&request("/", "")).await.unwrap();
    let task = tokio::spawn(async move {
        fandhe_backend_core::handle_connection(&server, stream).await;
    });
    let payload = task.await.unwrap_err().into_panic();
    assert_eq!(payload.downcast_ref::<Payload>(), Some(&Payload(7)));
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    assert!(out.is_empty());
}

/// 実際の WebSocket プラグインへ委譲する経路での確認。
#[cfg(feature = "websocket")]
mod websocket {
    use super::*;
    use fandhe_backend_plugin_websocket::handler::{
        BoxFuture, WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    };
    use fandhe_backend_plugin_websocket::{WebSocketConfig, WsHandshakeContext};

    /// 接続を開いたときに、ゲートと検査の値を記録する。
    struct Recorder(Log);

    impl WsMessageHandler for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }
        fn on_open(&self, ctx: WsOpenContext) {
            let values = ctx.extensions();
            self.0.push(format!(
                "open {}:{}",
                values.get::<Principal>().map_or("none", |p| p.0.as_str()),
                values.get::<Permissions>().map_or("none", |p| p.0.as_str()),
            ));
        }
        fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
            Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
        }
    }

    fn ws_server(log: &Log, checking: FnCheck) -> Server {
        let hook = log.clone();
        let config = WebSocketConfig::default()
            .with_handshake_check(move |_ctx: &WsHandshakeContext<'_>| {
                hook.push("handshake");
                Ok(())
            })
            .with_handler(Recorder(log.clone()));
        Server::new()
            .gate(AuthGate)
            .async_check(checking)
            .websocket(config)
    }

    fn upgrade(path_user: &str) -> Vec<u8> {
        request("/ws", &format!("X-User: {path_user}\r\n{UPGRADE}"))
    }

    /// 検査は `101` の前に走る。拒否すれば `101` を返さず、許可すれば足した値が接続後に読める。
    #[tokio::test]
    async fn check_runs_before_101_and_its_values_reach_the_session() {
        let log = Log::default();
        let hold = Hold::new();
        let held = hold.clone();
        let checking = check(move |mut ctx| {
            let hold = held.clone();
            Box::pin(async move {
                hold.wait().await;
                match verified(ctx.head()).map(str::to_string) {
                    Some(user) if user != "revoked" => {
                        ctx.insert(Permissions(format!("{user}-may-chat")))
                            .ok()
                            .unwrap();
                        GateOutcome::Allow
                    }
                    _ => GateOutcome::reject(401, b"revoked".to_vec()),
                }
            })
        });
        let addr = spawn(ws_server(&log, checking)).await;

        let mut stream = send(addr, &upgrade("revoked")).await;
        hold.entered().await;
        hold.release.add_permits(1);
        let resp = read_response(&mut stream).await;
        resp.assert_is(401, "revoked", KEEP);
        assert_eq!(resp.header("sec-websocket-accept"), None);
        assert!(log.take().is_empty());

        let mut stream = send(addr, &upgrade("alice")).await;
        hold.entered().await;
        // 検査が終わるまで `101` は返らない。
        let early = timeout(Duration::from_millis(100), stream.read_u8()).await;
        assert!(early.is_err(), "検査の前に応答が届いた");
        hold.release.add_permits(1);
        let resp = read_response(&mut stream).await;
        assert_eq!((resp.status, resp.body.as_str()), (101, ""));
        // 101 には本文も `Content-Length` もない（RFC 9110 8.6）。
        assert_eq!(resp.header("content-length"), None);
        assert_eq!(resp.header("content-type"), None);
        assert_eq!(resp.header("connection"), Some("Upgrade"));
        assert_eq!(resp.header("upgrade"), Some("websocket"));
        assert_eq!(
            resp.header("sec-websocket-accept"),
            Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
        );
        timeout(LIMIT, async {
            while log.0.lock().unwrap().len() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("on_open が呼ばれない");
        assert_eq!(log.take(), ["handshake", "open alice:alice-may-chat"]);
    }

    /// panic した検査・停止が始まった後に許可した検査では、`101` を返さない。
    #[tokio::test]
    async fn no_101_after_panic_or_shutdown() {
        let log = Log::default();
        let panicking = check(|_ctx| Box::pin(async { panic!("意図した panic") }));
        let addr = spawn(ws_server(&log, panicking)).await;
        let mut stream = send(addr, &upgrade("alice")).await;
        assert!(read_to_close(&mut stream).await.is_empty());

        let hold = Hold::new();
        let held = hold.clone();
        let waiting = check(move |_ctx| {
            let hold = held.clone();
            Box::pin(async move {
                hold.wait().await;
                GateOutcome::Allow
            })
        });
        let server = Stoppable::spawn(ws_server(&log, waiting)).await;
        let mut stream = send(server.addr, &upgrade("alice")).await;
        hold.entered().await;
        let run = server.shut_down().await;
        hold.release.add_permits(1);
        read_response(&mut stream).await.assert_is(503, "", CLOSE);
        timeout(LIMIT, run).await.unwrap().unwrap().unwrap();
        assert!(log.take().is_empty());
    }
}

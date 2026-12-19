//! 認証ゲートがプリフライトとして免除した要求（`CorsPreflight` 付き）が、
//! `Handler::handle_exempt_preflight` 以外の拡張点（アップグレード・`Interceptor::intercept`・
//! `handle_streaming`・`handle`）へ届かないことの統合テスト。印のない同じ要求では届くことを対照にする。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fandhe_backend_core::extension::{
    GateContext, GateOutcome, RequestExtensions, RequestGate, UpgradeHandler,
};
use fandhe_backend_core::interceptor::Interceptor;
use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `exempt` が真なら厳密なプリフライトだけ免除の印を付ける。どの要求も通す。
struct MarkGate {
    exempt: bool,
}

impl RequestGate for MarkGate {
    fn name(&self) -> &'static str {
        "mark"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        if self.exempt
            && let Some(p) = CorsPreflight::detect(head)
        {
            extensions.insert(p).unwrap();
        }
        GateOutcome::Allow
    }
}

type Log = Arc<Mutex<Vec<&'static str>>>;

struct Spy(Log);

impl UpgradeHandler for Spy {
    fn name(&self) -> &'static str {
        "spy"
    }
    fn matches(&self, _head: &RequestHead) -> bool {
        self.0.lock().unwrap().push("upgrade");
        false
    }
}

impl Interceptor for Spy {
    fn name(&self) -> &'static str {
        "spy"
    }
    fn intercept(&self, _head: &RequestHead, _body: &[u8]) -> Option<Response> {
        self.0.lock().unwrap().push("intercept");
        None
    }
}

impl Handler for Spy {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        self.0.lock().unwrap().push("handle");
        let marked = head.extensions().contains::<CorsPreflight>();
        Box::pin(std::future::ready(Response::new(
            200,
            format!("marked={marked}").into_bytes(),
        )))
    }
    fn handle_exempt_preflight(
        &self,
        head: &RequestHead,
    ) -> Option<fandhe_backend_routes::HandlerFuture> {
        self.0.lock().unwrap().push("exempt");
        let marked = head.extensions().contains::<CorsPreflight>();
        let body = format!("marked={marked}").into_bytes();
        Some(Box::pin(std::future::ready(Response::new(200, body))))
    }
    fn handle_streaming(&self, _head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        self.0.lock().unwrap().push("streaming");
        None
    }
}

fn server(exempt: bool, log: &Log) -> Server {
    Server::new()
        .gate(MarkGate { exempt })
        .upgrade_handler(Spy(log.clone()))
        .interceptor(Spy(log.clone()))
        .handler(Spy(log.clone()))
}

async fn roundtrip(server: &Server, request: &str) -> String {
    let (mut client, stream) = tokio::io::duplex(32 * 1024);
    client.write_all(request.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

/// ステータス・`Content-Type`（`None` は不在）・`Content-Length`・本文をすべて検証する。
fn assert_response(r: &str, status: u16, content_type: Option<&str>, body: &str) {
    let (head, actual) = r.split_once("\r\n\r\n").expect("head/body separator");
    let values = |name: &str| -> Vec<String> {
        head.lines()
            .skip(1)
            .filter_map(|l| l.split_once(": "))
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.to_owned())
            .collect()
    };
    assert!(head.starts_with(&format!("HTTP/1.1 {status} ")), "{r}");
    assert_eq!(values("Content-Type"), Vec::from_iter(content_type), "{r}");
    assert_eq!(values("Content-Length"), [body.len().to_string()], "{r}");
    assert_eq!(actual, body, "{r}");
}

const PREFLIGHT: &str = "OPTIONS /a HTTP/1.1\r\nHost: x\r\nOrigin: https://app.example\r\nAccess-Control-Request-Method: PUT\r\n\r\n";
const GET: &str = "GET /a HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn exempted_preflight_reaches_only_the_opt_in_method() {
    let log = Log::default();
    let r = roundtrip(&server(true, &log), PREFLIGHT).await;
    assert_response(&r, 200, None, "marked=true");
    assert_eq!(*log.lock().unwrap(), ["exempt"]);
}

#[tokio::test]
async fn without_the_mark_every_extension_point_still_runs() {
    let log = Log::default();
    let r = roundtrip(&server(false, &log), PREFLIGHT).await;
    assert_response(&r, 200, None, "marked=false");
    assert_eq!(
        *log.lock().unwrap(),
        ["upgrade", "intercept", "streaming", "handle"]
    );
}

/// keep-alive の後続の要求へ印が残らない。
#[tokio::test]
async fn the_mark_does_not_leak_to_the_next_request() {
    let log = Log::default();
    let r = roundtrip(&server(true, &log), &format!("{PREFLIGHT}{GET}")).await;
    let at = r.rfind("HTTP/1.1 ").unwrap();
    assert_response(&r[..at], 200, None, "marked=true");
    assert_response(&r[at..], 200, None, "marked=false");
    assert_eq!(
        *log.lock().unwrap(),
        ["exempt", "upgrade", "intercept", "streaming", "handle"]
    );
}

/// 受け口を実装しない `Handler` には届かず、コアが 403 を返す。ハンドラ未登録も同じ。
#[tokio::test]
async fn handler_without_the_opt_in_is_never_called() {
    struct Plain(Log);
    impl Handler for Plain {
        fn handle(&self, _h: &RequestHead, _b: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            self.0.lock().unwrap().push("handle");
            Box::pin(std::future::ready(Response::new(200, b"user".to_vec())))
        }
    }
    let log = Log::default();
    let base = || Server::new().gate(MarkGate { exempt: true });
    let r = roundtrip(&base().handler(Plain(log.clone())), PREFLIGHT).await;
    assert_response(&r, 403, None, "");
    assert!(log.lock().unwrap().is_empty());
    let r = roundtrip(&base().handler(Plain(log.clone())), GET).await;
    assert_response(&r, 200, None, "user");
    assert_response(&roundtrip(&base(), PREFLIGHT).await, 403, None, "");
}

/// 免除は後続のゲートの評価を飛ばさない。
#[tokio::test]
async fn later_gates_are_still_evaluated() {
    struct Deny(Arc<AtomicUsize>);
    impl RequestGate for Deny {
        fn name(&self) -> &'static str {
            "deny"
        }
        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            self.0.fetch_add(1, Ordering::Relaxed);
            GateOutcome::reject(403, Vec::new())
        }
    }
    let log = Log::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let r = roundtrip(&server(true, &log).gate(Deny(calls.clone())), PREFLIGHT).await;
    assert_response(&r, 403, None, "");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(log.lock().unwrap().is_empty());
}

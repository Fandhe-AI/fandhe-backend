//! `RouterStreamingExt` で登録したストリーミングルートを、`Router` を `Server::handler` へ
//! 直接登録した状態で `handle_connection` 経由で確かめる統合テスト。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::{
    DiagnosticEvent, Handler, RouterStreamingExt, Server, StreamingResponse, handle_connection,
};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{HandlerFuture, Router};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

fn streaming(chunks: Vec<Vec<u8>>) -> StreamingResponse {
    let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 8);
    tokio::spawn(async move {
        for chunk in chunks {
            if writer.send(chunk).await.is_err() {
                return;
            }
        }
        writer.finish().await.ok();
    });
    response
}

fn router() -> Router {
    Router::new()
        .route_streaming("GET", "/events", |_h, _b| {
            streaming(vec![b"one".to_vec(), b"two".to_vec()])
        })
        .route_streaming("GET", "/tagged", |_h, _b| {
            streaming(vec![b"x".to_vec()])
                .with_header("X-Stream", "yes")
                .expect("valid header")
        })
        .route_param_streaming("GET", "/logs/{id}", |_h, p, _b| {
            streaming(vec![p.get("id").unwrap_or("").as_bytes().to_vec()])
        })
        .expect("pattern")
        .route("GET", "/plain", |_h, _b| {
            Response::new(200, b"plain".to_vec())
        })
}

fn connect(handler: impl Handler + 'static) -> DuplexStream {
    let (client, stream) = tokio::io::duplex(8192);
    let server = Server::new()
        .handler(handler)
        .linger_timeout(Duration::ZERO)
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
    tokio::spawn(async move { handle_connection(&Arc::new(server), stream).await });
    client
}

/// 要求を送り、サーバがコネクションを閉じるまで（`Connection: close` 前提）読む。
async fn exchange(client: &mut DuplexStream, request: &str) -> String {
    client.write_all(request.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut got))
        .await
        .expect("timed out")
        .unwrap();
    String::from_utf8(got).unwrap()
}

/// 応答を先頭行・ヘッダ部・本文に分ける（ヘッダ部は先頭行を含まない）。
fn split(out: &str) -> (&str, &str, &str) {
    let (head, body) = out.split_once("\r\n\r\n").expect("header terminator");
    let (status, headers) = head.split_once("\r\n").unwrap_or((head, ""));
    (status, headers, body)
}

/// ストリーミング応答の framing を確かめる。ステータス行・`Content-Type`・
/// `Transfer-Encoding: chunked`（`Content-Length` なし）・本文（chunked の生バイト列）。
fn assert_streaming(out: &str, status: &str, content_type: &str, body: &str) {
    let (line, headers, got) = split(out);
    assert_eq!(line, status, "{out}");
    assert!(
        headers.contains(&format!("Content-Type: {content_type}")),
        "{out}"
    );
    assert!(headers.contains("Transfer-Encoding: chunked"), "{out}");
    assert!(!headers.contains("Content-Length"), "{out}");
    assert_eq!(got, body, "{out}");
}

const CLOSE: &str = "Host: h\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn static_streaming_route_sends_chunked_body() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    assert_streaming(
        &out,
        "HTTP/1.1 200 OK",
        "text/plain",
        "3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n",
    );
}

#[tokio::test]
async fn param_streaming_route_uses_path_param() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /logs/abc HTTP/1.1\r\n{CLOSE}")).await;
    assert_streaming(
        &out,
        "HTTP/1.1 200 OK",
        "text/plain",
        "3\r\nabc\r\n0\r\n\r\n",
    );
}

#[tokio::test]
async fn with_header_reaches_the_client() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /tagged HTTP/1.1\r\n{CLOSE}")).await;
    assert_streaming(&out, "HTTP/1.1 200 OK", "text/plain", "1\r\nx\r\n0\r\n\r\n");
    assert!(split(&out).1.contains("X-Stream: yes"), "{out}");
}

#[tokio::test]
async fn head_is_served_from_get_streaming_route_without_body() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("HEAD /events HTTP/1.1\r\n{CLOSE}")).await;
    let (line, headers, body) = split(&out);
    assert_eq!(line, "HTTP/1.1 200 OK", "{out}");
    assert!(headers.contains("Content-Type: text/plain"), "{out}");
    assert!(headers.contains("Transfer-Encoding: chunked"), "{out}");
    assert!(!headers.contains("Content-Length"), "{out}");
    assert_eq!(body, "", "{out}");
}

#[tokio::test]
async fn buffered_and_streaming_routes_mix_on_keep_alive() {
    let mut c = connect(router());
    c.write_all(b"GET /plain HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let mut first = String::new();
    while !first.contains("plain") {
        let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf))
            .await
            .expect("timed out")
            .unwrap();
        assert!(n > 0, "closed early: {first}");
        first.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    let (line, headers, body) = split(&first);
    assert_eq!(line, "HTTP/1.1 200 OK", "{first}");
    assert!(headers.contains("Content-Length: 5"), "{first}");
    assert!(!headers.contains("Transfer-Encoding"), "{first}");
    assert!(!headers.contains("Content-Type"), "{first}");
    assert_eq!(body, "plain", "{first}");
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    assert_streaming(
        &out,
        "HTTP/1.1 200 OK",
        "text/plain",
        "3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n",
    );
}

#[tokio::test]
async fn method_mismatch_405_allow_includes_streaming_method() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("DELETE /events HTTP/1.1\r\n{CLOSE}")).await;
    let (line, headers, body) = split(&out);
    assert_eq!(line, "HTTP/1.1 405 Method Not Allowed", "{out}");
    assert!(headers.contains("Allow: GET, HEAD"), "{out}");
    assert!(
        headers.contains(&format!("Content-Length: {}", body.len())),
        "{out}"
    );
    assert!(!headers.contains("Transfer-Encoding"), "{out}");
    assert!(!headers.contains("Content-Type"), "{out}");
    assert_eq!(body, "", "{out}");
}

/// `handle` だけを委譲し `handle_streaming` を委譲しないラッパーは 500（fail-closed）。
struct HandleOnly(Router);

impl Handler for HandleOnly {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        self.0.handle(head, body)
    }
}

#[tokio::test]
async fn wrapper_without_handle_streaming_delegation_returns_500() {
    let mut c = connect(HandleOnly(router()));
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    let (line, headers, body) = split(&out);
    assert_eq!(line, "HTTP/1.1 500 Internal Server Error", "{out}");
    assert!(
        headers.contains(&format!("Content-Length: {}", body.len())),
        "{out}"
    );
    assert!(!headers.contains("Transfer-Encoding"), "{out}");
    assert!(!headers.contains("Content-Type"), "{out}");
    assert_eq!(body, "", "{out}");
    assert!(!out.contains("one"), "{out}");
}

/// 診断イベントを `Debug` 表記で記録するシンクを付けて接続する。
fn connect_recording(handler: impl Handler + 'static) -> (DuplexStream, Arc<Mutex<Vec<String>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let (client, stream) = tokio::io::duplex(8192);
    let server = Server::new()
        .handler(handler)
        .linger_timeout(Duration::ZERO)
        .diagnostics(move |event: &DiagnosticEvent<'_>| {
            sink_events.lock().unwrap().push(format!("{event:?}"));
        });
    tokio::spawn(async move { handle_connection(&Arc::new(server), stream).await });
    (client, events)
}

/// 低水準 API に `StreamingResponse` 以外を返すハンドラを登録した `Router`。
fn mismatched_router() -> Router {
    Router::new()
        .route_streaming_erased("GET", "/wrong", Box::new(|_h, _p, _b| Box::new(42u32)))
        .route_param_streaming_erased(
            "GET",
            "/wrong/{id}",
            Box::new(|_h, _p, _b| Box::new("x".to_owned())),
        )
        .expect("pattern")
        .route_streaming("GET", "/events", |_h, _b| {
            streaming(vec![b"one".to_vec(), b"two".to_vec()])
        })
}

/// 型違いの登録は空の 500 になり、要求ごとに `StreamingPayloadMismatch` がちょうど 1 件届く。
#[tokio::test]
async fn mismatched_streaming_payload_returns_500_and_reports_once() {
    for target in ["/wrong", "/wrong/7"] {
        let (mut c, events) = connect_recording(mismatched_router());
        let out = exchange(&mut c, &format!("GET {target} HTTP/1.1\r\n{CLOSE}")).await;
        let (line, headers, body) = split(&out);
        assert_eq!(line, "HTTP/1.1 500 Internal Server Error", "{out}");
        assert!(headers.contains("Content-Length: 0"), "{out}");
        assert!(!headers.contains("Transfer-Encoding"), "{out}");
        assert!(!headers.contains("Content-Type"), "{out}");
        assert_eq!(body, "", "{out}");
        assert_eq!(
            *events.lock().unwrap(),
            vec!["StreamingPayloadMismatch".to_owned()],
            "{target}"
        );
    }
}

/// 正しい型のストリーミングルートでは診断は 1 件も届かない。
#[tokio::test]
async fn matched_streaming_payload_reports_nothing() {
    let (mut c, events) = connect_recording(mismatched_router());
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    assert_streaming(
        &out,
        "HTTP/1.1 200 OK",
        "text/plain",
        "3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n",
    );
    assert!(events.lock().unwrap().is_empty(), "{out}");
}

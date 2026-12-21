//! `RouterStreamingExt` で登録したストリーミングルートを、`Router` を `Server::handler` へ
//! 直接登録した状態で `handle_connection` 経由で確かめる統合テスト。

use std::sync::Arc;
use std::time::Duration;

use fandhe_backend_core::{
    Handler, RouterStreamingExt, Server, StreamingResponse, handle_connection,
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

const CLOSE: &str = "Host: h\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn static_streaming_route_sends_chunked_body() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.contains("Transfer-Encoding: chunked"), "{out}");
    assert!(out.contains("3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n"), "{out}");
}

#[tokio::test]
async fn param_streaming_route_uses_path_param() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /logs/abc HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.contains("3\r\nabc\r\n0\r\n\r\n"), "{out}");
}

#[tokio::test]
async fn with_header_reaches_the_client() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("GET /tagged HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.contains("X-Stream: yes\r\n"), "{out}");
}

#[tokio::test]
async fn head_is_served_from_get_streaming_route_without_body() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("HEAD /events HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with("\r\n\r\n"), "{out}");
    assert!(!out.contains("one"), "{out}");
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
    assert!(first.contains("Content-Length: 5"), "{first}");
    assert!(!first.contains("chunked"), "{first}");
    let out = exchange(&mut c, &format!("GET /events HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.contains("3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n"), "{out}");
}

#[tokio::test]
async fn method_mismatch_405_allow_includes_streaming_method() {
    let mut c = connect(router());
    let out = exchange(&mut c, &format!("DELETE /events HTTP/1.1\r\n{CLOSE}")).await;
    assert!(out.starts_with("HTTP/1.1 405"), "{out}");
    assert!(out.contains("Allow: GET, HEAD\r\n"), "{out}");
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
    assert!(out.starts_with("HTTP/1.1 500"), "{out}");
    assert!(!out.contains("one"), "{out}");
}

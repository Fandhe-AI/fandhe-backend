//! `Expect: 100-continue` への中間応答（RFC 9110 10.1.1、イシュー #1417）の統合テスト。
//!
//! 100 は本文が未着で、本文の長さの検査を通る HTTP/1.1 の要求にだけ返す。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fandhe_backend_core::Server;
use fandhe_backend_core::extension::Middleware;
use fandhe_backend_core::server::{Handler, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";

/// 受け取った本文をそのまま返す。
struct Echo;

impl Handler for Echo {
    fn handle(&self, _head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, body.to_vec())))
    }
}

struct CountResponses(Arc<AtomicUsize>);

impl Middleware for CountResponses {
    fn name(&self) -> &'static str {
        "count-responses"
    }

    fn on_request(&self, _head: &RequestHead) {}
    fn on_response(&self, _head: &RequestHead, _elapsed: Duration) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// 要求を全部先に流し込み、閉じるまで読む（本文が既に届いている場合）。
async fn all_at_once(server: &Server, request: &[u8]) -> Vec<u8> {
    let (mut client, server_stream) = tokio::io::duplex(8192);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, server_stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    out
}

/// ヘッドだけ送り、`expect_100` なら 100 を受けてから本文を送る。閉じるまでの全バイトを返す。
async fn head_then_body(server: &Server, head: &[u8], body: &[u8], expect_100: bool) -> Vec<u8> {
    let (mut client, server_stream) = tokio::io::duplex(8192);
    let head = head.to_vec();
    let body = body.to_vec();
    let client_task = tokio::spawn(async move {
        client.write_all(&head).await.unwrap();
        let mut out = Vec::new();
        if expect_100 {
            let mut first = vec![0u8; CONTINUE.len()];
            client.read_exact(&mut first).await.unwrap();
            assert_eq!(first, CONTINUE);
            out.extend_from_slice(&first);
        }
        client.write_all(&body).await.unwrap();
        client.shutdown().await.unwrap();
        client.read_to_end(&mut out).await.unwrap();
        out
    });
    handle_connection(server, server_stream).await;
    client_task.await.unwrap()
}

fn text(out: &[u8]) -> String {
    String::from_utf8(out.to_vec()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn content_length_body_gets_100_then_final_response() {
    let server = Server::new().handler(Echo);
    let head = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = head_then_body(&server, head, b"hello", true).await;
    let out = text(&out);
    assert!(
        out.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"),
        "{out}"
    );
    assert!(out.ends_with("\r\n\r\nhello"), "{out}");
    assert_eq!(out.matches("HTTP/1.1 100").count(), 1, "{out}");
}

#[tokio::test(start_paused = true)]
async fn chunked_body_gets_100_then_final_response() {
    let server = Server::new().handler(Echo);
    let head =
        b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nExpect: 100-Continue\r\n\r\n";
    let out = head_then_body(&server, head, b"3\r\nabc\r\n0\r\n\r\n", true).await;
    let out = text(&out);
    assert!(
        out.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"),
        "{out}"
    );
    assert!(out.ends_with("\r\n\r\nabc"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn oversized_content_length_gets_final_response_without_100() {
    let server = Server::new().handler(Echo).max_body_bytes(4);
    let head = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = all_at_once(&server, head).await;
    let out = text(&out);
    assert!(out.starts_with("HTTP/1.1 413 "), "{out}");
    assert!(out.contains("Connection: close\r\n"), "{out}");
    assert!(!out.contains("100 Continue"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn no_100_when_body_already_arrived() {
    let server = Server::new().handler(Echo);
    let req =
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\nhello";
    let out = text(&all_at_once(&server, req).await);
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
    assert!(!out.contains("100 Continue"), "{out}");

    // 本文の一部だけ先に届いた場合も 100 は返さない。
    let partial =
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\nhe";
    let out = head_then_body(&server, partial, b"llo", false).await;
    let out = text(&out);
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
    assert!(!out.contains("100 Continue"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn no_100_for_http10_or_bodyless_requests() {
    let server = Server::new().handler(Echo);
    let v10 = b"POST / HTTP/1.0\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = text(&head_then_body(&server, v10, b"hello", false).await);
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
    assert!(!out.contains("100 Continue"), "{out}");

    for req in [
        &b"GET / HTTP/1.1\r\nHost: h\r\nExpect: 100-continue\r\n\r\n"[..],
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\nExpect: 100-continue\r\n\r\n",
    ] {
        let out = text(&all_at_once(&server, req).await);
        assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
        assert!(!out.contains("100 Continue"), "{out}");
    }
}

#[tokio::test(start_paused = true)]
async fn no_100_when_head_or_framing_is_rejected() {
    let server = Server::new().handler(Echo);
    for req in [
        &b"POST / HTTP/1.1\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n"[..],
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n",
    ] {
        let out = text(&all_at_once(&server, req).await);
        assert!(out.starts_with("HTTP/1.1 400 "), "{out}");
        assert!(!out.contains("100 Continue"), "{out}");
    }
}

#[tokio::test(start_paused = true)]
async fn keep_alive_requests_each_get_100_and_100_is_not_counted_as_response() {
    let count = Arc::new(AtomicUsize::new(0));
    let server = Server::new()
        .handler(Echo)
        .middleware(CountResponses(count.clone()));
    let (mut client, server_stream) = tokio::io::duplex(8192);
    let client_task = tokio::spawn(async move {
        let mut out = Vec::new();
        for _ in 0..2 {
            client
                .write_all(
                    b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\n",
                )
                .await
                .unwrap();
            let mut first = vec![0u8; CONTINUE.len()];
            client.read_exact(&mut first).await.unwrap();
            assert_eq!(first, CONTINUE);
            client.write_all(b"ok").await.unwrap();
            // 最終応答（ヘッド + 本文 2 バイト）を読み切る。
            let mut got = Vec::new();
            while !got.ends_with(b"\r\n\r\nok") {
                let mut b = [0u8; 1];
                client.read_exact(&mut b).await.unwrap();
                got.push(b[0]);
            }
            assert!(text(&got).starts_with("HTTP/1.1 200 OK\r\n"));
            out.extend_from_slice(&got);
        }
        client.shutdown().await.unwrap();
        out
    });
    handle_connection(&server, server_stream).await;
    client_task.await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn blocked_100_write_closes_within_deadline_without_408() {
    let server = Server::new()
        .handler(Echo)
        .read_timeout(Duration::from_secs(1));
    // 容量 4 で 100（25 バイト）を書き切れない。クライアントは読まない。
    let (mut client, server_stream) = tokio::io::duplex(4);
    let client_task = tokio::spawn(async move {
        client
            .write_all(
                b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(600)).await;
        client
    });
    let start = tokio::time::Instant::now();
    handle_connection(&server, server_stream).await;
    let elapsed = start.elapsed();
    client_task.abort();
    assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
    assert!(elapsed <= Duration::from_millis(1100), "{elapsed:?}");
}

#[tokio::test(start_paused = true)]
async fn body_stall_after_100_times_out_with_408() {
    let server = Server::new()
        .handler(Echo)
        .read_timeout(Duration::from_secs(1));
    let (mut client, server_stream) = tokio::io::duplex(8192);
    let client_task = tokio::spawn(async move {
        client
            .write_all(
                b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
            )
            .await
            .unwrap();
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        out
    });
    handle_connection(&server, server_stream).await;
    let out = text(&client_task.await.unwrap());
    assert!(
        out.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 408 "),
        "{out}"
    );
}

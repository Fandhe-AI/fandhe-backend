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
        Box::pin(std::future::ready(
            Response::new(200, body.to_vec()).with_content_type("text/plain"),
        ))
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

/// 出力を中間応答（`interim` 個の 100）と最終応答に分け、最終応答のステータス・
/// `Content-Type`・`Content-Length`・本文を検証する。`content_type` が `None` ならヘッダなし。
fn assert_final(
    out: &[u8],
    interim: usize,
    status_line: &str,
    content_type: Option<&str>,
    body: &[u8],
) {
    let mut rest = out;
    for _ in 0..interim {
        rest = rest
            .strip_prefix(CONTINUE)
            .unwrap_or_else(|| panic!("100 が先頭にない: {}", text(out)));
    }
    assert!(
        !rest.starts_with(b"HTTP/1.1 100"),
        "100 が多すぎる: {}",
        text(out)
    );
    let split = rest
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("最終応答のヘッドが終わらない: {}", text(out)));
    let head = text(&rest[..split]);
    let actual_body = &rest[split + 4..];
    let mut lines = head.split("\r\n");
    assert_eq!(lines.next().unwrap(), status_line, "{head}");
    let headers: Vec<&str> = lines.collect();
    let find = |name: &str| {
        headers.iter().find_map(|l| {
            let (n, v) = l.split_once(": ")?;
            n.eq_ignore_ascii_case(name).then_some(v)
        })
    };
    assert_eq!(find("content-type"), content_type, "{head}");
    assert_eq!(
        find("content-length"),
        Some(body.len().to_string().as_str()),
        "{head}"
    );
    assert_eq!(actual_body, body, "{head}");
}

#[tokio::test(start_paused = true)]
async fn content_length_body_gets_100_then_final_response() {
    let server = Server::new().handler(Echo);
    let head = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = head_then_body(&server, head, b"hello", true).await;
    assert_final(&out, 1, "HTTP/1.1 200 OK", Some("text/plain"), b"hello");
}

#[tokio::test(start_paused = true)]
async fn chunked_body_gets_100_then_final_response() {
    let server = Server::new().handler(Echo);
    let head =
        b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nExpect: 100-Continue\r\n\r\n";
    let out = head_then_body(&server, head, b"3\r\nabc\r\n0\r\n\r\n", true).await;
    assert_final(&out, 1, "HTTP/1.1 200 OK", Some("text/plain"), b"abc");
}

#[tokio::test(start_paused = true)]
async fn oversized_content_length_gets_final_response_without_100() {
    let server = Server::new().handler(Echo).max_body_bytes(4);
    let head = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = all_at_once(&server, head).await;
    assert_final(&out, 0, "HTTP/1.1 413 Payload Too Large", None, b"");
    assert!(
        text(&out).contains("Connection: close\r\n"),
        "{}",
        text(&out)
    );
}

#[tokio::test(start_paused = true)]
async fn no_100_when_body_already_arrived() {
    let server = Server::new().handler(Echo);
    let req =
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\nhello";
    let out = all_at_once(&server, req).await;
    assert_final(&out, 0, "HTTP/1.1 200 OK", Some("text/plain"), b"hello");

    // 本文の一部だけ先に届いた場合も 100 は返さない。
    let partial =
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\nhe";
    let out = head_then_body(&server, partial, b"llo", false).await;
    assert_final(&out, 0, "HTTP/1.1 200 OK", Some("text/plain"), b"hello");
}

#[tokio::test(start_paused = true)]
async fn no_100_for_http10_or_bodyless_requests() {
    let server = Server::new().handler(Echo);
    let v10 = b"POST / HTTP/1.0\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n";
    let out = head_then_body(&server, v10, b"hello", false).await;
    assert_final(&out, 0, "HTTP/1.1 200 OK", Some("text/plain"), b"hello");

    for req in [
        &b"GET / HTTP/1.1\r\nHost: h\r\nExpect: 100-continue\r\n\r\n"[..],
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\nExpect: 100-continue\r\n\r\n",
    ] {
        let out = all_at_once(&server, req).await;
        assert_final(&out, 0, "HTTP/1.1 200 OK", Some("text/plain"), b"");
    }
}

#[tokio::test(start_paused = true)]
async fn no_100_when_head_or_framing_is_rejected() {
    let server = Server::new().handler(Echo);
    for req in [
        &b"POST / HTTP/1.1\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n"[..],
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n",
    ] {
        let out = all_at_once(&server, req).await;
        assert_final(&out, 0, "HTTP/1.1 400 Bad Request", None, b"");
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
            assert_final(&got, 0, "HTTP/1.1 200 OK", Some("text/plain"), b"ok");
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
        // 接続終了後に、受信済みのバイトを読み切る。
        tokio::time::sleep(Duration::from_secs(600)).await;
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        out
    });
    let start = tokio::time::Instant::now();
    handle_connection(&server, server_stream).await;
    let elapsed = start.elapsed();
    let received = client_task.await.unwrap();
    // 書き込みが途中で止まった 100 の先頭分だけが届き、408 は含まれない。
    assert!(CONTINUE.starts_with(&received), "{}", text(&received));
    assert!(received.len() < CONTINUE.len(), "{}", text(&received));
    assert!(!text(&received).contains("408"), "{}", text(&received));
    assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
    assert!(elapsed <= Duration::from_millis(1100), "{elapsed:?}");
}

/// 100 の途中で期限が切れた後に相手が読み始めても、途中の 100 に 408 をつなげない。
/// `body_read_timeout` を設定すると 408 の書き込みに猶予が付くので、その間に読み始める。
#[tokio::test(start_paused = true)]
async fn late_reader_after_blocked_100_gets_no_408() {
    let server = Server::new()
        .handler(Echo)
        .body_read_timeout(Duration::from_secs(1));
    let (mut client, server_stream) = tokio::io::duplex(4);
    let client_task = tokio::spawn(async move {
        client
            .write_all(
                b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        out
    });
    handle_connection(&server, server_stream).await;
    let received = client_task.await.unwrap();
    assert_eq!(received, &CONTINUE[..4], "{}", text(&received));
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
    let out = client_task.await.unwrap();
    assert_final(&out, 1, "HTTP/1.1 408 Request Timeout", None, b"");
}

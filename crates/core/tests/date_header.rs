//! 全応答経路での `Date` ヘッダ付与（RFC 9110 6.6.1、イシュー #1064）の統合テスト。
//!
//! 時刻は実時計に依存するため値は検証せず、行数がちょうど 1 つであることと
//! IMF-fixdate の書式（29 バイト・末尾 ` GMT`）だけを検証する。値の整形自体は
//! `fandhe_backend_http::date` の単体テストが固定値で検証している。

use fandhe_backend_core::Server;
use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_core::server::{Handler, handle_connection};
use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `status` を返し、`/stream` では chunked ストリーミング、`/user-date` では利用者 `Date` を返す。
struct TestHandler {
    status: u16,
}

impl Handler for TestHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        let res = if head.path() == "/user-date" {
            Response::empty(200)
                .with_header("Date", "Thu, 01 Jan 1970 00:00:00 GMT")
                .unwrap()
        } else {
            Response::new(self.status, Vec::new())
        };
        Box::pin(std::future::ready(res))
    }

    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        if head.path() != "/stream" {
            return None;
        }
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
        tokio::spawn(async move {
            let _ = writer.send(b"chunk".to_vec()).await;
            let _ = writer.finish().await;
        });
        Some(response)
    }
}

struct RejectGate;

impl RequestGate for RejectGate {
    fn name(&self) -> &'static str {
        "reject"
    }

    fn check(
        &self,
        _head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        GateOutcome::reject(403, b"no".to_vec())
    }
}

async fn roundtrip(server: &Server, request: &[u8]) -> String {
    let (mut client, server_stream) = tokio::io::duplex(8192);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, server_stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

/// ヘッド部の `Date` 行がちょうど 1 つで、IMF-fixdate の書式であることを確認する。
fn assert_one_imf_date(response: &str) {
    let head = response.split("\r\n\r\n").next().unwrap();
    let dates: Vec<&str> = head
        .split("\r\n")
        .filter_map(|l| l.strip_prefix("Date: "))
        .collect();
    assert_eq!(dates.len(), 1, "Date はちょうど 1 つ: {response}");
    let d = dates[0];
    assert_eq!(d.len(), 29, "{d:?}");
    assert!(d.ends_with(" GMT") && d.as_bytes()[3] == b',', "{d:?}");
}

#[tokio::test]
async fn normal_response_has_one_date() {
    let server = Server::new().handler(TestHandler { status: 200 });
    let r = roundtrip(&server, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").await;
    assert!(r.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_one_imf_date(&r);
}

#[tokio::test]
async fn redirect_client_error_and_server_error_have_one_date() {
    for status in [204, 304, 404, 500, 503] {
        let server = Server::new().handler(TestHandler { status });
        let r = roundtrip(&server, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").await;
        assert!(r.starts_with(&format!("HTTP/1.1 {status} ")), "{r}");
        assert_one_imf_date(&r);
    }
}

#[tokio::test]
async fn chunked_streaming_response_has_one_date() {
    let server = Server::new().handler(TestHandler { status: 200 });
    let r = roundtrip(
        &server,
        b"GET /stream HTTP/1.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(r.contains("Transfer-Encoding: chunked\r\n"), "{r}");
    assert_one_imf_date(&r);
}

#[tokio::test]
async fn http10_streaming_response_has_one_date() {
    let server = Server::new().handler(TestHandler { status: 200 });
    let r = roundtrip(&server, b"GET /stream HTTP/1.0\r\n\r\n").await;
    assert!(!r.contains("Transfer-Encoding"), "{r}");
    assert_one_imf_date(&r);
}

#[tokio::test]
async fn gate_rejection_has_one_date() {
    let server = Server::new()
        .handler(TestHandler { status: 200 })
        .gate(RejectGate);
    let r = roundtrip(&server, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").await;
    assert!(r.starts_with("HTTP/1.1 403 "), "{r}");
    assert_one_imf_date(&r);
}

#[tokio::test]
async fn core_one_shot_error_responses_have_one_date() {
    let server = Server::new().handler(TestHandler { status: 200 });
    // 400（不正なリクエスト行）と 501（未対応の Transfer-Encoding）。
    let bad = roundtrip(&server, b"GARBAGE\r\n\r\n").await;
    assert!(bad.starts_with("HTTP/1.1 400 "), "{bad}");
    assert_one_imf_date(&bad);
    let te = roundtrip(
        &server,
        b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n",
    )
    .await;
    assert!(te.starts_with("HTTP/1.1 501 "), "{te}");
    assert_one_imf_date(&te);
}

#[tokio::test]
async fn user_supplied_date_is_kept_and_not_duplicated() {
    let server = Server::new().handler(TestHandler { status: 200 });
    let r = roundtrip(
        &server,
        b"GET /user-date HTTP/1.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(r.matches("Date:").count(), 1, "{r}");
    assert!(r.contains("Date: Thu, 01 Jan 1970 00:00:00 GMT\r\n"), "{r}");
}

//! 要求行の拒否（RFC 9112 3 / 3.2、イシュー #1306）の統合テスト。
//!
//! - 要求先（origin-form）に `#` を含む要求は 400 で拒否し、パーセントエンコードされた `%23` は
//!   拒否しない
//! - 未対応の HTTP 版は 505、版の形をしていない token は 400 で拒否する

use fandhe_backend_core::Server;
use fandhe_backend_core::server::{Handler, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 常に 200 を返すハンドラ。
struct Ok200;

impl Handler for Ok200 {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, Vec::new())))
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

/// 応答を（ステータス行, ヘッダの (名前, 値) 列, ボディ）に分ける。
fn split(raw: &str) -> (&str, Vec<(&str, &str)>, &str) {
    let (head, body) = raw.split_once("\r\n\r\n").expect("ヘッダの終端がない");
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let headers = lines
        .map(|l| l.split_once(": ").expect("ヘッダ行の形が不正"))
        .collect();
    (status, headers, body)
}

/// ボディ無しの応答の契約: ステータス行・`Content-Length: 0`・`Connection: close`・`Date` があり、
/// `Content-Type` は無く（ボディが空のため付けない）、ボディは空。
fn assert_empty_response(raw: &str, status_line: &str) {
    let (status, headers, body) = split(raw);
    assert_eq!(status, status_line, "{raw}");
    let names: Vec<&str> = headers.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["Date", "Content-Length", "Connection"], "{raw}");
    assert!(headers.contains(&("Content-Length", "0")), "{raw}");
    assert!(headers.contains(&("Connection", "close")), "{raw}");
    assert!(
        !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("content-type")),
        "{raw}"
    );
    assert_eq!(body, "", "{raw}");
}

#[tokio::test]
async fn fragment_in_target_is_rejected_with_400() {
    let server = Server::new().handler(Ok200);
    let r = roundtrip(
        &server,
        b"POST /#a HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_empty_response(&r, "HTTP/1.1 400 Bad Request");
    let ok = roundtrip(
        &server,
        b"GET /a%23b HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_empty_response(&ok, "HTTP/1.1 200 OK");
}

#[tokio::test]
async fn unsupported_http_version_is_rejected_with_505() {
    let server = Server::new().handler(Ok200);
    for version in ["HTTP/2.0", "HTTP/1.2", "HTTP/0.9"] {
        let request = format!("GET / {version}\r\nHost: x\r\n\r\n");
        let r = roundtrip(&server, request.as_bytes()).await;
        assert_empty_response(&r, "HTTP/1.1 505 HTTP Version Not Supported");
    }
    let r = roundtrip(&server, b"GET / FTP/1.1\r\nHost: x\r\n\r\n").await;
    assert_empty_response(&r, "HTTP/1.1 400 Bad Request");
}

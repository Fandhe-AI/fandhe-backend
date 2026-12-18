//! 要求行の拒否（RFC 9112 3 / 3.2、イシュー #1306）の統合テスト。
//!
//! 要求先（origin-form）に `#` を含む要求は 400 で拒否し、パーセントエンコードされた `%23` は
//! 拒否しない。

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

#[tokio::test]
async fn fragment_in_target_is_rejected_with_400() {
    let server = Server::new().handler(Ok200);
    let r = roundtrip(&server, b"POST /#a HTTP/1.1\r\nContent-Length: 0\r\n\r\n").await;
    assert!(r.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{r}");
    let ok = roundtrip(&server, b"GET /a%23b HTTP/1.1\r\nConnection: close\r\n\r\n").await;
    assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "{ok}");
}

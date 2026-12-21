//! HTTP/1.1 で `Host` がない要求の拒否（RFC 9112 3.2、イシュー #1413）の統合テスト。
//!
//! - HTTP/1.1 で `Host` がない要求は、ハンドラを呼ばずに 400 で閉じる
//! - HTTP/1.0 は `Host` がなくても受理する

use std::sync::atomic::{AtomicUsize, Ordering};

use fandhe_backend_core::Server;
use fandhe_backend_core::server::{Handler, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static CALLS: AtomicUsize = AtomicUsize::new(0);

/// 呼ばれた回数を数えて 200 を返すハンドラ。
struct Counting;

impl Handler for Counting {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Response::new(200, Vec::new())))
    }
}

async fn roundtrip(request: &[u8]) -> String {
    let server = Server::new().handler(Counting);
    let (mut client, server_stream) = tokio::io::duplex(8192);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(&server, server_stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

/// 4 本の独立した検査を 1 つにまとめ、`CALLS` の共有による競合を避ける。
#[tokio::test]
async fn host_is_required_on_http11_only() {
    let before = CALLS.load(Ordering::SeqCst);
    let out = roundtrip(b"GET / HTTP/1.1\r\n\r\n").await;
    assert!(out.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{out}");
    assert!(out.contains("Connection: close\r\n"), "{out}");
    assert!(
        out.ends_with("Content-Length: 0\r\nConnection: close\r\n\r\n"),
        "{out}"
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), before, "ハンドラは呼ばれない");

    let out = roundtrip(b"GET / HTTP/1.0\r\n\r\n").await;
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");

    let out = roundtrip(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");

    // keep-alive: 1 本目は Host 付きで 200、2 本目は Host なしで 400 になり閉じる。
    let out = roundtrip(b"GET / HTTP/1.1\r\nHost: x\r\n\r\nGET / HTTP/1.1\r\n\r\n").await;
    let first = out.find("HTTP/1.1 200 OK\r\n").expect(&out);
    let second = out.find("HTTP/1.1 400 Bad Request\r\n").expect(&out);
    assert!(first < second, "{out}");
}

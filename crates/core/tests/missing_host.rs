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
    assert!(!out.contains("Content-Type"), "{out}");
    assert!(
        out.ends_with("Content-Length: 0\r\nConnection: close\r\n\r\n"),
        "{out}"
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), before, "ハンドラは呼ばれない");

    let ok = "HTTP/1.1 200 OK\r\n";
    let bad = "HTTP/1.1 400 Bad Request\r\n";

    // HTTP/1.0 は Host なしでも 200。空本文で Content-Length: 0 が付く。
    let out = roundtrip(b"GET / HTTP/1.0\r\n\r\n").await;
    assert!(out.starts_with(ok), "{out}");
    assert!(out.contains("Content-Length: 0\r\n"), "{out}");
    assert!(!out.contains("Content-Type"), "{out}");
    assert!(out.ends_with("\r\n\r\n"), "{out}");
    assert_eq!(out.matches("HTTP/1.1 ").count(), 1, "{out}");

    let out = roundtrip(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
    assert!(out.starts_with(ok), "{out}");
    assert!(out.contains("Content-Length: 0\r\n"), "{out}");
    assert!(!out.contains("Content-Type"), "{out}");
    assert!(out.ends_with("\r\n\r\n"), "{out}");
    assert_eq!(out.matches("HTTP/1.1 ").count(), 1, "{out}");

    // keep-alive: 1 本目は Host 付きで 200（接続は続く）、2 本目は Host なしで 400 になり閉じる。
    let out = roundtrip(b"GET / HTTP/1.1\r\nHost: x\r\n\r\nGET / HTTP/1.1\r\n\r\n").await;
    let second = out.find(bad).expect(&out);
    let (first_resp, second_resp) = out.split_at(second);
    assert!(first_resp.starts_with(ok), "{out}");
    assert!(first_resp.contains("Content-Length: 0\r\n"), "{out}");
    assert!(!first_resp.contains("Connection: close"), "{out}");
    assert!(!first_resp.contains("Content-Type"), "{out}");
    assert!(first_resp.ends_with("\r\n\r\n"), "{out}");
    // Date は時刻で変わるため固定せず、Content-Length・Connection: close・空本文だけ確かめる。
    assert!(second_resp.contains("Content-Length: 0\r\n"), "{out}");
    assert!(second_resp.ends_with("Connection: close\r\n\r\n"), "{out}");
    assert!(!second_resp.contains("Content-Type"), "{out}");
    assert_eq!(second_resp.matches("HTTP/1.1 ").count(), 1, "{out}");
}

//! chunked の本文のチャンク数の上限（`Server::max_chunk_count`）の統合テスト。

use fandhe_backend_core::server::{Handler, Server, handle_connection};
use fandhe_backend_http::chunked::MAX_CHUNK_COUNT;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 受け取った本文の長さを本文にして返す。
struct BodyLen;

impl Handler for BodyLen {
    fn handle(&self, _head: &RequestHead, body: &[u8]) -> HandlerFuture {
        let res =
            Response::new(200, body.len().to_string().into_bytes()).with_content_type("text/plain");
        Box::pin(std::future::ready(res))
    }
}

/// 1 バイトのチャンクを `count` 個並べた要求を送り、`Date` 行を除いた応答の全体を返す。
async fn send_chunks(server: Server, count: u64) -> String {
    let mut raw =
        b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            .to_vec();
    raw.extend(b"1\r\nA\r\n".repeat(usize::try_from(count).unwrap()));
    raw.extend_from_slice(b"0\r\n\r\n");
    let (mut client, stream) = tokio::io::duplex(1 << 20);
    let server = server.handler(BodyLen);
    let write = async {
        client.write_all(&raw).await.unwrap();
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        out
    };
    let ((), out) = tokio::join!(handle_connection(&server, stream), write);
    String::from_utf8(out)
        .unwrap()
        .split_inclusive("\r\n")
        .filter(|line| !line.starts_with("Date: "))
        .collect()
}

/// 受け取った応答。本文は受け取ったチャンクの数（1 バイトずつなので本文の長さ）。
fn accepted(count: u64) -> String {
    let body = count.to_string();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// 拒否した応答。`Content-Type` を持たず、本文は空。
const REJECTED: &str = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn default_limit_rejects_the_16385th_chunk() {
    assert_eq!(Server::new().limits().max_chunk_count, 16_384);
    assert_eq!(
        send_chunks(Server::new(), MAX_CHUNK_COUNT).await,
        accepted(MAX_CHUNK_COUNT)
    );
    assert_eq!(
        send_chunks(Server::new(), MAX_CHUNK_COUNT + 1).await,
        REJECTED
    );
}

#[tokio::test]
async fn raising_max_body_bytes_keeps_the_chunk_count_limit() {
    let server = || Server::new().max_body_bytes(64 << 20);
    assert_eq!(server().limits().max_chunk_count, MAX_CHUNK_COUNT);
    assert_eq!(
        send_chunks(server(), MAX_CHUNK_COUNT).await,
        accepted(MAX_CHUNK_COUNT)
    );
    assert_eq!(send_chunks(server(), MAX_CHUNK_COUNT + 1).await, REJECTED);
}

#[tokio::test]
async fn max_chunk_count_raises_the_limit() {
    let raised = MAX_CHUNK_COUNT * 2;
    let server = || Server::new().max_chunk_count(usize::try_from(raised).unwrap());
    assert_eq!(send_chunks(server(), raised).await, accepted(raised));
    assert_eq!(send_chunks(server(), raised + 1).await, REJECTED);
}

#[tokio::test]
async fn zero_accepts_only_an_empty_chunked_body() {
    let server = || Server::new().max_chunk_count(0);
    assert_eq!(send_chunks(server(), 0).await, accepted(0));
    assert_eq!(send_chunks(server(), 1).await, REJECTED);
}

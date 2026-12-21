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
        let res = Response::new(200, body.len().to_string().into_bytes());
        Box::pin(std::future::ready(res))
    }
}

/// 1 バイトのチャンクを `count` 個並べた要求を送り、ステータス行と本文を返す。
async fn send_chunks(server: Server, count: u64) -> (String, String) {
    let mut raw =
        b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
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
    let out = String::from_utf8(out).unwrap();
    let status = out.lines().next().unwrap().to_string();
    let body = out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string();
    (status, body)
}

#[tokio::test]
async fn default_limit_rejects_the_16385th_chunk() {
    assert_eq!(Server::new().limits().max_chunk_count, 16_384);
    let (status, body) = send_chunks(Server::new(), MAX_CHUNK_COUNT).await;
    assert_eq!(
        (status.as_str(), body.as_str()),
        ("HTTP/1.1 200 OK", "16384")
    );
    let (status, _) = send_chunks(Server::new(), MAX_CHUNK_COUNT + 1).await;
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
}

#[tokio::test]
async fn raising_max_body_bytes_keeps_the_chunk_count_limit() {
    let server = Server::new().max_body_bytes(64 << 20);
    assert_eq!(server.limits().max_chunk_count, MAX_CHUNK_COUNT);
    let (status, _) = send_chunks(server, MAX_CHUNK_COUNT + 1).await;
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
}

#[tokio::test]
async fn max_chunk_count_raises_the_limit() {
    let raised = MAX_CHUNK_COUNT * 2;
    let server = || Server::new().max_chunk_count(usize::try_from(raised).unwrap());
    let (status, body) = send_chunks(server(), raised).await;
    assert_eq!(
        (status.as_str(), body.as_str()),
        ("HTTP/1.1 200 OK", raised.to_string().as_str())
    );
    let (status, _) = send_chunks(server(), raised + 1).await;
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
}

#[tokio::test]
async fn zero_accepts_only_an_empty_chunked_body() {
    let server = || Server::new().max_chunk_count(0);
    let (status, body) = send_chunks(server(), 0).await;
    assert_eq!((status.as_str(), body.as_str()), ("HTTP/1.1 200 OK", "0"));
    let (status, _) = send_chunks(server(), 1).await;
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
}

//! 大きなチャンクを送った後、次のチャンクを待つ間に、枠のバッファの容量を抱えないことを確かめる。
//!
//! 確保の計数はプロセス全体で共有されるため、`#[test]` は 1 個だけ置く。試験の実行基盤の本体の
//! スレッドの確保（数回・約 1 KB）は混ざり得るが、上限の 64 KiB に対して小さいので判定に響かない。

use std::alloc::System;
use std::sync::Mutex;
use std::time::Duration;

use fandhe_backend_core::streaming::{BodyWriter, StreamingResponse};
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// 保持の上限（64 KiB）を十分に超える大きさ。
const LARGE: usize = 1024 * 1024;

struct Stream(Mutex<Option<StreamingResponse>>);

impl Handler for Stream {
    fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::empty(404)))
    }

    fn handle_streaming(&self, _: &RequestHead, _: &[u8]) -> Option<StreamingResponse> {
        self.0.lock().unwrap().take()
    }
}

async fn expect_bytes(client: &mut DuplexStream, expected: &[u8]) {
    let mut got = vec![0u8; expected.len()];
    client.read_exact(&mut got).await.unwrap();
    assert_eq!(got, expected);
}

/// 1 チャンクを送り、枠ごと受け取り終えて、サーバが次のチャンクを待つところまで進める。
async fn exchange(writer: &BodyWriter, client: &mut DuplexStream, size: usize) {
    writer.send(vec![b'x'; size]).await.unwrap();
    expect_bytes(client, format!("{size:x}\r\n").as_bytes()).await;
    let mut left = size;
    let mut scratch = [0u8; 4096];
    while left > 0 {
        let want = left.min(scratch.len());
        let n = client.read(&mut scratch[..want]).await.unwrap();
        assert_ne!(n, 0);
        assert!(scratch[..n].iter().all(|&b| b == b'x'));
        left -= n;
    }
    expect_bytes(client, b"\r\n").await;
    tokio::time::sleep(Duration::from_millis(1)).await;
}

#[tokio::test(start_paused = true)]
async fn waiting_for_the_next_chunk_does_not_hold_a_large_buffer() {
    let (response, writer) = StreamingResponse::channel(200, None, 1);
    let server = Server::new().handler(Stream(Mutex::new(Some(response))));
    let (mut client, stream) = tokio::io::duplex(8192);
    let connection = tokio::spawn(async move { handle_connection(&server, stream).await });
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(client.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap();
    let (date, rest): (Vec<&str>, Vec<&str>) = head
        .split("\r\n")
        .partition(|line| line.starts_with("Date: "));
    assert_eq!(date.len(), 1, "{head:?}");
    // `Content-Type`（指定なし）・`Content-Length` は付かない。
    assert_eq!(
        rest,
        ["HTTP/1.1 200 OK", "Transfer-Encoding: chunked", "", ""]
    );

    // 接続が使い続ける小さな確保を先に済ませる。
    exchange(&writer, &mut client, 16).await;

    let region = Region::new(ALLOCATOR);
    exchange(&writer, &mut client, LARGE).await;
    let stats = region.change();
    // 計測が効いていること: チャンクと、枠を付けた写しの 2 つ分を確保している。
    assert!(stats.bytes_allocated >= 2 * LARGE, "{stats:?}");
    let held = stats
        .bytes_allocated
        .saturating_sub(stats.bytes_deallocated);
    assert!(held <= 64 * 1024, "{held} バイトを抱えている: {stats:?}");

    writer.finish().await.unwrap();
    expect_bytes(&mut client, b"0\r\n\r\n").await;
    drop(client);
    connection.await.unwrap();
}

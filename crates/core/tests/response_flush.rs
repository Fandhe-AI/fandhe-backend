//! 書き込みを溜めるストリームでも、応答がその場で届くことの統合テスト（仮想時間）。
//!
//! `handle_connection` には TLS やバッファつきのラッパーも渡せる。それらは `poll_flush` まで送り出さなくてよい。
//! 503 は停止中にしか返らないため、`src/bounded_write.rs` の単体テストで見る。

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_core::{
    GateContext, GateOutcome, Handler, RequestExtensions, RequestGate, Server, UpgradeHandler,
    handle_connection,
};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf};
use tokio::sync::mpsc;

/// 書き込みを溜め、`poll_flush` でだけ送り出す。flush せずに drop すると失われる。
struct FlushOnly {
    inner: DuplexStream,
    held: Vec<u8>,
}

impl AsyncRead for FlushOnly {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for FlushOnly {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.held.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while !this.held.is_empty() {
            let n = ready!(Pin::new(&mut this.inner).poll_write(cx, &this.held))?;
            this.held.drain(..n);
        }
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// `/stream` は `pieces` から受け取ったものをチャンクとして送る。`None` で終える。
struct App {
    pieces: Mutex<Option<mpsc::Receiver<Option<&'static str>>>>,
}

impl Handler for App {
    fn handle(&self, _: &RequestHead, _: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, b"hello".to_vec())))
    }

    fn handle_streaming(&self, head: &RequestHead, _: &[u8]) -> Option<StreamingResponse> {
        let status = match head.target() {
            "/stream" => 200,
            "/replaced" => 100,
            _ => return None,
        };
        let (response, writer) = StreamingResponse::new(status);
        let pieces = self.pieces.lock().unwrap().take();
        tokio::spawn(async move {
            let mut pieces = pieces?;
            while let Some(Some(piece)) = pieces.recv().await {
                writer.send(piece.into()).await.ok()?;
            }
            writer.finish().await.ok()
        });
        Some(response)
    }
}

struct Deny;

impl RequestGate for Deny {
    fn name(&self) -> &'static str {
        "deny"
    }
    fn check(&self, head: &RequestHead, _: &GateContext, _: &mut RequestExtensions) -> GateOutcome {
        match head.target() {
            "/deny" => GateOutcome::Reject {
                response: Response::empty(403),
            },
            _ => GateOutcome::Allow,
        }
    }
}

struct Upgrade;

impl UpgradeHandler for Upgrade {
    fn name(&self) -> &'static str {
        "upgrade"
    }
    fn matches(&self, head: &RequestHead) -> bool {
        head.target() == "/upgrade"
    }
}

/// 接続を別タスクで処理し、相手側のストリームと、チャンクの送り口を返す。
fn connect() -> (DuplexStream, mpsc::Sender<Option<&'static str>>) {
    let (client, inner) = tokio::io::duplex(4096);
    let (send, pieces) = mpsc::channel(1);
    let server = Server::new()
        .handler(App {
            pieces: Mutex::new(Some(pieces)),
        })
        .gate(Deny)
        .upgrade_handler(Upgrade)
        // 読み捨ての前にも flush されるため、応答の送信だけを見るように止める。
        .linger_timeout(Duration::ZERO)
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
    tokio::spawn(async move {
        let stream = FlushOnly {
            inner,
            held: Vec::new(),
        };
        handle_connection(&Arc::new(server), stream).await;
    });
    (client, send)
}

/// `end` で終わるまで読む。接続が閉じるのを待たずに届くことを確かめる。
async fn read_until(client: &mut DuplexStream, end: &str) -> String {
    let mut got = Vec::new();
    let read = async {
        while !got.ends_with(end.as_bytes()) {
            match client.read_u8().await {
                Ok(byte) => got.push(byte),
                Err(_) => break,
            }
        }
    };
    let timely = tokio::time::timeout(Duration::from_secs(1), read).await;
    let got = String::from_utf8(got).unwrap();
    assert!(
        timely.is_ok() && got.ends_with(end),
        "{end:?} が届かない: {got:?}"
    );
    got
}

/// `Date` の行を 1 つだけ含むことを確かめ、取り除いて比べられるようにする。
fn without_date(text: &str) -> String {
    let start = text.find("\r\nDate: ").expect("Date が無い") + 2;
    let end = start + text[start..].find("\r\n").unwrap() + 2;
    assert_eq!(
        end - start,
        "Date: Mon, 21 Dec 2026 00:00:00 GMT\r\n".len(),
        "{text:?}"
    );
    let rest = format!("{}{}", &text[..start], &text[end..]);
    assert!(!rest.contains("\r\nDate: "), "{text:?}");
    rest
}

const OK_HELLO: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";

#[tokio::test(start_paused = true)]
async fn keep_alive_responses_arrive_before_the_next_request() {
    let (mut client, _pieces) = connect();
    for (target, want) in [
        ("/", OK_HELLO),
        (
            "/deny",
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
        ),
        (
            "/replaced",
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n",
        ),
        ("/", OK_HELLO),
    ] {
        let request = format!("GET {target} HTTP/1.1\r\nHost: h\r\n\r\n");
        client.write_all(request.as_bytes()).await.unwrap();
        let end = if target == "/" { "hello" } else { "\r\n\r\n" };
        let got = read_until(&mut client, end).await;
        assert_eq!(without_date(&got), want, "{target}");
    }
}

#[tokio::test(start_paused = true)]
async fn closing_responses_arrive() {
    for (input, want) in [
        (
            "BROKEN\r\n\r\n",
            "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ),
        (
            "GET /upgrade HTTP/1.1\r\nHost: h\r\n\r\n",
            "HTTP/1.1 501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ),
        (
            "GET / HTTP/1.0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
        ),
    ] {
        let (mut client, _pieces) = connect();
        client.write_all(input.as_bytes()).await.unwrap();
        // 閉じるまで読み、応答の後に余計なバイトが無いことも確かめる。
        let mut got = String::new();
        client.read_to_string(&mut got).await.unwrap();
        assert_eq!(without_date(&got), want, "{input:?}");
    }
}

/// ヘッドと各チャンクは、次のチャンクが作られる前に届く。
#[tokio::test(start_paused = true)]
async fn streaming_head_and_chunks_arrive_one_by_one() {
    for (version, head, chunks) in [
        (
            "1.0",
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n",
            ["data: a\n\n", "data: b\n\n"],
        ),
        (
            "1.1",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            ["9\r\ndata: a\n\n\r\n", "9\r\ndata: b\n\n\r\n"],
        ),
    ] {
        let (mut client, pieces) = connect();
        let request = format!("GET /stream HTTP/{version}\r\nHost: h\r\n\r\n");
        client.write_all(request.as_bytes()).await.unwrap();
        let got = read_until(&mut client, "\r\n\r\n").await;
        assert_eq!(without_date(&got), head, "HTTP/{version}");
        for (piece, chunk) in ["data: a\n\n", "data: b\n\n"].into_iter().zip(chunks) {
            pieces.send(Some(piece)).await.unwrap();
            assert_eq!(read_until(&mut client, chunk).await, chunk);
        }
        pieces.send(None).await.unwrap();
        if version == "1.1" {
            assert_eq!(read_until(&mut client, "0\r\n\r\n").await, "0\r\n\r\n");
            // 接続は続いていて、次の応答も届く。終端の後に余計なバイトがあれば、ここで食い違う。
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n")
                .await
                .unwrap();
            let got = read_until(&mut client, "hello").await;
            assert_eq!(without_date(&got), OK_HELLO);
        } else {
            let mut rest = Vec::new();
            client.read_to_end(&mut rest).await.unwrap();
            assert!(rest.is_empty(), "{rest:?}");
        }
    }
}

/// HEAD はヘッドだけを送る。本文を送っていれば、続く応答の先頭が食い違う。
#[tokio::test(start_paused = true)]
async fn head_only_streaming_response_arrives() {
    let (mut client, _pieces) = connect();
    client
        .write_all(b"HEAD /stream HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let got = read_until(&mut client, "\r\n\r\n").await;
    let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    assert_eq!(without_date(&got), head);
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let got = read_until(&mut client, "hello").await;
    assert_eq!(without_date(&got), OK_HELLO);
}

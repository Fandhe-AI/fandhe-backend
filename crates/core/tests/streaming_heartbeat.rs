//! `docs/guide/streaming.md` の SSE ハートビートの例を確かめる統合テスト（仮想時間）。
//!
//! `sse_producer` はガイドの例と同じ流れに保つ（終了通知のため、ガイドの `return` を `break` + `done` に替えている）。空のチャンクがワイヤへ何も出ないことも、
//! サーバの層でここで確かめる。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::streaming::{BodyWriter, StreamingResponse};
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, oneshot};

/// ガイドの例と同じ流れの producer。終わったら `done` へ知らせる。
async fn sse_producer(
    writer: BodyWriter,
    mut events: mpsc::Receiver<String>,
    done: oneshot::Sender<()>,
) {
    let mut ticker = tokio::time::interval(Duration::from_secs(15));
    ticker.tick().await; // 最初の tick はすぐ来るので 1 回消費する
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if writer.send(b": ping\n\n".to_vec()).await.is_err() {
                    break;
                }
            }
            event = events.recv() => match event {
                Some(event) => {
                    if writer.send(format!("data: {event}\n\n").into_bytes()).await.is_err() {
                        break;
                    }
                }
                None => {
                    let _ = writer.finish().await;
                    break;
                }
            },
        }
    }
    let _ = done.send(());
}

type Job = Box<dyn FnOnce(BodyWriter) + Send>;

struct App {
    job: Mutex<Option<Job>>,
}

impl Handler for App {
    fn handle(&self, _: &RequestHead, _: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(Response::new(404, Vec::new())))
    }

    fn handle_streaming(&self, _: &RequestHead, _: &[u8]) -> Option<StreamingResponse> {
        let job = self.job.lock().unwrap().take()?;
        let (response, writer) = StreamingResponse::channel(200, Some("text/event-stream"), 4);
        job(writer);
        Some(response)
    }
}

fn connect(job: Job) -> DuplexStream {
    let (client, stream) = tokio::io::duplex(4096);
    let server = Server::new()
        .handler(App {
            job: Mutex::new(Some(job)),
        })
        .linger_timeout(Duration::ZERO)
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
    tokio::spawn(async move { handle_connection(&Arc::new(server), stream).await });
    client
}

/// `end` で終わるまで読む。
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
    let timely = tokio::time::timeout(Duration::from_secs(120), read).await;
    let got = String::from_utf8(got).unwrap();
    assert!(
        timely.is_ok() && got.ends_with(end),
        "{end:?} が届かない: {got:?}"
    );
    got
}

#[tokio::test(start_paused = true)]
async fn empty_chunk_puts_nothing_on_the_wire() {
    for (version, body) in [("1.1", "4\r\ndata\r\n0\r\n\r\n"), ("1.0", "data")] {
        let client = connect(Box::new(|writer| {
            tokio::spawn(async move {
                for _ in 0..3 {
                    writer.send(Vec::new()).await.unwrap();
                }
                writer.send(b"data".to_vec()).await.unwrap();
                writer.send(Vec::new()).await.unwrap();
                writer.finish().await.unwrap();
            });
        }));
        let mut client = client;
        let request = format!("GET /s HTTP/{version}\r\nHost: h\r\n\r\n");
        client.write_all(request.as_bytes()).await.unwrap();
        let mut got = String::new();
        // HTTP/1.1 は keep-alive のため、終端チャンクまで読む。1.0 は閉じるまで読む。
        if version == "1.1" {
            got = read_until(&mut client, "0\r\n\r\n").await;
        } else {
            client.read_to_string(&mut got).await.unwrap();
        }
        let (head, tail) = got.split_once("\r\n\r\n").expect("ヘッドが無い");
        assert_eq!(tail, body, "HTTP/{version}");
        assert!(
            head.starts_with("HTTP/1.1 200 OK\r\n"),
            "HTTP/{version}: {head:?}"
        );
        assert!(
            head.contains("Content-Type: text/event-stream\r\n"),
            "HTTP/{version}: {head:?}"
        );
        // 1.0 は応答も接続を閉じて終端する。
        assert_eq!(
            head.contains("Connection: close"),
            version == "1.0",
            "HTTP/{version}: {head:?}"
        );
        assert!(!head.contains("Content-Length"), "HTTP/{version}: {head:?}");
        // 1.1 は chunked で枠付け、1.0 は chunked を使わず接続の終了で終端する。
        assert_eq!(
            head.contains("Transfer-Encoding: chunked"),
            version == "1.1",
            "HTTP/{version}: {head:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn sse_comment_heartbeat_keeps_the_stream_past_30_seconds() {
    let (events_tx, events) = mpsc::channel(1);
    let (done, _done_rx) = oneshot::channel();
    let mut client = connect(Box::new(move |writer| {
        tokio::spawn(sse_producer(writer, events, done));
    }));
    client
        .write_all(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let head = read_until(&mut client, "\r\n\r\n").await;
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head:?}");
    assert!(
        head.contains("Content-Type: text/event-stream\r\n"),
        "{head:?}"
    );
    assert!(head.contains("Transfer-Encoding: chunked\r\n"), "{head:?}");
    assert!(!head.contains("Content-Length"), "{head:?}");
    // イベントを送らないまま 45 秒（次のチャンクの待ちの上限 30 秒を超える）進める。
    for _ in 0..3 {
        assert_eq!(
            read_until(&mut client, "8\r\n: ping\n\n\r\n").await,
            "8\r\n: ping\n\n\r\n"
        );
    }
    events_tx.send("hello".into()).await.unwrap();
    assert_eq!(
        read_until(&mut client, "d\r\ndata: hello\n\n\r\n").await,
        "d\r\ndata: hello\n\n\r\n"
    );
    drop(events_tx);
    assert_eq!(read_until(&mut client, "0\r\n\r\n").await, "0\r\n\r\n");
}

#[tokio::test(start_paused = true)]
async fn sse_heartbeat_ends_the_producer_after_disconnect() {
    let (_events_tx, events) = mpsc::channel(1);
    let (done, done_rx) = oneshot::channel();
    let mut client = connect(Box::new(move |writer| {
        tokio::spawn(sse_producer(writer, events, done));
    }));
    client
        .write_all(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    let got = read_until(&mut client, "8\r\n: ping\n\n\r\n").await;
    let (head, _) = got.split_once("\r\n\r\n").expect("ヘッドが無い");
    let head = format!("{head}\r\n");
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head:?}");
    assert!(
        head.contains("Content-Type: text/event-stream\r\n"),
        "{head:?}"
    );
    assert!(head.contains("Transfer-Encoding: chunked\r\n"), "{head:?}");
    assert!(!head.contains("Content-Length"), "{head:?}");
    drop(client);
    // チャネルに溜まる分だけ遅れるため、数 tick の範囲で終わることを確かめる。
    tokio::time::timeout(Duration::from_secs(120), done_rx)
        .await
        .expect("producer が終わらない")
        .unwrap();
}

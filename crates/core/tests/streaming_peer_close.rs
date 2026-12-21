//! チャンクを待つ間の相手の切断を確かめる統合テスト（仮想時間）。
//!
//! 設計は `docs/design/streaming-peer-close.md`。

use std::io;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use fandhe_backend_core::streaming::{BodyWriter, StreamClosed, StreamingResponse};
use fandhe_backend_core::{Handler, Middleware, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const SEC: Duration = Duration::from_secs(1);

type Job = Box<dyn FnOnce(BodyWriter) + Send>;

/// 1 つ目の `/s` の要求だけを streaming で、それ以外は `second` で答える。
struct App {
    job: Mutex<Option<Job>>,
    reads: Arc<AtomicUsize>,
    reads_at_start: Arc<AtomicUsize>,
}

impl Handler for App {
    fn handle(&self, _: &RequestHead, _: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, b"second".to_vec())))
    }

    fn handle_streaming(&self, _: &RequestHead, _: &[u8]) -> Option<StreamingResponse> {
        let job = self.job.lock().unwrap().take()?;
        self.reads_at_start
            .store(self.reads.load(Ordering::SeqCst), Ordering::SeqCst);
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 8);
        job(writer);
        Some(response)
    }
}

struct EndProbe {
    reads: Arc<AtomicUsize>,
    at_end: Arc<AtomicUsize>,
}

impl Middleware for EndProbe {
    fn name(&self) -> &'static str {
        "end-probe"
    }

    fn on_request(&self, _: &RequestHead) {}

    fn on_response_with_status(&self, _: &RequestHead, _: u16, _: Duration) {
        self.at_end
            .store(self.reads.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// 読み取りの回数を数え、合図で読み取りエラーを返せる `DuplexStream`。
struct Probe {
    inner: DuplexStream,
    reads: Arc<AtomicUsize>,
    reset: Arc<Mutex<(bool, Option<Waker>)>>,
}

impl Probe {
    fn trigger_reset(reset: &Mutex<(bool, Option<Waker>)>) {
        let mut state = reset.lock().unwrap();
        state.0 = true;
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    }
}

impl AsyncRead for Probe {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        {
            let mut state = self.reset.lock().unwrap();
            if state.0 {
                return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
            }
            state.1 = Some(cx.waker().clone());
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Probe {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

struct Conn {
    client: DuplexStream,
    task: JoinHandle<()>,
    reset: Arc<Mutex<(bool, Option<Waker>)>>,
    reads_at_start: Arc<AtomicUsize>,
    reads_at_end: Arc<AtomicUsize>,
}

fn connect(job: Job) -> Conn {
    let (client, stream) = tokio::io::duplex(4096);
    let reads = Arc::new(AtomicUsize::new(0));
    let reset = Arc::new(Mutex::new((false, None)));
    let reads_at_start = Arc::new(AtomicUsize::new(usize::MAX));
    let reads_at_end = Arc::new(AtomicUsize::new(usize::MAX));
    let server = Server::new()
        .handler(App {
            job: Mutex::new(Some(job)),
            reads: Arc::clone(&reads),
            reads_at_start: Arc::clone(&reads_at_start),
        })
        .middleware(EndProbe {
            reads: Arc::clone(&reads),
            at_end: Arc::clone(&reads_at_end),
        })
        .linger_timeout(Duration::ZERO)
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
    let probe = Probe {
        inner: stream,
        reads,
        reset: Arc::clone(&reset),
    };
    let task = tokio::spawn(async move { handle_connection(&Arc::new(server), probe).await });
    Conn {
        client,
        task,
        reset,
        reads_at_start,
        reads_at_end,
    }
}

/// ストリーミング応答のヘッドを確かめる。
///
/// ステータス行（要求が HTTP/1.0 でも応答は `HTTP/1.1`）・`Content-Type` と、版に応じたフレーミング（HTTP/1.1 は `Transfer-Encoding:
/// chunked` のみ、HTTP/1.0 は EOF 終端のためどちらも無し）を見る。
fn assert_streaming_head(got: &str, version: &str) {
    let (head, _) = got.split_once("\r\n\r\n").expect("ヘッドが無い");
    let head = format!("{head}\r\n");
    assert!(
        head.starts_with("HTTP/1.1 200 OK\r\n"),
        "{version}: {head:?}"
    );
    assert!(
        head.contains("Content-Type: text/plain\r\n"),
        "{version}: {head:?}"
    );
    assert!(!head.contains("Content-Length"), "{version}: {head:?}");
    assert_eq!(
        head.contains("Transfer-Encoding: chunked\r\n"),
        version == "1.1",
        "{version}: {head:?}"
    );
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

/// 1 チャンク送って黙り、`after` 後にもう 1 回送った結果を返す producer。
fn silent_producer(after: Duration) -> (Job, oneshot::Receiver<Result<(), StreamClosed>>) {
    let (tx, rx) = oneshot::channel();
    let job: Job = Box::new(move |writer| {
        tokio::spawn(async move {
            writer.send(b"hello".to_vec()).await.unwrap();
            tokio::time::sleep(after).await;
            let _ = tx.send(writer.send(b"more".to_vec()).await);
        });
    });
    (job, rx)
}

fn request(version: &str) -> String {
    format!("GET /s HTTP/{version}\r\nHost: h\r\n\r\n")
}

/// 相手が閉じたら、次のチャンクを待たずに打ち切り、producer の次の送信が `StreamClosed` になる。
#[tokio::test(start_paused = true)]
async fn closing_the_peer_ends_the_response_without_waiting_for_the_next_chunk() {
    for (version, first) in [("1.1", "5\r\nhello\r\n"), ("1.0", "hello")] {
        let (job, result) = silent_producer(100 * SEC);
        let mut conn = connect(job);
        conn.client
            .write_all(request(version).as_bytes())
            .await
            .unwrap();
        let got = read_until(&mut conn.client, first).await;
        assert_streaming_head(&got, version);
        let started = Instant::now();
        drop(conn.client);
        conn.task.await.unwrap();
        // 待ちの上限（30 秒）よりずっと前に終わる。
        assert!(
            started.elapsed() <= 2 * SEC,
            "{version}: {:?}",
            started.elapsed()
        );
        assert_eq!(result.await.unwrap(), Err(StreamClosed), "{version}");
    }
}

/// 待つ間の読み取りエラーは、猶予も置かずに打ち切る。
#[tokio::test(start_paused = true)]
async fn read_error_while_waiting_ends_the_response_at_once() {
    for (version, first) in [("1.1", "5\r\nhello\r\n"), ("1.0", "hello")] {
        let (job, result) = silent_producer(100 * SEC);
        let mut conn = connect(job);
        conn.client
            .write_all(request(version).as_bytes())
            .await
            .unwrap();
        let got = read_until(&mut conn.client, first).await;
        assert_streaming_head(&got, version);
        let started = Instant::now();
        Probe::trigger_reset(&conn.reset);
        conn.task.await.unwrap();
        assert_eq!(started.elapsed(), Duration::ZERO, "{version}");
        assert_eq!(result.await.unwrap(), Err(StreamClosed), "{version}");
        // 終端チャンクは送らない。
        let mut rest = String::new();
        let _ = conn.client.read_to_string(&mut rest).await;
        assert!(!rest.contains("0\r\n\r\n"), "{version}: {rest:?}");
    }
}

/// 送信側だけを閉じた相手には、producer が猶予より短い間隔で送り続ける限り全文を返す。
#[tokio::test(start_paused = true)]
async fn half_closed_peer_still_gets_the_whole_response_from_a_live_producer() {
    for (version, want) in [
        ("1.1", "5\r\nhello\r\n5\r\nworld\r\n0\r\n\r\n"),
        ("1.0", "helloworld"),
    ] {
        let job: Job = Box::new(|writer| {
            tokio::spawn(async move {
                for part in ["hello", "world"] {
                    tokio::time::sleep(SEC / 2).await;
                    writer.send(part.as_bytes().to_vec()).await.unwrap();
                }
                tokio::time::sleep(SEC / 2).await;
                writer.finish().await.unwrap();
            });
        });
        let mut conn = connect(job);
        conn.client
            .write_all(request(version).as_bytes())
            .await
            .unwrap();
        conn.client.shutdown().await.unwrap();
        let mut got = String::new();
        conn.client.read_to_string(&mut got).await.unwrap();
        assert_streaming_head(&got, version);
        let (_, body) = got.split_once("\r\n\r\n").expect("ヘッドが無い");
        assert_eq!(body, want, "{version}");
    }
}

/// 送信側だけを閉じた相手でも、producer が猶予より長く止まれば打ち切る（終端は送らない）。
#[tokio::test(start_paused = true)]
async fn half_closed_peer_is_cut_when_the_producer_stalls_past_the_grace() {
    let (job, result) = silent_producer(10 * SEC);
    let mut conn = connect(job);
    conn.client
        .write_all(request("1.1").as_bytes())
        .await
        .unwrap();
    conn.client.shutdown().await.unwrap();
    let started = Instant::now();
    let mut got = String::new();
    conn.client.read_to_string(&mut got).await.unwrap();
    conn.task.await.unwrap();
    assert!(started.elapsed() <= 2 * SEC, "{:?}", started.elapsed());
    assert_streaming_head(&got, "1.1");
    assert!(got.ends_with("5\r\nhello\r\n"), "{got:?}");
    assert_eq!(result.await.unwrap(), Err(StreamClosed));
}

/// 待つ間に届いた次の要求は失われず、応答が終わった後に処理される。
#[tokio::test(start_paused = true)]
async fn request_arriving_while_waiting_is_served_after_the_response() {
    let (go, go_rx) = oneshot::channel::<()>();
    let job: Job = Box::new(move |writer| {
        tokio::spawn(async move {
            writer.send(b"hello".to_vec()).await.unwrap();
            go_rx.await.unwrap();
            writer.finish().await.unwrap();
        });
    });
    let mut conn = connect(job);
    conn.client
        .write_all(request("1.1").as_bytes())
        .await
        .unwrap();
    let first = read_until(&mut conn.client, "5\r\nhello\r\n").await;
    assert_streaming_head(&first, "1.1");
    conn.client
        .write_all(b"GET /next HTTP/1.1\r\nHost: h\r\n\r\n")
        .await
        .unwrap();
    // producer が黙ったまま、上限（30 秒）の手前まで待つ。
    tokio::time::sleep(20 * SEC).await;
    go.send(()).unwrap();
    let rest = read_until(&mut conn.client, "0\r\n\r\n").await;
    assert!(rest.ends_with("0\r\n\r\n"), "{rest:?}");
    let second = read_until(&mut conn.client, "second").await;
    assert!(second.starts_with("HTTP/1.1 200 OK\r\n"), "{second:?}");
    assert!(second.contains("Content-Length: 6\r\n"), "{second:?}");
    assert!(!second.contains("Transfer-Encoding"), "{second:?}");
    // Response::new は Content-Type を付けない。
    assert!(
        !second.to_ascii_lowercase().contains("content-type"),
        "{second:?}"
    );
}

/// チャンクがすぐ来る通常の経路では、要求を読んだ後に読み取りを poll しない。
#[tokio::test(start_paused = true)]
async fn ready_chunks_never_poll_the_read_side() {
    let job: Job = Box::new(|writer| {
        for part in [&b"ab"[..], b"cd"] {
            let mut send = pin!(writer.send(part.to_vec()));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(send.as_mut().poll(&mut cx).is_ready());
        }
        let mut finish = pin!(writer.finish());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(finish.as_mut().poll(&mut cx).is_ready());
    });
    let mut conn = connect(job);
    conn.client
        .write_all(request("1.1").as_bytes())
        .await
        .unwrap();
    let got = read_until(&mut conn.client, "0\r\n\r\n").await;
    assert_streaming_head(&got, "1.1");
    assert!(got.ends_with("2\r\nab\r\n2\r\ncd\r\n0\r\n\r\n"), "{got:?}");
    let start = conn.reads_at_start.load(Ordering::SeqCst);
    let end = conn.reads_at_end.load(Ordering::SeqCst);
    assert_ne!(start, usize::MAX);
    assert_eq!(start, end, "応答の間に読み取りが poll された");
}

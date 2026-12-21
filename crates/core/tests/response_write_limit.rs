//! 応答の送信が時間の上限で終わり、接続の枠が空くことの統合テスト。
//!
//! - 通常の応答・ゲートの拒否: 実 TCP。送受信バッファに収まらない本文で送信を止める
//! - 誤りの応答・501: 小さくて実 TCP では確実に止められないため、容量の小さい `duplex` を使う
//! - 503: 停止中にしか返らず公開 API では再現できないため、`src/bounded_write.rs` の単体テストで見る

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fandhe_backend_core::{
    GateContext, GateOutcome, Handler, Middleware, RequestExtensions, RequestGate, Server,
    UpgradeHandler, handle_connection,
};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

/// 送信バッファと受信バッファの自動調整の上限を足しても収まらない大きさ。
const BIG: usize = 48 * 1024 * 1024;
/// 失敗したテストが止まらないための上限。期待する所要時間ではない。
const GUARD: Duration = Duration::from_secs(30);

/// ハンドラ・ゲート・Upgrade・Middleware を 1 つで兼ねる。
#[derive(Clone, Default)]
struct App {
    /// `/slow` のハンドラが待つ時間。
    delay: Duration,
    /// 送信を終えた大きな応答の数。
    big_sent: Arc<AtomicUsize>,
}

impl Handler for App {
    fn handle(&self, head: &RequestHead, _: &[u8]) -> HandlerFuture {
        let (delay, len) = match head.target() {
            "/big" => (Duration::ZERO, BIG),
            "/slow" => (self.delay, BIG),
            _ => (Duration::ZERO, 2),
        };
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Response::new(200, vec![b'x'; len]).with_content_type("text/plain")
        })
    }
}

impl RequestGate for App {
    fn name(&self) -> &'static str {
        "app"
    }
    fn check(&self, head: &RequestHead, _: &GateContext, _: &mut RequestExtensions) -> GateOutcome {
        if head.target() != "/deny" {
            return GateOutcome::Allow;
        }
        GateOutcome::Reject {
            response: Response::new(403, vec![b'x'; BIG]),
        }
    }
}

impl UpgradeHandler for App {
    fn name(&self) -> &'static str {
        "app"
    }
    fn matches(&self, head: &RequestHead) -> bool {
        head.target() == "/upgrade"
    }
}

impl Middleware for App {
    fn name(&self) -> &'static str {
        "app"
    }
    fn on_request(&self, _: &RequestHead) {}
    fn on_response(&self, head: &RequestHead, _: Duration) {
        if head.target() != "/" {
            self.big_sent.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn server(app: &App) -> Server {
    Server::new()
        .handler(app.clone())
        .gate(app.clone())
        .upgrade_handler(app.clone())
        .middleware(app.clone())
        .shutdown_grace_period(Duration::from_millis(100))
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {})
}

/// `client` を別スレッドで動かし、終わったらサーバを止める。
async fn with_server<T: Send + 'static>(
    server: Server,
    client: impl FnOnce(SocketAddr) -> T + Send + 'static,
) -> T {
    let bound = server.bind("127.0.0.1:0").await.unwrap();
    let addr = bound.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(bound.run_until(async {
        let _ = stopped.await;
    }));
    let out = tokio::task::spawn_blocking(move || client(addr)).await;
    let _ = stop.send(());
    task.await.unwrap().unwrap();
    out.unwrap()
}

fn request(addr: SocketAddr, target: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(GUARD)).unwrap();
    stream.set_write_timeout(Some(GUARD)).unwrap();
    write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    stream
}

/// ヘッダ部と本文を返す。`pause` は 1 MiB ごとの休み。
fn read_response(stream: &mut TcpStream, pause: Duration) -> (String, Vec<u8>) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream
            .read_exact(&mut byte)
            .expect("応答のヘッダが届かない");
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let want: usize = head
        .split("\r\n")
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut body = vec![0u8; want];
    for (i, piece) in body.chunks_mut(1024 * 1024).enumerate() {
        if let Err(e) = stream.read_exact(piece) {
            panic!("本文が途中で切れた（{i} MiB / {want} バイト）: {e}");
        }
        std::thread::sleep(pause);
    }
    (head, body)
}

/// 200 の応答が、ステータス・ヘッダ・本文とも欠けずに届いたことを確かめる。
fn assert_ok(head: &str, body: &[u8], len: usize, close: bool) {
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("\r\nContent-Type: text/plain\r\n"), "{head}");
    let length = format!("\r\nContent-Length: {len}\r\n");
    assert!(head.contains(&length), "{head}");
    assert_eq!(head.contains("\r\nConnection: close\r\n"), close, "{head}");
    assert_eq!(body.len(), len);
    assert!(body == vec![b'x'; len], "本文の内容が違う");
}

/// Windows は送信バッファを超える量も 1 回で受け取り、送信が止まらない。期限の動作は
/// `src/bounded_write.rs` の単体テストが OS によらず確かめる。
#[cfg_attr(windows, ignore = "実 TCP では送信を止められない")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unread_response_frees_the_connection_slot() {
    let lifetime = Duration::from_secs(1);
    for target in ["/big", "/deny"] {
        let app = App::default();
        let server = server(&app)
            .max_connections(1)
            .max_connection_lifetime(lifetime);
        let waited = with_server(server, move |addr| {
            // 受信しないまま開いておく。ヘッダの 1 バイトで、送信が始まったことを確かめる。
            let mut unread = request(addr, target);
            unread.read_exact(&mut [0u8; 1]).unwrap();
            let started = Instant::now();
            let (head, body) = read_response(&mut request(addr, "/"), Duration::ZERO);
            assert_ok(&head, &body, 2, false);
            started.elapsed()
        })
        .await;
        assert!(
            waited >= lifetime / 4,
            "{target}: 1 本目が枠を使っていない: {waited:?}"
        );
        assert!(waited < GUARD / 2, "{target}: 枠が空かない: {waited:?}");
        assert_eq!(
            app.big_sent.load(Ordering::SeqCst),
            0,
            "{target}: 送信が止まっていない"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_reader_gets_the_whole_response_within_the_lifetime() {
    let app = App::default();
    let (head, body) = with_server(server(&app), |addr| {
        read_response(&mut request(addr, "/big"), Duration::from_millis(20))
    })
    .await;
    assert_ok(&head, &body, BIG, false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_is_delivered_after_the_handler_outlived_the_lifetime() {
    let lifetime = Duration::from_secs(5);
    let app = App {
        delay: lifetime + Duration::from_millis(100),
        ..App::default()
    };
    let server = server(&app).max_connection_lifetime(lifetime);
    let (head, body) = with_server(server, |addr| {
        // バッファを満たしてから読み始め、書き込みを待たせる（Windows では待たない）。
        let mut stream = request(addr, "/slow");
        stream.peek(&mut [0u8; 1]).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        read_response(&mut stream, Duration::ZERO)
    })
    .await;
    assert_ok(&head, &body, BIG, true);
}

/// 仮想時間。受信しない相手への送信は、既定の生存期間で終わる。
#[tokio::test(start_paused = true)]
async fn small_unread_responses_end_the_connection() {
    for (status, input) in [
        ("200", "GET / HTTP/1.1\r\nHost: h\r\n\r\n"),
        ("400", "BROKEN\r\n\r\n"),
        ("501", "GET /upgrade HTTP/1.1\r\nHost: h\r\n\r\n"),
    ] {
        let server = server(&App::default());
        let (near, mut far) = tokio::io::duplex(32);
        let started = tokio::time::Instant::now();
        let connection = async {
            tokio::time::timeout(
                Duration::from_secs(100_000),
                handle_connection(&server, near),
            )
            .await
            .unwrap_or_else(|_| panic!("{status}: 接続が閉じない"));
            started.elapsed()
        };
        let client = async {
            far.write_all(input.as_bytes()).await.unwrap();
        };
        let (elapsed, ()) = tokio::join!(connection, client);
        // 生存期間は実時間で測られるため、仮想時間の期限はその分だけ早まりうる。
        let limit = server.limits().max_connection_lifetime;
        assert!(
            elapsed >= limit - Duration::from_secs(15)
                && elapsed <= limit + Duration::from_millis(5),
            "{status}: {elapsed:?}"
        );
        let mut got = Vec::new();
        far.read_to_end(&mut got).await.unwrap();
        let got = String::from_utf8(got).unwrap();
        assert!(got.starts_with(&format!("HTTP/1.1 {status} ")), "{got}");
        assert_eq!(got.len(), 32, "途中まで送った応答の後に何かを書いた");
    }
}

/// 仮想時間。30 秒を超えて受信が止まっても、生存期間の中で再開すれば最後まで届く。
#[tokio::test(start_paused = true)]
async fn response_is_complete_when_reading_resumes_after_a_long_pause() {
    let server = server(&App::default());
    let (near, mut far) = tokio::io::duplex(32);
    let client = async {
        far.write_all(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(200)).await;
        let mut got = String::new();
        far.read_to_string(&mut got).await.unwrap();
        got
    };
    let ((), got) = tokio::join!(handle_connection(&server, near), client);
    let end = got.find("\r\n\r\n").unwrap() + 4;
    assert_ok(&got[..end], &got.as_bytes()[end..], 2, true);
}

/// 仮想時間。送信で使ったタイマーの期限が、次の読み取りに残らない。
#[tokio::test(start_paused = true)]
async fn read_timeout_still_applies_after_a_slow_response() {
    async fn read_one(far: &mut tokio::io::DuplexStream) -> Vec<u8> {
        let mut got = Vec::new();
        while !got.ends_with(b"\r\n\r\nxx") {
            got.push(far.read_u8().await.unwrap());
        }
        got
    }
    let server = server(&App::default());
    let (near, mut far) = tokio::io::duplex(32);
    let client = async {
        // 100 秒は送信を待たせ、20 秒は読み取りを待たせる。
        for (send_after, read_after) in [(0, 100), (20, 0)] {
            tokio::time::sleep(Duration::from_secs(send_after)).await;
            far.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(read_after)).await;
            let got = String::from_utf8(read_one(&mut far).await).unwrap();
            let end = got.len() - 2;
            assert_ok(&got[..end], &got.as_bytes()[end..], 2, false);
        }
        let idle = tokio::time::Instant::now();
        assert_eq!(far.read(&mut [0u8; 1]).await.unwrap(), 0);
        idle.elapsed()
    };
    let ((), idle) = tokio::join!(handle_connection(&server, near), client);
    let limit = server.limits().read_timeout;
    assert!(
        idle >= limit - Duration::from_secs(1) && idle <= limit + Duration::from_millis(5),
        "{idle:?}"
    );
}

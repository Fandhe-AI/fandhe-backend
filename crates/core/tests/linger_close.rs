//! 本文を読み切らずにエラー応答を返すとき、応答が RST で失われないことの統合テスト（実 TCP）。
//!
//! 相手が本文を送り終える前に応答を返すため、読み捨てずに閉じると、送信の失敗か
//! `ECONNRESET` として現れる。

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fandhe_backend_core::Server;
use tokio::sync::oneshot;

const BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
/// 失敗したテストが止まらないための上限。期待する所要時間ではない。
const GUARD: Duration = Duration::from_secs(20);
/// 413 の到達を見るテストの読み捨て時間。遅い CI でも時間の上限に掛からない長さにする。
const AMPLE_LINGER: Duration = Duration::from_secs(15);
/// 停止の確認で 1 回の接続試行を待つ上限。
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

type Running = (
    SocketAddr,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<io::Result<()>>,
);

async fn start(server: Server) -> Running {
    let bound = server.bind("127.0.0.1:0").await.unwrap();
    let addr = bound.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(bound.run_until(async {
        let _ = stopped.await;
    }));
    (addr, stop, task)
}

/// 停止が新しい接続の拒否として見えるまで待つ。
///
/// 1 回の試行は [`PROBE_TIMEOUT`] で打ち切る。Windows では拒否された接続の失敗が返るまで約 2 秒かかり、
/// 試行を打ち切らないと grace の短いテストで要求の送信が grace の後になる。
/// 打ち切りは「接続が確立しなかった」として拒否と同じに数える。開いている loopback の待ち受けは数 ms で受け付けるため。
/// 待ち受けが開いたまま誤って抜けた場合は、続く要求が 503 にならず、呼び出し側の 503 の確認で落ちる。
async fn wait_until_refused(addr: SocketAddr) {
    let deadline = Instant::now() + GUARD;
    while matches!(
        tokio::time::timeout(PROBE_TIMEOUT, tokio::net::TcpStream::connect(addr)).await,
        Ok(Ok(_))
    ) {
        assert!(Instant::now() < deadline, "停止が見えない");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn connect(addr: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(GUARD)).unwrap();
    stream.set_write_timeout(Some(GUARD)).unwrap();
    stream
}

/// 上限を超える本文を持つ要求。`chunked` でなければ `Content-Length` を付ける。
fn oversized_request(chunked: bool) -> Vec<u8> {
    let mut out = b"POST / HTTP/1.1\r\nHost: x\r\n".to_vec();
    if chunked {
        out.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
        let chunk = vec![b'x'; 64 * 1024];
        for _ in 0..BODY_BYTES / chunk.len() {
            out.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
            out.extend_from_slice(&chunk);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
    } else {
        out.extend_from_slice(format!("Content-Length: {BODY_BYTES}\r\n\r\n").as_bytes());
        out.resize(out.len() + BODY_BYTES, b'x');
    }
    out
}

/// 全量を送り終えてから応答を読む。
fn send_all_then_read(addr: SocketAddr, request: &[u8]) -> io::Result<Vec<u8>> {
    let mut stream = connect(addr);
    stream.write_all(request)?;
    let mut out = Vec::new();
    stream.read_to_end(&mut out)?;
    Ok(out)
}

/// 送りながら読み、応答の EOF を見たら送信をやめる（前段の中継と同じ動き）。
fn send_while_reading(addr: SocketAddr, request: &[u8]) -> io::Result<Vec<u8>> {
    let mut stream = connect(addr);
    let mut reader = stream.try_clone()?;
    let answered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&answered);
    let read = std::thread::spawn(move || {
        let mut out = Vec::new();
        let result = reader.read_to_end(&mut out);
        seen.store(true, Ordering::SeqCst);
        result.map(|_| out)
    });
    let mut sent = Ok(());
    for piece in request.chunks(16 * 1024) {
        if answered.load(Ordering::SeqCst) {
            break;
        }
        sent = stream.write_all(piece);
        if sent.is_err() {
            break;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let out = read.join().unwrap()?;
    sent.map(|()| out)
}

fn assert_complete_413(label: &str, result: io::Result<Vec<u8>>) {
    let bytes = result.unwrap_or_else(|e| panic!("{label}: 応答の前に接続が切れた: {e}"));
    assert_empty_error(label, "413", bytes);
}

/// `Date` 以外のヘッダが決まった 2 つだけで、本文が空のエラー応答であることを確かめる。
fn assert_empty_error(label: &str, code: &str, bytes: Vec<u8>) {
    let text = String::from_utf8(bytes).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap();
    assert!(
        status.starts_with(&format!("HTTP/1.1 {code} ")),
        "{label}: {text:?}"
    );
    let (date, others): (Vec<_>, Vec<_>) = lines.partition(|line| line.starts_with("Date: "));
    assert_eq!(date.len(), 1, "{label}: {text:?}");
    assert_eq!(
        others,
        ["Content-Length: 0", "Connection: close"],
        "{label}: {text:?}"
    );
    assert_eq!(body, "", "{label}: {text:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_body_gets_the_complete_413_without_reset() {
    let server = Server::new()
        .max_body_bytes(MAX_BODY_BYTES)
        .linger_timeout(AMPLE_LINGER);
    let (addr, stop, task) = start(server).await;
    tokio::task::spawn_blocking(move || {
        for round in 0..5 {
            for chunked in [false, true] {
                let request = oversized_request(chunked);
                assert_complete_413(
                    &format!("送信後に読む chunked={chunked} round={round}"),
                    send_all_then_read(addr, &request),
                );
                assert_complete_413(
                    &format!("送りながら読む chunked={chunked} round={round}"),
                    send_while_reading(addr, &request),
                );
            }
        }
    })
    .await
    .unwrap();
    let _ = stop.send(());
    task.await.unwrap().unwrap();
}

/// per-core の経路も同じ後始末を通る。
#[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
#[test]
fn oversized_body_gets_the_complete_413_without_reset_on_per_core() {
    let workers = std::num::NonZeroUsize::new(2).unwrap();
    let bound = Server::new()
        .max_body_bytes(MAX_BODY_BYTES)
        .linger_timeout(AMPLE_LINGER)
        .bind_per_core(
            "127.0.0.1:0",
            fandhe_backend_core::per_core::PerCoreConfig::new().workers(workers),
        )
        .unwrap();
    let addr = bound.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let running = std::thread::spawn(move || {
        bound.run_until(async {
            let _ = stopped.await;
        })
    });
    for round in 0..4 {
        let request = oversized_request(round % 2 == 1);
        assert_complete_413(
            &format!("per-core round={round}"),
            send_all_then_read(addr, &request),
        );
    }
    let _ = stop.send(());
    running.join().unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peer_that_never_stops_sending_is_closed_at_the_time_limit() {
    let linger = Duration::from_millis(300);
    let server = Server::new()
        .max_body_bytes(MAX_BODY_BYTES)
        .linger_timeout(linger)
        .linger_max_bytes(usize::MAX);
    let (addr, stop, task) = start(server).await;
    let elapsed = tokio::task::spawn_blocking(move || {
        let mut stream = connect(addr);
        stream
            .write_all(b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1099511627776\r\n\r\n")
            .unwrap();
        let started = Instant::now();
        let piece = vec![b'x'; 16 * 1024];
        while started.elapsed() < GUARD && stream.write_all(&piece).is_ok() {}
        started.elapsed()
    })
    .await
    .unwrap();
    assert!(elapsed >= linger / 2, "読み捨てずに閉じた: {elapsed:?}");
    assert!(elapsed < GUARD / 2, "時間の上限で閉じない: {elapsed:?}");
    let _ = stop.send(());
    task.await.unwrap().unwrap();
}

/// keep-alive の接続で 1 往復し、応答全体を読み切って確かめる。
///
/// 本文は `Content-Length` の分だけ読み、接続は次の要求を待つ状態のまま返す。
fn round_trip_keep_alive(
    label: &str,
    stream: &mut TcpStream,
    code: &str,
    content_type: Option<&str>,
    body: &[u8],
) {
    stream.write_all(PLAIN_REQUEST).unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let mut lines = head.trim_end_matches("\r\n").split("\r\n");
    let status = lines.next().unwrap();
    assert!(
        status.starts_with(&format!("HTTP/1.1 {code} ")),
        "{label}: {head:?}"
    );
    let lines: Vec<_> = lines.collect();
    let header = |name: &str| {
        let prefix = format!("{name}: ").to_ascii_lowercase();
        let found: Vec<_> = lines
            .iter()
            .filter(|line| line.to_ascii_lowercase().starts_with(&prefix))
            .map(|line| &line[prefix.len()..])
            .collect();
        assert!(found.len() <= 1, "{label}: {name} が重複: {head:?}");
        found.first().copied()
    };
    assert_eq!(
        header("Content-Length"),
        Some(body.len().to_string().as_str()),
        "{label}: {head:?}"
    );
    assert_eq!(header("Content-Type"), content_type, "{label}: {head:?}");
    assert_eq!(header("Connection"), None, "{label}: {head:?}");
    let mut got = vec![0u8; body.len()];
    stream.read_exact(&mut got).unwrap();
    assert_eq!(got, body, "{label}: 本文");
}

/// 誤った要求を送り、応答の EOF まで読んだうえで接続を開いたままにする。
fn hold_after_error(addr: SocketAddr) -> TcpStream {
    let mut stream = connect(addr);
    stream.write_all(b"BROKEN\r\n\r\n").unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).unwrap();
    assert_empty_error("誤った要求", "400", out);
    stream
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_shutdown_waits_for_linger_only_within_the_grace_period() {
    let short = Duration::from_millis(300);
    let long = Duration::from_secs(15);
    for (linger, grace) in [(short, long), (long, short)] {
        let server = Server::new()
            .linger_timeout(linger)
            .shutdown_grace_period(grace)
            .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
        let (addr, stop, task) = start(server).await;
        let begun = Instant::now();
        let held = tokio::task::spawn_blocking(move || hold_after_error(addr))
            .await
            .unwrap();
        let started = Instant::now();
        let _ = stop.send(());
        task.await.unwrap().unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed < long / 2,
            "linger={linger:?} grace={grace:?}: {elapsed:?}"
        );
        assert!(
            begun.elapsed() >= short,
            "読み捨て中の接続を待たずに終わった: linger={linger:?} grace={grace:?}"
        );
        let _ = held.shutdown(Shutdown::Both);
    }
}

// ---- 正常応答で閉じるとき（未読の入力が残る接続）----

const RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// 1 本目の要求の後に続けるパイプラインの入力量。最初の read に収まらない大きさにする。
const PIPELINED_BYTES: usize = 2 * 1024 * 1024;

struct BigBody;

impl fandhe_backend_core::Handler for BigBody {
    fn handle(
        &self,
        _head: &fandhe_backend_http::request::RequestHead,
        _body: &[u8],
    ) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(
            fandhe_backend_http::response::Response::new(200, vec![b'r'; RESPONSE_BYTES]),
        ))
    }
}

/// 1 本目の要求の直後に、読まれない入力を続けて送り、応答を EOF まで読む。
/// `first` の後ろへ `PIPELINED_BYTES` の入力を付ける（相手は読み捨てられるまで書き続ける）。
fn pipeline_then_read(addr: SocketAddr, first: &[u8]) -> io::Result<Vec<u8>> {
    pipeline_on(connect(addr), first)
}

/// [`pipeline_then_read`] を、接続済みの `stream` で行う。
fn pipeline_on(mut stream: TcpStream, first: &[u8]) -> io::Result<Vec<u8>> {
    let mut writer = stream.try_clone()?;
    let mut input = first.to_vec();
    input.extend_from_slice(b"GET /next HTTP/1.1\r\nHost: x\r\nX-Pad: ");
    input.resize(input.len() + PIPELINED_BYTES, b'p');
    let send = std::thread::spawn(move || {
        let _ = writer.write_all(&input);
    });
    let mut out = Vec::new();
    let read = stream.read_to_end(&mut out);
    let _ = stream.shutdown(Shutdown::Both);
    send.join().unwrap();
    read.map(|_| out)
}

/// 応答全体（ステータス・ヘッダ・本文）を検証する。`Response::new` は `Content-Type` を付けない。
fn assert_complete_big_response(label: &str, result: io::Result<Vec<u8>>) {
    let bytes = result.unwrap_or_else(|e| panic!("{label}: 応答が途中で切れた: {e}"));
    assert_big_response_bytes(label, &bytes);
}

fn assert_big_response_bytes(label: &str, bytes: &[u8]) {
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("{label}: ヘッドが無い"));
    let head = std::str::from_utf8(&bytes[..split]).unwrap();
    let lower = head.to_ascii_lowercase();
    assert!(head.starts_with("HTTP/1.1 200 "), "{label}: {head:?}");
    assert!(head.contains("Connection: close"), "{label}: {head:?}");
    assert!(
        lower.contains(&format!("content-length: {RESPONSE_BYTES}\r\n"))
            || lower.ends_with(&format!("content-length: {RESPONSE_BYTES}")),
        "{label}: Content-Length: {head:?}"
    );
    assert!(!lower.contains("content-type:"), "{label}: {head:?}");
    assert!(
        bytes[split + 4..].iter().all(|&b| b == b'r') && bytes.len() - split - 4 == RESPONSE_BYTES,
        "{label}: 本文が一致しない（長さ {}）",
        bytes.len() - split - 4
    );
}

const CLOSE_REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
const PLAIN_REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_response_is_delivered_whole_when_closing_with_unread_input() {
    type Build = fn() -> Server;
    let cases: [(&str, Build, &[u8]); 3] = [
        ("Connection: close", || Server::new(), CLOSE_REQUEST),
        (
            "max_requests_per_connection",
            || Server::new().max_requests_per_connection(1),
            PLAIN_REQUEST,
        ),
        (
            "keep_alive(false)",
            || Server::new().keep_alive(false),
            PLAIN_REQUEST,
        ),
    ];
    for (label, build, request) in cases {
        let server = build().handler(BigBody).linger_timeout(AMPLE_LINGER);
        let (addr, stop, task) = start(server).await;
        tokio::task::spawn_blocking(move || {
            for round in 0..5 {
                assert_complete_big_response(
                    &format!("{label} round={round}"),
                    pipeline_then_read(addr, request),
                );
            }
        })
        .await
        .unwrap();
        let _ = stop.send(());
        task.await.unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_without_unread_input_does_not_wait_for_the_peer() {
    let server = Server::new().handler(BigBody).linger_timeout(AMPLE_LINGER);
    let (addr, stop, task) = start(server).await;
    let elapsed = tokio::task::spawn_blocking(move || {
        let mut stream = connect(addr);
        stream.write_all(CLOSE_REQUEST).unwrap();
        let started = Instant::now();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        assert_big_response_bytes("no unread", &out);
        started.elapsed()
    })
    .await
    .unwrap();
    assert!(
        elapsed < AMPLE_LINGER / 3,
        "待たずに閉じるはず: {elapsed:?}"
    );
    let _ = stop.send(());
    task.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unread_input_after_a_normal_response_is_drained_only_up_to_the_time_limit() {
    let linger = Duration::from_millis(300);
    let server = Server::new()
        .handler(BigBody)
        .linger_timeout(linger)
        .linger_max_bytes(usize::MAX);
    let (addr, stop, task) = start(server).await;
    let elapsed = tokio::task::spawn_blocking(move || {
        let mut stream = connect(addr);
        let mut reader = stream.try_clone().unwrap();
        // 応答は読み続ける（読まないとサーバーが応答の書き込みで止まる）。
        let drain = std::thread::spawn(move || io::copy(&mut reader, &mut io::sink()));
        let piece = vec![b'x'; 16 * 1024];
        // 応答を書き終える前に未読を届けるため、最初の入力は要求と 1 回で送る。分けて送ると、
        // 応答を一度に書き切れる環境（Windows）では、届く前に未読なしと判定されて閉じうる。
        stream.write_all(&[CLOSE_REQUEST, &piece].concat()).unwrap();
        let started = Instant::now();
        while started.elapsed() < GUARD && stream.write_all(&piece).is_ok() {}
        let elapsed = started.elapsed();
        let _ = stream.shutdown(Shutdown::Both);
        let _ = drain.join();
        elapsed
    })
    .await
    .unwrap();
    assert!(elapsed >= linger / 2, "読み捨てずに閉じた: {elapsed:?}");
    assert!(elapsed < GUARD / 2, "時間の上限で閉じない: {elapsed:?}");
    let _ = stop.send(());
    task.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_response_is_delivered_whole_when_shutdown_closes_the_connection() {
    let release = Arc::new(tokio::sync::Notify::new());
    let entered = Arc::new(tokio::sync::Notify::new());
    struct Gated(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);
    impl fandhe_backend_core::Handler for Gated {
        fn handle(
            &self,
            _head: &fandhe_backend_http::request::RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            let (entered, release) = (Arc::clone(&self.0), Arc::clone(&self.1));
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                fandhe_backend_http::response::Response::new(200, vec![b'r'; RESPONSE_BYTES])
            })
        }
    }
    let server = Server::new()
        .handler(Gated(Arc::clone(&entered), Arc::clone(&release)))
        .linger_timeout(AMPLE_LINGER);
    let (addr, stop, task) = start(server).await;
    let client = tokio::task::spawn_blocking(move || pipeline_then_read(addr, PLAIN_REQUEST));
    entered.notified().await;
    let _ = stop.send(());
    tokio::time::sleep(Duration::from_millis(200)).await;
    release.notify_one();
    assert_complete_big_response("shutdown", client.await.unwrap());
    task.await.unwrap().unwrap();
}

/// `Upgrade: x-test` の要求にだけ一致する。登録された Upgrade 型プラグインは無い。
///
/// `src/linger.rs` の単体試験の `XTestUpgrade` と趣旨は同じだが、あちらはヘッダの値を見ない。
/// 単体試験とは別のクレートになるため共有しない。
struct AnyUpgrade;
impl fandhe_backend_core::UpgradeHandler for AnyUpgrade {
    fn name(&self) -> &'static str {
        "x-test"
    }
    fn matches(&self, head: &fandhe_backend_http::request::RequestHead) -> bool {
        head.headers()
            .any(|(name, value)| name.eq_ignore_ascii_case("upgrade") && value == "x-test")
    }
}

const UPGRADE_REQUEST: &[u8] =
    b"GET /u HTTP/1.1\r\nHost: x\r\nUpgrade: x-test\r\nConnection: Upgrade\r\n\r\n";

/// 委譲先が無い Upgrade 要求（501）でも、未読の入力を残した相手に応答全体が届く。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upgrade_without_target_gets_the_complete_501_with_unread_input() {
    let server = Server::new()
        .upgrade_handler(AnyUpgrade)
        .linger_timeout(AMPLE_LINGER);
    let (addr, stop, task) = start(server).await;
    tokio::task::spawn_blocking(move || {
        for round in 0..5 {
            let bytes = pipeline_then_read(addr, UPGRADE_REQUEST)
                .unwrap_or_else(|e| panic!("round={round}: 応答の前に接続が切れた: {e}"));
            assert_empty_error(&format!("501 round={round}"), "501", bytes);
        }
    })
    .await
    .unwrap();
    let _ = stop.send(());
    task.await.unwrap().unwrap();
}

/// shutdown 後の Upgrade 要求（503）でも、未読の入力を残した相手に応答全体が届く。
///
/// shutdown 前に 1 往復して待ち状態にした keep-alive 接続へ、shutdown 後に Upgrade 要求を送る。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upgrade_after_shutdown_gets_the_complete_503_with_unread_input() {
    let server = Server::new()
        .upgrade_handler(AnyUpgrade)
        .linger_timeout(AMPLE_LINGER)
        .shutdown_grace_period(GUARD);
    let (addr, stop, task) = start(server).await;
    let streams = tokio::task::spawn_blocking(move || {
        (0..5)
            .map(|_| {
                let mut stream = connect(addr);
                round_trip_keep_alive("shutdown 前", &mut stream, "404", None, b"");
                stream
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap();
    let _ = stop.send(());
    wait_until_refused(addr).await;
    tokio::task::spawn_blocking(move || {
        for (round, stream) in streams.into_iter().enumerate() {
            let bytes = pipeline_on(stream, UPGRADE_REQUEST)
                .unwrap_or_else(|e| panic!("round={round}: 応答の前に接続が切れた: {e}"));
            assert_empty_error(&format!("503 round={round}"), "503", bytes);
        }
    })
    .await
    .unwrap();
    task.await.unwrap().unwrap();
}

/// shutdown 後の 503 の読み捨ては、`linger_timeout` が長くても grace で打ち切られ、`run_until` は grace の後に戻る。
///
/// grace は停止の確認（Windows で約 2 秒の実績）と 503 の受信に十分な長さにし、
/// 上限は grace と `AMPLE_LINGER` の中間に置く。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upgrade_after_shutdown_drain_ends_at_the_grace_period() {
    let grace = Duration::from_secs(6);
    let server = Server::new()
        .upgrade_handler(AnyUpgrade)
        .linger_timeout(AMPLE_LINGER)
        .shutdown_grace_period(grace)
        .diagnostics(|_: &fandhe_backend_core::DiagnosticEvent<'_>| {});
    let (addr, stop, task) = start(server).await;
    let stream = tokio::task::spawn_blocking(move || {
        let mut stream = connect(addr);
        round_trip_keep_alive("shutdown 前", &mut stream, "404", None, b"");
        stream
    })
    .await
    .unwrap();
    let started = Instant::now();
    let _ = stop.send(());
    wait_until_refused(addr).await;
    // 503 を EOF まで読んだ後も接続を開いたままにし、サーバを読み捨ての待ちに置く。
    let stream = tokio::task::spawn_blocking(move || {
        let mut stream = stream;
        let mut input = UPGRADE_REQUEST.to_vec();
        input.extend_from_slice(b"GET /next HTTP/1.1\r\n");
        stream.write_all(&input).unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        assert_empty_error("503", "503", out);
        // EOF が grace の前に届いたなら、サーバは grace の前に FIN を送って読み捨てに入っている。
        assert!(
            started.elapsed() < grace,
            "503 の EOF が grace の後に届いた"
        );
        stream
    })
    .await
    .unwrap();
    task.await.unwrap().unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed >= grace, "grace の前に戻った: {elapsed:?}");
    // 読み捨ての時間の上限は 503 の送信後に始まるため、`started` から `AMPLE_LINGER` より後になる。
    assert!(
        elapsed < (grace + AMPLE_LINGER) / 2,
        "grace で打ち切られない: {elapsed:?}"
    );
    let _ = stream.shutdown(Shutdown::Both);
}

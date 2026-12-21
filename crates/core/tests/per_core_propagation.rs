//! `unstable-per-core` で shutdown・rebind・WS 世代キャンセルが全ワーカへ届くことの統合テスト
//! （Linux、イシュー #1126）。
//!
//! 各テストは接続が 2 本以上のワーカ（スレッド名 `fandhe-per-core-w*`）へ載ったことを確かめてから、
//! 全体の上限・共通の grace 期限・all-or-nothing の rebind を検証する。時間の上限は CI の揺れを
//! 見込んで余裕を持たせる。

#![cfg(all(feature = "unstable-per-core", target_os = "linux"))]

use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::per_core::{PerCoreConfig, PerCoreRebindHandle};
use fandhe_backend_core::{DiagnosticEvent, Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::sync::oneshot;

/// ハンドラが観測した状態。
#[derive(Default)]
struct Probe {
    threads: Mutex<BTreeSet<String>>,
    /// `/hold`・`/stuck` に入った要求の数。
    entered: AtomicUsize,
    /// `/hold` を解放する。
    release: AtomicBool,
}

impl Probe {
    fn record_thread(&self) {
        if let Some(name) = std::thread::current().name() {
            self.threads.lock().unwrap().insert(name.to_owned());
        }
    }

    fn thread_names(&self) -> BTreeSet<String> {
        self.threads.lock().unwrap().clone()
    }

    fn clear_threads(&self) {
        self.threads.lock().unwrap().clear();
    }
}

/// `/hold` は `release` まで、`/stuck` は永久に応答しない。それ以外は即 200。
struct ProbeHandler(Arc<Probe>);

impl Handler for ProbeHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let probe = Arc::clone(&self.0);
        let path = head.path().to_owned();
        Box::pin(async move {
            probe.record_thread();
            match path.as_str() {
                "/hold" => {
                    probe.entered.fetch_add(1, Ordering::SeqCst);
                    while !probe.release.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                "/stuck" => {
                    probe.entered.fetch_add(1, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                }
                _ => {}
            }
            Response::new(200, b"ok".to_vec()).with_content_type("text/plain")
        })
    }
}

/// 診断イベントの件数。
#[derive(Default)]
struct Counts {
    shutdown_exceeded: AtomicUsize,
    rebind_exceeded: AtomicUsize,
}

fn server(probe: &Arc<Probe>, counts: &Arc<Counts>, grace: Duration) -> Server {
    let counts = Arc::clone(counts);
    Server::new()
        .handler(ProbeHandler(Arc::clone(probe)))
        .shutdown_grace_period(grace)
        .diagnostics(move |event: &DiagnosticEvent<'_>| match event {
            DiagnosticEvent::ShutdownGraceExceeded { .. } => {
                counts.shutdown_exceeded.fetch_add(1, Ordering::SeqCst);
            }
            DiagnosticEvent::RebindDrainGraceExceeded { .. } => {
                counts.rebind_exceeded.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        })
}

/// 動作中の per-core サーバ。
struct Running {
    addr: SocketAddr,
    rebind: PerCoreRebindHandle,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl Running {
    fn start(server: Server, workers: usize) -> Self {
        let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(workers).unwrap());
        let mut bound = server.bind_per_core("127.0.0.1:0", cfg).unwrap();
        let addr = bound.local_addr().unwrap();
        let rebind = bound.rebind_handle();
        let (stop, stop_rx) = oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            bound.run_until(async move {
                let _ = stop_rx.await;
            })
        });
        // `run_until` の開始（`rebind` の受付開始）を、応答が返ることで確かめる。
        get_ok(addr);
        Self {
            addr,
            rebind,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    /// shutdown を発火し、`run_until` が戻るまでの時間を返す。
    fn shutdown(&mut self) -> Duration {
        let started = Instant::now();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap().unwrap();
        }
        started.elapsed()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "条件が成立しない: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn send(addr: SocketAddr, path: &str) -> TcpStream {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    s
}

/// 応答の終端（EOF）まで読む。タイムアウトは `Err`。接続リセットは終端として扱う。
fn read_to_end_or_reset(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    match s.read_to_end(&mut out) {
        Ok(_) => Ok(out),
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => Ok(out),
        Err(e) => Err(e),
    }
}

/// ステータス行・Content-Type・Content-Length・ボディが `ProbeHandler` の応答と一致することを確かめる。
fn assert_ok(resp: &[u8]) {
    let text = String::from_utf8_lossy(resp);
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "応答: {text}");
    let (head, body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("ヘッダ終端がない: {text}"));
    let head = head.to_ascii_lowercase();
    assert!(
        head.contains("\r\ncontent-type: text/plain"),
        "応答: {text}"
    );
    assert!(head.contains("\r\ncontent-length: 2"), "応答: {text}");
    assert_eq!(body, "ok", "応答: {text}");
}

fn get_ok(addr: SocketAddr) {
    let mut s = send(addr, "/");
    assert_ok(&read_to_end_or_reset(&mut s).unwrap());
}

fn assert_spread(probe: &Probe) {
    let threads = probe.thread_names();
    assert!(
        threads.len() >= 2,
        "2 本以上のワーカへ載っていない: {threads:?}"
    );
    assert!(
        threads.iter().all(|n| n.starts_with("fandhe-per-core-w")),
        "{threads:?}"
    );
}

#[test]
fn max_connections_is_a_global_limit_across_workers() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let srv = server(&probe, &counts, Duration::from_secs(5)).max_connections(2);
    let mut running = Running::start(srv, 2);

    let held: Vec<TcpStream> = (0..2).map(|_| send(running.addr, "/hold")).collect();
    wait_until("2 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 2
    });
    assert_spread(&probe);

    // 3 本目は permit が空くまで受理されず、応答が返らない（ワーカ単位の上限なら通ってしまう）。
    let mut third = send(running.addr, "/");
    third
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let mut buf = [0u8; 16];
    let err = third
        .read(&mut buf)
        .expect_err("上限超過の接続が処理された");
    assert!(
        matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ),
        "{err:?}"
    );

    // 1 本を解放すると 3 本目が処理される。
    probe.release.store(true, Ordering::SeqCst);
    third
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    assert_ok(&read_to_end_or_reset(&mut third).unwrap());
    drop(held);
    running.shutdown();
}

#[test]
fn shutdown_force_closes_every_worker_within_one_grace() {
    let grace = Duration::from_millis(200);
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, grace), 2);

    let mut clients: Vec<TcpStream> = (0..4).map(|_| send(running.addr, "/stuck")).collect();
    wait_until("4 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 4
    });
    assert_spread(&probe);

    let elapsed = running.shutdown();
    // 全ワーカで共通の 1 つの期限（ワーカ数倍にならない）。
    assert!(elapsed < Duration::from_secs(2), "elapsed={elapsed:?}");
    for c in &mut clients {
        let resp = read_to_end_or_reset(c).expect("全クライアントが有界時間内に EOF になる");
        assert!(resp.is_empty(), "応答が返らないまま閉じられる");
    }
    assert_eq!(counts.shutdown_exceeded.load(Ordering::SeqCst), 1);
}

#[test]
fn rebind_switches_all_workers_to_the_new_address() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, Duration::from_secs(5)), 2);
    let old_addr = running.addr;

    let new_addr = running.rebind.rebind("127.0.0.1:0").unwrap();
    assert_ne!(new_addr, old_addr);
    probe.clear_threads();
    let mut conns: Vec<TcpStream> = (0..8).map(|_| send(new_addr, "/hold")).collect();
    wait_until("8 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 8
    });
    assert_spread(&probe);
    probe.release.store(true, Ordering::SeqCst);
    for c in &mut conns {
        assert_ok(&read_to_end_or_reset(c).unwrap());
    }
    // 旧 listener は閉じている。
    assert!(TcpStream::connect_timeout(&old_addr, Duration::from_secs(2)).is_err());
    running.shutdown();
}

#[test]
fn rebind_bind_failure_leaves_old_listener_and_in_flight_untouched() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, Duration::from_secs(5)), 2);

    let mut in_flight = send(running.addr, "/hold");
    wait_until("1 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 1
    });

    // 使用中のポートへの rebind は失敗する。
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let err = running
        .rebind
        .rebind(occupied.local_addr().unwrap())
        .expect_err("使用中のポートへの rebind は失敗する");
    assert_eq!(err.kind(), io::ErrorKind::AddrInUse, "{err:?}");

    // 旧アドレスは全ワーカで処理を続け、in-flight も完走する。
    probe.clear_threads();
    let mut conns: Vec<TcpStream> = (0..8).map(|_| send(running.addr, "/")).collect();
    for c in &mut conns {
        assert_ok(&read_to_end_or_reset(c).unwrap());
    }
    probe.release.store(true, Ordering::SeqCst);
    assert_ok(&read_to_end_or_reset(&mut in_flight).unwrap());
    assert_eq!(counts.rebind_exceeded.load(Ordering::SeqCst), 0);
    running.shutdown();
}

#[test]
fn rebind_drain_over_grace_force_closes_old_generation_once() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, Duration::from_millis(200)), 2);

    let mut old: Vec<TcpStream> = (0..4).map(|_| send(running.addr, "/stuck")).collect();
    wait_until("4 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 4
    });
    assert_spread(&probe);

    let new_addr = running.rebind.rebind("127.0.0.1:0").unwrap();
    for c in &mut old {
        let resp = read_to_end_or_reset(c).expect("旧世代は有界時間内に強制クローズされる");
        assert!(resp.is_empty());
    }
    wait_until("RebindDrainGraceExceeded", || {
        counts.rebind_exceeded.load(Ordering::SeqCst) >= 1
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(counts.rebind_exceeded.load(Ordering::SeqCst), 1);
    get_ok(new_addr);
    running.shutdown();
    assert_eq!(counts.shutdown_exceeded.load(Ordering::SeqCst), 0);
}

#[test]
fn rebind_fails_without_panic_inside_runtime_and_after_shutdown() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, Duration::from_secs(1)), 2);

    let rebind = running.rebind.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let inside = rt.block_on(async move { rebind.rebind("127.0.0.1:0") });
    assert!(inside.is_err());

    running.shutdown();
    assert!(running.rebind.rebind("127.0.0.1:0").is_err());
}

/// `run_until` を呼ぶ前の `rebind` は、待たずに `Err` を返す。
#[test]
fn rebind_before_run_until_fails_fast() {
    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(1).unwrap());
    let mut bound = Server::new().bind_per_core("127.0.0.1:0", cfg).unwrap();
    let rebind = bound.rebind_handle();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(rebind.rebind("127.0.0.1:0"));
    });
    let result = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("開始前の rebind は待ち続けない");
    assert!(result.is_err());
}

#[test]
fn single_worker_per_core_shuts_down_and_rebinds() {
    let probe = Arc::new(Probe::default());
    let counts = Arc::new(Counts::default());
    let mut running = Running::start(server(&probe, &counts, Duration::from_millis(200)), 1);

    let new_addr = running.rebind.rebind("127.0.0.1:0").unwrap();
    get_ok(new_addr);
    let mut stuck = send(new_addr, "/stuck");
    wait_until("1 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 1
    });
    let elapsed = running.shutdown();
    assert!(elapsed < Duration::from_secs(2), "elapsed={elapsed:?}");
    assert!(read_to_end_or_reset(&mut stuck).unwrap().is_empty());
    assert_eq!(counts.shutdown_exceeded.load(Ordering::SeqCst), 1);
}

#[cfg(feature = "websocket")]
mod websocket {
    use super::*;
    use fandhe_backend_core::extension::{
        GateContext, GateOutcome, RequestExtensions, RequestGate,
    };
    use fandhe_backend_plugin_websocket::WebSocketConfig;

    const HANDSHAKE: &[u8] = b"GET /ws HTTP/1.1\r\n\
        Host: example.com\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
        Sec-WebSocket-Version: 13\r\n\
        \r\n";

    /// ゲートを評価したスレッド名を記録して通す（接続がどのワーカに載ったかの観測用）。
    struct ThreadGate(Arc<Probe>);

    impl RequestGate for ThreadGate {
        fn name(&self) -> &'static str {
            "thread-gate"
        }

        fn check(
            &self,
            _head: &RequestHead,
            _ctx: &GateContext,
            _extensions: &mut RequestExtensions,
        ) -> GateOutcome {
            self.0.record_thread();
            GateOutcome::Allow
        }
    }

    fn ws_server(probe: &Arc<Probe>, counts: &Arc<Counts>, grace: Duration) -> Server {
        server(probe, counts, grace)
            .websocket(WebSocketConfig::default())
            .gate(ThreadGate(Arc::clone(probe)))
    }

    fn open_session(addr: SocketAddr) -> TcpStream {
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(HANDSHAKE).unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(
            head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "{head}"
        );
        s
    }

    /// Close フレームを読み、コードが 1001 であることを確かめる。
    fn expect_close_1001(s: &mut TcpStream) {
        let mut header = [0u8; 2];
        s.read_exact(&mut header)
            .expect("Close フレームが有界時間内に届く");
        assert_eq!(header[0] & 0x0f, 0x8, "opcode は Close のはず: {header:?}");
        let len = usize::from(header[1] & 0x7f);
        assert!(len >= 2);
        let mut payload = vec![0u8; len];
        s.read_exact(&mut payload).unwrap();
        assert_eq!(u16::from_be_bytes([payload[0], payload[1]]), 1001);
    }

    #[test]
    fn final_shutdown_cancels_websocket_sessions_on_every_worker() {
        let grace = Duration::from_secs(10);
        let probe = Arc::new(Probe::default());
        let counts = Arc::new(Counts::default());
        let mut running = Running::start(ws_server(&probe, &counts, grace), 2);

        let mut sessions: Vec<TcpStream> = (0..4).map(|_| open_session(running.addr)).collect();
        assert_spread(&probe);

        let started = Instant::now();
        let stop = running.stop.take().unwrap();
        let _ = stop.send(());
        for s in &mut sessions {
            expect_close_1001(s);
        }
        drop(sessions);
        let thread = running.thread.take().unwrap();
        thread.join().unwrap().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "grace を待たずに戻る"
        );
        assert_eq!(counts.shutdown_exceeded.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn rebind_cancels_old_generation_websocket_sessions_on_every_worker() {
        let probe = Arc::new(Probe::default());
        let counts = Arc::new(Counts::default());
        let mut running = Running::start(ws_server(&probe, &counts, Duration::from_secs(10)), 2);

        let mut sessions: Vec<TcpStream> = (0..4).map(|_| open_session(running.addr)).collect();
        assert_spread(&probe);

        let new_addr = running.rebind.rebind("127.0.0.1:0").unwrap();
        for s in &mut sessions {
            expect_close_1001(s);
        }
        drop(sessions);
        get_ok(new_addr);
        running.shutdown();
    }
}

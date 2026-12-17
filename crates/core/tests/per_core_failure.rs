//! `unstable-per-core` の障害契約・遅延検知・統計（イシュー #1127）の統合テスト（Linux）。

#![cfg(all(feature = "unstable-per-core", target_os = "linux"))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::per_core::PerCoreConfig;
use fandhe_backend_core::{DiagnosticEvent, Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::sync::oneshot;

/// `/panic` は panic、`/block` は 400ms ワーカを塞ぐ、`/busy` は 300ms 計算する。
/// 他は実行スレッド名を本文に返す。`/block` の実行スレッド名は `blocked` へ記録する。
struct TestHandler {
    blocked: Arc<Mutex<Vec<String>>>,
}

impl Handler for TestHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let name = std::thread::current().name().unwrap_or("?").to_owned();
        match head.path() {
            "/panic" => panic!("試験用のハンドラ panic"),
            "/block" => {
                self.blocked.lock().unwrap().push(name.clone());
                std::thread::sleep(Duration::from_millis(800));
            }
            "/busy" => {
                let end = Instant::now() + Duration::from_millis(300);
                while Instant::now() < end {
                    std::hint::spin_loop();
                }
            }
            _ => {}
        }
        Box::pin(std::future::ready(
            Response::new(200, name.into_bytes()).with_content_type("text/plain"),
        ))
    }
}

type Events = Arc<Mutex<Vec<String>>>;
type Lags = Arc<Mutex<Vec<(usize, Duration, Duration)>>>;

struct Harness {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    thread: std::thread::JoinHandle<std::io::Result<()>>,
    stats: fandhe_backend_core::per_core::PerCoreStatsHandle,
    blocked: Arc<Mutex<Vec<String>>>,
    stopped: Events,
    lags: Lags,
}

fn start(config: PerCoreConfig) -> Harness {
    let blocked: Arc<Mutex<Vec<String>>> = Arc::default();
    let stopped: Events = Arc::default();
    let lags: Lags = Arc::default();
    let (s, l) = (Arc::clone(&stopped), Arc::clone(&lags));
    let bound = Server::new()
        .handler(TestHandler {
            blocked: Arc::clone(&blocked),
        })
        .shutdown_grace_period(Duration::from_secs(5))
        .diagnostics(move |event: &DiagnosticEvent<'_>| match event {
            DiagnosticEvent::PerCoreWorkerStopped { worker } => {
                s.lock().unwrap().push(format!("stopped-{worker}"));
            }
            DiagnosticEvent::PerCoreWorkerLoopLag {
                worker,
                lag,
                threshold,
            } => l.lock().unwrap().push((*worker, *lag, *threshold)),
            _ => {}
        })
        .bind_per_core("127.0.0.1:0", config)
        .unwrap();
    let addr = bound.local_addr().unwrap();
    let stats = bound.stats_handle();
    let (stop, stop_rx) = oneshot::channel::<()>();
    let thread = std::thread::spawn(move || {
        bound.run_until(async move {
            let _ = stop_rx.await;
        })
    });
    Harness {
        addr,
        stop,
        thread,
        stats,
        blocked,
        stopped,
        lags,
    }
}

fn two_workers() -> PerCoreConfig {
    PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap())
}

fn connect(addr: SocketAddr) -> TcpStream {
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// keep-alive 接続で 1 往復し、本文を返す。
fn roundtrip(s: &mut TcpStream, path: &str) -> String {
    write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        assert_eq!(s.read(&mut byte).unwrap(), 1, "応答が途中で閉じた");
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert!(head.contains("content-type: text/plain"), "{head}");
    let len: usize = head
        .split("content-length: ")
        .nth(1)
        .and_then(|r| r.split("\r\n").next())
        .unwrap()
        .parse()
        .unwrap();
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).unwrap();
    let body = String::from_utf8(body).unwrap();
    body
}

fn worker_id(thread_name: &str) -> usize {
    thread_name
        .strip_prefix("fandhe-per-core-w")
        .unwrap()
        .parse()
        .unwrap()
}

impl Harness {
    fn shutdown(self) -> std::io::Result<()> {
        self.stop.send(()).unwrap();
        self.thread.join().unwrap()
    }
}

#[test]
fn handler_panic_is_isolated_to_its_connection() {
    let h = start(two_workers());
    let mut a = connect(h.addr);
    let mut b = connect(h.addr);
    let (name_a, name_b) = (roundtrip(&mut a, "/who"), roundtrip(&mut b, "/who"));
    assert_ne!(name_a, name_b, "2 接続が別ワーカへ配られていない");

    // panic した接続は閉じる。それ以外へは影響しない。
    for _ in 0..4 {
        let mut p = connect(h.addr);
        write!(p, "GET /panic HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut sink = Vec::new();
        let _ = p.read_to_end(&mut sink);
        assert!(sink.is_empty(), "panic した接続に応答が返った");
    }

    assert_eq!(roundtrip(&mut a, "/who"), name_a);
    assert_eq!(roundtrip(&mut b, "/who"), name_b);
    let mut fresh = connect(h.addr);
    assert!(roundtrip(&mut fresh, "/who").starts_with("fandhe-per-core-w"));

    assert!(h.stopped.lock().unwrap().is_empty());
    let stopped = Arc::clone(&h.stopped);
    drop((a, b, fresh));
    h.shutdown().unwrap();
    assert!(stopped.lock().unwrap().is_empty());
}

#[test]
fn blocked_worker_reports_loop_lag_with_its_id() {
    let h = start(two_workers().loop_lag_threshold(Duration::from_millis(200)));
    let mut s = connect(h.addr);
    roundtrip(&mut s, "/block");
    // 回復後にワーカが動いていることも確かめる。
    roundtrip(&mut s, "/who");
    let blocked = h.blocked.lock().unwrap().clone();
    assert_eq!(blocked.len(), 1);
    let id = worker_id(&blocked[0]);
    let lags = h.lags.lock().unwrap().clone();
    assert!(!lags.is_empty(), "遅延が診断に流れていない");
    for (worker, lag, threshold) in &lags {
        assert_eq!(*worker, id, "塞がれていないワーカの遅延が通知された");
        assert!(lag >= threshold);
        assert_eq!(*threshold, Duration::from_millis(200));
    }
    // エッジトリガ: 1 回の塞がりにつき 1 回だけ。
    assert_eq!(lags.len(), 1);
    // 塞がっていた間も統計の poll_lag に現れる（最大値が残る）。
    let max = h.stats.snapshot().workers()[id].max_poll_lag;
    assert!(max >= Duration::from_millis(200), "{max:?}");
    drop(s);
    h.shutdown().unwrap();
}

#[test]
fn stats_report_connections_busy_and_imbalance() {
    let h = start(two_workers());
    let mut conns: Vec<TcpStream> = (0..4).map(|_| connect(h.addr)).collect();
    for c in &mut conns {
        roundtrip(c, "/who");
    }
    let snap = h.stats.snapshot();
    assert_eq!(snap.workers().len(), 2);
    assert_eq!(snap.workers()[0].worker, 0);
    assert_eq!(
        snap.workers().iter().map(|w| w.connections).sum::<usize>(),
        4
    );
    assert_eq!(snap.connection_imbalance(), Some(1.0));
    let text = snap.to_string();
    assert!(text.contains("connection_imbalance=1.000"), "{text}");

    // 1 つのワーカへ計算を寄せ、1 秒の窓を 1 つ以上完了させる。
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(2500) {
        roundtrip(&mut conns[0], "/busy");
    }
    let snap = h.stats.snapshot();
    #[cfg(target_has_atomic = "64")]
    {
        let busiest = snap
            .workers()
            .iter()
            .filter_map(|w| w.busy_ratio)
            .fold(0.0_f64, f64::max);
        assert!(busiest > 0.1, "busy 率が計測されていない: {snap}");
        assert!(snap.busy_imbalance().is_some_and(|r| r > 1.0), "{snap}");
    }
    #[cfg(not(target_has_atomic = "64"))]
    assert!(snap.workers().iter().all(|w| w.busy_ratio.is_none()));
    drop(conns);
    h.shutdown().unwrap();
}

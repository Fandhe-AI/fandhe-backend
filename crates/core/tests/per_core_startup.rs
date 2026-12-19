//! `unstable-per-core` の N ワーカ起動（Linux）の統合テスト（イシュー #1125）。

#![cfg(all(feature = "unstable-per-core", target_os = "linux"))]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroUsize;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::per_core::{
    MAX_BLOCKING_THREADS_PER_WORKER, PerCoreConfig, WorkerCountSource,
};
use fandhe_backend_core::{DiagnosticEvent, Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::sync::oneshot;

const BODY: &[u8] = b"hello-1125";

struct FixedHandler;
impl Handler for FixedHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(
            Response::new(200, BODY.to_vec()).with_content_type("text/plain"),
        ))
    }
}

/// 実行スレッド名（`fandhe-per-core-w{id}`）を記録するハンドラ。
struct RecordingHandler(Arc<Mutex<BTreeSet<String>>>);
impl Handler for RecordingHandler {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        if let Some(name) = std::thread::current().name() {
            self.0.lock().unwrap().insert(name.to_owned());
        }
        FixedHandler.handle(head, body)
    }
}

type Resolved = Arc<Mutex<Vec<(usize, WorkerCountSource)>>>;

fn server_with_sink(resolved: &Resolved) -> Server {
    let sink = Arc::clone(resolved);
    Server::new()
        .handler(FixedHandler)
        .diagnostics(move |event: &DiagnosticEvent<'_>| {
            if let DiagnosticEvent::PerCoreWorkersResolved { count } = event {
                sink.lock()
                    .unwrap()
                    .push((count.workers.get(), count.source));
            }
        })
}

fn get_once(addr: SocketAddr) -> Vec<u8> {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    out
}

/// ステータス行・Content-Type・Content-Length・本文を検証する。
fn assert_full_response(resp: &[u8]) {
    let text = String::from_utf8_lossy(resp);
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "応答: {text}");
    let lower = text.to_ascii_lowercase();
    assert!(
        lower.contains("\r\ncontent-type: text/plain"),
        "応答: {text}"
    );
    let len = format!("\r\ncontent-length: {}\r\n", BODY.len());
    assert!(lower.contains(&len), "応答: {text}");
    let sep = text.find("\r\n\r\n").expect("ヘッダ終端がない");
    assert_eq!(&resp[sep + 4..], BODY, "本文が一致しない: {text}");
}

#[test]
fn override_two_workers_serves_connections_and_shuts_down() {
    let resolved: Resolved = Arc::default();
    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap());
    let seen_threads: Arc<Mutex<BTreeSet<String>>> = Arc::default();
    let bound = server_with_sink(&resolved)
        .handler(RecordingHandler(Arc::clone(&seen_threads)))
        .bind_per_core("127.0.0.1:0", cfg)
        .unwrap();
    let addr = bound.local_addr().unwrap();
    assert_eq!(bound.worker_count().workers.get(), 2);

    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let server_thread = std::thread::spawn(move || {
        bound.run_until(async move {
            let _ = stop_rx.await;
        })
    });

    // 先に全接続を張ってから要求を流し、least-conn で複数ワーカへ配られるようにする。
    let mut conns: Vec<TcpStream> = (0..8)
        .map(|_| TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap())
        .collect();
    for s in &mut conns {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
    }
    for s in &mut conns {
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).unwrap();
        assert_full_response(&resp);
    }
    for _ in 0..8 {
        assert_full_response(&get_once(addr));
    }
    let threads = seen_threads.lock().unwrap().clone();
    assert!(
        threads.len() >= 2,
        "接続が 2 本以上のワーカへ配られていない: {threads:?}"
    );
    assert!(
        threads.iter().all(|n| n.starts_with("fandhe-per-core-w")),
        "{threads:?}"
    );

    let started = Instant::now();
    stop_tx.send(()).unwrap();
    server_thread.join().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));

    let seen = resolved.lock().unwrap().clone();
    assert_eq!(seen, vec![(2, WorkerCountSource::Override)]);
}

#[test]
fn auto_mode_matches_available_parallelism() {
    let resolved: Resolved = Arc::default();
    let bound = server_with_sink(&resolved)
        .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
        .unwrap();
    let expected = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let count = bound.worker_count();
    assert_eq!(count.source, WorkerCountSource::Auto);
    assert_eq!(count.workers.get(), expected.min(1024));
}

#[test]
fn bind_per_core_inside_runtime_returns_err_without_panic() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result =
        rt.block_on(async { Server::new().bind_per_core("127.0.0.1:0", PerCoreConfig::new()) });
    assert!(result.is_err());
}

#[test]
fn run_until_inside_runtime_returns_err_without_panic() {
    let server = Server::new()
        .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
        .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = rt.block_on(async move { server.run_until(async {}) });
    assert!(result.is_err());
}

#[test]
fn override_above_max_is_invalid_input() {
    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(1025).unwrap());
    let err = Server::new()
        .bind_per_core("127.0.0.1:0", cfg)
        .err()
        .unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
}

/// blocking プール上限の超過は `InvalidInput`、上限ちょうどは通る。
#[test]
fn max_blocking_threads_above_max_is_invalid_input() {
    let bind = |n: usize| {
        let cfg = PerCoreConfig::new()
            .workers(NonZeroUsize::new(1).unwrap())
            .max_blocking_threads_per_worker(NonZeroUsize::new(n).unwrap());
        Server::new().bind_per_core("127.0.0.1:0", cfg)
    };
    let err = bind(MAX_BLOCKING_THREADS_PER_WORKER + 1).err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(bind(MAX_BLOCKING_THREADS_PER_WORKER).is_ok());
}

/// blocking タスクの（実行中の数, 最大値）。
type Gauge = Arc<(Mutex<(usize, usize)>, Condvar)>;

/// `limit` より多い blocking タスクを投げ、同時実行数を `Gauge` に記録するハンドラ。
struct BlockingHandler {
    limit: usize,
    gauge: Gauge,
}

impl Handler for BlockingHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let limit = self.limit;
        let gauge = Arc::clone(&self.gauge);
        Box::pin(async move {
            let tasks: Vec<_> = (0..limit * 2 + 1)
                .map(|_| {
                    let gauge = Arc::clone(&gauge);
                    tokio::task::spawn_blocking(move || {
                        let (lock, cvar) = &*gauge;
                        let mut g = lock.lock().unwrap();
                        g.0 += 1;
                        g.1 = g.1.max(g.0);
                        cvar.notify_all();
                        // 上限まで同時に走るのを待ち（期限つき）、超過分が現れる間を少し置く。
                        let (g, _) = cvar
                            .wait_timeout_while(g, Duration::from_secs(5), |g| g.1 < limit)
                            .unwrap();
                        drop(g);
                        std::thread::sleep(Duration::from_millis(50));
                        lock.lock().unwrap().0 -= 1;
                    })
                })
                .collect();
            for t in tasks {
                t.await.unwrap();
            }
            Response::new(200, BODY.to_vec()).with_content_type("text/plain")
        })
    }
}

/// 設定した上限が、ワーカの blocking プールの同時実行数になる（既定の 2 と違う値で確かめる）。
#[test]
fn max_blocking_threads_limits_concurrent_blocking_tasks() {
    for limit in [1, 3] {
        let gauge = Gauge::default();
        let cfg = PerCoreConfig::new()
            .workers(NonZeroUsize::new(1).unwrap())
            .max_blocking_threads_per_worker(NonZeroUsize::new(limit).unwrap());
        let bound = Server::new()
            .handler(BlockingHandler {
                limit,
                gauge: Arc::clone(&gauge),
            })
            .bind_per_core("127.0.0.1:0", cfg)
            .unwrap();
        let addr = bound.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let server_thread = std::thread::spawn(move || {
            bound.run_until(async move {
                let _ = stop_rx.await;
            })
        });
        assert_full_response(&get_once(addr));
        stop_tx.send(()).unwrap();
        server_thread.join().unwrap().unwrap();
        assert_eq!(gauge.0.lock().unwrap().1, limit, "上限 {limit}");
    }
}

/// ループ遅延閾値の範囲外（50ms 未満・60s 超）は `InvalidInput`、境界値は通る。
#[test]
fn loop_lag_threshold_out_of_range_is_invalid_input() {
    for threshold in [Duration::from_millis(49), Duration::from_secs(61)] {
        let cfg = PerCoreConfig::new()
            .workers(NonZeroUsize::new(1).unwrap())
            .loop_lag_threshold(threshold);
        let err = Server::new()
            .bind_per_core("127.0.0.1:0", cfg)
            .err()
            .unwrap();
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::InvalidInput,
            "{threshold:?}"
        );
    }
}

#[test]
fn loop_lag_threshold_boundaries_are_accepted() {
    for threshold in [Duration::from_millis(50), Duration::from_secs(60)] {
        let cfg = PerCoreConfig::new()
            .workers(NonZeroUsize::new(1).unwrap())
            .loop_lag_threshold(threshold);
        assert!(
            Server::new().bind_per_core("127.0.0.1:0", cfg).is_ok(),
            "{threshold:?}"
        );
    }
}

#[test]
fn stalled_connection_is_force_closed_within_grace() {
    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap());
    let bound = Server::new()
        .handler(FixedHandler)
        .shutdown_grace_period(Duration::from_millis(200))
        .bind_per_core("127.0.0.1:0", cfg)
        .unwrap();
    let addr = bound.local_addr().unwrap();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let server_thread = std::thread::spawn(move || {
        bound.run_until(async move {
            let _ = stop_rx.await;
        })
    });

    // リクエストを完結させない接続を張り、ワーカに接続が載るまで待つ。
    let mut stalled = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    stalled.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(100));

    let started = Instant::now();
    stop_tx.send(()).unwrap();
    server_thread.join().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn dropping_unrun_server_inside_runtime_does_not_panic() {
    let bound = Server::new()
        .handler(FixedHandler)
        .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
        .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async move {
        drop(bound);
    });
}

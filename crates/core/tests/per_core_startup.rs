//! `unstable-per-core` の N ワーカ起動（Linux）の統合テスト（イシュー #1125）。

#![cfg(all(feature = "unstable-per-core", target_os = "linux"))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::per_core::{PerCoreConfig, WorkerCountSource};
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

#[test]
fn override_two_workers_serves_connections_and_shuts_down() {
    let resolved: Resolved = Arc::default();
    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap());
    let bound = server_with_sink(&resolved)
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

    for _ in 0..16 {
        let resp = get_once(addr);
        let text = String::from_utf8_lossy(&resp);
        assert!(text.starts_with("HTTP/1.1 200"), "応答: {text}");
        assert!(resp.ends_with(BODY), "本文が一致しない: {text}");
    }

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

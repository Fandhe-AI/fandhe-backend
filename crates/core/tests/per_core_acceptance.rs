//! `unstable-per-core` の受入テスト（イシュー #1128、Linux）。
//!
//! 計画 v4 の AC12 と AC-L3-3/4/5/7 のうち CI で検証できる部分を持つ。専有機が要る計測
//! （負荷下の p99・実 SIGTERM・rolling restart）は `benches/per-core-acceptance.sh`、対応表は
//! `docs/acceptance/per-core-l3.md`。時間の上限は CI の揺れを見込んで余裕を持たせる。

#![cfg(all(feature = "unstable-per-core", target_os = "linux"))]

use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroUsize;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fandhe_backend_core::per_core::{PerCoreConfig, WorkerCountSource};
use fandhe_backend_core::{DiagnosticEvent, Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::sync::oneshot;

const FIXED: &[u8] = b"fixed-1128";
const THREAD_PREFIX: &str = "fandhe-per-core-w";

/// 試験用ハンドラの共有状態。
#[derive(Default)]
struct Probe {
    threads: Mutex<BTreeSet<String>>,
    /// `/hold`・`/sleep` に入った要求の数。
    entered: AtomicUsize,
    release: AtomicBool,
}

/// `/hold` は release まで待つ。`/sleep` は非同期に 300ms 待つ。`/block` は 800ms ワーカを
/// 塞ぐ。`/fixed` は固定本文。それ以外は実行スレッド名を返す。
struct TestHandler(Arc<Probe>);

impl Handler for TestHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let name = std::thread::current().name().unwrap_or("?").to_owned();
        let probe = Arc::clone(&self.0);
        let path = head.path().to_owned();
        if path == "/block" {
            std::thread::sleep(Duration::from_millis(800));
        }
        Box::pin(async move {
            probe.threads.lock().unwrap().insert(name.clone());
            match path.as_str() {
                "/hold" => {
                    probe.entered.fetch_add(1, Ordering::SeqCst);
                    while !probe.release.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                "/sleep" => {
                    probe.entered.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                "/fixed" => {
                    return Response::new(200, FIXED.to_vec()).with_content_type("text/plain");
                }
                _ => {}
            }
            Response::new(200, name.into_bytes()).with_content_type("text/plain")
        })
    }
}

/// 起動した per-core / 既定経路のサーバ。
struct Running {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl Running {
    fn per_core(server: Server, workers: usize) -> Self {
        let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(workers).unwrap());
        Self::per_core_at(server, cfg, "127.0.0.1:0")
    }

    fn per_core_at(server: Server, cfg: PerCoreConfig, addr: &str) -> Self {
        let bound = server.bind_per_core(addr, cfg).unwrap();
        let addr = bound.local_addr().unwrap();
        let (stop, rx) = oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            bound.run_until(async move {
                let _ = rx.await;
            })
        });
        Self {
            addr,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    /// 既定経路（tokio multi-thread ランタイム上の `Server::bind`）。
    fn default_path(server: Server, addr: &str) -> Self {
        let addr = addr.to_owned();
        let (stop, rx) = oneshot::channel::<()>();
        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            rt.block_on(async move {
                let bound = server.bind(addr.as_str()).await?;
                addr_tx.send(bound.local_addr()?).unwrap();
                bound
                    .run_until(async move {
                        let _ = rx.await;
                    })
                    .await
            })
        });
        let addr = addr_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        Self {
            addr,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap().unwrap();
        }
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

fn server(probe: &Arc<Probe>) -> Server {
    Server::new()
        .handler(TestHandler(Arc::clone(probe)))
        .shutdown_grace_period(Duration::from_secs(5))
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "条件が成立しない: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn connect(addr: SocketAddr) -> TcpStream {
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// 要求を書く。`close` なら `Connection: close` を付ける。
fn send_request(s: &mut TcpStream, path: &str, close: bool) {
    let conn = if close { "Connection: close\r\n" } else { "" };
    write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n{conn}\r\n").unwrap();
}

/// keep-alive 接続で 1 往復して本文を返す。
fn roundtrip(s: &mut TcpStream, path: &str) -> String {
    send_request(s, path, false);
    read_response(s)
}

fn read_response(s: &mut TcpStream) -> String {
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
    String::from_utf8(body).unwrap()
}

fn worker_id(name: &str) -> usize {
    name.strip_prefix(THREAD_PREFIX).unwrap().parse().unwrap()
}

/// 全体上限 3 のとき、ワーカが 4 つあっても 4 本目は処理されない（ワーカ単位の上限なら通る）。
#[test]
fn ac12_max_connections_is_global_with_four_workers() {
    let probe = Arc::new(Probe::default());
    let mut running = Running::per_core(server(&probe).max_connections(3), 4);

    let mut held: Vec<TcpStream> = (0..3)
        .map(|_| {
            let mut s = connect(running.addr);
            send_request(&mut s, "/hold", true);
            s
        })
        .collect();
    wait_until("3 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 3
    });
    let spread = probe.threads.lock().unwrap().len();
    assert!(spread >= 2, "2 本以上のワーカへ載っていない: {spread}");

    let mut fourth = connect(running.addr);
    send_request(&mut fourth, "/who", true);
    fourth
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let err = fourth
        .read(&mut [0u8; 16])
        .expect_err("上限超過の接続が処理された");
    assert!(
        matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ),
        "{err:?}"
    );

    probe.release.store(true, Ordering::SeqCst);
    fourth
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    // read_response がステータス行・Content-Type・Content-Length・本文長を検証する。
    let body = read_response(&mut fourth);
    assert!(
        body.starts_with(THREAD_PREFIX),
        "解放後の本文が不正: {body}"
    );
    for s in &mut held {
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
    }
    running.shutdown();
}

const CHILD_ENV: &str = "FANDHE_AC_L3_3_CHILD";

/// 親: 自分のバイナリを `taskset` の cpuset 下で再実行し、N と根拠が起動ログに出ることを確かめる。
/// `taskset`（util-linux）が無ければ fail-closed で失敗する。
#[test]
fn ac_l3_3_cpuset_decides_worker_count_and_logs_basis() {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let list = status
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .expect("Cpus_allowed_list が読めない")
        .trim();
    let first: usize = list
        .split([',', '-'])
        .next()
        .and_then(|s| s.parse().ok())
        .expect("Cpus_allowed_list を解釈できない");

    let exe = std::env::current_exe().unwrap();
    let out = Command::new("taskset")
        .arg("-c")
        .arg(first.to_string())
        .arg(exe)
        .args([
            "--exact",
            "ac_l3_3_child_runs_under_cpuset",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .output()
        .expect("taskset を起動できない（util-linux が必要）");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "子が失敗: {stderr}");
    let line = stderr
        .lines()
        .find(|l| l.contains("per-core: ワーカ数"))
        .unwrap_or_else(|| panic!("起動ログが無い: {stderr}"));
    assert!(line.contains("per-core: ワーカ数 1（根拠: 自動"), "{line}");
    assert!(line.contains("cpus_allowed=1"), "{line}");
}

/// 子: `CHILD_ENV` が無ければ何もしない。既定の診断シンクで自動 N のまま起動して即停止する。
#[test]
fn ac_l3_3_child_runs_under_cpuset() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let bound = Server::new()
        .handler(TestHandler(Arc::default()))
        .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
        .unwrap();
    let count = bound.worker_count();
    assert_eq!(count.workers.get(), 1);
    assert_eq!(count.source, WorkerCountSource::Auto);
    assert_eq!(count.cpus_allowed, Some(1));
    bound.run_until(async {}).unwrap();
}

/// 1 ワーカを 800ms 塞いでも、遅延する接続は塞がれたワーカ上の（全体の 1/N 以下の）ものだけ。
#[test]
fn ac_l3_4_blocking_handler_affects_at_most_one_over_n() {
    const N: usize = 4;
    let probe = Arc::new(Probe::default());
    let lags: Arc<Mutex<Vec<usize>>> = Arc::default();
    let sink = Arc::clone(&lags);
    let srv = server(&probe).diagnostics(move |e: &DiagnosticEvent<'_>| {
        if let DiagnosticEvent::PerCoreWorkerLoopLag { worker, .. } = e {
            sink.lock().unwrap().push(*worker);
        }
    });
    let cfg = PerCoreConfig::new()
        .workers(NonZeroUsize::new(N).unwrap())
        .loop_lag_threshold(Duration::from_millis(200));
    let mut running = Running::per_core_at(srv, cfg, "127.0.0.1:0");

    // 1 本ずつ張って往復し、各ワーカに 2 本ずつ載ったことを確かめる。
    let mut conns: Vec<(TcpStream, usize)> = (0..2 * N)
        .map(|_| {
            let mut s = connect(running.addr);
            let id = worker_id(&roundtrip(&mut s, "/who"));
            (s, id)
        })
        .collect();
    for w in 0..N {
        let n = conns.iter().filter(|(_, id)| *id == w).count();
        assert_eq!(n, 2, "前提不成立: ワーカ {w} の接続が {n} 本");
    }

    let (mut victim, blocked) = conns.remove(0);
    send_request(&mut victim, "/block", false);
    std::thread::sleep(Duration::from_millis(50));
    let threads: Vec<_> = conns
        .into_iter()
        .map(|(mut s, id)| {
            std::thread::spawn(move || {
                let t = Instant::now();
                roundtrip(&mut s, "/who");
                (id, t.elapsed())
            })
        })
        .collect();
    let results: Vec<(usize, Duration)> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    read_response(&mut victim);

    let slow: Vec<_> = results
        .iter()
        .filter(|(_, d)| *d > Duration::from_millis(400))
        .collect();
    assert!(slow.iter().all(|(id, _)| *id == blocked), "{results:?}");
    // 塞がれた接続（victim）を含めて全 2N 本の 1/N（= 2 本）以内。victim を除くと 1 本以下。
    assert!(slow.len() < 2 * N / N, "影響が 1/N を超えた: {results:?}");
    assert!(
        results
            .iter()
            .filter(|(id, _)| *id != blocked)
            .all(|(_, d)| *d < Duration::from_millis(400)),
        "{results:?}"
    );
    // 塞がれたワーカの遅延が（超過中に 1 回だけ）通知される。他ワーカの遅延はホスト負荷でも起きうるので
    // 件数の一致は求めず、影響の局所性は上の応答時間の判定で見る。
    let lagged = lags.lock().unwrap().clone();
    assert_eq!(
        lagged.iter().filter(|w| **w == blocked).count(),
        1,
        "塞がれたワーカの遅延通知が 1 回ではない: {lagged:?}"
    );
    running.shutdown();
}

/// 接続の結末。
#[derive(Default, Debug)]
struct Outcomes {
    completed: usize,
    eof: usize,
    rst: usize,
    other: usize,
}

/// 200・Content-Type・Content-Length と本文長が揃った完全な応答か。途中で切れた応答は false。
fn is_complete_response(buf: &[u8]) -> bool {
    let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
    let body_len = buf.len() - (pos + 4);
    let len = head
        .split("content-length: ")
        .nth(1)
        .and_then(|r| r.split("\r\n").next())
        .and_then(|v| v.trim().parse::<usize>().ok());
    head.starts_with("http/1.1 200")
        && head.contains("content-type: text/plain")
        && len == Some(body_len)
}

/// 応答を終端まで読み、結末を分類する。
fn classify(s: &mut TcpStream, out: &mut Outcomes) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let end = loop {
        match s.read(&mut chunk) {
            Ok(0) => break Ok(()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => break Err(e),
        }
    };
    // ステータス行だけでなくヘッダと本文の完全性まで確かめてから完了に数える。
    let complete = is_complete_response(&buf);
    if complete {
        out.completed += 1;
    }
    match end {
        Ok(()) if buf.is_empty() || complete => out.eof += 1,
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => out.rst += 1,
        _ => out.other += 1,
    }
}

/// keep-alive の待機接続 8 本と grace 内に終わる in-flight 4 本を抱えて shutdown する。
fn shutdown_scenario(start: impl FnOnce(Server) -> Running) -> Outcomes {
    let probe = Arc::new(Probe::default());
    let mut running = start(server(&probe).shutdown_grace_period(Duration::from_secs(2)));
    let mut idle: Vec<TcpStream> = (0..8)
        .map(|_| {
            let mut s = connect(running.addr);
            roundtrip(&mut s, "/who");
            s
        })
        .collect();
    let mut busy: Vec<TcpStream> = (0..4)
        .map(|_| {
            let mut s = connect(running.addr);
            send_request(&mut s, "/sleep", false);
            s
        })
        .collect();
    wait_until("4 本が in-flight", || {
        probe.entered.load(Ordering::SeqCst) == 4
    });
    running.shutdown();
    let mut out = Outcomes::default();
    for s in busy.iter_mut().chain(idle.iter_mut()) {
        classify(s, &mut out);
    }
    out
}

/// per-core の shutdown が既定経路より悪くならない（絶対値でなく同一シナリオの比較）。
#[test]
fn ac_l3_5_shutdown_is_no_worse_than_default_path() {
    let default = shutdown_scenario(|s| Running::default_path(s, "127.0.0.1:0"));
    let per_core = shutdown_scenario(|s| Running::per_core(s, 2));
    assert!(
        per_core.completed >= default.completed,
        "{per_core:?} vs {default:?}"
    );
    assert_eq!(
        per_core.completed, 4,
        "in-flight が完了していない: {per_core:?}"
    );
    assert!(per_core.rst <= default.rst, "{per_core:?} vs {default:?}");
    assert!(
        per_core.other <= default.other,
        "{per_core:?} vs {default:?}"
    );
}

/// 同じ構成を、同じアドレスで再起動だけで per-core と既定経路の間を行き来できる。
#[test]
fn ac_l3_7_same_config_switches_between_per_core_and_default_by_restart() {
    fn build() -> Server {
        server(&Arc::default())
    }
    fn check(addr: SocketAddr, per_core: bool) {
        let mut s = connect(addr);
        assert_eq!(roundtrip(&mut s, "/fixed").as_bytes(), FIXED);
        let name = roundtrip(&mut s, "/who");
        assert_eq!(name.starts_with(THREAD_PREFIX), per_core, "{name}");
    }

    let mut first = Running::per_core(build(), 2);
    let addr = first.addr;
    check(addr, true);
    first.shutdown();

    let mut second = Running::default_path(build(), &addr.to_string());
    assert_eq!(second.addr, addr);
    check(addr, false);
    second.shutdown();

    let cfg = PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap());
    let mut third = Running::per_core_at(build(), cfg, &addr.to_string());
    check(addr, true);
    third.shutdown();
}

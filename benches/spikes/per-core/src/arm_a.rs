//! 腕 (a): OS スレッドごとに `current_thread` ランタイムと `SO_REUSEPORT` リスナーを持ち、
//! accept も接続処理もスレッド内で完結させる（work-stealing なし・共有は接続上限セマフォのみ）。
//!
//! accept ループの順序は accept → permit 取得（shared モードで待機中のワーカが共有枠を占有しないため）。
//! 現行経路（permit 取得 → accept）との差分は README を参照。

use crate::cli::{Config, ConnLimit};
use crate::handler::{BenchHandler, CountingHandler};
use crate::limits::{ACCEPT_ERROR_BACKOFF_MS, LISTEN_BACKLOG, MAX_CONNECTIONS, per_worker_permits};
use crate::stats::{ActiveGuard, WorkerStats};
use fandhe_backend_core::{Server, handle_connection_with_peer_addr};
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpSocket};
use tokio::sync::Semaphore;

pub struct RunningArm {
    pub local_addr: SocketAddr,
    pub stats: Vec<Arc<WorkerStats>>,
    /// ワーカが終了（panic・listen 失敗等）したときに理由が届く。正常運転中は何も来ない。
    pub failure: mpsc::Receiver<String>,
    _threads: Vec<std::thread::JoinHandle<()>>,
}

/// ワーカスレッドの終了を `failure` へ通知する（panic 含む）。
struct ExitNotice {
    id: usize,
    tx: mpsc::Sender<String>,
}

impl Drop for ExitNotice {
    fn drop(&mut self) {
        let why = if std::thread::panicking() {
            "panicked"
        } else {
            "exited"
        };
        let _ = self.tx.send(format!("worker {} {why}", self.id));
    }
}

#[cfg(unix)]
fn make_socket(addr: SocketAddr) -> io::Result<TcpSocket> {
    let s = if addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    s.set_reuseaddr(true)?;
    s.set_reuseport(true)?;
    s.bind(addr)?;
    Ok(s)
}

#[cfg(not(unix))]
fn make_socket(_addr: SocketAddr) -> io::Result<TcpSocket> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "arm a requires unix (SO_REUSEPORT)",
    ))
}

fn resolve(bind: &str) -> io::Result<SocketAddr> {
    bind.to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bind address did not resolve"))
}

/// N 本のリスナーを bind し、全ワーカが listen を始めてから戻る。1 つでも失敗したら `Err`。
pub fn start(cfg: &Config) -> io::Result<RunningArm> {
    let first = resolve(&cfg.bind)?;
    let mut sockets = Vec::with_capacity(cfg.workers);
    let s0 = make_socket(first)?;
    // ポート 0 指定時は 1 本目の実ポートへ残りを揃える。
    let addr = s0.local_addr()?;
    sockets.push(s0);
    for _ in 1..cfg.workers {
        sockets.push(make_socket(addr)?);
    }

    let shared = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let stats: Vec<_> = (0..cfg.workers).map(|_| WorkerStats::new()).collect();
    let core_ids = if cfg.pin {
        core_affinity::get_core_ids().unwrap_or_default()
    } else {
        Vec::new()
    };
    let (fail_tx, fail_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<io::Result<()>>();
    let mut threads = Vec::new();

    for (id, socket) in sockets.into_iter().enumerate() {
        let permits = match cfg.conn_limit {
            ConnLimit::Shared => Arc::clone(&shared),
            ConnLimit::PerWorker => Arc::new(Semaphore::new(per_worker_permits(cfg.workers))),
        };
        let st = Arc::clone(&stats[id]);
        let core = core_ids.get(id % core_ids.len().max(1)).copied();
        let count = cfg.count_requests;
        let (fail_tx, ready_tx) = (fail_tx.clone(), ready_tx.clone());
        let t = std::thread::Builder::new()
            .name(format!("per-core-a-w{id}"))
            .spawn(move || {
                let _notice = ExitNotice { id, tx: fail_tx };
                if let Some(c) = core {
                    let ok = core_affinity::set_for_current(c);
                    st.pinned.store(ok, Ordering::Relaxed);
                    if ok {
                        st.cpu.store(c.id as u64, Ordering::Relaxed);
                    }
                }
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                rt.block_on(worker(socket, permits, st, count, ready_tx));
            })?;
        threads.push(t);
    }
    drop(ready_tx);
    for _ in 0..cfg.workers {
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(io::Error::other("worker exited before listen")),
        }
    }
    Ok(RunningArm {
        local_addr: addr,
        stats,
        failure: fail_rx,
        _threads: threads,
    })
}

async fn worker(
    socket: TcpSocket,
    permits: Arc<Semaphore>,
    st: Arc<WorkerStats>,
    count: bool,
    ready: mpsc::Sender<io::Result<()>>,
) {
    let listener: TcpListener = match socket.listen(LISTEN_BACKLOG) {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    // 上限系の設定メソッドは呼ばず既定値を使う（設定ダンプとの一致を構造的に保つ）。
    let server = Arc::new(if count {
        Server::new().handler(CountingHandler::new(BenchHandler, Arc::clone(&st)))
    } else {
        Server::new().handler(BenchHandler)
    });
    loop {
        // accept → permit 取得の順。permit を先に取ると、接続のないワーカが listener の accept
        // 待ちで共有枠を 1 つずつ占有し続け、実効上限が腕 (b)・現行経路とずれる。
        // 上限中は accept 済みの 1 接続がワーカごとに待つだけで、それ以降はカーネルの backlog に滞留する。
        match listener.accept().await {
            Ok((stream, peer)) => {
                let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
                    return;
                };
                if fandhe_backend_http::socket::configure_stream(&stream).is_err() {
                    st.nodelay_errors.fetch_add(1, Ordering::Relaxed);
                }
                st.on_accept();
                let guard = ActiveGuard(Arc::clone(&st));
                let server = Arc::clone(&server);
                tokio::spawn(async move {
                    handle_connection_with_peer_addr(&server, stream, peer).await;
                    drop(guard);
                    drop(permit);
                });
            }
            Err(e) => {
                st.accept_errors.fetch_add(1, Ordering::Relaxed);
                eprintln!("accept error: {:?}", e.kind());
                tokio::time::sleep(Duration::from_millis(ACCEPT_ERROR_BACKOFF_MS)).await;
            }
        }
    }
}

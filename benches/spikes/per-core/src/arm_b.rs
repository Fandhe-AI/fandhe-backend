//! 腕 (b): acceptor 1 スレッドが listener 1 本で accept し、接続をワーカごとの有界チャネルで
//! 1 hop 渡す。ワーカは OS スレッド上のランタイムで接続を処理する（work-stealing なし）。
//!
//! 受け渡しは `std::net::TcpStream`（`into_std` で acceptor の reactor から外す）で行い、
//! ワーカのランタイム内で `from_std` する。permit と active カウントは接続と一緒に移動し、
//! どの失敗経路でも drop で回収される。満杯のワーカは飛ばし、全滅なら接続を閉じる。

use crate::cli::{Config, Dispatch, WorkerRt};
use crate::handoff::{AcceptorStats, HandoffStats};
use crate::limits::{ACCEPT_ERROR_BACKOFF_MS, HANDOFF_CAPACITY, LISTEN_BACKLOG, MAX_CONNECTIONS};
use crate::stats::{ActiveGuard, WorkerStats};
use fandhe_backend_core::{Server, handle_connection_with_peer_addr};
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc as tmpsc};

pub struct RunningArmB {
    pub local_addr: SocketAddr,
    pub stats: Vec<Arc<WorkerStats>>,
    pub handoff: Vec<Arc<HandoffStats>>,
    pub acceptor: Arc<AcceptorStats>,
    /// acceptor・ワーカの終了（panic・起動失敗含む）の理由が届く。正常運転中は何も来ない。
    pub failure: mpsc::Receiver<String>,
    // 最後に drop される（フィールド順）。停止通知と join は `Threads::drop` が行う。
    _threads: Threads,
}

/// 起動済みスレッドの停止通知と回収。起動途中の失敗・利用側の drop のどちらでも働く。
struct Threads {
    shutdown: tokio::sync::watch::Sender<bool>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl Drop for Threads {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        for t in self.handles.drain(..) {
            let _ = t.join();
        }
    }
}

/// acceptor からワーカへ渡すもの。permit・guard は接続の終了まで保持される。
struct Msg {
    stream: std::net::TcpStream,
    peer: SocketAddr,
    permit: OwnedSemaphorePermit,
    guard: ActiveGuard,
    t0: Instant,
}

/// スレッド終了を `failure` へ通知する（腕 (a) の `ExitNotice` と同型。panic 含む）。
struct ExitNotice {
    name: String,
    tx: mpsc::Sender<String>,
}

impl Drop for ExitNotice {
    fn drop(&mut self) {
        let why = if std::thread::panicking() {
            "panicked"
        } else {
            "exited"
        };
        let _ = self.tx.send(format!("{} {why}", self.name));
    }
}

/// 試す順序を `out` に詰める。`cursor` は巡回の起点（タイブレークにも使う）。
/// least-conn は active 昇順で、同値は cursor からの巡回順。
pub fn fill_order(policy: Dispatch, cursor: usize, actives: &[u64], out: &mut Vec<usize>) {
    let n = actives.len();
    out.clear();
    out.extend(0..n);
    let rot = |i: usize| (i + n - cursor % n.max(1)) % n.max(1);
    match policy {
        Dispatch::RoundRobin => out.sort_unstable_by_key(|&i| rot(i)),
        Dispatch::LeastConn => out.sort_unstable_by_key(|&i| (actives[i], rot(i))),
    }
}

fn resolve(bind: &str) -> io::Result<SocketAddr> {
    bind.to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bind address did not resolve"))
}

fn make_socket(addr: SocketAddr) -> io::Result<TcpSocket> {
    let s = if addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    // SO_REUSEPORT は使わない（別プロセスによる横取りと偏りを避ける）。
    #[cfg(unix)]
    s.set_reuseaddr(true)?;
    s.bind(addr)?;
    Ok(s)
}

type Stop = tokio::sync::watch::Receiver<bool>;
type Ready = mpsc::Sender<io::Result<Option<SocketAddr>>>;

/// 全ワーカと acceptor が起動してから戻る。1 つでも失敗したら `Err`。
pub fn start(cfg: &Config) -> io::Result<RunningArmB> {
    let first = resolve(&cfg.bind)?;
    let shared = Arc::new(Semaphore::new(
        cfg.max_connections.unwrap_or(MAX_CONNECTIONS),
    ));
    let stats: Vec<_> = (0..cfg.workers).map(|_| WorkerStats::new()).collect();
    let handoff: Vec<_> = (0..cfg.workers).map(|_| HandoffStats::new()).collect();
    let acceptor = AcceptorStats::new();
    let core_ids = if cfg.pin {
        core_affinity::get_core_ids().unwrap_or_default()
    } else {
        Vec::new()
    };
    let (fail_tx, fail_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (shutdown, _) = tokio::sync::watch::channel(false);
    // 以降の `?`・早期 return でも drop で起動済みスレッドを停止・join する。
    let mut threads = Threads {
        shutdown,
        handles: Vec::new(),
    };
    let mut senders = Vec::with_capacity(cfg.workers);

    for id in 0..cfg.workers {
        let (tx, rx) = tmpsc::channel::<Msg>(HANDOFF_CAPACITY);
        senders.push(tx);
        let (st, hs) = (Arc::clone(&stats[id]), Arc::clone(&handoff[id]));
        let core = core_ids.get(id % core_ids.len().max(1)).copied();
        let (count, rt_kind) = ((cfg.count_requests, cfg.ac13), cfg.worker_rt);
        let blocking = cfg.blocking_threads;
        let (fail_tx, ready_tx) = (fail_tx.clone(), ready_tx.clone());
        let stop = threads.shutdown.subscribe();
        threads.handles.push(
            std::thread::Builder::new()
                .name(format!("per-core-b-w{id}"))
                .spawn(move || {
                    let _notice = ExitNotice {
                        name: format!("worker {id}"),
                        tx: fail_tx,
                    };
                    if let Some(c) = core {
                        let ok = core_affinity::set_for_current(c);
                        st.pinned.store(ok, Ordering::Relaxed);
                        if ok {
                            st.cpu.store(c.id as u64, Ordering::Relaxed);
                        }
                    }
                    run_worker(rt_kind, rx, st, hs, count, blocking, ready_tx, stop);
                })?,
        );
    }
    {
        let (st, acc) = (stats.clone(), Arc::clone(&acceptor));
        let policy = cfg.dispatch;
        let (fail_tx, ready_tx) = (fail_tx.clone(), ready_tx.clone());
        let stop = threads.shutdown.subscribe();
        threads.handles.push(
            std::thread::Builder::new()
                .name("per-core-b-acceptor".into())
                .spawn(move || {
                    let _notice = ExitNotice {
                        name: "acceptor".into(),
                        tx: fail_tx,
                    };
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
                    rt.block_on(acceptor_loop(
                        first, shared, senders, st, acc, policy, ready_tx, stop,
                    ));
                })?,
        );
    }
    drop(ready_tx);
    let mut local_addr = None;
    for _ in 0..=cfg.workers {
        match ready_rx.recv() {
            Ok(Ok(a)) => local_addr = local_addr.or(a),
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(io::Error::other("thread exited before ready")),
        }
    }
    Ok(RunningArmB {
        local_addr: local_addr.ok_or_else(|| io::Error::other("acceptor reported no address"))?,
        stats,
        handoff,
        acceptor,
        failure: fail_rx,
        _threads: threads,
    })
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    kind: WorkerRt,
    rx: tmpsc::Receiver<Msg>,
    st: Arc<WorkerStats>,
    hs: Arc<HandoffStats>,
    count: (bool, bool),
    blocking: Option<usize>,
    ready: Ready,
    stop: Stop,
) {
    let mut b = tokio::runtime::Builder::new_current_thread();
    b.enable_all();
    if let Some(n) = blocking {
        b.max_blocking_threads(n);
    }
    // 上限系の設定メソッドは呼ばず既定値を使う（設定ダンプとの一致を構造的に保つ）。
    let server = Arc::new(crate::handler::build_server(
        count.1,
        count.0,
        Arc::clone(&st),
    ));
    match kind {
        WorkerRt::CurrentThread => match b.build() {
            Ok(rt) => {
                let _ = ready.send(Ok(None));
                rt.block_on(worker_loop(rx, hs, server, false, stop));
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        },
        WorkerRt::Local => match b.build_local(tokio::runtime::LocalOptions::default()) {
            Ok(rt) => {
                let _ = ready.send(Ok(None));
                rt.block_on(worker_loop(rx, hs, server, true, stop));
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        },
    }
}

async fn worker_loop(
    mut rx: tmpsc::Receiver<Msg>,
    hs: Arc<HandoffStats>,
    server: Arc<Server>,
    local: bool,
    mut stop: Stop,
) {
    loop {
        let msg = tokio::select! {
            _ = stop.wait_for(|s| *s) => return,
            m = rx.recv() => m,
        };
        let Some(Msg {
            stream,
            peer,
            permit,
            guard,
            t0,
        }) = msg
        else {
            return;
        };
        // 失敗時は stream・permit・guard が drop されて fd・上限の枠・active が戻る。
        let Ok(stream) = TcpStream::from_std(stream) else {
            hs.errors.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        hs.record(t0.elapsed());
        let server = Arc::clone(&server);
        let task = async move {
            handle_connection_with_peer_addr(&server, stream, peer).await;
            drop(guard);
            drop(permit);
        };
        if local {
            tokio::task::spawn_local(task);
        } else {
            tokio::spawn(task);
        }
    }
}

#[allow(clippy::too_many_arguments)] // スパイクのため引数構造体にはまとめない
async fn acceptor_loop(
    addr: SocketAddr,
    permits: Arc<Semaphore>,
    senders: Vec<tmpsc::Sender<Msg>>,
    stats: Vec<Arc<WorkerStats>>,
    acc: Arc<AcceptorStats>,
    policy: Dispatch,
    ready: Ready,
    mut stop: Stop,
) {
    let listener: TcpListener = match make_socket(addr).and_then(|s| s.listen(LISTEN_BACKLOG)) {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(listener.local_addr().ok()));
    let n = senders.len();
    let (mut cursor, mut actives, mut order) = (0usize, vec![0u64; n], Vec::with_capacity(n));
    loop {
        // permit 取得 → accept の順。上限中は accept せずカーネルの backlog に滞留させる。
        let permit = tokio::select! {
            _ = stop.wait_for(|s| *s) => return,
            p = Arc::clone(&permits).acquire_owned() => match p {
                Ok(p) => p,
                Err(_) => return,
            },
        };
        let accepted = tokio::select! {
            _ = stop.wait_for(|s| *s) => return,
            r = listener.accept() => r,
        };
        let (stream, peer) = match accepted {
            Ok(v) => v,
            Err(e) => {
                drop(permit);
                acc.accept_errors.fetch_add(1, Ordering::Relaxed);
                eprintln!("accept error: {:?}", e.kind());
                tokio::time::sleep(Duration::from_millis(ACCEPT_ERROR_BACKOFF_MS)).await;
                continue;
            }
        };
        let t0 = Instant::now();
        let nodelay_failed = fandhe_backend_http::socket::configure_stream(&stream).is_err();
        let Ok(stream) = stream.into_std() else {
            acc.detach_errors.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        for (a, s) in actives.iter_mut().zip(&stats) {
            *a = s.active.load(Ordering::Relaxed);
        }
        fill_order(policy, cursor, &actives, &mut order);
        let mut pending = Some((stream, permit));
        let mut all_closed = true;
        for &w in &order {
            match senders[w].try_reserve() {
                Ok(slot) => {
                    let (stream, permit) = pending.take().expect("pending until sent");
                    let st = &stats[w];
                    st.on_accept();
                    if nodelay_failed {
                        st.nodelay_errors.fetch_add(1, Ordering::Relaxed);
                    }
                    slot.send(Msg {
                        stream,
                        peer,
                        permit,
                        guard: ActiveGuard(Arc::clone(st)),
                        t0,
                    });
                    acc.accepted.fetch_add(1, Ordering::Relaxed);
                    cursor = match policy {
                        Dispatch::RoundRobin => (w + 1) % n,
                        Dispatch::LeastConn => (cursor + 1) % n,
                    };
                    all_closed = false;
                    break;
                }
                Err(tmpsc::error::TrySendError::Full(())) => all_closed = false,
                Err(tmpsc::error::TrySendError::Closed(())) => {}
            }
        }
        // 全ワーカが満杯（または終了）なら待たずに閉じる（fail-closed）。
        if pending.is_some() {
            acc.dispatch_rejected.fetch_add(1, Ordering::Relaxed);
            drop(pending);
            if all_closed {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(p: Dispatch, cursor: usize, actives: &[u64]) -> Vec<usize> {
        let mut v = Vec::new();
        fill_order(p, cursor, actives, &mut v);
        v
    }

    #[test]
    fn round_robin_rotates_from_cursor() {
        assert_eq!(order(Dispatch::RoundRobin, 0, &[9, 0, 0, 0]), [0, 1, 2, 3]);
        assert_eq!(order(Dispatch::RoundRobin, 2, &[0; 4]), [2, 3, 0, 1]);
    }

    #[test]
    fn least_conn_picks_min_and_breaks_ties_from_cursor() {
        assert_eq!(order(Dispatch::LeastConn, 0, &[3, 1, 2]), [1, 2, 0]);
        // 全 0 のときワーカ 0 へ偏らず、cursor から巡回する。
        assert_eq!(order(Dispatch::LeastConn, 2, &[0, 0, 0]), [2, 0, 1]);
        assert_eq!(order(Dispatch::LeastConn, 1, &[1, 0, 0]), [1, 2, 0]);
    }

    #[test]
    fn single_worker_order() {
        assert_eq!(order(Dispatch::LeastConn, 0, &[5]), [0]);
        assert_eq!(order(Dispatch::RoundRobin, 0, &[5]), [0]);
    }
}

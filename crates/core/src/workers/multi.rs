//! N ワーカの [`WorkerSet`]（ADR-3 の腕 (b)、イシュー #1125）。
//!
//! accept は acceptor（呼び出し側のランタイム）の 1 か所で行い、接続を専用 OS スレッド上の
//! `LocalRuntime` へ有界チャネルで配る。`max_connections` の共有セマフォは変えない（全体の
//! 上限のまま）。ワーカ停止時の fail-fast・panic の隔離は #1127 で扱う。
//! shutdown・世代キャンセル・`SessionDrain` は協調層が全ワーカへ届ける（#1126）。
//!
//! least-conn の `active` は接続の寿命で数える。WebSocket へ委譲された後も、`ActiveGuard` を
//! `UpgradeCancel` の keepalive 経由でセッションタスクへ引き継ぎ、セッション終了まで計上する。

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::Poll;
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::runtime::{Builder, LocalOptions};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};
use tokio::task::JoinSet;

use super::WorkerSet;
use crate::plugin::UpgradeCancel;
use crate::server::{Server, handle_connection_with_permit};

/// 制御コマンド用の余裕。接続は permit 1 つにつき 1 件までしか滞留しないため、容量を
/// `permit_total + この値` にすれば接続の `try_send` は `Full` にならない。
const CONTROL_MARGIN: usize = 8;

/// `stop` がワーカスレッドの終了通知を待つ有界時間。超えたら切り離して戻る。
pub(crate) const WORKER_STOP_WAIT: Duration = Duration::from_millis(200);

/// ワーカの active 接続数。キュー内の接続も数える。
struct ActiveGuard(Arc<AtomicUsize>);

impl ActiveGuard {
    fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(counter))
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct ConnJob {
    server: Arc<Server>,
    stream: std::net::TcpStream,
    peer_addr: SocketAddr,
    permit: OwnedSemaphorePermit,
    shutdown_flag: Arc<AtomicBool>,
    cancel: UpgradeCancel,
    generation: u64,
    guard: Option<ActiveGuard>,
}

/// ワーカへのコマンド。接続と同じチャネルに流し、接続と世代操作の順序を保つ。
enum Cmd {
    Conn(ConnJob),
    Drain {
        generation: u64,
        ack: oneshot::Sender<()>,
    },
    ForceCloseGeneration {
        generation: u64,
        ack: oneshot::Sender<()>,
    },
    JoinAll {
        ack: oneshot::Sender<()>,
    },
    ForceClose {
        ack: oneshot::Sender<()>,
    },
    Stop,
}

struct WorkerHandle {
    tx: mpsc::Sender<Cmd>,
    active: Arc<AtomicUsize>,
    done: Option<oneshot::Receiver<()>>,
    thread: Option<JoinHandle<()>>,
}

/// N 本のワーカスレッドを束ねる [`WorkerSet`]。
pub(crate) struct MultiWorker {
    workers: Vec<WorkerHandle>,
    generation: u64,
    cursor: usize,
}

/// 切り離した 1 世代。各ワーカへ世代番号つきのコマンドを送るための送信口を持つ。
pub(crate) struct MultiGeneration {
    id: u64,
    senders: Vec<mpsc::Sender<Cmd>>,
}

/// active が最小のワーカを選ぶ。同数なら `start` から巡回して最初のもの。
fn pick_least_conn(n: usize, start: usize, load: impl Fn(usize) -> usize) -> usize {
    let mut best = start % n;
    let mut best_load = load(best);
    for off in 1..n {
        let i = (start + off) % n;
        let l = load(i);
        if l < best_load {
            best = i;
            best_load = l;
        }
    }
    best
}

impl MultiWorker {
    /// `count` 本のワーカを起動し、全員の準備完了を待つ。
    /// - 失敗: 1 本でも起動できなければ起動済みを止めてから `Err`（panic しない）
    /// - 前提: 同期コンテキストから呼ぶ（失敗時の後始末でスレッドを join する）
    pub(crate) fn start(
        count: usize,
        permit_total: u32,
        max_blocking_threads: usize,
    ) -> io::Result<Self> {
        let capacity = usize::try_from(permit_total)
            .map_err(|_| {
                io::Error::other("max_connections がこの環境のチャネル容量に収まりません")
            })?
            .saturating_add(CONTROL_MARGIN);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<io::Result<()>>();
        let mut this = Self {
            workers: Vec::with_capacity(count),
            generation: 0,
            cursor: 0,
        };
        for id in 0..count {
            let (tx, rx) = mpsc::channel(capacity);
            let (done_tx, done_rx) = oneshot::channel();
            let ready = ready_tx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("fandhe-per-core-w{id}"))
                .spawn(move || run_worker(rx, max_blocking_threads, &ready, done_tx));
            match spawned {
                Ok(thread) => this.workers.push(WorkerHandle {
                    tx,
                    active: Arc::new(AtomicUsize::new(0)),
                    done: Some(done_rx),
                    thread: Some(thread),
                }),
                Err(err) => {
                    this.abort_start();
                    return Err(err);
                }
            }
        }
        drop(ready_tx);
        for _ in 0..count {
            match ready_rx.recv() {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    this.abort_start();
                    return Err(err);
                }
                Err(_) => {
                    this.abort_start();
                    return Err(io::Error::other("ワーカスレッドが起動中に終了しました"));
                }
            }
        }
        Ok(this)
    }

    /// 起動途中の失敗時に、起動済みのワーカを止めて join する。
    fn abort_start(&mut self) {
        for w in &self.workers {
            let _ = w.tx.try_send(Cmd::Stop);
        }
        for w in &mut self.workers {
            if let Some(t) = w.thread.take() {
                let _ = t.join();
            }
        }
        self.workers.clear();
    }

    fn senders(&self) -> Vec<mpsc::Sender<Cmd>> {
        self.workers.iter().map(|w| w.tx.clone()).collect()
    }
}

impl Drop for MultiWorker {
    fn drop(&mut self) {
        // 最終 shutdown を経ずに落ちた場合の後始末（待たない）。
        for w in &self.workers {
            let _ = w.tx.try_send(Cmd::Stop);
        }
    }
}

/// 全 `senders` へコマンドを送り、全員の応答を待つ。ワーカが消えて応答が来ない場合は
/// 「完了」として扱う（ハングさせない）。
async fn request_all(senders: Vec<mpsc::Sender<Cmd>>, make: impl Fn(oneshot::Sender<()>) -> Cmd) {
    let mut acks = Vec::with_capacity(senders.len());
    for tx in &senders {
        let (ack, rx) = oneshot::channel();
        if tx.send(make(ack)).await.is_ok() {
            acks.push(rx);
        }
    }
    for rx in acks {
        let _ = rx.await;
    }
}

impl WorkerSet for MultiWorker {
    const AWAIT_SESSION_DRAIN_BEFORE_STOP: bool = true;

    type Generation = MultiGeneration;

    fn spawn(
        &mut self,
        server: &Arc<Server>,
        stream: TcpStream,
        peer_addr: SocketAddr,
        permit: OwnedSemaphorePermit,
        shutdown_flag: &Arc<AtomicBool>,
        cancel: UpgradeCancel,
    ) {
        // reactor の登録を外して他スレッドのランタイムへ渡す。失敗したら接続ごと drop する。
        let Ok(stream) = stream.into_std() else {
            return;
        };
        let n = self.workers.len();
        let start = self.cursor;
        self.cursor = (start + 1) % n;
        let first = pick_least_conn(n, start, |i| self.workers[i].active.load(Ordering::Relaxed));
        let mut cmd = Cmd::Conn(ConnJob {
            server: Arc::clone(server),
            stream,
            peer_addr,
            permit,
            shutdown_flag: Arc::clone(shutdown_flag),
            cancel,
            generation: self.generation,
            guard: None,
        });
        for off in 0..n {
            let w = &self.workers[(first + off) % n];
            if let Cmd::Conn(job) = &mut cmd {
                job.guard = Some(ActiveGuard::new(&w.active));
            }
            match w.tx.try_send(cmd) {
                Ok(()) => return,
                Err(TrySendError::Full(c) | TrySendError::Closed(c)) => cmd = c,
            }
        }
        // 全ワーカへ渡せなかった。drop で permit と fd が戻る（fail-closed）。
        // 停止したワーカの扱い（fail-fast）は #1127。
    }

    fn reap(&mut self) {
        // 回収はワーカ側で行う。
    }

    fn detach_generation(&mut self) -> Self::Generation {
        let id = self.generation;
        self.generation += 1;
        MultiGeneration {
            id,
            senders: self.senders(),
        }
    }

    async fn join_all(&mut self) {
        // 正常終了側の応答待ちも期限で打ち切る。ワーカが止まっていても run_until が戻る（grace + ε）。
        // 期限切れ分は呼び出し側が続けて force_close へ進む。
        let _ = tokio::time::timeout(
            WORKER_STOP_WAIT,
            request_all(self.senders(), |ack| Cmd::JoinAll { ack }),
        )
        .await;
    }

    async fn force_close(&mut self) {
        // grace 超過後の強制停止。応答しないワーカがいても有界時間で戻す（送信と応答待ちで共通の期限）。
        let _ = tokio::time::timeout(
            WORKER_STOP_WAIT,
            request_all(self.senders(), |ack| Cmd::ForceClose { ack }),
        )
        .await;
    }

    async fn drain_generation(generation: &mut Self::Generation) {
        let id = generation.id;
        // 期限は呼び出し側の `within_grace`（世代ごとに 1 点）だけで評価する。ここで打ち切ると
        // 未完了でも「完了」と見なされ、超過時の強制クローズと通知が走らない。
        request_all(generation.senders.clone(), |ack| Cmd::Drain {
            generation: id,
            ack,
        })
        .await;
    }

    async fn force_close_generation(generation: &mut Self::Generation) {
        let id = generation.id;
        // force_close と同じく、送信と応答待ちを共通の期限で打ち切る。
        let _ = tokio::time::timeout(
            WORKER_STOP_WAIT,
            request_all(generation.senders.clone(), |ack| {
                Cmd::ForceCloseGeneration {
                    generation: id,
                    ack,
                }
            }),
        )
        .await;
    }

    async fn stop(&mut self) {
        let deadline = tokio::time::Instant::now() + WORKER_STOP_WAIT;
        for w in &self.workers {
            let _ = tokio::time::timeout_at(deadline, w.tx.send(Cmd::Stop)).await;
        }
        for w in &mut self.workers {
            if let Some(done) = w.done.take() {
                let _ = tokio::time::timeout_at(deadline, done).await;
            }
        }
        for w in &mut self.workers {
            // 終了済みのスレッドだけ join する。残りは切り離し、戻りを遅らせない。
            if let Some(t) = w.thread.take()
                && t.is_finished()
            {
                let _ = t.join();
            }
        }
    }
}

/// ワーカスレッドの本体。`LocalRuntime` を作り、準備完了を知らせてからループを回す。
fn run_worker(
    rx: mpsc::Receiver<Cmd>,
    max_blocking_threads: usize,
    ready: &std::sync::mpsc::Sender<io::Result<()>>,
    done: oneshot::Sender<()>,
) {
    let rt = match Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(max_blocking_threads)
        .build_local(LocalOptions::default())
    {
        Ok(rt) => rt,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    rt.block_on(worker_loop(rx));
    // blocking タスクの完了を待たずに止める（stop の有界性のため）。
    rt.shutdown_timeout(Duration::ZERO);
    let _ = done.send(());
}

/// 世代ごとの接続タスクと、完了待ちの応答先。
#[derive(Default)]
struct WorkerState {
    sets: HashMap<u64, JoinSet<()>>,
    waiters: Vec<Waiter>,
    newest: u64,
}

struct Waiter {
    /// `None` は全世代。
    generation: Option<u64>,
    ack: oneshot::Sender<()>,
}

impl WorkerState {
    /// 完了済みタスクを回収し、待ちが満たされた応答を返す。waker は未完了の `JoinSet` に登録される。
    fn poll_progress(&mut self, cx: &mut std::task::Context<'_>) {
        for set in self.sets.values_mut() {
            while let Poll::Ready(Some(_)) = set.poll_join_next(cx) {}
        }
        self.settle();
    }

    fn settle(&mut self) {
        let newest = self.newest;
        self.sets.retain(|g, s| !s.is_empty() || *g == newest);
        let sets = &self.sets;
        let pending = std::mem::take(&mut self.waiters);
        for w in pending {
            let done = match w.generation {
                Some(g) => sets.get(&g).is_none_or(JoinSet::is_empty),
                None => sets.values().all(JoinSet::is_empty),
            };
            if done {
                let _ = w.ack.send(());
            } else {
                self.waiters.push(w);
            }
        }
    }

    fn handle_conn(&mut self, job: ConnJob) {
        let ConnJob {
            server,
            stream,
            peer_addr,
            permit,
            shutdown_flag,
            cancel,
            generation,
            guard,
        } = job;
        // WebSocket 委譲ではセッションが別タスクへ移るため、ガードは cancel 経由でそこへ渡し、
        // セッション終了まで least-conn の active 数に残す。
        #[cfg(feature = "websocket")]
        let (cancel, guard) = match guard {
            Some(g) => (cancel.with_keepalive(Box::new(g)), None::<ActiveGuard>),
            None => (cancel, None),
        };
        // 登録に失敗したら接続ごと drop する（permit も戻る）。
        let Ok(stream) = TcpStream::from_std(stream) else {
            return;
        };
        self.newest = self.newest.max(generation);
        self.sets.entry(generation).or_default().spawn(async move {
            let _guard = guard;
            handle_connection_with_permit(
                &server,
                stream,
                Some(permit),
                &shutdown_flag,
                Some(peer_addr),
                cancel,
            )
            .await;
        });
    }
}

/// ワーカのループ。`select!` を使わず、1 本の `poll_fn` でコマンド受信とタスク回収を回す。
async fn worker_loop(mut rx: mpsc::Receiver<Cmd>) {
    let mut state = WorkerState::default();
    loop {
        let cmd = std::future::poll_fn(|cx| {
            state.poll_progress(cx);
            rx.poll_recv(cx)
        })
        .await;
        let Some(cmd) = cmd else {
            break;
        };
        match cmd {
            Cmd::Conn(job) => state.handle_conn(job),
            Cmd::Drain { generation, ack } => {
                state.waiters.push(Waiter {
                    generation: Some(generation),
                    ack,
                });
                state.settle();
            }
            Cmd::JoinAll { ack } => {
                state.waiters.push(Waiter {
                    generation: None,
                    ack,
                });
                state.settle();
            }
            Cmd::ForceCloseGeneration { generation, ack } => {
                if let Some(mut set) = state.sets.remove(&generation) {
                    set.shutdown().await;
                }
                state.settle();
                let _ = ack.send(());
            }
            Cmd::ForceClose { ack } => {
                let sets: Vec<_> = state.sets.drain().map(|(_, s)| s).collect();
                for mut set in sets {
                    set.shutdown().await;
                }
                state.settle();
                let _ = ack.send(());
            }
            Cmd::Stop => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn least_conn_prefers_smaller_load() {
        let loads = [3usize, 1, 2];
        assert_eq!(pick_least_conn(3, 0, |i| loads[i]), 1);
    }

    #[test]
    fn ties_rotate_from_cursor() {
        let loads = [0usize, 0, 0];
        assert_eq!(pick_least_conn(3, 0, |i| loads[i]), 0);
        assert_eq!(pick_least_conn(3, 1, |i| loads[i]), 1);
        assert_eq!(pick_least_conn(3, 2, |i| loads[i]), 2);
    }

    #[test]
    fn single_worker_is_always_picked() {
        assert_eq!(pick_least_conn(1, 0, |_| 5), 0);
    }

    #[test]
    fn start_stop_without_connections_returns_promptly() {
        let rt = Builder::new_current_thread().enable_all().build().unwrap();
        let mut w = MultiWorker::start(2, 16, 2).unwrap();
        let started = std::time::Instant::now();
        rt.block_on(async {
            w.join_all().await;
            w.force_close().await;
            let mut g = w.detach_generation();
            MultiWorker::drain_generation(&mut g).await;
            MultiWorker::force_close_generation(&mut g).await;
            w.stop().await;
        });
        assert!(started.elapsed() < Duration::from_secs(2));
    }
    /// 応答しないワーカがいても `join_all` / `force_close` は期限内に戻る。
    #[test]
    fn join_all_returns_within_deadline_when_worker_unresponsive() {
        let rt = Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            // 受信側を持つだけで読まないワーカ。ack は返らない。
            let (tx, _rx) = mpsc::channel::<Cmd>(1);
            let mut w = MultiWorker {
                workers: vec![WorkerHandle {
                    tx,
                    active: Arc::new(AtomicUsize::new(0)),
                    done: None,
                    thread: None,
                }],
                cursor: 0,
                generation: 0,
            };
            let started = std::time::Instant::now();
            w.join_all().await;
            assert!(started.elapsed() < Duration::from_secs(2));
        });
    }

    /// 応答しないワーカがいても `force_close` は期限内に戻る。
    #[test]
    fn force_close_returns_within_deadline_when_worker_unresponsive() {
        let rt = Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            // 受信側を持つだけで読まないワーカ（容量 1 を埋めて送信も詰まらせる）。
            let (tx, _rx) = mpsc::channel::<Cmd>(1);
            let (ack, _ack_rx) = oneshot::channel();
            tx.try_send(Cmd::JoinAll { ack }).unwrap();
            let started = std::time::Instant::now();
            let _ = tokio::time::timeout(
                WORKER_STOP_WAIT,
                request_all(vec![tx], |ack| Cmd::ForceClose { ack }),
            )
            .await;
            assert!(started.elapsed() < Duration::from_secs(2));
        });
    }

    /// 未完了のタスクがある世代の drain は、応答待ちの固定打ち切りで「完了」を返さない。
    /// 期限は呼び出し側の `within_grace` だけが評価する。
    #[test]
    fn drain_generation_is_not_cut_short_by_worker_stop_wait() {
        let rt = Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            // 受信側を持つだけで読まないワーカ。ack は返らない。
            let (tx, _rx) = mpsc::channel::<Cmd>(8);
            let mut gen_ = MultiGeneration {
                id: 0,
                senders: vec![tx],
            };
            let grace = WORKER_STOP_WAIT * 3;
            let started = std::time::Instant::now();
            let out =
                super::super::within_grace(grace, MultiWorker::drain_generation(&mut gen_)).await;
            assert!(out.is_none());
            assert!(started.elapsed() >= grace);
        });
    }

    /// WebSocket 委譲後も、`UpgradeCancel` へ載せたガードが取り出し先で生きている間は
    /// active 数が維持され、解放で戻る（least-conn から長寿命セッションが消えない）。
    #[cfg(feature = "websocket")]
    #[test]
    fn guard_survives_via_cancel_keepalive_until_dropped() {
        let counter = Arc::new(AtomicUsize::new(0));
        let guard = ActiveGuard::new(&counter);
        let mut cancel = UpgradeCancel::disabled().with_keepalive(Box::new(guard));
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        // try_handle_upgrade はセッションタスクへ move する側。取り出した値が生存中は維持される。
        let kept = cancel.take_keepalive();
        drop(cancel);
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        drop(kept);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
    }
}

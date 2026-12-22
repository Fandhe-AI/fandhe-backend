//! N ワーカの [`WorkerSet`]（ADR-3 の腕 (b)、イシュー #1125）。
//!
//! accept は acceptor（呼び出し側のランタイム）の 1 か所で行い、接続を専用 OS スレッド上の
//! `LocalRuntime` へ有界チャネルで配る。`max_connections` の共有セマフォは変えない（全体の
//! 上限のまま）。ワーカ停止は fail-fast（`poll_failure` が検知し、acceptor が全ワーカを止めて
//! `Err`）で、ハンドラの panic は接続タスクに閉じる（#1127）。
//! shutdown・世代キャンセル・`SessionDrain` は協調層が全ワーカへ届ける（#1126）。
//!
//! least-conn の `active` は接続の寿命で数える。WebSocket へ委譲された後も、`ActiveGuard` を
//! `UpgradeCancel` の keepalive 経由でセッションタスクへ引き継ぎ、セッション終了まで計上する。

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::runtime::{Builder, LocalOptions};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Interval, MissedTickBehavior};

use super::{Conn, WorkerFailure, WorkerSet};
use crate::diagnostics::{DiagnosticEvent, Diagnostics};
use crate::per_core::stats::{BUSY_WINDOW, SAMPLE_INTERVAL, StatsBoard};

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
    stream: std::net::TcpStream,
    conn: Conn,
    generation: u64,
    guard: Option<ActiveGuard>,
}

/// ワーカへのコマンド。接続と同じチャネルに流し、接続と世代操作の順序を保つ。
enum Cmd {
    Conn(ConnJob),
    /// 対象の接続がすべて終わったら応答する。
    Drain(Waiter),
    /// 対象の接続を強制 abort し、回収してから応答する。
    ForceClose(Waiter),
    /// 試験用の故障注入。ワーカのループを panic させる。
    #[cfg(test)]
    InjectPanic,
    Stop,
}

/// コマンドの対象と応答先。
struct Waiter {
    /// 対象の世代。`None` は全世代。
    generation: Option<u64>,
    ack: oneshot::Sender<()>,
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
    /// 最初に記録したワーカ停止。
    failed: Option<usize>,
    /// `poll_failure` が `failed` を報告済みか。
    failure_reported: bool,
    stats: Arc<StatsBoard>,
    diagnostics: Arc<dyn Diagnostics>,
    loop_lag_threshold: Duration,
    /// 遅延判定の周期。ランタイム内で最初に poll されたときに作る。
    lag_tick: Option<Interval>,
    /// 閾値超過を通知済みのワーカ（エッジトリガ）。
    lagging: Vec<bool>,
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
        stats: Arc<StatsBoard>,
        diagnostics: Arc<dyn Diagnostics>,
        loop_lag_threshold: Duration,
    ) -> io::Result<Self> {
        let capacity = usize::try_from(permit_total)
            .ok()
            .and_then(|permits| permits.checked_add(CONTROL_MARGIN))
            .filter(|c| *c <= tokio::sync::Semaphore::MAX_PERMITS)
            .ok_or_else(|| {
                io::Error::other("max_connections がこの環境のチャネル容量に収まりません")
            })?;
        let mut this = Self {
            workers: Vec::with_capacity(count),
            generation: 0,
            cursor: 0,
            failed: None,
            failure_reported: false,
            stats,
            diagnostics,
            loop_lag_threshold,
            lag_tick: None,
            lagging: vec![false; count],
        };
        if let Err(err) = this.spawn_workers(count, capacity, max_blocking_threads) {
            this.abort_start();
            return Err(err);
        }
        Ok(this)
    }

    /// `count` 本のスレッドを起動し、全員の準備完了を待つ。起動できたものは `self.workers` に入る。
    /// 途中で失敗しても止めない（後始末は `start` が `abort_start` で行う）。
    fn spawn_workers(
        &mut self,
        count: usize,
        capacity: usize,
        max_blocking_threads: usize,
    ) -> io::Result<()> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<io::Result<()>>();
        for id in 0..count {
            #[cfg(test)]
            let panic_before_ready = tests::inject_start_fault(id, &ready_tx)?;
            let (tx, rx) = mpsc::channel(capacity);
            let (done_tx, done_rx) = oneshot::channel();
            let ready = ready_tx.clone();
            let board = Arc::clone(&self.stats);
            let thread = std::thread::Builder::new()
                .name(format!("fandhe-per-core-w{id}"))
                .spawn(move || {
                    #[cfg(test)]
                    assert!(!panic_before_ready, "試験用の故障注入");
                    run_worker(id, rx, max_blocking_threads, ready, done_tx, board);
                })?;
            self.workers.push(WorkerHandle {
                tx,
                active: Arc::clone(&self.stats.cell(id).connections),
                done: Some(done_rx),
                thread: Some(thread),
            });
        }
        drop(ready_tx);
        for _ in 0..count {
            ready_rx
                .recv()
                .map_err(|_| io::Error::other("ワーカスレッドが起動中に終了しました"))??;
        }
        Ok(())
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

    /// `stop` より前にワーカスレッドが終わっていれば、停止として記録する。
    /// `cx` があれば未終了のワーカの waker を登録する。
    fn observe_done(&mut self, mut cx: Option<&mut Context<'_>>) {
        for (i, w) in self.workers.iter_mut().enumerate() {
            let Some(done) = w.done.as_mut() else {
                continue;
            };
            // 正常終了 `Ok` も panic による sender の drop `Err` も、`stop` 前なら異常として扱う。
            let ended = match cx.as_deref_mut() {
                Some(cx) => std::pin::Pin::new(done).poll(cx).is_ready(),
                None => !matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
            };
            if ended {
                w.done = None;
                self.failed.get_or_insert(i);
            }
        }
    }

    /// 各ワーカの heartbeat の超過を閾値と比べ、超えた時点で 1 回だけ通知する。
    fn check_loop_lag(&mut self) {
        for id in 0..self.lagging.len() {
            match self.stats.beat_overdue(id) {
                Some(lag) if lag >= self.loop_lag_threshold => {
                    if !self.lagging[id] {
                        self.lagging[id] = true;
                        crate::diagnostics::emit(
                            &*self.diagnostics,
                            DiagnosticEvent::PerCoreWorkerLoopLag {
                                worker: id,
                                lag,
                                threshold: self.loop_lag_threshold,
                            },
                        );
                    }
                }
                _ => self.lagging[id] = false,
            }
        }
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

/// 全 `senders` へ `generation`（`None` は全世代）宛てのコマンドを送り、全員の応答を待つ。
/// ワーカが消えて応答が来ない場合は「完了」として扱う（ハングさせない）。
async fn request_all(
    senders: &[mpsc::Sender<Cmd>],
    generation: Option<u64>,
    make: fn(Waiter) -> Cmd,
) {
    let mut acks = Vec::with_capacity(senders.len());
    for tx in senders {
        let (ack, rx) = oneshot::channel();
        if tx.send(make(Waiter { generation, ack })).await.is_ok() {
            acks.push(rx);
        }
    }
    for rx in acks {
        let _ = rx.await;
    }
}

/// [`request_all`] を `WORKER_STOP_WAIT` で打ち切る（送信と応答待ちで共通の期限）。応答しない
/// ワーカがいても有界時間で戻すため（`run_until` は grace + ε で戻る）。
async fn request_all_bounded(
    senders: &[mpsc::Sender<Cmd>],
    generation: Option<u64>,
    make: fn(Waiter) -> Cmd,
) {
    let _ = tokio::time::timeout(WORKER_STOP_WAIT, request_all(senders, generation, make)).await;
}

impl WorkerSet for MultiWorker {
    const AWAIT_SESSION_DRAIN_BEFORE_STOP: bool = true;

    type Generation = MultiGeneration;

    fn spawn(&mut self, stream: TcpStream, conn: Conn) {
        // reactor の登録を外して他スレッドのランタイムへ渡す。失敗したら接続ごと drop する。
        let Ok(stream) = stream.into_std() else {
            return;
        };
        let n = self.workers.len();
        let start = self.cursor;
        self.cursor = (start + 1) % n;
        let first = pick_least_conn(n, start, |i| self.workers[i].active.load(Ordering::Relaxed));
        let mut cmd = Cmd::Conn(ConnJob {
            stream,
            conn,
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
                Err(TrySendError::Full(c)) => cmd = c,
                Err(TrySendError::Closed(c)) => {
                    // 受信側が無い = ワーカの停止。次の `poll_failure` が報告する。
                    self.failed.get_or_insert((first + off) % n);
                    cmd = c;
                }
            }
        }
        // 全ワーカへ渡せなかった。drop で permit と fd が戻る（fail-closed）。
    }

    fn poll_failure(&mut self, cx: &mut Context<'_>) -> Poll<WorkerFailure> {
        if self.failed.is_none() {
            self.observe_done(Some(cx));
        }
        if let Some(worker) = self.failed
            && !self.failure_reported
        {
            self.failure_reported = true;
            return Poll::Ready(WorkerFailure { worker });
        }
        // 周期の遅延判定（acceptor 側。ワーカが塞がっていても判定できる）。
        let tick = self.lag_tick.get_or_insert_with(|| {
            let mut t = tokio::time::interval(SAMPLE_INTERVAL);
            t.set_missed_tick_behavior(MissedTickBehavior::Skip);
            t
        });
        let mut ticked = false;
        while tick.poll_tick(cx).is_ready() {
            ticked = true;
        }
        if ticked {
            self.check_loop_lag();
        }
        Poll::Pending
    }

    fn failed_worker(&mut self) -> Option<usize> {
        if self.failed.is_none() {
            self.observe_done(None);
        }
        self.failed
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
        // 正常終了側の応答待ちも期限で打ち切る。
        // 期限切れでも呼び出し側は force_close を呼ばず、続く `stop` でワーカごと止める。
        request_all_bounded(&self.senders(), None, Cmd::Drain).await;
    }

    async fn force_close(&mut self) {
        request_all_bounded(&self.senders(), None, Cmd::ForceClose).await;
    }

    async fn drain_generation(generation: &mut Self::Generation) {
        // 期限は呼び出し側の `within_grace`（世代ごとに 1 点）だけで評価する。ここで打ち切ると
        // 未完了でも「完了」と見なされ、超過時の強制クローズと通知が走らない。
        request_all(&generation.senders, Some(generation.id), Cmd::Drain).await;
    }

    async fn force_close_generation(generation: &mut Self::Generation) {
        request_all_bounded(&generation.senders, Some(generation.id), Cmd::ForceClose).await;
    }

    async fn stop(&mut self) {
        // 以降の終了は正常停止（`failed_worker` は呼び出し側が先に確認する）。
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
    id: usize,
    rx: mpsc::Receiver<Cmd>,
    max_blocking_threads: usize,
    ready: std::sync::mpsc::Sender<io::Result<()>>,
    done: oneshot::Sender<()>,
    board: Arc<StatsBoard>,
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
    // 送信口を持ち続けると、報告の前に panic したワーカがいるとき `start` の受信が終わらない。
    drop(ready);
    // panic で巻き戻っても heartbeat を無効にする（停止後の遅延が増え続けて見えるのを防ぐ）。
    let _clear = ClearBeat(Arc::clone(&board), id);
    board.beat(id, Duration::ZERO);
    rt.spawn_local(heartbeat(id, Arc::clone(&board), rt.metrics()));
    rt.block_on(worker_loop(rx));
    // blocking タスクの完了を待たずに止める（stop の有界性のため）。
    rt.shutdown_timeout(Duration::ZERO);
    let _ = done.send(());
}

struct ClearBeat(Arc<StatsBoard>, usize);

impl Drop for ClearBeat {
    fn drop(&mut self) {
        self.0.clear_beat(self.1);
    }
}

/// ワーカ上の監視タスク。`SAMPLE_INTERVAL` ごとに heartbeat・tick の超過・busy 率を書く。
/// 遅延の判定と通知は acceptor 側が行う（塞がっている間はこのタスクが動けないため）。
#[cfg_attr(not(target_has_atomic = "64"), allow(unused_variables))]
async fn heartbeat(id: usize, board: Arc<StatsBoard>, metrics: tokio::runtime::RuntimeMetrics) {
    let mut prev = std::time::Instant::now();
    #[cfg(target_has_atomic = "64")]
    let (mut window_start, mut window_busy) = (prev, metrics.worker_total_busy_duration(0));
    loop {
        tokio::time::sleep(SAMPLE_INTERVAL).await;
        let now = std::time::Instant::now();
        board.beat(id, now.duration_since(prev).saturating_sub(SAMPLE_INTERVAL));
        prev = now;
        #[cfg(target_has_atomic = "64")]
        {
            let elapsed = now.duration_since(window_start);
            if elapsed >= BUSY_WINDOW {
                let busy = metrics.worker_total_busy_duration(0);
                let ratio = busy.saturating_sub(window_busy).as_secs_f64() / elapsed.as_secs_f64();
                board.set_busy_ratio(id, ratio.min(1.0));
                (window_start, window_busy) = (now, busy);
            }
        }
    }
}

/// 世代ごとの接続タスクと、完了待ちの応答先。
#[derive(Default)]
struct WorkerState {
    sets: HashMap<u64, JoinSet<()>>,
    waiters: Vec<Waiter>,
    newest: u64,
}

impl WorkerState {
    /// 完了済みタスクを回収し、待ちが満たされた応答を返す。waker は未完了の `JoinSet` に登録される。
    fn poll_progress(&mut self, cx: &mut Context<'_>) {
        for set in self.sets.values_mut() {
            // ハンドラの panic は `JoinError` になる。ここで捨てるので、panic した接続だけが
            // 終わり、ワーカと他の接続には影響しない（`unhandled_panic` には頼らない）。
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
            stream,
            conn,
            generation,
            guard,
        } = job;
        // WebSocket 委譲ではセッションが別タスクへ移るため、ガードは cancel 経由でそこへ渡し、
        // セッション終了まで least-conn の active 数に残す。
        #[cfg(feature = "websocket")]
        let (conn, guard) = {
            let mut conn = conn;
            if let Some(g) = guard {
                conn.cancel = conn.cancel.with_keepalive(Box::new(g));
            }
            (conn, None::<ActiveGuard>)
        };
        // 登録に失敗したら接続ごと drop する（permit も戻る）。
        let Ok(stream) = TcpStream::from_std(stream) else {
            return;
        };
        self.newest = self.newest.max(generation);
        let set = self.sets.entry(generation).or_default();
        set.spawn(conn.serve(stream, guard));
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
            Cmd::Drain(waiter) => {
                state.waiters.push(waiter);
                state.settle();
            }
            Cmd::ForceClose(Waiter { generation, ack }) => {
                for (id, set) in &mut state.sets {
                    if generation.is_none_or(|g| g == *id) {
                        set.shutdown().await;
                    }
                }
                state.settle();
                let _ = ack.send(());
            }
            #[cfg(test)]
            Cmd::InjectPanic => panic!("試験用の故障注入"),
            Cmd::Stop => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::net::SocketAddr;
    use std::sync::Mutex;

    use fandhe_backend_http::request::RequestHead;
    use fandhe_backend_http::response::Response;
    use fandhe_backend_routes::HandlerFuture;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::Semaphore;

    use super::*;
    #[cfg(feature = "websocket")]
    use crate::plugin::UpgradeCancel;
    use crate::server::{Handler, Server};

    /// 起こるはずの事象を待つ上限。届いたら失敗とみなす。
    const GUARD: Duration = Duration::from_secs(10);

    async fn bounded<F: Future>(what: &str, fut: F) -> F::Output {
        match tokio::time::timeout(GUARD, fut).await {
            Ok(out) => out,
            Err(_) => panic!("{what}が {GUARD:?} 以内に終わらない"),
        }
    }

    fn no_diagnostics() -> Arc<dyn Diagnostics> {
        Arc::new(|_event: &DiagnosticEvent<'_>| {})
    }

    fn start_test_workers(n: usize) -> MultiWorker {
        MultiWorker::start(
            n,
            16,
            2,
            StatsBoard::new(n),
            no_diagnostics(),
            Duration::from_secs(10),
        )
        .unwrap()
    }

    /// スレッドを持たない `MultiWorker`（周期判定の単体試験用）。
    fn bare_workers(n: usize, stats: Arc<StatsBoard>, threshold: Duration) -> MultiWorker {
        MultiWorker {
            workers: Vec::new(),
            generation: 0,
            cursor: 0,
            failed: None,
            failure_reported: false,
            stats,
            diagnostics: no_diagnostics(),
            loop_lag_threshold: threshold,
            lag_tick: None,
            lagging: vec![false; n],
        }
    }

    fn current_thread_rt() -> tokio::runtime::Runtime {
        Builder::new_current_thread().enable_all().build().unwrap()
    }

    /// 起動の途中で起こす失敗（値は対象のワーカ ID）。
    #[derive(Clone, Copy)]
    enum StartFault {
        /// スレッドを生成できない。
        Spawn(usize),
        /// スレッドは動いたが、準備の失敗を報告する。
        Ready(usize),
        /// 準備を報告する前に、スレッドが panic する。
        PanicBeforeReady(usize),
    }

    thread_local! {
        /// `MultiWorker::start` を呼ぶスレッドだけに効く（並列に走る他の試験へ漏らさない）。
        static START_FAULT: Cell<Option<StartFault>> = const { Cell::new(None) };
    }

    /// 戻り値が `true` なら、起動するスレッドを準備の報告前に panic させる。
    pub(super) fn inject_start_fault(
        id: usize,
        ready: &std::sync::mpsc::Sender<io::Result<()>>,
    ) -> io::Result<bool> {
        let fault = || io::Error::other("試験用の起動失敗");
        match START_FAULT.get() {
            Some(StartFault::Spawn(n)) if n == id => return Err(fault()),
            Some(StartFault::Ready(n)) if n == id => ready.send(Err(fault())).unwrap(),
            Some(StartFault::PanicBeforeReady(n)) if n == id => return Ok(true),
            _ => {}
        }
        Ok(false)
    }

    /// 起動の途中で失敗したら、`start` は起動済みのワーカを止めて join してから `Err` を返す。
    #[test]
    fn failed_start_stops_already_started_workers() {
        let injected = "試験用の起動失敗";
        let died = "ワーカスレッドが起動中に終了しました";
        for (fault, want) in [
            (StartFault::Spawn(2), injected),
            (StartFault::Ready(1), injected),
            (StartFault::PanicBeforeReady(1), died),
        ] {
            let stats = StatsBoard::new(3);
            let board = Arc::clone(&stats);
            let (tx, rx) = std::sync::mpsc::channel();
            // `start` が戻らない不具合を、試験の停止ではなく失敗にするため、別スレッドで呼ぶ。
            std::thread::spawn(move || {
                START_FAULT.set(Some(fault));
                let threshold = Duration::from_secs(10);
                let result = MultiWorker::start(3, 16, 2, board, no_diagnostics(), threshold);
                let _ = tx.send(result.err().map(|err| err.to_string()));
            });
            let err = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("start は有界時間で戻る");
            assert_eq!(err.as_deref(), Some(want));
            // ワーカスレッドは終了まで `stats` を持つ。待たずに 1 なら、全員が終わっている。
            assert_eq!(Arc::strong_count(&stats), 1);
        }
    }

    #[test]
    fn injected_panic_is_reported_once_as_worker_failure() {
        let rt = current_thread_rt();
        let mut w = start_test_workers(2);
        rt.block_on(async {
            let pending = std::future::poll_fn(|cx| Poll::Ready(w.poll_failure(cx).is_pending()));
            assert!(pending.await, "停止前は Pending");
            w.senders()[0].send(Cmd::InjectPanic).await.unwrap();
            let failure = std::future::poll_fn(|cx| w.poll_failure(cx));
            let failure = bounded("停止の検知", failure).await;
            assert_eq!(failure, WorkerFailure { worker: 0 });
            // 報告は 1 度だけ。記録は残る。
            let again = std::future::poll_fn(|cx| Poll::Ready(w.poll_failure(cx).is_pending()));
            assert!(again.await);
            assert_eq!(w.failed_worker(), Some(0));
            w.stop().await;
        });
    }

    #[test]
    fn graceful_stop_is_not_reported_as_failure() {
        let rt = current_thread_rt();
        let mut w = start_test_workers(2);
        rt.block_on(async {
            assert_eq!(w.failed_worker(), None);
            w.join_all().await;
            assert_eq!(w.failed_worker(), None);
            w.stop().await;
            assert_eq!(w.failed_worker(), None);
        });
    }

    #[test]
    fn loop_lag_is_edge_triggered_and_rearms_after_recovery() {
        let count = Arc::new(Mutex::new(Vec::<(usize, Duration)>::new()));
        let sink = Arc::clone(&count);
        let board = StatsBoard::new(1);
        // 記録から判定までの間に試験のスレッドが少し止まっても、超過とみなされない長さにする。
        let threshold = Duration::from_millis(500);
        let mut w = bare_workers(1, Arc::clone(&board), threshold);
        w.diagnostics = Arc::new(move |event: &DiagnosticEvent<'_>| {
            if let DiagnosticEvent::PerCoreWorkerLoopLag { worker, lag, .. } = event {
                sink.lock().unwrap().push((*worker, *lag));
            }
        });
        let stall = || {
            while board.beat_overdue(0).unwrap() < threshold {
                std::thread::sleep(SAMPLE_INTERVAL);
            }
        };
        board.beat(0, Duration::ZERO);
        w.check_loop_lag();
        assert!(count.lock().unwrap().is_empty(), "遅延が無いのに通知した");
        stall();
        w.check_loop_lag();
        w.check_loop_lag();
        assert_eq!(count.lock().unwrap().len(), 1, "超過中は 1 回だけ");
        board.beat(0, Duration::ZERO);
        w.check_loop_lag();
        stall();
        w.check_loop_lag();
        let seen = count.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "回復後に再び通知できる");
        assert!(seen.iter().all(|(id, lag)| *id == 0 && *lag >= threshold));
    }

    /// 門が開くまで応答しないハンドラ。経過時間に頼らずに、要求を処理中のまま保つ。
    #[derive(Clone)]
    struct GatedHandler {
        /// ハンドラに届いた要求の数だけ permit が増える。
        entered: Arc<Semaphore>,
        /// `close` で開く。
        gate: Arc<Semaphore>,
    }

    impl GatedHandler {
        fn new() -> Self {
            Self {
                entered: Arc::new(Semaphore::new(0)),
                gate: Arc::new(Semaphore::new(0)),
            }
        }

        async fn wait_entered(&self, n: u32) {
            let entered = bounded("要求の到着", self.entered.acquire_many(n)).await;
            entered.unwrap().forget();
        }

        fn open(&self) {
            self.gate.close();
        }
    }

    impl Handler for GatedHandler {
        fn handle(&self, _head: &RequestHead, _body: &[u8]) -> HandlerFuture {
            self.entered.add_permits(1);
            let gate = Arc::clone(&self.gate);
            Box::pin(async move {
                assert!(gate.acquire().await.is_err(), "門は閉じる以外で開かない");
                Response::new(200, b"ok".to_vec()).with_content_type("text/plain")
            })
        }
    }

    async fn one_request(addr: SocketAddr) -> Vec<u8> {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        out
    }

    /// 応答が欠けずに届いたこと（ステータス・ヘッダ・ボディ）を確かめる。
    #[track_caller]
    fn assert_ok_response(raw: &[u8]) {
        let text = String::from_utf8_lossy(raw).to_ascii_lowercase();
        assert!(text.starts_with("http/1.1 200 ok\r\n"), "{text}");
        assert!(text.contains("\r\ncontent-type: text/plain\r\n"), "{text}");
        assert!(text.contains("\r\ncontent-length: 2\r\n"), "{text}");
        assert!(text.ends_with("\r\n\r\nok"), "{text}");
    }

    /// 旧世代の強制クローズと終了待ちは、新世代の処理中の接続に触れず、その完了も待たない。
    #[test]
    fn generation_commands_leave_the_newer_generation_running() {
        let rt = current_thread_rt();
        let mut w = start_test_workers(1);
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let handler = GatedHandler::new();
            let server = Arc::new(Server::new().handler(handler.clone()));
            let limit = Arc::new(tokio::sync::Semaphore::new(2));
            let dispatch = async |w: &mut MultiWorker| {
                let (stream, peer_addr) = listener.accept().await.unwrap();
                let conn = Conn {
                    server: Arc::clone(&server),
                    peer_addr,
                    permit: Arc::clone(&limit).try_acquire_owned().unwrap(),
                    shutdown_flag: Arc::default(),
                    cancel: crate::plugin::UpgradeCancel::disabled(),
                };
                w.spawn(stream, conn);
            };
            let old_client = tokio::spawn(one_request(addr));
            dispatch(&mut w).await;
            let mut old = w.detach_generation();
            let new_client = tokio::spawn(one_request(addr));
            dispatch(&mut w).await;
            handler.wait_entered(2).await;

            MultiWorker::force_close_generation(&mut old).await;
            bounded("旧世代の終了待ち", MultiWorker::drain_generation(&mut old)).await;
            // 新世代を遅れて切る不具合も見つけるため、強制クローズの待ちより長く空ける。
            tokio::time::sleep(WORKER_STOP_WAIT * 2).await;
            assert_eq!(limit.available_permits(), 1, "旧世代の permit だけが戻る");
            assert!(!new_client.is_finished(), "新世代の完了を待っている");
            assert!(
                old_client.await.unwrap().is_empty(),
                "旧世代は応答前に閉じる"
            );
            handler.open();
            assert_ok_response(&new_client.await.unwrap());
            w.stop().await;
        });
    }

    /// 1 本が死ぬと、生き残りの in-flight は grace 内で完走し、全ワーカが止まって `Err` になる。
    #[test]
    fn worker_death_fails_fast_after_survivor_finishes() {
        let rt = current_thread_rt();
        rt.block_on(async {
            let stopped = Arc::new(Mutex::new(Vec::<usize>::new()));
            let sink = Arc::clone(&stopped);
            let handler = GatedHandler::new();
            let bound = Server::new()
                .handler(handler.clone())
                .shutdown_grace_period(GUARD)
                .diagnostics(move |event: &DiagnosticEvent<'_>| {
                    if let DiagnosticEvent::PerCoreWorkerStopped { worker } = event {
                        sink.lock().unwrap().push(*worker);
                    }
                })
                .bind("127.0.0.1:0")
                .await
                .unwrap();
            let addr = bound.local_addr().unwrap();
            let workers = MultiWorker::start(
                2,
                bound.permit_total(),
                2,
                StatsBoard::new(2),
                Arc::clone(&bound.server().diagnostics),
                Duration::from_secs(10),
            )
            .unwrap();
            let killer = workers.senders()[0].clone();
            let run = tokio::spawn(bound.run_loop_with(std::future::pending::<()>(), workers));

            let (c0, c1) = (
                tokio::spawn(one_request(addr)),
                tokio::spawn(one_request(addr)),
            );
            handler.wait_entered(2).await;
            killer.send(Cmd::InjectPanic).await.unwrap();
            // 停止の手順に入ってから応答させる。
            bounded("ワーカ停止の通知", async {
                while stopped.lock().unwrap().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await;
            // 猶予より早く生き残りを切る不具合を見つけるため、停止の手順がひと通り進む時間を空ける。
            tokio::time::sleep(WORKER_STOP_WAIT * 2).await;
            let opened = std::time::Instant::now();
            handler.open();

            let (r0, r1) = (c0.await.unwrap(), c1.await.unwrap());
            let ok = |r: &[u8]| r.starts_with(b"HTTP/1.1 200");
            assert!(
                ok(&r0) != ok(&r1),
                "生き残り側だけが完走する: {r0:?} / {r1:?}"
            );
            let done = if ok(&r0) { &r0 } else { &r1 };
            assert_ok_response(done);

            let result = run.await.unwrap();
            let err = result.expect_err("ワーカ停止は Err");
            assert!(err.to_string().contains("ワーカ 0"), "{err}");
            // 上の待ちを含めず、応答を許してから戻るまでを測る。猶予（`GUARD`）より十分に短い。
            let elapsed = opened.elapsed();
            assert!(
                elapsed < Duration::from_secs(3),
                "猶予を使い切らずに戻る: {elapsed:?}"
            );
            assert_eq!(*stopped.lock().unwrap(), vec![0], "通知はちょうど 1 回");
            // listener は閉じられ、以後の接続は拒否される（Windows では失敗が返るまで約 2 秒かかる）。
            let late = bounded("接続の拒否", tokio::net::TcpStream::connect(addr)).await;
            assert!(late.is_err());
        });
    }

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
        let mut w = start_test_workers(2);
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
            let mut w = bare_workers(1, StatsBoard::new(1), Duration::from_millis(100));
            w.workers = vec![WorkerHandle {
                tx,
                active: Arc::new(AtomicUsize::new(0)),
                done: None,
                thread: None,
            }];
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
            let generation = None;
            tx.try_send(Cmd::Drain(Waiter { generation, ack })).unwrap();
            let started = std::time::Instant::now();
            request_all_bounded(&[tx], None, Cmd::ForceClose).await;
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

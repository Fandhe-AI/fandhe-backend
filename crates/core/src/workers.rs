//! ワーカ集合の協調層（ADR-3 の L3 第 1 段、イシュー #1123）。
//!
//! shutdown 伝播・grace 期限・`JoinSet` の回収と abort・permit 回収・世代キャンセル・
//! `SessionDrain` の呼び出しを [`Coordinator`] に集約する。現行経路は [`SingleWorker`]
//! （ワーカ数 1）として載る。型と trait はすべて `pub(crate)` で、利用者へは公開しない。
//! 順序契約は `docs/design/worker-set-coordination.md` 5 章を参照。
//!
//! grace 期限は [`grace_deadline`] の 1 か所だけで計算する（ワーカごとに `timeout(grace)` を
//! 重ねない）。最終 shutdown は期限を 1 度だけ確定し、permit 回収と `SessionDrain` の
//! 完了待ちで共有する。

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::JoinSet;

use crate::plugin::{GenerationCancel, SessionDrain, UpgradeCancel};
use crate::server::{Server, handle_connection_with_permit};

#[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
pub(crate) mod multi;

/// grace 超過強制クローズ（`ShutdownGraceExceeded`）通知の OS スレッド切り離し後、`run_until` が
/// その完了を待つ有界時間。
///
/// 通知は OS スレッドで行う fire-and-forget だが、これを一切待たずに `run_until` が返ると、
/// 呼び出し元が返却直後にプロセスを終了する使い方では通知スレッドが 1 度もスケジュールされず
/// 失われうる。既定シンク（同期 `eprintln!` 1 行）を含む大半のシンクはこの時間内に完了するため、
/// 実質的に「返却前に通知済み」となる。契約違反（ブロッキング I/O）のシンクが完了しない場合は
/// 待機を打ち切って fire-and-forget へフォールバックするため、`run_until` の
/// 「`shutdown_grace_period` + ε 以内に必ず戻る」契約（`docs/design/graceful-shutdown.md`）は破らない。
/// 値は ε の一部として十分小さく取る（`docs/design/diagnostics-sink.md` 9 節）。
const SHUTDOWN_NOTIFY_FLUSH_WAIT: Duration = Duration::from_millis(200);

/// ワーカ停止の報告（fail-fast の入力）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkerFailure {
    /// 停止したワーカの ID。
    pub(crate) worker: usize,
}

/// accept 済みの 1 接続について、ストリーム以外にワーカへ渡すもの（permit と、属する世代のハンドル）。
///
/// ストリームは含めない。per-core では reactor の登録を外した形で別スレッドへ渡すため。
pub(crate) struct Conn {
    pub(crate) server: Arc<Server>,
    pub(crate) peer_addr: SocketAddr,
    pub(crate) permit: OwnedSemaphorePermit,
    pub(crate) shutdown_flag: Arc<AtomicBool>,
    pub(crate) cancel: UpgradeCancel,
}

impl Conn {
    /// 接続を最後まで処理する future を返す。`keep` は処理の終わりまで保持する（per-core の active 数）。
    ///
    /// `async fn` にせず、`async move` に入れる前に分解する。`self` のまま捕まえると、分解後の値と
    /// 二重に場所を取り、接続ごとの future が大きくなるため。
    pub(crate) fn serve(
        self,
        stream: TcpStream,
        keep: impl Send,
    ) -> impl Future<Output = ()> + Send {
        let Self {
            server,
            peer_addr,
            permit,
            shutdown_flag,
            cancel,
        } = self;
        async move {
            let _keep = keep;
            // permit は WebSocket 委譲時に `handle_connection_with_permit` 内部で専用タスクへ
            // move されうる。move された場合ここでの drop は無 op（`None`）で、二重解放しない。
            handle_connection_with_permit(
                &server,
                stream,
                Some(permit),
                &shutdown_flag,
                Some(peer_addr),
                cancel,
            )
            .await;
        }
    }
}

/// ワーカ集合の境界。静的ディスパッチ専用（`dyn` にしない）。
///
/// 非同期メソッドは `tokio::spawn` される future に含まれるため、`Send` を契約に含める。
pub(crate) trait WorkerSet: Send + 'static {
    /// `true` なら最終 shutdown で `SessionDrain` の完了を（共通の grace 期限まで）待ってから
    /// `stop` する。ワーカのランタイムを止める前に drain を終えるための契約
    /// （`docs/design/worker-set-coordination.md` 5.2）。ワーカ数 1 は現行どおり待たない。
    const AWAIT_SESSION_DRAIN_BEFORE_STOP: bool;

    /// 切り離した 1 世代ぶんのタスク集合。
    type Generation: Send + 'static;

    /// accept 済みの接続を現行世代のワーカへ渡す。
    fn spawn(&mut self, stream: TcpStream, conn: Conn);

    /// 完了済みタスクを非ブロッキングで全件回収する。
    fn reap(&mut self);

    /// 現行世代を切り離して返し、空の新世代に替える。
    fn detach_generation(&mut self) -> Self::Generation;

    /// 全タスクを最後まで回収する。
    fn join_all(&mut self) -> impl Future<Output = ()> + Send + '_;

    /// 全タスクを強制 abort して回収する。
    fn force_close(&mut self) -> impl Future<Output = ()> + Send + '_;

    /// 切り離した世代のタスクを最後まで回収する。
    fn drain_generation(generation: &mut Self::Generation) -> impl Future<Output = ()> + Send + '_;

    /// 切り離した世代のタスクを強制 abort して回収する。
    fn force_close_generation(
        generation: &mut Self::Generation,
    ) -> impl Future<Output = ()> + Send + '_;

    /// ワーカの停止を検知する。停止（`stop` 前の終了）を 1 度だけ `Ready` で返す。
    /// 同時に、acceptor 側の周期処理（遅延の判定）を進める。ワーカ数 1 は常に `Pending`
    /// （waker を登録せず、単相化で消える）。
    fn poll_failure(&mut self, cx: &mut Context<'_>) -> Poll<WorkerFailure>;

    /// これまでに記録された停止（`poll_failure` の消費済みを含む）。非ブロッキング。
    fn failed_worker(&mut self) -> Option<usize>;

    /// 最終 shutdown の最後に呼ぶ。ワーカ数 1 では何もしない。
    /// 複数ワーカは有界時間（`WORKER_STOP_WAIT`）でスレッドの終了を待つ。
    fn stop(&mut self) -> impl Future<Output = ()> + Send + '_;
}

/// ワーカ数 1 の [`WorkerSet`]。呼び出し側のランタイム上でそのまま動く。
pub(crate) struct SingleWorker {
    join_set: CancelSafeJoinSet,
}

impl SingleWorker {
    pub(crate) fn new() -> Self {
        Self {
            join_set: CancelSafeJoinSet(JoinSet::new()),
        }
    }
}

impl WorkerSet for SingleWorker {
    const AWAIT_SESSION_DRAIN_BEFORE_STOP: bool = false;

    type Generation = CancelSafeJoinSet;

    fn spawn(&mut self, stream: TcpStream, conn: Conn) {
        self.join_set.spawn(conn.serve(stream, ()));
    }

    fn reap(&mut self) {
        // 1 件だけ回収すると accept 待ちの間に完了タスクが溜まるため、尽くす。
        while self.join_set.try_join_next().is_some() {}
    }

    fn detach_generation(&mut self) -> Self::Generation {
        std::mem::replace(&mut self.join_set, CancelSafeJoinSet(JoinSet::new()))
    }

    async fn join_all(&mut self) {
        while self.join_set.join_next().await.is_some() {}
    }

    fn force_close(&mut self) -> impl Future<Output = ()> + Send + '_ {
        self.join_set.shutdown()
    }

    async fn drain_generation(generation: &mut Self::Generation) {
        while generation.join_next().await.is_some() {}
    }

    fn force_close_generation(
        generation: &mut Self::Generation,
    ) -> impl Future<Output = ()> + Send + '_ {
        generation.shutdown()
    }

    fn poll_failure(&mut self, _cx: &mut Context<'_>) -> Poll<WorkerFailure> {
        Poll::Pending
    }

    fn failed_worker(&mut self) -> Option<usize> {
        None
    }

    async fn stop(&mut self) {}
}

/// [`JoinSet`] をラップし、`Drop` 時は `abort_all` ではなく `detach_all` する。
///
/// `run_until` の `Future` が外部で cancel されても、in-flight 接続を abort せず完走させる
/// （`run()` の cancel は accept 停止のみ）。強制 abort は `force_close` 経由の
/// `JoinSet::shutdown` だけが行う。詳細は `docs/design/graceful-shutdown.md`。
pub(crate) struct CancelSafeJoinSet(JoinSet<()>);

impl std::ops::Deref for CancelSafeJoinSet {
    type Target = JoinSet<()>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for CancelSafeJoinSet {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for CancelSafeJoinSet {
    fn drop(&mut self) {
        self.0.detach_all();
    }
}

/// `grace` 後の期限を 1 点で確定する。桁あふれする `grace` は期限なし（`None`）。
/// `Instant + Duration` の panic を避けるため `checked_add` を使う。
fn grace_deadline(grace: Duration) -> Option<tokio::time::Instant> {
    tokio::time::Instant::now().checked_add(grace)
}

/// `fut` を `deadline` までに完了させる。超過なら `None`。期限なしならそのまま待つ。
async fn within_deadline<F: Future>(
    deadline: Option<tokio::time::Instant>,
    fut: F,
) -> Option<F::Output> {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, fut).await.ok(),
        None => Some(fut.await),
    }
}

/// `fut` を `grace` 以内に完了させる。超過なら `None`（期限は呼び出し時点で 1 点に確定する）。
async fn within_grace<F: Future>(grace: Duration, fut: F) -> Option<F::Output> {
    within_deadline(grace_deadline(grace), fut).await
}

/// `rebind()` で切り離した旧世代を、`run_until` をブロックせず背景タスクで drain する。
///
/// grace 内に完了を待ち、超過分は強制クローズして `RebindDrainGraceExceeded` を通知する。
/// 旧世代の permit は現行世代と共有のセマフォ由来のため、最終 shutdown が暗黙に完了を待つ。
/// 冒頭で `old_cancel.fire()` と `session_drain.fire(false)` を 1 回ずつ呼ぶ。
/// 詳細は `docs/design/ws-cancellation-propagation.md` 5.2 節・`docs/design/graceful-shutdown.md`。
pub(crate) fn spawn_generation_drain<W: WorkerSet>(
    mut old_generation: W::Generation,
    old_cancel: GenerationCancel,
    session_drain: SessionDrain,
    grace: Duration,
    diagnostics: Arc<dyn crate::diagnostics::Diagnostics>,
) {
    tokio::spawn(async move {
        old_cancel.fire();
        session_drain.fire(false);
        let drained = within_grace(grace, W::drain_generation(&mut old_generation)).await;
        if drained.is_none() {
            // 強制クローズ（フェイルクローズ）を確定させてから通知する
            // （利用側シンクの異常・遅延が有界時間でのクローズを妨げないようにする）。
            W::force_close_generation(&mut old_generation).await;
            crate::diagnostics::emit(
                &*diagnostics,
                crate::diagnostics::DiagnosticEvent::RebindDrainGraceExceeded { grace },
            );
        }
    });
}

/// 最終 shutdown で listener の accept backlog をどう扱うか。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ShutdownBacklog {
    /// 有界に回収して応答する（通常の shutdown）。
    Serve,
    /// 回収せず破棄する（per-core ワーカ停止の fail-fast）。
    Discard,
}

/// 協調層。現行世代の `shutdown_flag` と [`GenerationCancel`]・`run_until` 全体で 1 個の
/// [`SessionDrain`]・ワーカ集合を束ねる。grace 期限の計算は [`within_grace`] だけが行う。
pub(crate) struct Coordinator<W: WorkerSet> {
    server: Arc<Server>,
    connection_limit: Arc<Semaphore>,
    permit_total: u32,
    shutdown_flag: Arc<AtomicBool>,
    cancel: GenerationCancel,
    session_drain: SessionDrain,
    workers: W,
}

impl<W: WorkerSet> Coordinator<W> {
    pub(crate) fn new(
        server: Arc<Server>,
        connection_limit: Arc<Semaphore>,
        permit_total: u32,
        shutdown_flag: Arc<AtomicBool>,
        session_drain: SessionDrain,
        workers: W,
    ) -> Self {
        Self {
            server,
            connection_limit,
            permit_total,
            shutdown_flag,
            cancel: GenerationCancel::new(),
            session_drain,
            workers,
        }
    }

    /// 完了済みタスクを回収する（ループ先頭で呼ぶ）。
    pub(crate) fn reap(&mut self) {
        self.workers.reap();
    }

    /// ワーカの停止を検知する（`WorkerSet::poll_failure`）。
    pub(crate) fn poll_worker_failure(&mut self, cx: &mut Context<'_>) -> Poll<WorkerFailure> {
        self.workers.poll_failure(cx)
    }

    /// 現行世代の接続としてワーカへ渡す。
    pub(crate) fn dispatch(
        &mut self,
        stream: TcpStream,
        peer_addr: SocketAddr,
        permit: OwnedSemaphorePermit,
    ) {
        let conn = Conn {
            server: Arc::clone(&self.server),
            peer_addr,
            permit,
            shutdown_flag: Arc::clone(&self.shutdown_flag),
            // この接続が属する世代のキャンセルハンドル。WS 委譲が確定した場合のみ消費される。
            cancel: self.cancel.handle(),
        };
        self.workers.spawn(stream, conn);
    }

    /// `listener` の accept 待ちを、待たずに有界（件数と permit）に回収し、現行世代の接続として
    /// ワーカへ渡す。`listener` を drop する直前に呼ぶ（rebind と最終 shutdown で共有）。
    pub(crate) async fn serve_backlog(&mut self, listener: &TcpListener) {
        let drained = crate::server::drain_listener_backlog(
            listener,
            &self.connection_limit,
            crate::server::BACKLOG_DRAIN_LIMIT,
            &*self.server.diagnostics,
        )
        .await;
        for (stream, peer_addr, permit) in drained {
            self.dispatch(stream, peer_addr, permit);
        }
    }

    /// rebind 手順 1: 現行（これから旧世代になる）世代の keep-alive を早期クローズ側へ倒す。
    pub(crate) fn mark_generation_closing(&self) {
        self.shutdown_flag.store(true, Ordering::Relaxed);
    }

    /// rebind 手順 3〜4: 旧世代を切り離して背景 drain へ渡し、新世代へ替える。
    pub(crate) fn rotate_generation(&mut self) {
        let old_generation = self.workers.detach_generation();
        let old_cancel = std::mem::replace(&mut self.cancel, GenerationCancel::new());
        spawn_generation_drain::<W>(
            old_generation,
            old_cancel,
            self.session_drain.clone(),
            self.server.shutdown_grace_period,
            Arc::clone(&self.server.diagnostics),
        );
        self.shutdown_flag = Arc::new(AtomicBool::new(false));
    }

    /// 最終 graceful shutdown。`listener` は発火と backlog 回収の後・permit 回収の前に drop する。
    ///
    /// `backlog` が [`ShutdownBacklog::Serve`] なら、drop 前に accept 待ちの接続を待たず
    /// 有界（件数と permit）に回収して現行世代へ渡す。回収分も共通の grace 期限に従う。
    ///
    /// 戻り値は、`stop` の前に記録されていたワーカ停止（手順の途中で起きた停止を含む）。
    pub(crate) async fn shutdown(
        mut self,
        listener: TcpListener,
        backlog: ShutdownBacklog,
    ) -> Option<usize> {
        // accept 停止: 以降の keep-alive 判定を早期クローズ側へ倒す。
        self.shutdown_flag.store(true, Ordering::Relaxed);
        // grace 期限は 1 点。backlog 回収・permit 回収・drain 完了待ちで共有し、待ちを積み増さない。
        let deadline = grace_deadline(self.server.shutdown_grace_period);
        // 現行世代のキャンセル発火（`docs/design/ws-cancellation-propagation.md` 5.3 節）。
        self.cancel.fire();
        // WebRTC セッションの終端 drain。`cancel.fire()` と同じ位置で呼び発火順序を揃える。
        let drain_done = self.session_drain.fire_tracked(true);
        // 待たない構成（ワーカ数 1）では切り離したままにする（現行どおり）。
        let drain_done = W::AWAIT_SESSION_DRAIN_BEFORE_STOP.then_some(drain_done);
        if backlog == ShutdownBacklog::Serve {
            self.serve_backlog(&listener).await;
        }
        drop(listener);

        // in-flight 完了待ち（grace 上限）。
        let drain_result = within_deadline(
            deadline,
            Arc::clone(&self.connection_limit).acquire_many_owned(self.permit_total),
        )
        .await;

        match drain_result {
            Some(Ok(_permits)) => {
                // 全接続が完了済み。JoinHandle を最後まで回収する（完了確認のみ）。
                self.workers.join_all().await;
            }
            _ => {
                // grace 超過、またはセマフォ側の異常（`close()` 経路がなく通常発生しない）。
                // ハング防止のため強制クローズへ倒し、確定させてから通知する。
                self.workers.force_close().await;
                self.notify_shutdown_grace_exceeded().await;
            }
        }
        // ワーカのランタイムを止める前に drain を終える（共通の期限が上限。超過は諦めて止める）。
        if let Some(done) = drain_done {
            let _ = within_deadline(deadline, done.wait()).await;
        }
        let failed = self.workers.failed_worker();
        self.workers.stop().await;
        failed
    }

    async fn notify_shutdown_grace_exceeded(&self) {
        // 既定シンクは同期 emit、カスタムシンクは OS スレッドへ切り離して有界待ち
        // （`docs/design/diagnostics-sink.md` 9 節）。
        let grace = self.server.shutdown_grace_period;
        if self.server.diagnostics_is_default {
            crate::diagnostics::emit(
                &*self.server.diagnostics,
                crate::diagnostics::DiagnosticEvent::ShutdownGraceExceeded { grace },
            );
        } else {
            // tokio タスクでなく OS スレッドへ切り離し、`SHUTDOWN_NOTIFY_FLUSH_WAIT` だけ待つ
            // （理由は `docs/design/diagnostics-sink.md` 9 節）。
            let diagnostics = Arc::clone(&self.server.diagnostics);
            let (notified_tx, notified_rx) = oneshot::channel::<()>();
            // 生成失敗は panic させず `Result` で受け、通知を諦める（インライン実行しない）。
            let _spawned = std::thread::Builder::new()
                .name("fandhe-shutdown-diagnostics".to_owned())
                .spawn(move || {
                    crate::diagnostics::emit(
                        &*diagnostics,
                        crate::diagnostics::DiagnosticEvent::ShutdownGraceExceeded { grace },
                    );
                    // 受信側が drop 済みでも `send` は panic しない。
                    let _ = notified_tx.send(());
                });
            let _ = tokio::time::timeout(SHUTDOWN_NOTIFY_FLUSH_WAIT, notified_rx).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::diagnostics::{DiagnosticEvent, Diagnostics};

    struct CountRebindExceeded(Arc<AtomicUsize>);

    impl Diagnostics for CountRebindExceeded {
        fn report(&self, event: &DiagnosticEvent<'_>) {
            if matches!(event, DiagnosticEvent::RebindDrainGraceExceeded { .. }) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[tokio::test]
    async fn reap_collects_finished_tasks() {
        let mut w = SingleWorker::new();
        w.join_set.spawn(async {});
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        w.reap();
        assert!(w.join_set.is_empty());
    }

    #[tokio::test]
    async fn detached_generation_drains_and_new_generation_is_empty() {
        let mut w = SingleWorker::new();
        w.join_set.spawn(async {
            tokio::time::sleep(Duration::from_millis(10)).await;
        });
        let mut old = w.detach_generation();
        assert!(w.join_set.is_empty());
        SingleWorker::drain_generation(&mut old).await;
        assert!(old.is_empty());
    }

    #[tokio::test]
    async fn dropping_set_detaches_instead_of_aborting() {
        let (tx, rx) = oneshot::channel::<()>();
        let mut w = SingleWorker::new();
        w.join_set.spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = tx.send(());
        });
        drop(w);
        assert!(rx.await.is_ok());
    }

    #[tokio::test]
    async fn within_grace_handles_overflowing_duration_without_panic() {
        assert_eq!(within_grace(Duration::MAX, async { 7 }).await, Some(7));
        let late = within_grace(Duration::from_millis(10), std::future::pending::<()>()).await;
        assert!(late.is_none());
    }

    #[tokio::test]
    async fn generation_drain_over_grace_force_closes_and_notifies_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let mut w = SingleWorker::new();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        w.join_set.spawn(async move {
            // 強制クローズで abort されるまで終わらない。
            let _keep = done_tx;
            std::future::pending::<()>().await;
        });
        let old = w.detach_generation();
        let server = Arc::new(crate::server::Server::new());
        spawn_generation_drain::<SingleWorker>(
            old,
            GenerationCancel::new(),
            SessionDrain::new(&server),
            Duration::from_millis(20),
            Arc::new(CountRebindExceeded(Arc::clone(&count))),
        );
        // abort でタスクが drop されると `done_tx` が drop され受信がエラーで返る。
        assert!(done_rx.await.is_err());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    /// 順序を記録する偽のワーカ集合。`AWAIT` で `AWAIT_SESSION_DRAIN_BEFORE_STOP` を切り替える。
    struct Recorder<const AWAIT: bool> {
        log: Arc<std::sync::Mutex<Vec<&'static str>>>,
        spawned: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl<const AWAIT: bool> Recorder<AWAIT> {
        fn push(&self, what: &'static str) {
            self.log.lock().unwrap().push(what);
        }
    }

    impl<const AWAIT: bool> WorkerSet for Recorder<AWAIT> {
        const AWAIT_SESSION_DRAIN_BEFORE_STOP: bool = AWAIT;
        type Generation = ();

        fn spawn(&mut self, _stream: TcpStream, _conn: Conn) {
            self.spawned.fetch_add(1, Ordering::SeqCst);
        }
        fn reap(&mut self) {}
        fn detach_generation(&mut self) -> Self::Generation {}
        async fn join_all(&mut self) {
            self.push("join_all");
        }
        async fn force_close(&mut self) {
            self.push("force_close");
        }
        async fn drain_generation(_generation: &mut Self::Generation) {}
        async fn force_close_generation(_generation: &mut Self::Generation) {}
        fn poll_failure(&mut self, _cx: &mut Context<'_>) -> Poll<WorkerFailure> {
            Poll::Pending
        }
        fn failed_worker(&mut self) -> Option<usize> {
            None
        }
        async fn stop(&mut self) {
            self.push("stop");
        }
    }

    /// `delay` 後に `drain_done` を記録して完了する `SessionDrain` を持つ協調層で shutdown し、
    /// 記録を返す。permit は全回収できる（in-flight なし）。
    async fn run_shutdown<const AWAIT: bool>(
        grace: Duration,
        delay: Option<Duration>,
    ) -> (Vec<&'static str>, Duration) {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let server = Arc::new(crate::server::Server::new().shutdown_grace_period(grace));
        let drain_log = Arc::clone(&log);
        let drain = SessionDrain::new(&server).with_test_wait(Arc::new(move || {
            let log = Arc::clone(&drain_log);
            Box::pin(async move {
                match delay {
                    Some(d) => tokio::time::sleep(d).await,
                    None => std::future::pending::<()>().await,
                }
                log.lock().unwrap().push("drain_done");
            })
        }));
        let sem = Arc::new(Semaphore::new(1));
        let coordinator = Coordinator::new(
            Arc::clone(&server),
            sem,
            1,
            Arc::new(AtomicBool::new(false)),
            drain,
            Recorder::<AWAIT> {
                log: Arc::clone(&log),
                spawned: Arc::default(),
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let started = std::time::Instant::now();
        coordinator
            .shutdown(listener, ShutdownBacklog::Discard)
            .await;
        let elapsed = started.elapsed();
        let recorded = log.lock().unwrap().clone();
        (recorded, elapsed)
    }

    #[tokio::test]
    async fn drain_completes_before_workers_stop() {
        let (log, _) =
            run_shutdown::<true>(Duration::from_secs(5), Some(Duration::from_millis(50))).await;
        assert_eq!(log, ["join_all", "drain_done", "stop"]);
    }

    #[tokio::test]
    async fn unfinished_drain_is_bounded_by_the_shared_deadline() {
        let grace = Duration::from_millis(300);
        let (log, elapsed) = run_shutdown::<true>(grace, None).await;
        assert_eq!(log, ["join_all", "stop"]);
        // 期限は 1 点。permit 待ち + drain 待ちで 2 倍にならない。
        assert!(elapsed >= grace);
        assert!(elapsed < grace * 2, "elapsed={elapsed:?}");
    }

    #[tokio::test]
    async fn single_worker_style_does_not_wait_for_drain() {
        let (log, elapsed) = run_shutdown::<false>(Duration::from_secs(5), None).await;
        assert_eq!(log, ["join_all", "stop"]);
        assert!(elapsed < Duration::from_secs(1));
    }

    /// accept キューに `n` 件積んだ listener で shutdown し、`spawn` された回数を返す。
    #[cfg(unix)]
    async fn spawned_on_shutdown(n: usize, permits: usize, backlog: ShutdownBacklog) -> usize {
        let server = Arc::new(crate::server::Server::new());
        let spawned = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let drain = SessionDrain::new(&server);
        let coordinator = Coordinator::new(
            Arc::clone(&server),
            Arc::new(Semaphore::new(permits)),
            permits as u32,
            Arc::new(AtomicBool::new(false)),
            drain,
            Recorder::<false> {
                log: Arc::default(),
                spawned: Arc::clone(&spawned),
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut clients = Vec::new();
        for _ in 0..n {
            clients.push(TcpStream::connect(addr).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        coordinator.shutdown(listener, backlog).await;
        spawned.load(Ordering::SeqCst)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_serves_queued_backlog() {
        assert_eq!(spawned_on_shutdown(3, 8, ShutdownBacklog::Serve).await, 3);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_after_worker_failure_discards_backlog() {
        assert_eq!(spawned_on_shutdown(3, 8, ShutdownBacklog::Discard).await, 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_backlog_respects_permits() {
        assert_eq!(spawned_on_shutdown(3, 2, ShutdownBacklog::Serve).await, 2);
    }
}

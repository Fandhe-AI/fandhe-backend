//! ワーカ集合の協調層（ADR-3 の L3 第 1 段、イシュー #1123）。
//!
//! shutdown 伝播・grace 期限・`JoinSet` の回収と abort・permit 回収・世代キャンセル・
//! `SessionDrain` の呼び出しを [`Coordinator`] に集約する。現行経路は [`SingleWorker`]
//! （ワーカ数 1）として載る。型と trait はすべて `pub(crate)` で、利用者へは公開しない。
//! 順序契約は `docs/design/worker-set-coordination.md` 5 章を参照。
//!
//! grace 期限は [`within_grace`] の 1 か所だけで計算する（ワーカごとに `timeout(grace)` を
//! 重ねない）。

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::JoinSet;

use crate::plugin::{GenerationCancel, SessionDrain, UpgradeCancel};
use crate::server::{Server, handle_connection_with_permit};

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

/// ワーカ集合の境界。静的ディスパッチ専用（`dyn` にしない）。
///
/// 非同期メソッドは `tokio::spawn` される future に含まれるため、`Send` を契約に含める。
pub(crate) trait WorkerSet: Send + 'static {
    /// 切り離した 1 世代ぶんのタスク集合。
    type Generation: Send + 'static;

    /// accept 済みの接続を現行世代のワーカへ渡す。
    fn spawn(
        &mut self,
        server: &Arc<Server>,
        stream: TcpStream,
        peer_addr: SocketAddr,
        permit: OwnedSemaphorePermit,
        shutdown_flag: &Arc<AtomicBool>,
        cancel: UpgradeCancel,
    );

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

    /// 最終 shutdown の最後に呼ぶ。ワーカ数 1 では何もしない。
    fn stop(&mut self);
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
    type Generation = CancelSafeJoinSet;

    fn spawn(
        &mut self,
        server: &Arc<Server>,
        stream: TcpStream,
        peer_addr: SocketAddr,
        permit: OwnedSemaphorePermit,
        shutdown_flag: &Arc<AtomicBool>,
        cancel: UpgradeCancel,
    ) {
        let server = Arc::clone(server);
        let shutdown_flag = Arc::clone(shutdown_flag);
        self.join_set.spawn(async move {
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
        });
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

    fn stop(&mut self) {}
}

/// [`JoinSet`] をラップし、外部キャンセルによる `Drop` 時は `abort_all` では
/// なく `detach_all` する。
///
/// `tokio::task::JoinSet::drop` は保持中の未完了タスクを全て `abort` する。
/// `BoundServer::run_until` 内部では、grace 超過時に明示的な
/// [`JoinSet::shutdown`] 呼び出しで意図的に abort する（フェイルクローズ、
/// `run_until` の doc「上限超過時は強制クローズ」）が、それ以外の経路では
/// `join_set` は使い切られて空になってから関数を抜ける（`join_next` で
/// 全件回収済み）ため、通常完了時の `Drop` は無 op になる。
///
/// 問題になるのは、`run_until` が返す `Future` 自体が呼び出し側の
/// `tokio::select!` 等で外部キャンセルされ、accept ループや in-flight 完了
/// 待ちの途中で打ち切られるケースである。この場合 `join_set` にはまだ
/// 未完了タスクが残っており、素の `JoinSet::drop` だと全 in-flight
/// コネクションを即座に abort してしまう。これは「`run()` の cancel は
/// accept 停止のみで、処理中のリクエストは継続する」挙動の退行になるため、本ラッパーで `Drop` を
/// `detach_all`（タスクを JoinSet の追跡から外すだけで abort しない）に
/// 差し替え、外部キャンセル時も in-flight 接続をそのまま独立タスクとして
/// 完走させる。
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

/// `fut` を `grace` 以内に完了させる。超過なら `None`。
///
/// 期限は `tokio::time::Instant` で 1 点に確定する。桁あふれする `grace` は期限なしとして
/// 待つ（`tokio::time::timeout` と同じ意味。`Instant + Duration` の panic を避ける）。
async fn within_grace<F: Future>(grace: Duration, fut: F) -> Option<F::Output> {
    match tokio::time::Instant::now().checked_add(grace) {
        Some(deadline) => tokio::time::timeout_at(deadline, fut).await.ok(),
        None => Some(fut.await),
    }
}

/// `rebind()` で listener を差し替える際、差し替え直前までに accept 済みだった「旧世代」の
/// コネクションタスク一式（`old_join_set`）を、`run_until` をブロックせず背景タスクで drain する。
///
/// `run_until` の最終 graceful shutdown と同じ「grace 期間内に全タスク完了を待ち、超過分は
/// 強制クローズ」の手順を世代単位で適用する。`old_join_set` は accept ループから切り離された
/// 時点で新規タスクが追加されないため、「完了済みタスクを尽くす」だけで安全に drain できる。
///
/// 生成する `tokio::spawn` タスクは detached（`JoinHandle` を保持しない）。旧世代の各接続が握る
/// permit は現行世代と共有の `connection_limit` セマフォ由来（`Server::bind` の doc「セマフォは
/// 世代を跨いで単一共有」）のため、最終 shutdown の `acquire_many_owned(permit_total)` が
/// この背景タスクの完了（または強制クローズ）を暗黙に待つ。
///
/// - `old_cancel`: この世代に対応する [`crate::plugin::GenerationCancel`]。drain タスク冒頭で
///   1 回だけ発火し（`docs/design/ws-cancellation-propagation.md` 5.2 節）、この世代の WS
///   委譲タスクへキャンセルを伝播する。`websocket` feature 無効時 `fire()` は no-op（型 doc を参照）
/// - `session_drain`: [`crate::plugin::SessionDrain`]（WS 以外の長時間委譲プラグイン向け、同 10 節）。
///   WebRTC セッションは世代非依存のレジストリで管理されるため、`run_until` 全体で共有する
///   1 個のインスタンスを受け取り、`fire(false)`（以降の新規登録は拒否しないスナップショット
///   drain）を同じタイミングで呼ぶ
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

/// 協調層。現行世代の `shutdown_flag` と [`GenerationCancel`]・`run_until` 全体で 1 個の
/// [`SessionDrain`]・ワーカ集合を束ねる。grace 期限の計算は [`within_grace`] だけが行う。
pub(crate) struct Coordinator<W: WorkerSet> {
    server: Arc<Server>,
    connection_limit: Arc<Semaphore>,
    permit_total: u32,
    grace: Duration,
    diagnostics: Arc<dyn crate::diagnostics::Diagnostics>,
    diagnostics_is_default: bool,
    shutdown_flag: Arc<AtomicBool>,
    cancel: GenerationCancel,
    session_drain: SessionDrain,
    workers: W,
}

impl<W: WorkerSet> Coordinator<W> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        server: Arc<Server>,
        connection_limit: Arc<Semaphore>,
        permit_total: u32,
        grace: Duration,
        diagnostics: Arc<dyn crate::diagnostics::Diagnostics>,
        diagnostics_is_default: bool,
        shutdown_flag: Arc<AtomicBool>,
        session_drain: SessionDrain,
        workers: W,
    ) -> Self {
        Self {
            server,
            connection_limit,
            permit_total,
            grace,
            diagnostics,
            diagnostics_is_default,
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

    /// 現行世代の接続としてワーカへ渡す。
    pub(crate) fn dispatch(
        &mut self,
        stream: TcpStream,
        peer_addr: SocketAddr,
        permit: OwnedSemaphorePermit,
    ) {
        // この接続が属する世代のキャンセルハンドル。WS 委譲が確定した場合のみ消費される。
        let cancel = self.cancel.handle();
        self.workers.spawn(
            &self.server,
            stream,
            peer_addr,
            permit,
            &self.shutdown_flag,
            cancel,
        );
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
            self.grace,
            Arc::clone(&self.diagnostics),
        );
        self.shutdown_flag = Arc::new(AtomicBool::new(false));
    }

    /// 最終 graceful shutdown。`listener` は発火の後・permit 回収の前に drop する。
    pub(crate) async fn shutdown(mut self, listener: TcpListener) {
        // accept 停止: 以降の keep-alive 判定を早期クローズ側へ倒す。
        self.shutdown_flag.store(true, Ordering::Relaxed);
        // 現行世代のキャンセル発火（`docs/design/ws-cancellation-propagation.md` 5.3 節）。
        self.cancel.fire();
        // WebRTC セッションの終端 drain。`cancel.fire()` と同じ位置で呼び発火順序を揃える。
        self.session_drain.fire(true);
        drop(listener);

        // in-flight 完了待ち（grace 上限）。
        let drain_result = within_grace(
            self.grace,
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
        self.workers.stop();
    }

    async fn notify_shutdown_grace_exceeded(&self) {
        // 通知の確定経路は既定シンクとカスタムシンクで分ける
        // （`docs/design/diagnostics-sink.md` 9 節）。強制クローズは上の
        // `force_close` で確定済みのため、どちらでもフェイルクローズの
        // 安全性は損なわれない。
        //
        // - 既定シンク（`StderrDiagnostics`、同期 `eprintln!` 1 行）: 返却前に必ず `emit` を
        //   同期で完了させる。`report` は非ブロッキング契約の対象外（`crate::diagnostics`
        //   モジュール doc）だが一瞬で完了するため、「shutdown_grace_period + ε 以内に
        //   戻る」契約を破らず、通知を確定的に保証できる
        // - カスタムシンク: 非ブロッキング契約は利用者が負う（`crate::diagnostics::
        //   Diagnostics`）。契約違反（`report` 内で停止・長時間ブロック）が `run_until` を
        //   ハングさせないよう、通知を OS スレッドへ切り離し、完了を
        //   `SHUTDOWN_NOTIFY_FLUSH_WAIT` だけ待ってから返す（超過時は fire-and-forget）
        let grace = self.grace;
        if self.diagnostics_is_default {
            crate::diagnostics::emit(
                &*self.diagnostics,
                crate::diagnostics::DiagnosticEvent::ShutdownGraceExceeded { grace },
            );
        } else {
            // 切り離し先は `tokio::spawn` ではなく OS スレッド。detached な tokio タスクは
            // ランタイムが以後もポーリングして初めて実行されるが、`run_until` を最後の
            // await として呼ぶ典型的な使い方ではその直後にランタイムが shutdown し
            // （特に `current_thread`）、通知が 1 度もポーリングされず失われる。
            // `emit` は同期関数で `.await` 点を持たないため、タスクにする必要はない。
            //
            // OS スレッドでも、呼び出し元が返却直後にプロセスを終了するとスレッドが
            // スケジュールされず通知が届かないことがある。そのため完了を
            // `SHUTDOWN_NOTIFY_FLUSH_WAIT` だけ待ってから返す。ブロッキング I/O のシンクが
            // 待機内に完了しなくても待機を打ち切って返し（fire-and-forget）、
            // 「grace + ε 以内に必ず戻る」契約は破らない（`shutdown_grace_exceeded_sink_
            // blocking_does_not_delay_run_until_return` で検証）。完了通知は `oneshot`
            // （同期 `Sender::send` だけで済み、受信側のみ非同期に待てる）。
            let diagnostics = Arc::clone(&self.diagnostics);
            let (notified_tx, notified_rx) = oneshot::channel::<()>();
            // `std::thread::spawn` はスレッド生成失敗時に panic する
            // ため `Builder::spawn` の `Result` を使う（panic を
            // ライブラリ境界の外へ漏らさない）。生成に失敗した場合は
            // クロージャごと `notified_tx` が drop されて下の待機は
            // 即座に終わり、通知は行わずに `Ok(())` を返す。インライン
            // 実行へフォールバックしないのは、停止したシンクで
            // `run_until` の返却を遅らせないため（リソース枯渇時に
            // 1 行の通知を諦めるほうを選ぶ）。
            let _spawned = std::thread::Builder::new()
                .name("fandhe-shutdown-diagnostics".to_owned())
                .spawn(move || {
                    crate::diagnostics::emit(
                        &*diagnostics,
                        crate::diagnostics::DiagnosticEvent::ShutdownGraceExceeded { grace },
                    );
                    // 受信側が待機を打ち切って drop 済みでも `send`
                    // はエラーを返すだけで panic しない（無視して
                    // よい）。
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
}

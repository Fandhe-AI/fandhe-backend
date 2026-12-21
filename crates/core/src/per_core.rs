//! 実験機能: N ワーカでの起動（`unstable-per-core` feature、Linux 先行）。
//!
//! accept は 1 か所・listener は 1 本で、接続を専用スレッド上のワーカへ配る（`SO_REUSEPORT` は
//! 使わない）。`max_connections` は全ワーカで共有する 1 つの上限のまま。
//! 設計は `docs/design/worker-set-coordination.md`（N ワーカの起動の節）。
//!
//! # 位置づけ
//!
//! - **実験**: API と挙動は semver の対象外で、予告なく変わる
//! - **既定は無効**: `fandhe-backend-core` の `features = ["unstable-per-core"]` で有効にする。
//!   default にも他の feature にも含めない
//! - **Linux 先行**: 非 Linux でもモジュールと型はコンパイルできるが、`bind_per_core` が
//!   `ErrorKind::Unsupported` を返して起動しない
//! - **専用 UID**: 本実装は listener が 1 本で `SO_REUSEPORT` を使わないため、相乗りの前提は
//!   要らない。`SO_REUSEPORT` を使う方式へ変える場合は、同一 UID の別プロセスによる相乗りを
//!   防ぐため専用 UID で動かすことを前提にする
//! - 容量計画と既定構成への切り戻しの手順は `docs/guide/per-core-capacity.md`
//!
//! # 契約
//!
//! - 非 Linux では [`Server::bind_per_core`] が `ErrorKind::Unsupported` で失敗する
//!   （既定経路へ黙ってフォールバックしない）
//! - 入口は同期 API。tokio ランタイムの内側から呼ぶと `Err` を返す
//! - shutdown・rebind・WS 世代キャンセル・`SessionDrain` は全ワーカへ届く。grace 期限は全体で
//!   1 点、`max_connections` は全体の上限、rebind は all-or-nothing（bind 失敗は旧 listener と
//!   in-flight に無影響）
//! - API は予告なく変わりうる（実験）

use std::io;
use std::net::SocketAddr;
use std::num::NonZeroUsize;
#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::time::Duration;

use tokio::net::ToSocketAddrs;

use crate::server::Server;

pub(crate) mod stats;
mod worker_count;

pub use stats::{PerCoreStats, PerCoreStatsHandle, WorkerStats};
pub use worker_count::{MAX_WORKERS, WorkerCount, WorkerCountSource};

/// blocking プールの既定上限（ワーカあたり）。ADR-3 の腕 (b) の計測値（#1238）で、他の値は
/// 未計測のため暫定。
pub const DEFAULT_MAX_BLOCKING_THREADS_PER_WORKER: usize = 2;

/// blocking プール上限の最大値（上書き時の検証用）。
pub const MAX_BLOCKING_THREADS_PER_WORKER: usize = 1024;

/// イベントループ遅延の既定の閾値。暫定・未計測（`docs/design/worker-set-coordination.md` 13 章）。
pub const DEFAULT_LOOP_LAG_THRESHOLD: Duration = Duration::from_millis(100);

/// イベントループ遅延の閾値の最大値（上書き時の検証用）。
pub const MAX_LOOP_LAG_THRESHOLD: Duration = Duration::from_secs(60);

/// [`Server::bind_per_core`] の設定。
///
/// # Examples
///
/// ```
/// use std::num::NonZeroUsize;
/// use fandhe_backend_core::per_core::PerCoreConfig;
///
/// // ワーカ数を 2 に固定する（未指定なら利用可能な CPU 数で自動決定）。
/// let config = PerCoreConfig::new().workers(NonZeroUsize::new(2).unwrap());
/// # let _ = config;
/// ```
///
/// 切り戻しの前提: 同じ `Server` 構成のまま、起動時の設定で入口だけを切り替える。
/// 設定を既定へ変えて再起動すれば、再ビルドなしで既定の multi-thread ランタイムへ戻る。
/// 下の例の `run()` は SIGTERM で graceful shutdown しない。本番では `run_until` へ配線する
/// （`per_core_accept.rs` の `spawn_signal_thread` 参照）。
///
/// ```no_run
/// use fandhe_backend_core::Server;
/// use fandhe_backend_core::per_core::PerCoreConfig;
///
/// fn build() -> Server {
///     Server::new()
/// }
///
/// fn main() -> std::io::Result<()> {
///     // 外部公開する場合は呼び出し側の責任でアドレスを明示する。ここではループバック限定。
///     let addr = "127.0.0.1:3000";
///     if std::env::var("FANDHE_MODE").as_deref() == Ok("default") {
///         let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
///         rt.block_on(async { build().bind(addr).await?.run().await })
///     } else {
///         build().bind_per_core(addr, PerCoreConfig::new())?.run()
///     }
/// }
/// ```
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct PerCoreConfig {
    workers: Option<NonZeroUsize>,
    max_blocking_threads_per_worker: Option<NonZeroUsize>,
    loop_lag_threshold: Option<Duration>,
}

impl PerCoreConfig {
    /// 既定の設定（ワーカ数は自動）。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// ワーカ数を指定する。`MAX_WORKERS` を超えると `bind_per_core` が `InvalidInput` で失敗する。
    #[must_use]
    pub fn workers(mut self, n: NonZeroUsize) -> Self {
        self.workers = Some(n);
        self
    }

    /// ワーカあたりの blocking プール上限を指定する（既定は
    /// `DEFAULT_MAX_BLOCKING_THREADS_PER_WORKER`、上限は `MAX_BLOCKING_THREADS_PER_WORKER`）。
    #[must_use]
    pub fn max_blocking_threads_per_worker(mut self, n: NonZeroUsize) -> Self {
        self.max_blocking_threads_per_worker = Some(n);
        self
    }

    /// イベントループ遅延を診断（`DiagnosticEvent::PerCoreWorkerLoopLag`）へ流す閾値を指定する。
    ///
    /// 既定は [`DEFAULT_LOOP_LAG_THRESHOLD`]（暫定・未計測）。範囲は 50 ms 以上
    /// [`MAX_LOOP_LAG_THRESHOLD`] 以下で、範囲外は `bind_per_core` が `InvalidInput` で失敗する
    /// （切り詰めない）。無効にする設定は設けない。
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use fandhe_backend_core::per_core::PerCoreConfig;
    ///
    /// let config = PerCoreConfig::new().loop_lag_threshold(Duration::from_millis(250));
    /// # let _ = config;
    /// ```
    #[must_use]
    pub fn loop_lag_threshold(mut self, threshold: Duration) -> Self {
        self.loop_lag_threshold = Some(threshold);
        self
    }

    /// 検証して `(WorkerCount, blocking 上限, 遅延の閾値)` を返す。
    #[cfg(target_os = "linux")]
    fn resolve(&self) -> io::Result<(WorkerCount, usize, Duration)> {
        let threshold = self
            .loop_lag_threshold
            .unwrap_or(DEFAULT_LOOP_LAG_THRESHOLD);
        if threshold < stats::SAMPLE_INTERVAL || threshold > MAX_LOOP_LAG_THRESHOLD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "イベントループ遅延の閾値 {threshold:?} が範囲（{:?} 以上 {MAX_LOOP_LAG_THRESHOLD:?} 以下）の外です",
                    stats::SAMPLE_INTERVAL
                ),
            ));
        }
        let blocking = self
            .max_blocking_threads_per_worker
            .map_or(DEFAULT_MAX_BLOCKING_THREADS_PER_WORKER, NonZeroUsize::get);
        if blocking > MAX_BLOCKING_THREADS_PER_WORKER {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "blocking プール上限 {blocking} が上限 {MAX_BLOCKING_THREADS_PER_WORKER} を超えています"
                ),
            ));
        }
        Ok((worker_count::resolve(self.workers)?, blocking, threshold))
    }
}

impl Server {
    /// `addr` へ bind し、N ワーカで動かす [`PerCoreServer`] を返す（`unstable-per-core`、実験）。
    ///
    /// - 前提: tokio ランタイムの外（同期コンテキスト）から呼ぶ
    /// - エラー: 非 Linux は `Unsupported`、ランタイム内からの呼び出し・上限超過は `Err`
    ///   （bind より前に判定する）
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::per_core::PerCoreConfig;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let server = Server::new().bind_per_core("127.0.0.1:3000", PerCoreConfig::new())?;
    /// server.run()
    /// # }
    /// ```
    #[cfg(target_os = "linux")]
    pub fn bind_per_core(
        self,
        addr: impl ToSocketAddrs,
        config: PerCoreConfig,
    ) -> io::Result<PerCoreServer> {
        reject_inside_runtime()?;
        #[cfg(feature = "webrtc")]
        if self.webrtc_config().is_some() {
            // 停止順序（drain 完了後にワーカのランタイムを止める）は実装済みだが、WebRTC の
            // ドライバがワーカの LocalRuntime で動く構成の close 完遂は未検証。黙って縮退させず
            // 拒否する（worker-set-coordination.md 13 章）。
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unstable-per-core は Server::webrtc と併用できません",
            ));
        }
        let (count, max_blocking_threads, loop_lag_threshold) = config.resolve()?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let bound = rt.block_on(self.bind(addr))?;
        Ok(PerCoreServer {
            rt: RuntimeGuard(Some(rt)),
            bound,
            stats: stats::StatsBoard::new(count.workers.get()),
            count,
            max_blocking_threads,
            loop_lag_threshold,
        })
    }

    /// 非 Linux では常に `Unsupported` で失敗する（既定経路へフォールバックしない）。
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::per_core::PerCoreConfig;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let server = Server::new().bind_per_core("127.0.0.1:3000", PerCoreConfig::new())?;
    /// server.run()
    /// # }
    /// ```
    #[cfg(not(target_os = "linux"))]
    pub fn bind_per_core(
        self,
        addr: impl ToSocketAddrs,
        config: PerCoreConfig,
    ) -> io::Result<PerCoreServer> {
        let _ = (self, addr, config);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unstable-per-core は Linux でのみ使えます",
        ))
    }
}

/// tokio ランタイムの内側かを調べ、内側なら `Err`（`block_on` の panic を境界の外へ出さない）。
#[cfg(target_os = "linux")]
fn reject_inside_runtime() -> io::Result<()> {
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err(io::Error::other(
            "bind_per_core / run は tokio ランタイムの外から呼んでください",
        ));
    }
    Ok(())
}

/// ランタイムの所有者。非同期コンテキスト内で drop されても panic しないよう、その場合は
/// 待たずに畳む（実行せず破棄された `PerCoreServer` の後始末）。
#[cfg(target_os = "linux")]
struct RuntimeGuard(Option<tokio::runtime::Runtime>);

#[cfg(target_os = "linux")]
impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            if tokio::runtime::Handle::try_current().is_ok() {
                rt.shutdown_background();
            } else {
                drop(rt);
            }
        }
    }
}

/// [`Server::bind_per_core`] が返す、bind 済みの N ワーカサーバ。
#[cfg(target_os = "linux")]
pub struct PerCoreServer {
    rt: RuntimeGuard,
    bound: crate::server::BoundServer,
    count: WorkerCount,
    max_blocking_threads: usize,
    loop_lag_threshold: Duration,
    stats: Arc<stats::StatsBoard>,
}

#[cfg(target_os = "linux")]
impl PerCoreServer {
    /// bind したアドレス。
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.bound.local_addr()
    }

    /// 決定したワーカ数と根拠。
    #[must_use]
    pub fn worker_count(&self) -> &WorkerCount {
        &self.count
    }

    /// ワーカごとの統計を取るハンドル（接続数・busy 率・poll 遅延、偏りの比）。
    ///
    /// `run` / `run_until` は `self` を消費するため、起動の前に取る。
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::per_core::PerCoreConfig;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let server = Server::new().bind_per_core("127.0.0.1:3000", PerCoreConfig::new())?;
    /// let stats = server.stats_handle();
    /// std::thread::spawn(move || {
    ///     // 任意の時点で取れる。偏りの比は `connection_imbalance()` / `busy_imbalance()`。
    ///     println!("{}", stats.snapshot());
    /// });
    /// server.run()
    /// # }
    /// ```
    #[must_use]
    pub fn stats_handle(&self) -> PerCoreStatsHandle {
        PerCoreStatsHandle::new(Arc::clone(&self.stats))
    }

    /// 稼働中の [`PerCoreServer::run_until`] へ listener 差し替えを指示するハンドルを返す。
    ///
    /// `run` / `run_until` を呼ぶ**前**に取得する。ハンドルは別スレッドで `run_until` の実行中に使う。
    #[must_use]
    pub fn rebind_handle(&mut self) -> PerCoreRebindHandle {
        let inner = self.bound.rebind_handle();
        let runtime = self.rt.0.as_ref().map(|rt| rt.handle().clone());
        PerCoreRebindHandle { inner, runtime }
    }

    /// 停止しないまま動かす（`run_until` に完了しない Future を渡す）。呼び出しスレッドを塞ぐ。
    pub fn run(self) -> io::Result<()> {
        self.run_until(std::future::pending::<()>())
    }

    /// `shutdown` が完了するまで動かし、graceful shutdown して戻る。呼び出しスレッドを塞ぐ。
    ///
    /// - 前提: tokio ランタイムの外から呼ぶ。`shutdown` は呼び出しスレッドで poll され、`Send` 不要
    /// - 順序: ワーカ起動 → 起動ログ（`PerCoreWorkersResolved`）→ accept 開始
    /// - 戻り: `shutdown_grace_period` + ε 以内
    /// - 障害: ワーカ停止で fail-fast し `Err` を返す。ハンドラの panic は接続内に閉じる
    ///   （詳細: `docs/design/worker-set-coordination.md` 13 章）
    pub fn run_until<F>(self, shutdown: F) -> io::Result<()>
    where
        F: std::future::Future<Output = ()>,
    {
        // `run_until` を呼んだ時点を開始とする（`rebind` はこれ以前だと `Err`）。
        self.bound.mark_run_started();
        let Self {
            rt,
            bound,
            count,
            max_blocking_threads,
            loop_lag_threshold,
            stats,
        } = self;
        // 非同期コンテキスト内なら `rt`（`RuntimeGuard`）が drop 時に待たずに畳む。
        reject_inside_runtime()?;
        let workers = crate::workers::multi::MultiWorker::start(
            count.workers.get(),
            bound.permit_total(),
            max_blocking_threads,
            stats,
            Arc::clone(&bound.server().diagnostics),
            loop_lag_threshold,
        )?;
        crate::diagnostics::emit(
            &*bound.server().diagnostics,
            crate::diagnostics::DiagnosticEvent::PerCoreWorkersResolved { count: &count },
        );
        let Some(runtime) = rt.0.as_ref() else {
            return Err(io::Error::other("ランタイムが既に解放されています"));
        };
        runtime.block_on(bound.run_loop_with(shutdown, workers))
    }
}

/// [`PerCoreServer`] の listener を差し替えるハンドル（同期 API、実験）。
///
/// listener は acceptor のランタイムに登録して bind する。ワーカは listener を持たないため、
/// 一部のワーカだけが新アドレスという状態は構造上できない（旧世代は全ワーカぶんまとめて切り離す）。
///
/// # セキュリティ
///
/// [`PerCoreRebindHandle::rebind`] のアドレスへ、HTTP リクエスト由来の値を渡さないこと。
/// 運用者が制御する設定値からのみ呼ぶ（意図しないインターフェースへの待受を防ぐ）。
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub struct PerCoreRebindHandle {
    inner: crate::server::RebindHandle,
    runtime: Option<tokio::runtime::Handle>,
}

#[cfg(target_os = "linux")]
impl PerCoreRebindHandle {
    /// `addr` へ bind し、全ワーカへ新アドレスでの受理を始めさせる。実際の bind アドレスを返す。
    ///
    /// - 前提: tokio ランタイムの外から、`run_until` の実行中に別スレッドで呼ぶ。呼び出しスレッドは
    ///   差し替え完了まで塞がる
    /// - fail-closed: bind に失敗したら `Err` を返すだけで何も送らず、旧 listener と in-flight は不変
    /// - 差し替え後: 旧世代は `shutdown_grace_period` を上限に drain し、超過分は強制クローズする
    ///   （全ワーカ共通の 1 つの期限）
    /// - 並行呼び出し: 直列化され、最後に処理された 1 つが有効になる。逐次に呼ぶこと
    /// - listen backlog: `Server::listen_backlog` に従う
    /// - エラー: ランタイム内からの呼び出し・`run` / `run_until` 未呼び出し（待たずに即 `Err`）・終了済み・bind 失敗
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use fandhe_backend_core::Server;
    /// use fandhe_backend_core::per_core::PerCoreConfig;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut server = Server::new().bind_per_core("127.0.0.1:3000", PerCoreConfig::new())?;
    /// let rebind = server.rebind_handle();
    /// std::thread::spawn(move || {
    ///     // `run` の開始後に呼ぶ（実運用では起動確認後）。開始前なら `Err`。
    ///     let _ = rebind.rebind("127.0.0.1:3001");
    /// });
    /// server.run()
    /// # }
    /// ```
    pub fn rebind(&self, addr: impl std::net::ToSocketAddrs) -> io::Result<SocketAddr> {
        reject_inside_runtime()?;
        self.inner.ensure_started()?;
        if self.inner.is_closed() {
            return Err(io::Error::other(
                "rebind: PerCoreServer::run_until はすでに終了しています",
            ));
        }
        let Some(runtime) = &self.runtime else {
            return Err(io::Error::other("ランタイムが既に解放されています"));
        };
        let listener = bind_on_runtime(runtime, addr, self.inner.backlog())?;
        let local_addr = listener.local_addr()?;
        self.inner.send_bound_blocking(listener)?;
        Ok(local_addr)
    }
}

/// `runtime`（acceptor）の reactor に登録した listener を bind する。
///
/// `SO_REUSEADDR` と backlog は既定経路の `RebindHandle::rebind` と同じ
/// （backlog は `Server::listen_backlog` に従う）。全アドレスで失敗したら最後のエラーを返す
/// （panic しない）。
#[cfg(target_os = "linux")]
fn bind_on_runtime(
    runtime: &tokio::runtime::Handle,
    addr: impl std::net::ToSocketAddrs,
    backlog: u32,
) -> io::Result<tokio::net::TcpListener> {
    let _enter = runtime.enter();
    let mut last_err = None;
    for a in addr.to_socket_addrs()? {
        match crate::server::listen_on(a, backlog) {
            Ok(listener) => return Ok(listener),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(crate::server::no_address_error))
}

/// 非 Linux 用の構築不能なハンドル（`PerCoreServer` が作れないため値は作られない）。
#[cfg(not(target_os = "linux"))]
#[derive(Clone)]
pub struct PerCoreRebindHandle {
    never: std::convert::Infallible,
}

#[cfg(not(target_os = "linux"))]
impl PerCoreRebindHandle {
    /// 非 Linux では到達不能。
    pub fn rebind(&self, addr: impl std::net::ToSocketAddrs) -> io::Result<SocketAddr> {
        let _ = addr;
        match self.never {}
    }
}

/// 非 Linux 用の構築不能な型。`bind_per_core` が `Err` を返すため値は作られない。
#[cfg(not(target_os = "linux"))]
pub struct PerCoreServer {
    never: std::convert::Infallible,
}

#[cfg(not(target_os = "linux"))]
impl PerCoreServer {
    /// bind したアドレス（非 Linux では到達不能）。
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self.never {}
    }

    /// 決定したワーカ数と根拠（非 Linux では到達不能）。
    #[must_use]
    pub fn worker_count(&self) -> &WorkerCount {
        match self.never {}
    }

    /// 統計ハンドル（非 Linux では到達不能）。
    #[must_use]
    pub fn stats_handle(&self) -> PerCoreStatsHandle {
        match self.never {}
    }

    /// 非 Linux では到達不能。
    #[must_use]
    pub fn rebind_handle(&mut self) -> PerCoreRebindHandle {
        match self.never {}
    }

    /// 非 Linux では到達不能。
    pub fn run(self) -> io::Result<()> {
        match self.never {}
    }

    /// 非 Linux では到達不能。
    pub fn run_until<F>(self, _shutdown: F) -> io::Result<()>
    where
        F: std::future::Future<Output = ()>,
    {
        match self.never {}
    }
}

#[cfg(all(test, target_os = "linux"))]
mod backlog_tests {
    use super::*;
    use std::time::Duration;

    /// `/proc/sys/net/core/somaxconn`（読めなければ kernel 既定の 4096 とみなす）。
    fn somaxconn() -> usize {
        std::fs::read_to_string("/proc/sys/net/core/somaxconn")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(4096)
    }

    #[test]
    fn rebind_handle_carries_listen_backlog() {
        let mut custom = Server::new()
            .listen_backlog(256)
            .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
            .unwrap();
        assert_eq!(custom.rebind_handle().inner.backlog(), 256);
        let mut default = Server::new()
            .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
            .unwrap();
        assert_eq!(
            default.rebind_handle().inner.backlog(),
            crate::server::DEFAULT_LISTEN_BACKLOG
        );
    }

    #[test]
    fn bind_on_runtime_applies_backlog() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let listener = bind_on_runtime(rt.handle(), "127.0.0.1:0", 64).unwrap();
        let addr = listener.local_addr().unwrap();
        // accept しないまま確立できる接続数を数える（Linux の accept キューは backlog + 1 件まで）。
        let mut held = Vec::new();
        for _ in 0..400 {
            match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                Ok(s) => held.push(s),
                Err(_) => break,
            }
        }
        let want = 64.min(somaxconn());
        assert!(
            (want..=want + 2).contains(&held.len()),
            "確立数: {}",
            held.len()
        );
    }
}

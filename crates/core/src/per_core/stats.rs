//! per-core のワーカごとの統計（AC-L3-1、イシュー #1127）。
//!
//! 取得は pull 型: [`PerCoreServer::stats_handle`](super::PerCoreServer::stats_handle) で
//! 起動前にハンドルを取り、[`PerCoreStatsHandle::snapshot`] で任意の時点の値を読む。値は
//! ワーカが atomic へ書いたものを読むだけで、ワーカの処理を止めない。
//!
//! 運ぶのはワーカ ID・件数・時間だけで、peer・パス等は含めない。

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// ワーカのループが heartbeat を書く間隔。判定の基準でもある。
/// 暫定・未計測（`docs/design/worker-set-coordination.md` 13 章）。
pub(crate) const SAMPLE_INTERVAL: Duration = Duration::from_millis(50);

/// busy 率を取る窓の長さ。
pub(crate) const BUSY_WINDOW: Duration = Duration::from_secs(1);

/// 1 ワーカぶんの統計セル。ワーカが書き、読み手は snapshot で読む（全て atomic）。
pub(crate) struct WorkerStatsCell {
    /// least-conn の active 数（`ActiveGuard` が増減する）。
    pub(crate) connections: Arc<AtomicUsize>,
    /// 直近の heartbeat の `base` からの経過 ns。0 は未開始・終了済み。
    last_beat_ns: AtomicU64,
    last_lag_ns: AtomicU64,
    max_lag_ns: AtomicU64,
    /// 直近に完了した窓の busy 率（`f64` のビット列）。NaN は未計測。
    busy_bits: AtomicU64,
}

impl WorkerStatsCell {
    fn new() -> Self {
        Self {
            connections: Arc::new(AtomicUsize::new(0)),
            last_beat_ns: AtomicU64::new(0),
            last_lag_ns: AtomicU64::new(0),
            max_lag_ns: AtomicU64::new(0),
            busy_bits: AtomicU64::new(f64::NAN.to_bits()),
        }
    }
}

/// 全ワーカの統計セルと、時刻の基準。
pub(crate) struct StatsBoard {
    base: Instant,
    cells: Box<[WorkerStatsCell]>,
}

fn ns(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

impl StatsBoard {
    pub(crate) fn new(workers: usize) -> Arc<Self> {
        Arc::new(Self {
            base: Instant::now(),
            cells: (0..workers).map(|_| WorkerStatsCell::new()).collect(),
        })
    }

    pub(crate) fn cell(&self, worker: usize) -> &WorkerStatsCell {
        &self.cells[worker]
    }

    /// ワーカが生きている印を書く。`lag` は直前の tick の超過分。
    pub(crate) fn beat(&self, worker: usize, lag: Duration) {
        let cell = self.cell(worker);
        let lag = ns(lag);
        cell.last_lag_ns.store(lag, Ordering::Relaxed);
        cell.max_lag_ns.fetch_max(lag, Ordering::Relaxed);
        // 0 を「未開始」に使うため 1 以上へ丸める。
        let now = ns(self.base.elapsed()).max(1);
        cell.last_beat_ns.store(now, Ordering::Relaxed);
    }

    /// ワーカの終了時に heartbeat を無効にする（停止後の遅延が増え続けて見えるのを防ぐ）。
    pub(crate) fn clear_beat(&self, worker: usize) {
        self.cell(worker).last_beat_ns.store(0, Ordering::Relaxed);
    }

    pub(crate) fn set_busy_ratio(&self, worker: usize, ratio: f64) {
        self.cell(worker)
            .busy_bits
            .store(ratio.to_bits(), Ordering::Relaxed);
    }

    /// 最後の heartbeat からの超過（`SAMPLE_INTERVAL` を引いた分）。未開始・終了済みは `None`。
    pub(crate) fn beat_overdue(&self, worker: usize) -> Option<Duration> {
        let last = self.cell(worker).last_beat_ns.load(Ordering::Relaxed);
        if last == 0 {
            return None;
        }
        let now = ns(self.base.elapsed());
        let since = Duration::from_nanos(now.saturating_sub(last));
        Some(since.saturating_sub(SAMPLE_INTERVAL))
    }

    fn snapshot(&self) -> PerCoreStats {
        let workers = (0..self.cells.len())
            .map(|id| {
                let cell = self.cell(id);
                let busy = f64::from_bits(cell.busy_bits.load(Ordering::Relaxed));
                let own = Duration::from_nanos(cell.last_lag_ns.load(Ordering::Relaxed));
                let overdue = self.beat_overdue(id).unwrap_or(Duration::ZERO);
                let max = Duration::from_nanos(cell.max_lag_ns.load(Ordering::Relaxed));
                let poll_lag = own.max(overdue);
                WorkerStats {
                    worker: id,
                    connections: cell.connections.load(Ordering::Relaxed),
                    busy_ratio: if busy.is_nan() { None } else { Some(busy) },
                    poll_lag,
                    max_poll_lag: max.max(poll_lag),
                }
            })
            .collect();
        PerCoreStats { workers }
    }
}

/// per-core の統計を取るためのハンドル。`Clone` して別スレッドから読める。
///
/// [`PerCoreServer::stats_handle`](super::PerCoreServer::stats_handle) で `run` の前に取る
/// （`run` は `PerCoreServer` を消費する）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::per_core::PerCoreStatsHandle;
///
/// fn assert_clone_send_sync<T: Clone + Send + Sync>() {}
/// assert_clone_send_sync::<PerCoreStatsHandle>();
/// ```
#[derive(Clone)]
pub struct PerCoreStatsHandle {
    board: Arc<StatsBoard>,
}

impl PerCoreStatsHandle {
    pub(crate) fn new(board: Arc<StatsBoard>) -> Self {
        Self { board }
    }

    /// 現時点の統計を取る。ワーカを止めず、ブロックしない。
    #[must_use]
    pub fn snapshot(&self) -> PerCoreStats {
        self.board.snapshot()
    }
}

impl fmt::Debug for PerCoreStatsHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PerCoreStatsHandle")
            .field("workers", &self.board.cells.len())
            .finish()
    }
}

/// 1 ワーカの統計。
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct WorkerStats {
    /// ワーカ ID（スレッド名 `fandhe-per-core-w{id}` の id）。
    pub worker: usize,
    /// least-conn の active 数。キュー内の接続と WebSocket へ委譲中の接続を含む。
    pub connections: usize,
    /// 直近に完了した 1 秒窓の busy 率（0.0〜1.0 程度）。最初の窓が終わる前と、64 bit atomic の
    /// 無い環境では `None`。
    pub busy_ratio: Option<f64>,
    /// イベントループの遅延。ワーカ自身が測った直近の値と、heartbeat が途絶えている時間の
    /// 大きい方（塞がっている最中でも見える）。
    pub poll_lag: Duration,
    /// 起動以降の `poll_lag` の最大。
    pub max_poll_lag: Duration,
}

/// ある時点の per-core 統計。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::per_core::PerCoreStats;
///
/// // ワーカが無い統計では偏りの比は未定義（None）。
/// let stats = PerCoreStats::default();
/// assert_eq!(stats.connection_imbalance(), None);
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct PerCoreStats {
    workers: Vec<WorkerStats>,
}

/// 最大 / 平均。平均が 0 または空なら `None`（1.0 を詐称しない）。
fn max_over_mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    if mean <= 0.0 || !mean.is_finite() {
        return None;
    }
    let max = values.iter().copied().fold(f64::MIN, f64::max);
    Some(max / mean)
}

impl PerCoreStats {
    /// ワーカごとの統計（ワーカ ID の昇順）。
    #[must_use]
    pub fn workers(&self) -> &[WorkerStats] {
        &self.workers
    }

    /// 接続数の偏りの比（最大 / 平均）。無負荷（平均 0）とワーカ 0 本は `None`。
    /// ワーカ 1 本なら 1.0。
    #[must_use]
    pub fn connection_imbalance(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)]
        let v: Vec<f64> = self.workers.iter().map(|w| w.connections as f64).collect();
        max_over_mean(&v)
    }

    /// busy 率の偏りの比（最大 / 平均）。1 本でも未計測（`None`）があるか、平均が 0 なら `None`。
    #[must_use]
    pub fn busy_imbalance(&self) -> Option<f64> {
        let v: Option<Vec<f64>> = self.workers.iter().map(|w| w.busy_ratio).collect();
        max_over_mean(&v?)
    }
}

impl fmt::Display for PerCoreStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for w in &self.workers {
            write!(
                f,
                "worker {}: connections={} busy=",
                w.worker, w.connections
            )?;
            match w.busy_ratio {
                Some(b) => write!(f, "{b:.3}")?,
                None => f.write_str("n/a")?,
            }
            writeln!(
                f,
                " poll_lag={:?} max_poll_lag={:?}",
                w.poll_lag, w.max_poll_lag
            )?;
        }
        fmt_ratio(
            f,
            "connection_imbalance",
            self.connection_imbalance(),
            false,
        )?;
        fmt_ratio(f, "busy_imbalance", self.busy_imbalance(), true)
    }
}

fn fmt_ratio(f: &mut fmt::Formatter<'_>, name: &str, v: Option<f64>, last: bool) -> fmt::Result {
    match v {
        Some(r) => write!(f, "{name}={r:.3}")?,
        None => write!(f, "{name}=n/a")?,
    }
    if last { Ok(()) } else { writeln!(f) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(conns: &[usize], busy: &[Option<f64>]) -> PerCoreStats {
        PerCoreStats {
            workers: conns
                .iter()
                .zip(busy)
                .enumerate()
                .map(|(i, (&c, &b))| WorkerStats {
                    worker: i,
                    connections: c,
                    busy_ratio: b,
                    poll_lag: Duration::ZERO,
                    max_poll_lag: Duration::ZERO,
                })
                .collect(),
        }
    }

    #[test]
    fn single_worker_ratio_is_one() {
        let s = stats(&[5], &[Some(0.5)]);
        assert_eq!(s.connection_imbalance(), Some(1.0));
        assert_eq!(s.busy_imbalance(), Some(1.0));
    }

    #[test]
    fn even_load_ratio_is_one_and_skew_is_above_one() {
        assert_eq!(
            stats(&[2, 2], &[None, None]).connection_imbalance(),
            Some(1.0)
        );
        let skew = stats(&[3, 1], &[None, None])
            .connection_imbalance()
            .unwrap();
        assert!((skew - 1.5).abs() < 1e-9);
    }

    #[test]
    fn idle_and_empty_are_undefined() {
        assert_eq!(stats(&[0, 0], &[None, None]).connection_imbalance(), None);
        assert_eq!(PerCoreStats::default().connection_imbalance(), None);
        assert_eq!(
            stats(&[1, 1], &[Some(0.0), Some(0.0)]).busy_imbalance(),
            None
        );
    }

    #[test]
    fn busy_imbalance_needs_all_workers_measured() {
        assert_eq!(stats(&[1, 1], &[Some(0.5), None]).busy_imbalance(), None);
        let r = stats(&[1, 1], &[Some(0.9), Some(0.3)])
            .busy_imbalance()
            .unwrap();
        assert!((r - 1.5).abs() < 1e-9);
    }

    #[test]
    fn display_lists_each_worker_and_both_ratios() {
        let text = stats(&[3, 1], &[Some(0.5), None]).to_string();
        assert!(
            text.contains("worker 0: connections=3 busy=0.500"),
            "{text}"
        );
        assert!(text.contains("worker 1: connections=1 busy=n/a"), "{text}");
        assert!(text.contains("connection_imbalance=1.500"), "{text}");
        assert!(text.contains("busy_imbalance=n/a"), "{text}");
    }

    /// heartbeat の超過は、最後の heartbeat からの経過のうち `SAMPLE_INTERVAL` を超えた分になる。
    #[test]
    fn beat_overdue_counts_only_time_beyond_the_interval() {
        let board = StatsBoard::new(1);
        let before = Instant::now();
        board.beat(0, Duration::ZERO);
        let after = Instant::now();
        for sleep in [Duration::ZERO, SAMPLE_INTERVAL * 2] {
            std::thread::sleep(sleep);
            // 刻みの粗い時計では、`beat` が 0 を 1 ns へ丸める分だけ短く見える。
            let least = after
                .elapsed()
                .saturating_sub(SAMPLE_INTERVAL + Duration::from_nanos(1));
            let overdue = board.beat_overdue(0).unwrap();
            let most = before.elapsed().saturating_sub(SAMPLE_INTERVAL);
            assert!(
                (least..=most).contains(&overdue),
                "{overdue:?}（{least:?} 以上 {most:?} 以下）"
            );
        }
    }

    #[test]
    fn snapshot_reflects_cells_and_beat_lifecycle() {
        let board = StatsBoard::new(2);
        let handle = PerCoreStatsHandle::new(Arc::clone(&board));
        board.cell(1).connections.store(4, Ordering::Relaxed);
        // 未開始のワーカは heartbeat 由来の遅延を持たない。
        assert_eq!(handle.snapshot().workers()[0].poll_lag, Duration::ZERO);
        let lag = Duration::from_millis(30);
        let before = Instant::now();
        board.beat(0, lag);
        board.set_busy_ratio(0, 0.25);
        let s = handle.snapshot();
        // 試験のスレッドが止まると heartbeat の超過が加わる。実際の経過から上限を決める。
        let most = lag.max(before.elapsed().saturating_sub(SAMPLE_INTERVAL));
        assert_eq!(s.workers()[0].busy_ratio, Some(0.25));
        let max = s.workers()[0].max_poll_lag;
        assert!((lag..=most).contains(&max), "{max:?}（上限 {most:?}）");
        assert_eq!(s.workers()[1].connections, 4);
        assert_eq!(s.workers()[1].busy_ratio, None);
        board.clear_beat(0);
        assert_eq!(board.beat_overdue(0), None);
    }
}

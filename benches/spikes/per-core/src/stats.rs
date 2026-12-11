//! ワーカ別カウンタと JSON 出力。ワーカごとに別確保して false sharing を避ける。

use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct WorkerStats {
    pub accepted: AtomicU64,
    pub active: AtomicU64,
    pub peak_active: AtomicU64,
    pub requests: AtomicU64,
    pub nodelay_errors: AtomicU64,
    pub accept_errors: AtomicU64,
    /// 固定を試みて成功したか（未要求・失敗は false）。
    pub pinned: AtomicBool,
    /// 固定先 CPU（未固定は `u64::MAX`）。
    pub cpu: AtomicU64,
}

impl WorkerStats {
    pub fn new() -> Arc<Self> {
        let s = Self::default();
        s.cpu.store(u64::MAX, Ordering::Relaxed);
        Arc::new(s)
    }

    pub fn on_accept(&self) {
        self.accepted.fetch_add(1, Ordering::Relaxed);
        let now = self.active.fetch_add(1, Ordering::Relaxed) + 1;
        self.peak_active.fetch_max(now, Ordering::Relaxed);
    }

    pub fn on_close(&self) {
        self.active.fetch_sub(1, Ordering::Relaxed);
    }
}

/// drop で active を確実に減らす。
pub struct ActiveGuard(pub Arc<WorkerStats>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.on_close();
    }
}

#[derive(Debug, Serialize)]
pub struct WorkerSnapshot {
    pub id: usize,
    pub cpu: Option<u64>,
    pub pinned: bool,
    pub accepted: u64,
    pub active: u64,
    pub peak_active: u64,
    pub requests: u64,
    pub nodelay_errors: u64,
    pub accept_errors: u64,
}

#[derive(Debug, Serialize)]
pub struct Totals {
    pub accepted: u64,
    pub requests: u64,
}

#[derive(Debug, Serialize)]
pub struct Skew {
    pub accepted_max_over_mean: Option<f64>,
    pub requests_max_over_mean: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub kind: &'static str,
    pub arm: String,
    pub workers: usize,
    pub elapsed_ms: u128,
    pub per_worker: Vec<WorkerSnapshot>,
    pub total: Totals,
    pub skew: Skew,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 最大 / 平均。平均 0 は `None`（0 除算しない）。
pub fn max_over_mean(values: &[u64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let sum: u64 = values.iter().sum();
    if sum == 0 {
        return None;
    }
    let mean = sum as f64 / values.len() as f64;
    let max = *values.iter().max()? as f64;
    Some(max / mean)
}

pub fn snapshot(
    arm: &str,
    elapsed_ms: u128,
    stats: &[Arc<WorkerStats>],
    note: Option<String>,
) -> Snapshot {
    let per_worker: Vec<WorkerSnapshot> = stats
        .iter()
        .enumerate()
        .map(|(id, s)| {
            let cpu = s.cpu.load(Ordering::Relaxed);
            WorkerSnapshot {
                id,
                cpu: (cpu != u64::MAX).then_some(cpu),
                pinned: s.pinned.load(Ordering::Relaxed),
                accepted: s.accepted.load(Ordering::Relaxed),
                active: s.active.load(Ordering::Relaxed),
                peak_active: s.peak_active.load(Ordering::Relaxed),
                requests: s.requests.load(Ordering::Relaxed),
                nodelay_errors: s.nodelay_errors.load(Ordering::Relaxed),
                accept_errors: s.accept_errors.load(Ordering::Relaxed),
            }
        })
        .collect();
    let acc: Vec<u64> = per_worker.iter().map(|w| w.accepted).collect();
    let req: Vec<u64> = per_worker.iter().map(|w| w.requests).collect();
    Snapshot {
        kind: "stats",
        arm: arm.to_string(),
        workers: stats.len(),
        elapsed_ms,
        total: Totals {
            accepted: acc.iter().sum(),
            requests: req.iter().sum(),
        },
        skew: Skew {
            accepted_max_over_mean: max_over_mean(&acc),
            requests_max_over_mean: max_over_mean(&req),
        },
        per_worker,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skew_basic_and_zero() {
        assert_eq!(max_over_mean(&[]), None);
        assert_eq!(max_over_mean(&[0, 0]), None);
        assert_eq!(max_over_mean(&[2, 2]), Some(1.0));
        assert_eq!(max_over_mean(&[3, 1]), Some(1.5));
    }

    #[test]
    fn snapshot_totals_and_guard() {
        let a = WorkerStats::new();
        let b = WorkerStats::new();
        a.on_accept();
        a.on_accept();
        b.on_accept();
        {
            let _g = ActiveGuard(Arc::clone(&a));
        }
        let s = snapshot("a", 5, &[a, b], None);
        assert_eq!(s.total.accepted, 3);
        assert_eq!(s.per_worker[0].active, 1);
        assert_eq!(s.per_worker[0].peak_active, 2);
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains("\"kind\":\"stats\"")
        );
    }
}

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
    /// 接続系の項目は未計測（baseline）のとき `None`（null）。0 と区別するため。
    pub accepted: Option<u64>,
    pub active: Option<u64>,
    pub peak_active: Option<u64>,
    pub requests: u64,
    pub nodelay_errors: Option<u64>,
    pub accept_errors: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Totals {
    pub accepted: Option<u64>,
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

/// `conn_stats` が false のとき、接続系カウンタ（accepted / active / peak_active /
/// nodelay_errors / accept_errors）は未計測として null にする。
pub fn snapshot(
    arm: &str,
    elapsed_ms: u128,
    stats: &[Arc<WorkerStats>],
    conn_stats: bool,
    note: Option<String>,
) -> Snapshot {
    let per_worker: Vec<WorkerSnapshot> = stats
        .iter()
        .enumerate()
        .map(|(id, s)| {
            let cpu = s.cpu.load(Ordering::Relaxed);
            let c = |a: &AtomicU64| conn_stats.then(|| a.load(Ordering::Relaxed));
            WorkerSnapshot {
                id,
                cpu: (cpu != u64::MAX).then_some(cpu),
                pinned: s.pinned.load(Ordering::Relaxed),
                accepted: c(&s.accepted),
                active: c(&s.active),
                peak_active: c(&s.peak_active),
                requests: s.requests.load(Ordering::Relaxed),
                nodelay_errors: c(&s.nodelay_errors),
                accept_errors: c(&s.accept_errors),
            }
        })
        .collect();
    let acc: Option<Vec<u64>> = per_worker.iter().map(|w| w.accepted).collect();
    let req: Vec<u64> = per_worker.iter().map(|w| w.requests).collect();
    Snapshot {
        kind: "stats",
        arm: arm.to_string(),
        workers: stats.len(),
        elapsed_ms,
        total: Totals {
            accepted: acc.as_ref().map(|a| a.iter().sum()),
            requests: req.iter().sum(),
        },
        skew: Skew {
            accepted_max_over_mean: acc.as_deref().and_then(max_over_mean),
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
        let s = snapshot("a", 5, &[a, b], true, None);
        assert_eq!(s.total.accepted, Some(3));
        assert_eq!(s.per_worker[0].active, Some(1));
        assert_eq!(s.per_worker[0].peak_active, Some(2));
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains("\"kind\":\"stats\"")
        );
    }

    #[test]
    fn unmeasured_conn_stats_are_null() {
        let a = WorkerStats::new();
        a.requests.fetch_add(7, Ordering::Relaxed);
        let s = snapshot("baseline", 5, &[a], false, None);
        let v = serde_json::to_value(&s).unwrap();
        let w = &v["per_worker"][0];
        for k in [
            "accepted",
            "active",
            "peak_active",
            "nodelay_errors",
            "accept_errors",
        ] {
            assert!(w[k].is_null(), "{k}");
        }
        assert_eq!(w["requests"], 7);
        assert!(v["total"]["accepted"].is_null());
        assert_eq!(v["total"]["requests"], 7);
        assert!(v["skew"]["accepted_max_over_mean"].is_null());
        assert_eq!(v["skew"]["requests_max_over_mean"], 1.0);
    }
}

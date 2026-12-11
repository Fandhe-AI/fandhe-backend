//! 腕 (b) の受け渡し計測。accept 直後からワーカでの reactor 登録完了までを数える。
//! ロックもアロケーションもしない atomic のみで、ワーカごとに別確保して false sharing を避ける。

use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// log2 バケット数。バケット k は `[2^k, 2^(k+1))` ns で、最後のバケットは上側を含む。
pub const BUCKETS: usize = 32;

#[derive(Debug, Default)]
pub struct HandoffStats {
    pub count: AtomicU64,
    pub ns_sum: AtomicU64,
    pub ns_max: AtomicU64,
    /// ワーカ側の `from_std` 失敗数。
    pub errors: AtomicU64,
    buckets: [AtomicU64; BUCKETS],
}

impl HandoffStats {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn record(&self, d: Duration) {
        let ns = u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
        self.count.fetch_add(1, Ordering::Relaxed);
        self.ns_sum.fetch_add(ns, Ordering::Relaxed);
        self.ns_max.fetch_max(ns, Ordering::Relaxed);
        self.buckets[bucket_index(ns)].fetch_add(1, Ordering::Relaxed);
    }
}

/// 0 ns はバケット 0 へ入れる。
pub fn bucket_index(ns: u64) -> usize {
    (ns.max(1).ilog2() as usize).min(BUCKETS - 1)
}

/// acceptor スレッド側のカウンタ。
#[derive(Debug, Default)]
pub struct AcceptorStats {
    pub accepted: AtomicU64,
    pub accept_errors: AtomicU64,
    /// `into_std` 失敗数。
    pub detach_errors: AtomicU64,
    /// 全ワーカのチャネルが満杯で閉じた接続数。
    pub dispatch_rejected: AtomicU64,
}

impl AcceptorStats {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[derive(Debug, Serialize)]
pub struct HandoffWorker {
    pub id: usize,
    pub count: u64,
    pub ns_sum: u64,
    pub ns_max: u64,
    pub errors: u64,
    /// `[下限 ns, 件数]`。件数 0 のバケットは省く。
    pub buckets: Vec<(u64, u64)>,
}

#[derive(Debug, Serialize)]
pub struct AcceptorSnapshot {
    pub accepted: u64,
    pub accept_errors: u64,
    pub detach_errors: u64,
    pub dispatch_rejected: u64,
}

#[derive(Debug, Serialize)]
pub struct HandoffSnapshot {
    pub kind: &'static str,
    pub arm: &'static str,
    pub elapsed_ms: u128,
    pub acceptor: AcceptorSnapshot,
    pub per_worker: Vec<HandoffWorker>,
}

pub fn snapshot(
    elapsed_ms: u128,
    acceptor: &AcceptorStats,
    workers: &[Arc<HandoffStats>],
) -> HandoffSnapshot {
    let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
    HandoffSnapshot {
        kind: "handoff",
        arm: "b",
        elapsed_ms,
        acceptor: AcceptorSnapshot {
            accepted: g(&acceptor.accepted),
            accept_errors: g(&acceptor.accept_errors),
            detach_errors: g(&acceptor.detach_errors),
            dispatch_rejected: g(&acceptor.dispatch_rejected),
        },
        per_worker: workers
            .iter()
            .enumerate()
            .map(|(id, w)| HandoffWorker {
                id,
                count: g(&w.count),
                ns_sum: g(&w.ns_sum),
                ns_max: g(&w.ns_max),
                errors: g(&w.errors),
                buckets: w
                    .buckets
                    .iter()
                    .enumerate()
                    .filter_map(|(k, c)| {
                        let c = g(c);
                        (c > 0).then_some((1u64 << k, c))
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_boundaries() {
        assert_eq!(bucket_index(0), 0);
        assert_eq!(bucket_index(1), 0);
        assert_eq!(bucket_index(2), 1);
        assert_eq!(bucket_index(3), 1);
        assert_eq!(bucket_index(4), 2);
        assert_eq!(bucket_index(1 << 31), BUCKETS - 1);
        assert_eq!(bucket_index(u64::MAX), BUCKETS - 1);
    }

    #[test]
    fn record_updates_sum_max_and_buckets() {
        let h = HandoffStats::new();
        h.record(Duration::from_nanos(0));
        h.record(Duration::from_nanos(1000));
        h.record(Duration::from_nanos(500));
        let a = AcceptorStats::new();
        let s = snapshot(7, &a, &[h]);
        let w = &s.per_worker[0];
        assert_eq!((w.count, w.ns_sum, w.ns_max), (3, 1500, 1000));
        // 0 ns はバケット 0、500 は [256, 512)、1000 は [512, 1024)。
        assert_eq!(w.buckets, vec![(1, 1), (256, 1), (512, 1)]);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["kind"], "handoff");
        assert_eq!(v["per_worker"][0]["buckets"][1][0], 256);
    }
}

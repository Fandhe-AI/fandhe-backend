//! N（ワーカ数）の決定と、その根拠の読み取り。
//!
//! N は `available_parallelism`（std が cpuset と cgroup v1/v2 の quota の小さい方を返す）で
//! 決める。cpuset と quota は根拠として別に読むが、報告用で N の決定には使わず、読めなければ
//! `None` にして起動は続ける。読むのは固定パスだけで、サイズに上限を付ける。
// 非 Linux では読み取り側が使われず、パーサは単体テストからだけ使われる。
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::fmt;
use std::io;
use std::num::NonZeroUsize;

/// N の上限。上書き・自動のどちらもこれを超えない。
pub const MAX_WORKERS: usize = 1024;

/// ワーカ数の決まり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkerCountSource {
    /// `available_parallelism` から自動で決めた。
    Auto,
    /// 自動の値が [`MAX_WORKERS`] を超えたため切り詰めた。
    AutoClamped,
    /// 利用者が [`PerCoreConfig::workers`](super::PerCoreConfig::workers) で指定した。
    Override,
}

/// 決定したワーカ数と、その根拠となった観測値（報告用）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorkerCount {
    /// 実際に起動するワーカ数。
    pub workers: NonZeroUsize,
    /// 決まり方。
    pub source: WorkerCountSource,
    /// `std::thread::available_parallelism` の値。取得に失敗したら `None`。
    pub available_parallelism: Option<NonZeroUsize>,
    /// `Cpus_allowed_list` が示す CPU 数（Linux のみ。読めなければ `None`）。
    pub cpus_allowed: Option<usize>,
    /// cgroup v2 の CPU quota と period（マイクロ秒）。無制限・v1・読めない場合は `None`。
    pub cgroup_cpu_quota: Option<(u64, u64)>,
}

impl fmt::Display for WorkerCount {
    /// 起動ログ用の 1 行。数値だけを載せる。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = match self.source {
            WorkerCountSource::Auto => "自動",
            WorkerCountSource::AutoClamped => "自動（上限で切り詰め）",
            WorkerCountSource::Override => "上書き",
        };
        write!(f, "per-core: ワーカ数 {}（根拠: {source}", self.workers)?;
        match self.available_parallelism {
            Some(n) => write!(f, ", available_parallelism={n}")?,
            None => write!(f, ", available_parallelism=不明")?,
        }
        match self.cpus_allowed {
            Some(n) => write!(f, ", cpus_allowed={n}")?,
            None => write!(f, ", cpus_allowed=不明")?,
        }
        match self.cgroup_cpu_quota {
            Some((q, p)) => write!(f, ", cgroup_cpu_quota={q}/{p}）"),
            None => write!(f, ", cgroup_cpu_quota=なしまたは不明）"),
        }
    }
}

/// N を決める。`requested` が `MAX_WORKERS` を超えたら `InvalidInput`（切り詰めない）。
pub(super) fn resolve(requested: Option<NonZeroUsize>) -> io::Result<WorkerCount> {
    if let Some(n) = requested
        && n.get() > MAX_WORKERS
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("ワーカ数 {n} が上限 {MAX_WORKERS} を超えています（切り詰めずに拒否します）"),
        ));
    }
    let available_parallelism = std::thread::available_parallelism().ok();
    let (workers, source) = match requested {
        Some(n) => (n, WorkerCountSource::Override),
        None => {
            let auto = available_parallelism.map_or(1, NonZeroUsize::get);
            if auto > MAX_WORKERS {
                (clamp_max(), WorkerCountSource::AutoClamped)
            } else {
                (
                    NonZeroUsize::new(auto).unwrap_or(NonZeroUsize::MIN),
                    WorkerCountSource::Auto,
                )
            }
        }
    };
    let (cpus_allowed, cgroup_cpu_quota) = read_basis();
    Ok(WorkerCount {
        workers,
        source,
        available_parallelism,
        cpus_allowed,
        cgroup_cpu_quota,
    })
}

fn clamp_max() -> NonZeroUsize {
    NonZeroUsize::new(MAX_WORKERS).unwrap_or(NonZeroUsize::MIN)
}

/// `Cpus_allowed_list` の値（例: `0-3,8,10-11`）が示す CPU 数。形式が不正なら `None`。
pub(super) fn parse_cpus_allowed_list(s: &str) -> Option<usize> {
    const SANITY_LIMIT: usize = 1 << 20;
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut total = 0usize;
    for part in s.split(',') {
        let part = part.trim();
        let count = match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (usize, usize) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                b.checked_sub(a)?.checked_add(1)?
            }
            None => {
                let _: usize = part.parse().ok()?;
                1
            }
        };
        total = total.checked_add(count)?;
        if total > SANITY_LIMIT {
            return None;
        }
    }
    Some(total)
}

/// cgroup v2 の `cpu.max`（`<quota> <period>`）を読む。`max` や不正な値は `None`。
pub(super) fn parse_cpu_max(s: &str) -> Option<(u64, u64)> {
    let mut it = s.split_whitespace();
    let quota: u64 = it.next()?.parse().ok()?;
    let period: u64 = it.next()?.parse().ok()?;
    if it.next().is_some() || quota == 0 || period == 0 {
        return None;
    }
    Some((quota, period))
}

#[cfg(target_os = "linux")]
fn read_basis() -> (Option<usize>, Option<(u64, u64)>) {
    (linux::cpus_allowed(), linux::cgroup_cpu_quota())
}

#[cfg(not(target_os = "linux"))]
fn read_basis() -> (Option<usize>, Option<(u64, u64)>) {
    (None, None)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Read;
    use std::path::{Component, Path, PathBuf};

    use super::{parse_cpu_max, parse_cpus_allowed_list};

    const CGROUP_ROOT: &str = "/sys/fs/cgroup";
    const MAX_DEPTH: usize = 64;

    fn read_limited(path: &Path, limit: u64) -> Option<String> {
        let mut buf = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(limit)
            .read_to_string(&mut buf)
            .ok()?;
        Some(buf)
    }

    pub(super) fn cpus_allowed() -> Option<usize> {
        let status = read_limited(Path::new("/proc/self/status"), 16 * 1024)?;
        let line = status
            .lines()
            .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))?;
        parse_cpus_allowed_list(line)
    }

    /// 自分の cgroup から祖先へ辿り、`cpu.max` の quota が最も小さいものを返す（v2 のみ）。
    pub(super) fn cgroup_cpu_quota() -> Option<(u64, u64)> {
        let cgroup = read_limited(Path::new("/proc/self/cgroup"), 4096)?;
        let rel = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?.trim();
        let comps: Vec<&str> = Path::new(rel)
            .components()
            .filter_map(|c| match c {
                Component::Normal(n) => n.to_str(),
                _ => None,
            })
            .collect();
        // `..` や非 UTF-8 を含むパスは辿らない。
        if Path::new(rel)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
            || comps.len() > MAX_DEPTH
        {
            return None;
        }
        let mut best: Option<(u64, u64)> = None;
        for depth in (0..=comps.len()).rev() {
            let mut dir = PathBuf::from(CGROUP_ROOT);
            dir.extend(&comps[..depth]);
            let Some(text) = read_limited(&dir.join("cpu.max"), 4096) else {
                continue;
            };
            if let Some((q, p)) = parse_cpu_max(&text) {
                // q/p が小さい方を残す（クロス乗算で比較）。
                let smaller = best.is_none_or(|(bq, bp)| {
                    u128::from(q) * u128::from(bp) < u128::from(bq) * u128::from(p)
                });
                if smaller {
                    best = Some((q, p));
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_max_parses_quota_and_period() {
        assert_eq!(parse_cpu_max("max 100000\n"), None);
        assert_eq!(parse_cpu_max("150000 100000\n"), Some((150_000, 100_000)));
        assert_eq!(parse_cpu_max("200000 100000"), Some((200_000, 100_000)));
        assert_eq!(parse_cpu_max("100000 0"), None);
        assert_eq!(parse_cpu_max("0 100000"), None);
        assert_eq!(parse_cpu_max("abc def"), None);
        assert_eq!(parse_cpu_max(""), None);
        assert_eq!(parse_cpu_max("1 2 3"), None);
    }

    #[test]
    fn cpus_allowed_list_counts_ranges() {
        assert_eq!(parse_cpus_allowed_list("0-3,8,10-11\n"), Some(7));
        assert_eq!(parse_cpus_allowed_list("0"), Some(1));
        assert_eq!(parse_cpus_allowed_list(" 2-2 "), Some(1));
        assert_eq!(parse_cpus_allowed_list(""), None);
        assert_eq!(parse_cpus_allowed_list("3-1"), None);
        assert_eq!(parse_cpus_allowed_list("0-99999999999"), None);
        assert_eq!(parse_cpus_allowed_list("a,b"), None);
        assert_eq!(parse_cpus_allowed_list("1,,2"), None);
    }

    #[test]
    fn override_above_max_is_rejected() {
        let n = NonZeroUsize::new(MAX_WORKERS + 1).unwrap();
        let err = resolve(Some(n)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn override_is_kept_as_is() {
        let n = NonZeroUsize::new(3).unwrap();
        let c = resolve(Some(n)).unwrap();
        assert_eq!(c.workers, n);
        assert_eq!(c.source, WorkerCountSource::Override);
    }

    #[test]
    fn auto_matches_available_parallelism() {
        let c = resolve(None).unwrap();
        assert_eq!(c.source, WorkerCountSource::Auto);
        let expected = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        assert_eq!(c.workers.get(), expected.min(MAX_WORKERS));
    }

    #[test]
    fn display_is_numbers_only_single_line() {
        let c = WorkerCount {
            workers: NonZeroUsize::new(2).unwrap(),
            source: WorkerCountSource::Override,
            available_parallelism: NonZeroUsize::new(8),
            cpus_allowed: Some(8),
            cgroup_cpu_quota: Some((200_000, 100_000)),
        };
        assert_eq!(
            c.to_string(),
            "per-core: ワーカ数 2（根拠: 上書き, available_parallelism=8, cpus_allowed=8, cgroup_cpu_quota=200000/100000）"
        );
    }
}

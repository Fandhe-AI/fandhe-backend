//! 引数解析。外部 CLI クレートは使わない。

use std::path::PathBuf;

pub const DEFAULT_BIND: &str = "127.0.0.1:3003";
pub const MAX_WORKERS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    A,
    Baseline,
}

impl Arm {
    pub fn as_str(self) -> &'static str {
        match self {
            Arm::A => "a",
            Arm::Baseline => "baseline",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnLimit {
    Shared,
    PerWorker,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub arm: Arm,
    pub workers: usize,
    pub pin: bool,
    pub conn_limit: ConnLimit,
    pub count_requests: bool,
    pub bind: String,
    pub stats_interval_secs: u64,
    pub stats_file: Option<PathBuf>,
    pub print_config: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            arm: Arm::A,
            workers: std::thread::available_parallelism().map_or(1, |n| n.get()),
            pin: false,
            conn_limit: ConnLimit::Shared,
            count_requests: true,
            bind: DEFAULT_BIND.to_string(),
            stats_interval_secs: 0,
            stats_file: None,
            print_config: false,
        }
    }
}

pub const USAGE: &str = "usage: per-core-spike [--arm a|baseline] [--workers N] [--pin] \
[--conn-limit shared|per-worker] [--count-requests on|off] [--bind ADDR] \
[--stats-interval-secs S] [--stats-file PATH] [--print-config]\n  BIND_ADDR env also sets --bind";

/// `args` は argv[0] を除いたもの。`env_bind` は `BIND_ADDR`（引数が優先）。
pub fn parse<I: IntoIterator<Item = String>>(
    args: I,
    env_bind: Option<String>,
) -> Result<Config, String> {
    let mut cfg = Config::default();
    if let Some(b) = env_bind.filter(|b| !b.is_empty()) {
        cfg.bind = b;
    }
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| format!("{name} requires a value"));
        match a.as_str() {
            "--arm" => {
                cfg.arm = match val("--arm")?.as_str() {
                    "a" => Arm::A,
                    "baseline" => Arm::Baseline,
                    v => return Err(format!("invalid --arm: {v}")),
                }
            }
            "--workers" => {
                let v = val("--workers")?;
                let n: usize = v.parse().map_err(|_| format!("invalid --workers: {v}"))?;
                if !(1..=MAX_WORKERS).contains(&n) {
                    return Err(format!("--workers must be in 1..={MAX_WORKERS}"));
                }
                cfg.workers = n.min(MAX_WORKERS);
            }
            "--pin" => cfg.pin = true,
            "--conn-limit" => {
                cfg.conn_limit = match val("--conn-limit")?.as_str() {
                    "shared" => ConnLimit::Shared,
                    "per-worker" => ConnLimit::PerWorker,
                    v => return Err(format!("invalid --conn-limit: {v}")),
                }
            }
            "--count-requests" => {
                cfg.count_requests = match val("--count-requests")?.as_str() {
                    "on" => true,
                    "off" => false,
                    v => return Err(format!("invalid --count-requests: {v}")),
                }
            }
            "--bind" => cfg.bind = val("--bind")?,
            "--stats-interval-secs" => {
                let v = val("--stats-interval-secs")?;
                cfg.stats_interval_secs = v
                    .parse()
                    .map_err(|_| format!("invalid --stats-interval-secs: {v}"))?;
            }
            "--stats-file" => cfg.stats_file = Some(PathBuf::from(val("--stats-file")?)),
            "--print-config" => cfg.print_config = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    // baseline は現行の `Server` をそのまま使い、接続上限をワーカ別にできない。
    // 実際の上限と食い違う設定ダンプを出さないよう受理しない。
    if cfg.arm == Arm::Baseline && cfg.conn_limit == ConnLimit::PerWorker {
        return Err("--conn-limit per-worker is not supported with --arm baseline".into());
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Config, String> {
        parse(a.iter().map(|s| s.to_string()), None)
    }

    #[test]
    fn defaults_and_overrides() {
        let c = p(&[]).unwrap();
        assert_eq!(
            (c.arm, c.bind.as_str(), c.pin),
            (Arm::A, DEFAULT_BIND, false)
        );
        let c = p(&[
            "--workers",
            "3",
            "--pin",
            "--conn-limit",
            "per-worker",
            "--count-requests",
            "off",
        ])
        .unwrap();
        assert_eq!(
            (c.workers, c.pin, c.conn_limit, c.count_requests),
            (3, true, ConnLimit::PerWorker, false)
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&["--workers", "0"]).is_err());
        assert!(p(&["--workers", "1025"]).is_err());
        assert!(p(&["--arm", "z"]).is_err());
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["--bind"]).is_err());
        assert!(p(&["--arm", "baseline", "--conn-limit", "per-worker"]).is_err());
        assert!(p(&["--arm", "baseline", "--conn-limit", "shared"]).is_ok());
    }

    #[test]
    fn env_bind_is_overridden_by_arg() {
        let c = parse(
            ["--bind".to_string(), "127.0.0.1:1".to_string()],
            Some("127.0.0.1:2".into()),
        )
        .unwrap();
        assert_eq!(c.bind, "127.0.0.1:1");
        let c = parse(Vec::<String>::new(), Some("127.0.0.1:2".into())).unwrap();
        assert_eq!(c.bind, "127.0.0.1:2");
    }
}

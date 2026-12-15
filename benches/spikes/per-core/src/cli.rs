//! 引数解析。外部 CLI クレートは使わない。

use std::path::PathBuf;

pub const DEFAULT_BIND: &str = "127.0.0.1:3003";
pub const MAX_WORKERS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    A,
    B,
    Baseline,
}

impl Arm {
    pub fn as_str(self) -> &'static str {
        match self {
            Arm::A => "a",
            Arm::B => "b",
            Arm::Baseline => "baseline",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnLimit {
    Shared,
    PerWorker,
}

/// 腕 (b) の配布方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    LeastConn,
    RoundRobin,
}

impl Dispatch {
    pub fn as_str(self) -> &'static str {
        match self {
            Dispatch::LeastConn => "least-conn",
            Dispatch::RoundRobin => "round-robin",
        }
    }
}

/// 腕 (b) のワーカ側ランタイム。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerRt {
    CurrentThread,
    Local,
}

impl WorkerRt {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkerRt::CurrentThread => "current-thread",
            WorkerRt::Local => "local",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub arm: Arm,
    pub workers: usize,
    pub pin: bool,
    pub conn_limit: ConnLimit,
    /// 以下 2 つは `--arm b` のときだけ意味を持つ（他腕では既定値のまま）。
    pub dispatch: Dispatch,
    pub worker_rt: WorkerRt,
    pub count_requests: bool,
    pub bind: String,
    pub stats_interval_secs: u64,
    pub stats_file: Option<PathBuf>,
    pub print_config: bool,
    /// AC13 用の追加エンドポイント（`/slow`・`/compress`・`/ws`）と WebSocket・圧縮の登録を有効にする（#1100）。
    pub ac13: bool,
    /// 同時接続の総上限（#1238）。未指定は既定の `MAX_CONNECTIONS`（1 万）。c=16384 の受け付けの計測用。
    pub max_connections: Option<usize>,
    /// 各ランタイムの `spawn_blocking` プールのスレッド数上限（#1238）。未指定は tokio の既定（512）。
    pub blocking_threads: Option<usize>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            arm: Arm::A,
            workers: std::thread::available_parallelism().map_or(1, |n| n.get()),
            pin: false,
            conn_limit: ConnLimit::Shared,
            dispatch: Dispatch::LeastConn,
            worker_rt: WorkerRt::CurrentThread,
            count_requests: true,
            bind: DEFAULT_BIND.to_string(),
            stats_interval_secs: 0,
            stats_file: None,
            print_config: false,
            ac13: false,
            max_connections: None,
            blocking_threads: None,
        }
    }
}

pub const USAGE: &str = "usage: per-core-spike [--arm a|b|baseline] [--workers N] [--pin] \
[--conn-limit shared|per-worker] \
[--dispatch least-conn|round-robin] [--worker-rt current-thread|local] [--count-requests on|off] [--bind ADDR] \
[--max-connections N] [--blocking-threads N] [--ac13] [--stats-interval-secs S] [--stats-file PATH] [--print-config]\n  BIND_ADDR env also sets --bind";

/// `args` は argv[0] を除いたもの。`env_bind` は `BIND_ADDR`（引数が優先）。
pub fn parse<I: IntoIterator<Item = String>>(
    args: I,
    env_bind: Option<String>,
) -> Result<Config, String> {
    let mut cfg = Config::default();
    if let Some(b) = env_bind.filter(|b| !b.is_empty()) {
        cfg.bind = b;
    }
    let (mut dispatch_set, mut rt_set) = (false, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| format!("{name} requires a value"));
        match a.as_str() {
            "--arm" => {
                cfg.arm = match val("--arm")?.as_str() {
                    "a" => Arm::A,
                    "b" => Arm::B,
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
            "--dispatch" => {
                dispatch_set = true;
                cfg.dispatch = match val("--dispatch")?.as_str() {
                    "least-conn" => Dispatch::LeastConn,
                    "round-robin" => Dispatch::RoundRobin,
                    v => return Err(format!("invalid --dispatch: {v}")),
                }
            }
            "--worker-rt" => {
                rt_set = true;
                cfg.worker_rt = match val("--worker-rt")?.as_str() {
                    "current-thread" => WorkerRt::CurrentThread,
                    "local" => WorkerRt::Local,
                    v => return Err(format!("invalid --worker-rt: {v}")),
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
            "--ac13" => cfg.ac13 = true,
            "--max-connections" => {
                let v = val("--max-connections")?;
                let n: usize = v
                    .parse()
                    .map_err(|_| format!("invalid --max-connections: {v}"))?;
                if !(1..=1_000_000).contains(&n) {
                    return Err("--max-connections must be in 1..=1000000".into());
                }
                cfg.max_connections = Some(n);
            }
            "--blocking-threads" => {
                let v = val("--blocking-threads")?;
                let n: usize = v
                    .parse()
                    .map_err(|_| format!("invalid --blocking-threads: {v}"))?;
                if !(1..=4096).contains(&n) {
                    return Err("--blocking-threads must be in 1..=4096".into());
                }
                cfg.blocking_threads = Some(n);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    // baseline は現行の `Server` をそのまま使い、接続上限をワーカ別にできない。
    // 実際の上限と食い違う設定ダンプを出さないよう受理しない。
    if cfg.arm == Arm::Baseline && cfg.conn_limit == ConnLimit::PerWorker {
        return Err("--conn-limit per-worker is not supported with --arm baseline".into());
    }
    // baseline は multi-thread ランタイムでワーカを CPU へ固定しない。腕 a・b と固定条件が
    // 異なる比較にならないよう `--pin` は受理しない。
    if cfg.arm == Arm::Baseline && cfg.pin {
        return Err("--pin is not supported with --arm baseline".into());
    }
    // 腕 (b) 専用の指定を他腕で黙って無視すると、実際と食い違うダンプになる。
    if cfg.arm != Arm::B && (dispatch_set || rt_set) {
        return Err("--dispatch / --worker-rt require --arm b".into());
    }
    // 腕 (b) は acceptor 1 か所が総上限を握る。ワーカ別上限は腕 (a) の偏り観察用で意味を持たない。
    if cfg.arm == Arm::B && cfg.conn_limit == ConnLimit::PerWorker {
        return Err("--conn-limit per-worker is not supported with --arm b".into());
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
    fn max_connections_and_blocking_threads() {
        let c = p(&[]).unwrap();
        assert_eq!((c.max_connections, c.blocking_threads), (None, None));
        let c = p(&["--max-connections", "40000", "--blocking-threads", "2"]).unwrap();
        assert_eq!(
            (c.max_connections, c.blocking_threads),
            (Some(40000), Some(2))
        );
        assert!(p(&["--max-connections", "0"]).is_err());
        assert!(p(&["--max-connections", "1000001"]).is_err());
        assert!(p(&["--blocking-threads", "0"]).is_err());
        assert!(p(&["--blocking-threads", "x"]).is_err());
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
        assert!(p(&["--arm", "baseline", "--pin"]).is_err());
    }

    #[test]
    fn arm_b_options() {
        let c = p(&["--arm", "b"]).unwrap();
        assert_eq!(
            (c.dispatch, c.worker_rt),
            (Dispatch::LeastConn, WorkerRt::CurrentThread)
        );
        let c = p(&[
            "--arm",
            "b",
            "--dispatch",
            "round-robin",
            "--worker-rt",
            "local",
        ])
        .unwrap();
        assert_eq!(
            (c.dispatch, c.worker_rt),
            (Dispatch::RoundRobin, WorkerRt::Local)
        );
        assert!(p(&["--dispatch", "round-robin"]).is_err());
        assert!(p(&["--arm", "baseline", "--worker-rt", "local"]).is_err());
        assert!(p(&["--arm", "b", "--dispatch", "x"]).is_err());
        assert!(p(&["--arm", "b", "--conn-limit", "per-worker"]).is_err());
        assert!(p(&["--arm", "b", "--conn-limit", "shared"]).is_ok());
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

//! 設定ダンプ。値ごとに出所を付け、`crates/core/tests/golden/limits.golden` 互換の
//! `key = value`（時間は `_ms`）で出す。
//!
//! 出所は 3 つ:
//! - `server-limits`: 起動する腕が使う `Server`（[`server_for`]）の `Server::limits()` から読んだ値
//! - `http-const`: `Server::limits()` に無い、`fandhe_backend_http` の公開定数
//! - `spike`: スパイクが自分で持つ値

use crate::cli::{Arm, Config, ConnLimit};
use crate::handler::server_for;
use crate::stats::WorkerStats;
use fandhe_backend_core::ServerLimits;
use fandhe_backend_http::{chunked, cookie, form, query, request};
use std::collections::BTreeMap;

/// 同時接続数の総上限。スパイクがセマフォで強制する値で、core の既定と同じ。
pub const MAX_CONNECTIONS: usize = 10_000;
pub const ACCEPT_ERROR_BACKOFF_MS: u64 = 10;
pub const LISTEN_BACKLOG: u32 = 1024;
/// 腕 (b) の acceptor → ワーカ間チャネル容量（ワーカごと）。
pub const HANDOFF_CAPACITY: usize = 1024;

/// [`ServerLimits`] から読んだ値の出所。
const SERVER: &str = "server-limits";

pub struct Entry {
    pub value: String,
    pub source: &'static str,
}

fn e(value: impl ToString, source: &'static str) -> Entry {
    Entry {
        value: value.to_string(),
        source,
    }
}

/// 腕 (a)・(b) がセマフォで強制する `max_connections` の実効総数（per-worker は `ceil(総数 / N)` × N）。
pub fn effective_max_connections(cfg: &Config) -> usize {
    let total = cfg.max_connections.unwrap_or(MAX_CONNECTIONS);
    match cfg.conn_limit {
        ConnLimit::Shared => total,
        ConnLimit::PerWorker => per_worker_permits(total, cfg.workers) * cfg.workers,
    }
}

pub fn per_worker_permits(total: usize, workers: usize) -> usize {
    total.div_ceil(workers.max(1))
}

/// `pin_applied` は起動後にしか分からないため呼び出し側が渡す（出力前は `None`）。
pub fn entries(cfg: &Config, pin_applied: Option<bool>) -> BTreeMap<String, Entry> {
    let limits = server_for(cfg, WorkerStats::new()).limits();
    entries_from(cfg, &limits, pin_applied)
}

fn entries_from(
    cfg: &Config,
    limits: &ServerLimits,
    pin_applied: Option<bool>,
) -> BTreeMap<String, Entry> {
    let mut m = BTreeMap::new();
    let mut put = |k: &str, v: Entry| {
        m.insert(k.to_string(), v);
    };
    // baseline は listen と接続上限の強制も `Server` に任せる。腕 (a)・(b) は自前で行う。
    let (max_connections, listen_backlog) = match cfg.arm {
        Arm::Baseline => (
            e(limits.max_connections, SERVER),
            e(limits.listen_backlog, SERVER),
        ),
        Arm::A | Arm::B => (
            e(effective_max_connections(cfg), "spike"),
            e(LISTEN_BACKLOG, "spike"),
        ),
    };
    put(
        "read_timeout_ms",
        e(limits.read_timeout.as_millis(), SERVER),
    );
    put(
        "write_timeout_ms",
        e(limits.write_timeout.as_millis(), SERVER),
    );
    put(
        "max_connection_lifetime_ms",
        e(limits.max_connection_lifetime.as_millis(), SERVER),
    );
    put(
        "max_requests_per_connection",
        e(limits.max_requests_per_connection, SERVER),
    );
    put(
        "shutdown_grace_period_ms",
        e(limits.shutdown_grace_period.as_millis(), SERVER),
    );
    put("max_connections", max_connections);
    put(
        "accept_error_backoff_ms",
        e(ACCEPT_ERROR_BACKOFF_MS, "spike"),
    );
    put("max_body_bytes", e(limits.max_body_bytes, SERVER));
    put(
        "max_header_bytes",
        e(request::MAX_HEADER_BYTES, "http-const"),
    );
    put(
        "max_header_count",
        e(request::MAX_HEADER_COUNT, "http-const"),
    );
    put("max_chunk_count", e(limits.max_chunk_count, SERVER));
    put(
        "max_chunk_line_bytes",
        e(chunked::MAX_CHUNK_LINE_BYTES, "http-const"),
    );
    put(
        "max_cookie_count",
        e(cookie::MAX_COOKIE_COUNT, "http-const"),
    );
    put(
        "max_cookie_string_bytes",
        e(cookie::MAX_COOKIE_STRING_BYTES, "http-const"),
    );
    put("max_form_bytes", e(form::MAX_FORM_BYTES, "http-const"));
    put("max_form_pairs", e(form::MAX_FORM_PAIRS, "http-const"));
    put("max_query_bytes", e(query::MAX_QUERY_BYTES, "http-const"));
    put("max_query_pairs", e(query::MAX_QUERY_PAIRS, "http-const"));
    // 以下は golden に無いスパイク固有の項目。
    put("spike.arm", e(cfg.arm.as_str(), "spike"));
    put("spike.workers", e(cfg.workers, "spike"));
    put(
        "spike.conn_limit_mode",
        e(
            match cfg.conn_limit {
                ConnLimit::Shared => "shared",
                ConnLimit::PerWorker => "per-worker",
            },
            "spike",
        ),
    );
    put("spike.listen_backlog", listen_backlog);
    put("spike.tcp_nodelay", e(true, "spike"));
    put("spike.reuseport", e(cfg.arm == Arm::A, "spike"));
    if cfg.arm == Arm::B {
        put("spike.dispatch", e(cfg.dispatch.as_str(), "spike"));
        put("spike.worker_runtime", e(cfg.worker_rt.as_str(), "spike"));
        put("spike.handoff_capacity", e(HANDOFF_CAPACITY, "spike"));
        put("spike.acceptor_pinned", e(false, "spike"));
    }
    put("spike.count_requests", e(cfg.count_requests, "spike"));
    put("spike.pin_requested", e(cfg.pin, "spike"));
    if let Some(p) = pin_applied {
        put("spike.pin_applied", e(p, "spike"));
    }
    m
}

/// golden 互換の行（`spike.` 始まりを除く）。
pub fn golden_lines(cfg: &Config) -> String {
    entries(cfg, None)
        .iter()
        .filter(|(k, _)| !k.starts_with("spike."))
        .map(|(k, v)| format!("{k} = {}\n", v.value))
        .collect()
}

/// `--print-config` の出力（全項目 + 出所コメント）。
pub fn render_text(cfg: &Config) -> String {
    let mut out = String::new();
    for (k, v) in entries(cfg, None) {
        out.push_str(&format!("{k} = {}  # source: {}\n", v.value, v.source));
    }
    out
}

pub fn render_json(cfg: &Config, pin_applied: Option<bool>) -> String {
    let map: BTreeMap<_, _> = entries(cfg, pin_applied)
        .into_iter()
        .map(|(k, v)| (k, serde_json::json!({"value": v.value, "source": v.source})))
        .collect();
    serde_json::json!({"kind": "config", "entries": map}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_core::Server;
    use std::time::Duration;

    /// 起動する腕の `Server` で変えた値が、そのまま記録に出る。
    #[test]
    fn server_settings_appear_in_the_dump() {
        let limits = Server::new()
            .read_timeout(Duration::from_millis(1))
            .max_connection_lifetime(Duration::from_millis(2))
            .max_requests_per_connection(3)
            .shutdown_grace_period(Duration::from_millis(4))
            .max_body_bytes(5)
            .max_chunk_count(6)
            .limits();
        let m = entries_from(&Config::default(), &limits, None);
        for (key, value) in [
            ("read_timeout_ms", "1"),
            ("max_connection_lifetime_ms", "2"),
            ("max_requests_per_connection", "3"),
            ("shutdown_grace_period_ms", "4"),
            ("max_body_bytes", "5"),
            ("max_chunk_count", "6"),
        ] {
            let got = (m[key].value.as_str(), m[key].source);
            assert_eq!(got, (value, "server-limits"), "{key}");
        }
    }

    /// 接続上限の出所は、強制する側に合わせる（baseline は `Server`、腕 (a)・(b) はスパイク）。
    #[test]
    fn max_connections_comes_from_the_enforcing_side() {
        for (arm, source) in [
            (Arm::A, "spike"),
            (Arm::B, "spike"),
            (Arm::Baseline, "server-limits"),
        ] {
            for (max_connections, value) in [(None, "10000"), (Some(77), "77")] {
                let m = entries(
                    &Config {
                        arm,
                        max_connections,
                        ..Config::default()
                    },
                    None,
                );
                let got = &m["max_connections"];
                assert_eq!((got.value.as_str(), got.source), (value, source), "{arm:?}");
                assert_eq!(m["spike.listen_backlog"].source, source, "{arm:?}");
            }
        }
    }

    /// スパイクが自分で持つ値は、core の既定と同じにする（腕どうしの条件をそろえるため）。
    #[test]
    fn spike_values_match_core_defaults() {
        let limits = Server::new().limits();
        assert_eq!(MAX_CONNECTIONS, limits.max_connections);
        assert_eq!(LISTEN_BACKLOG, limits.listen_backlog);

        // `Server::limits()` に無いため、server.rs の定義から読む。
        let src = include_str!("../../../../crates/core/src/server.rs");
        let expected = format!(
            "const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis({ACCEPT_ERROR_BACKOFF_MS});"
        );
        assert!(src.lines().any(|l| l.trim() == expected), "{expected}");
    }

    #[test]
    fn per_worker_mode_changes_total() {
        let mut c = Config {
            workers: 3,
            ..Config::default()
        };
        assert_eq!(effective_max_connections(&c), MAX_CONNECTIONS);
        c.conn_limit = ConnLimit::PerWorker;
        assert_eq!(effective_max_connections(&c), 3334 * 3);
        assert!(golden_lines(&c).contains("max_connections = 10002"));
    }

    #[test]
    fn arm_b_golden_lines_equal_arm_a() {
        let a = Config {
            workers: 4,
            ..Config::default()
        };
        let b = Config {
            arm: Arm::B,
            ..a.clone()
        };
        assert_eq!(golden_lines(&a), golden_lines(&b));
        assert!(golden_lines(&b).contains("max_connections = 10000\n"));
        let t = render_text(&b);
        assert!(t.contains("spike.arm = b"));
        assert!(t.contains("spike.reuseport = false"));
        assert!(t.contains("spike.dispatch = least-conn"));
        assert!(t.contains("spike.worker_runtime = current-thread"));
        assert!(t.contains("spike.acceptor_pinned = false"));
        assert!(!render_text(&a).contains("spike.dispatch"));
    }

    #[test]
    fn baseline_dump_uses_shared_limit() {
        let c = Config {
            arm: Arm::Baseline,
            workers: 3,
            ..Config::default()
        };
        assert_eq!(effective_max_connections(&c), MAX_CONNECTIONS);
        assert!(golden_lines(&c).contains("max_connections = 10000\n"));
    }

    #[test]
    fn json_dump_has_sources() {
        let v: serde_json::Value =
            serde_json::from_str(&render_json(&Config::default(), Some(false))).unwrap();
        assert_eq!(v["entries"]["max_body_bytes"]["source"], "server-limits");
        assert_eq!(v["entries"]["max_header_bytes"]["source"], "http-const");
        assert_eq!(v["entries"]["spike.pin_applied"]["value"], "false");
    }
}

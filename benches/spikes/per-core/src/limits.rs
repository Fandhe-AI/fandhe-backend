//! 設定ダンプ。値ごとに出所を付け、`crates/core/tests/golden/limits.golden` 互換の
//! `key = value`（時間は `_ms`）で出す。
//!
//! `Server::limits()`（#1087）が base に無いため、core 内部の既定値は `mirrored`
//! （server.rs の `DEFAULT_*` 定数の写し）として持ち、テストで server.rs の定義と照合する。
//! #1087 のマージ後は `Server` から読む方式へ切り替える。

use crate::cli::{Config, ConnLimit};
use fandhe_backend_http::{body, chunked, cookie, form, query, request};
use std::collections::BTreeMap;

pub const MIRRORED_READ_TIMEOUT_MS: u64 = 30_000;
pub const MIRRORED_WRITE_TIMEOUT_MS: u64 = 30_000;
pub const MIRRORED_MAX_CONNECTION_LIFETIME_MS: u64 = 300_000;
pub const MIRRORED_MAX_REQUESTS_PER_CONNECTION: u64 = 1_000;
pub const MIRRORED_SHUTDOWN_GRACE_PERIOD_MS: u64 = 30_000;
/// 同時接続数の総上限。スパイクがセマフォで強制する値で、core の既定と同じ。
pub const MAX_CONNECTIONS: usize = 10_000;
pub const ACCEPT_ERROR_BACKOFF_MS: u64 = 10;
pub const LISTEN_BACKLOG: u32 = 1024;
/// 腕 (b) の acceptor → ワーカ間チャネル容量（ワーカごと）。
pub const HANDOFF_CAPACITY: usize = 1024;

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

/// `max_connections` の実効総数（per-worker は `ceil(総数 / N)` × N）。
pub fn effective_max_connections(cfg: &Config) -> usize {
    let total = cfg.max_connections.unwrap_or(MAX_CONNECTIONS);
    match cfg.conn_limit {
        ConnLimit::Shared => total,
        // baseline はワーカ別上限を適用しない（cli が組み合わせを拒否する。念のため）。
        ConnLimit::PerWorker if cfg.arm == crate::cli::Arm::Baseline => total,
        ConnLimit::PerWorker => per_worker_permits(total, cfg.workers) * cfg.workers,
    }
}

pub fn per_worker_permits(total: usize, workers: usize) -> usize {
    total.div_ceil(workers.max(1))
}

/// `pin_applied` は起動後にしか分からないため呼び出し側が渡す（出力前は `None`）。
pub fn entries(cfg: &Config, pin_applied: Option<bool>) -> BTreeMap<String, Entry> {
    let mut m = BTreeMap::new();
    let mut put = |k: &str, v: Entry| {
        m.insert(k.to_string(), v);
    };
    put("read_timeout_ms", e(MIRRORED_READ_TIMEOUT_MS, "mirrored"));
    put("write_timeout_ms", e(MIRRORED_WRITE_TIMEOUT_MS, "mirrored"));
    put(
        "max_connection_lifetime_ms",
        e(MIRRORED_MAX_CONNECTION_LIFETIME_MS, "mirrored"),
    );
    put(
        "max_requests_per_connection",
        e(MIRRORED_MAX_REQUESTS_PER_CONNECTION, "mirrored"),
    );
    put(
        "shutdown_grace_period_ms",
        e(MIRRORED_SHUTDOWN_GRACE_PERIOD_MS, "mirrored"),
    );
    put(
        "max_connections",
        e(effective_max_connections(cfg), "spike"),
    );
    put(
        "accept_error_backoff_ms",
        e(ACCEPT_ERROR_BACKOFF_MS, "spike"),
    );
    put("max_body_bytes", e(body::MAX_BODY_BYTES, "http-const"));
    put(
        "max_header_bytes",
        e(request::MAX_HEADER_BYTES, "http-const"),
    );
    put(
        "max_header_count",
        e(request::MAX_HEADER_COUNT, "http-const"),
    );
    put("max_chunk_count", e(chunked::MAX_CHUNK_COUNT, "http-const"));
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
    put("spike.listen_backlog", e(LISTEN_BACKLOG, "spike"));
    put("spike.tcp_nodelay", e(true, "spike"));
    put("spike.reuseport", e(cfg.arm == crate::cli::Arm::A, "spike"));
    if cfg.arm == crate::cli::Arm::B {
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
    use crate::cli::Config;

    /// server.rs の `const NAME: ... = <式>;` から数値を取り出す（ms 換算）。
    fn server_const_ms(src: &str, name: &str) -> u64 {
        let line = src
            .lines()
            .find(|l| l.contains(&format!("const {name}:")))
            .unwrap_or_else(|| panic!("const {name} not found"));
        let rhs = line.split('=').nth(1).unwrap().trim().trim_end_matches(';');
        let num = |s: &str| -> u64 {
            let inner = s.split('(').nth(1).unwrap().trim_end_matches(')');
            inner.replace('_', "").parse().unwrap()
        };
        if rhs.contains("from_secs") {
            num(rhs) * 1000
        } else if rhs.contains("from_millis") {
            num(rhs)
        } else {
            rhs.replace('_', "").parse().unwrap()
        }
    }

    #[test]
    fn mirrored_values_match_core_server_rs() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../crates/core/src/server.rs"
        ))
        .unwrap();
        assert_eq!(
            server_const_ms(&src, "DEFAULT_READ_TIMEOUT"),
            MIRRORED_READ_TIMEOUT_MS
        );
        assert_eq!(
            server_const_ms(&src, "DEFAULT_WRITE_TIMEOUT"),
            MIRRORED_WRITE_TIMEOUT_MS
        );
        assert_eq!(
            server_const_ms(&src, "DEFAULT_MAX_CONNECTION_LIFETIME"),
            MIRRORED_MAX_CONNECTION_LIFETIME_MS
        );
        assert_eq!(
            server_const_ms(&src, "DEFAULT_MAX_REQUESTS_PER_CONNECTION"),
            MIRRORED_MAX_REQUESTS_PER_CONNECTION
        );
        assert_eq!(
            server_const_ms(&src, "DEFAULT_SHUTDOWN_GRACE_PERIOD"),
            MIRRORED_SHUTDOWN_GRACE_PERIOD_MS
        );
        assert_eq!(
            server_const_ms(&src, "DEFAULT_MAX_CONNECTIONS") as usize,
            MAX_CONNECTIONS
        );
        assert_eq!(
            server_const_ms(&src, "ACCEPT_ERROR_BACKOFF"),
            ACCEPT_ERROR_BACKOFF_MS
        );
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
            arm: crate::cli::Arm::B,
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
            arm: crate::cli::Arm::Baseline,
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
        assert_eq!(v["entries"]["max_body_bytes"]["source"], "http-const");
        assert_eq!(v["entries"]["spike.pin_applied"]["value"], "false");
    }
}

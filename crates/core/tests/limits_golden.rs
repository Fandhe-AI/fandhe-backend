//! 既定の DoS 上限・タイムアウトの golden 固定テスト。
//!
//! 値を変える変更は `tests/golden/limits.golden` の更新を伴い、差分がレビューに出る。
//! golden を自動で書き換える仕組みは意図的に持たない。

use fandhe_backend_core::{Server, ServerLimits};
use fandhe_backend_http::{body, chunked, cookie, form, query, request};
use std::time::Duration;

const GOLDEN: &str = include_str!("golden/limits.golden");

fn render(l: &ServerLimits) -> String {
    let ms = |d: Duration| d.as_millis().to_string();
    let mut rows: Vec<(&str, String)> = vec![
        ("max_connections", l.max_connections.to_string()),
        ("max_connection_lifetime_ms", ms(l.max_connection_lifetime)),
        (
            "max_requests_per_connection",
            l.max_requests_per_connection.to_string(),
        ),
        ("max_body_bytes", l.max_body_bytes.to_string()),
        ("read_timeout_ms", ms(l.read_timeout)),
        (
            "body_read_timeout_ms",
            l.body_read_timeout.map_or("read_timeout".to_string(), ms),
        ),
        (
            "read_timeout_resets_at_first_byte",
            l.read_timeout_resets_at_first_byte.to_string(),
        ),
        ("linger_timeout_ms", ms(l.linger_timeout)),
        ("linger_max_bytes", l.linger_max_bytes.to_string()),
        ("keep_alive", l.keep_alive.to_string()),
        ("listen_backlog", l.listen_backlog.to_string()),
        ("shutdown_grace_period_ms", ms(l.shutdown_grace_period)),
        ("write_timeout_ms", ms(l.write_timeout)),
        (
            "rebind_backlog_drain_limit",
            l.rebind_backlog_drain_limit.to_string(),
        ),
        (
            "streaming_channel_capacity",
            l.streaming_channel_capacity.to_string(),
        ),
        (
            "streaming_write_resets_on_progress",
            l.streaming_write_resets_on_progress.to_string(),
        ),
        (
            "http_default_max_body_bytes",
            body::MAX_BODY_BYTES.to_string(),
        ),
        ("max_header_bytes", request::MAX_HEADER_BYTES.to_string()),
        ("max_header_count", request::MAX_HEADER_COUNT.to_string()),
        ("max_chunk_count", l.max_chunk_count.to_string()),
        (
            "http_default_max_chunk_count",
            chunked::MAX_CHUNK_COUNT.to_string(),
        ),
        (
            "max_chunk_line_bytes",
            chunked::MAX_CHUNK_LINE_BYTES.to_string(),
        ),
        ("max_cookie_count", cookie::MAX_COOKIE_COUNT.to_string()),
        (
            "max_cookie_string_bytes",
            cookie::MAX_COOKIE_STRING_BYTES.to_string(),
        ),
        ("max_form_bytes", form::MAX_FORM_BYTES.to_string()),
        ("max_form_pairs", form::MAX_FORM_PAIRS.to_string()),
        ("max_query_bytes", query::MAX_QUERY_BYTES.to_string()),
        ("max_query_pairs", query::MAX_QUERY_PAIRS.to_string()),
    ];
    rows.sort_by(|a, b| a.0.cmp(b.0));
    rows.iter().map(|(k, v)| format!("{k} = {v}\n")).collect()
}

fn golden_body() -> String {
    GOLDEN
        .replace("\r\n", "\n")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn default_limits_match_golden() {
    let actual = render(&Server::new().limits());
    let expected = golden_body();
    assert_eq!(
        actual, expected,
        "既定の上限値が golden と一致しない。意図した変更なら \
         crates/core/tests/golden/limits.golden を更新し、変更理由を PR 本文に書いてレビューを受けること。\n\
         --- 実値 ---\n{actual}--- golden ---\n{expected}"
    );
}

#[test]
fn server_default_equals_new() {
    assert_eq!(Server::default().limits(), Server::new().limits());
}

#[test]
fn each_setter_change_breaks_golden() {
    let expected = golden_body();
    let variants: Vec<(&str, Server)> = vec![
        ("max_connections", Server::new().max_connections(1)),
        (
            "max_connection_lifetime",
            Server::new().max_connection_lifetime(Duration::from_secs(1)),
        ),
        (
            "max_requests_per_connection",
            Server::new().max_requests_per_connection(1),
        ),
        ("max_body_bytes", Server::new().max_body_bytes(1)),
        (
            "read_timeout",
            Server::new().read_timeout(Duration::from_secs(1)),
        ),
        (
            "linger_timeout",
            Server::new().linger_timeout(Duration::from_secs(1)),
        ),
        ("linger_max_bytes", Server::new().linger_max_bytes(1)),
        ("keep_alive", Server::new().keep_alive(false)),
        ("listen_backlog", Server::new().listen_backlog(1)),
        (
            "shutdown_grace_period",
            Server::new().shutdown_grace_period(Duration::from_secs(1)),
        ),
    ];
    for (name, server) in variants {
        assert_ne!(
            render(&server.limits()),
            expected,
            "{name} を変えても golden との差が出ない"
        );
    }
}

#[test]
fn limits_reflect_setters() {
    let l = Server::new()
        .max_connections(0)
        .max_connection_lifetime(Duration::from_secs(7))
        .max_requests_per_connection(3)
        .max_body_bytes(42)
        .read_timeout(Duration::from_millis(250))
        .linger_timeout(Duration::from_millis(120))
        .linger_max_bytes(5)
        .keep_alive(false)
        .listen_backlog(77)
        .shutdown_grace_period(Duration::from_secs(9))
        .limits();
    assert_eq!(l.max_connections, 0);
    assert_eq!(l.max_connection_lifetime, Duration::from_secs(7));
    assert_eq!(l.max_requests_per_connection, 3);
    assert_eq!(l.max_body_bytes, 42);
    assert_eq!(l.read_timeout, Duration::from_millis(250));
    assert_eq!(l.linger_timeout, Duration::from_millis(120));
    assert_eq!(l.linger_max_bytes, 5);
    assert!(!l.keep_alive);
    assert_eq!(l.listen_backlog, 77);
    assert_eq!(l.shutdown_grace_period, Duration::from_secs(9));
}

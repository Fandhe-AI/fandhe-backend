use per_core_spike::cli::{Config, ConnLimit};
use per_core_spike::{arm_a, limits};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering;

fn cfg(workers: usize) -> Config {
    Config {
        workers,
        bind: "127.0.0.1:0".into(),
        ..Config::default()
    }
}

fn get(addr: std::net::SocketAddr, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn serves_fixed_responses_and_counts() {
    let run = arm_a::start(&cfg(2)).unwrap();
    let n = 64u64;
    for _ in 0..n {
        let r = get(run.local_addr, "/health");
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.ends_with("OK"), "{r}");
    }
    assert!(get(run.local_addr, "/users/42").contains("\"name\":\"User 42\""));
    assert!(get(run.local_addr, "/missing").starts_with("HTTP/1.1 404"));
    let total = n + 2;
    let acc: u64 = run
        .stats
        .iter()
        .map(|s| s.accepted.load(Ordering::Relaxed))
        .sum();
    let req: u64 = run
        .stats
        .iter()
        .map(|s| s.requests.load(Ordering::Relaxed))
        .sum();
    assert_eq!((acc, req), (total, total));
    // macOS の SO_REUSEPORT は TCP の負荷分散をしないため、分布は Linux でのみ検査する。
    #[cfg(target_os = "linux")]
    assert!(
        run.stats
            .iter()
            .all(|s| s.accepted.load(Ordering::Relaxed) > 0)
    );
    assert!(run.failure.try_recv().is_err());
}

#[test]
fn config_dump_matches_server_defaults() {
    let c = cfg(4);
    let dump = limits::golden_lines(&c);
    assert!(dump.contains("max_connections = 10000\n"));
    assert!(dump.contains("read_timeout_ms = 30000\n"));
    let pw = Config {
        conn_limit: ConnLimit::PerWorker,
        ..cfg(3)
    };
    assert!(limits::render_text(&pw).contains("spike.conn_limit_mode = per-worker"));
    assert!(limits::golden_lines(&pw).contains("max_connections = 10002"));
}

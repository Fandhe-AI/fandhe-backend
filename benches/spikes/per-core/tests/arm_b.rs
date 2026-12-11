use per_core_spike::cli::{Arm, Config, Dispatch, WorkerRt};
use per_core_spike::{arm_a, arm_b, limits, stats};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering;

fn cfg(workers: usize) -> Config {
    Config {
        arm: Arm::B,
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

fn accepted(run: &arm_b::RunningArmB) -> Vec<u64> {
    run.stats
        .iter()
        .map(|s| s.accepted.load(Ordering::Relaxed))
        .collect()
}

fn assert_wire(raw: &str, status_line: &str, content_type: Option<&str>, body: &str) {
    let (head, got_body) = raw.split_once("\r\n\r\n").expect("head/body separator");
    let mut lines = head.split("\r\n");
    assert_eq!(lines.next(), Some(status_line), "{raw}");
    let headers: Vec<(String, &str)> = lines
        .map(|l| {
            let (k, v) = l.split_once(": ").expect("header line");
            (k.to_ascii_lowercase(), v)
        })
        .collect();
    let find = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| *v);
    assert_eq!(find("content-type"), content_type, "{raw}");
    assert_eq!(
        find("content-length"),
        Some(body.len().to_string().as_str()),
        "{raw}"
    );
    assert_eq!(got_body, body, "{raw}");
}

fn assert_serves(addr: std::net::SocketAddr) {
    assert_wire(&get(addr, "/health"), "HTTP/1.1 200 OK", None, "OK");
    assert_wire(
        &get(addr, "/users/42"),
        "HTTP/1.1 200 OK",
        Some("application/json"),
        r#"{"id":42,"name":"User 42"}"#,
    );
    assert_wire(&get(addr, "/missing"), "HTTP/1.1 404 Not Found", None, "");
}

#[test]
fn serves_fixed_responses_and_counts_handoffs() {
    let run = arm_b::start(&cfg(2)).unwrap();
    assert_serves(run.local_addr);
    for _ in 0..61 {
        get(run.local_addr, "/health");
    }
    let total = 64u64;
    let acc: u64 = accepted(&run).iter().sum();
    let req: u64 = run
        .stats
        .iter()
        .map(|s| s.requests.load(Ordering::Relaxed))
        .sum();
    assert_eq!((acc, req), (total, total));
    let hs: u64 = run
        .handoff
        .iter()
        .map(|h| h.count.load(Ordering::Relaxed))
        .sum();
    assert_eq!(hs, total);
    assert!(
        run.handoff
            .iter()
            .any(|h| h.ns_sum.load(Ordering::Relaxed) > 0)
    );
    assert_eq!(run.acceptor.accepted.load(Ordering::Relaxed), total);
    assert_eq!(run.acceptor.dispatch_rejected.load(Ordering::Relaxed), 0);
    assert!(run.failure.try_recv().is_err());
}

#[test]
fn local_runtime_serves() {
    let run = arm_b::start(&Config {
        worker_rt: WorkerRt::Local,
        ..cfg(2)
    })
    .unwrap();
    assert_serves(run.local_addr);
    assert!(run.failure.try_recv().is_err());
}

#[test]
fn round_robin_is_even_and_deterministic() {
    let run = arm_b::start(&Config {
        dispatch: Dispatch::RoundRobin,
        ..cfg(4)
    })
    .unwrap();
    for _ in 0..12 {
        get(run.local_addr, "/health");
    }
    assert_eq!(accepted(&run), vec![3, 3, 3, 3]);
}

#[test]
fn least_conn_balances_open_connections() {
    let run = arm_b::start(&cfg(4)).unwrap();
    // keep-alive で 1 往復させ、配布済みを確定させてから接続を保持する。
    let mut conns = Vec::new();
    for _ in 0..8 {
        let mut s = TcpStream::connect(run.local_addr).unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut buf = [0u8; 256];
        let mut got = 0;
        while !String::from_utf8_lossy(&buf[..got]).contains("\r\n\r\nOK") {
            got += s.read(&mut buf[got..]).unwrap();
        }
        conns.push(s);
    }
    let active: Vec<u64> = run
        .stats
        .iter()
        .map(|s| s.active.load(Ordering::Relaxed))
        .collect();
    let (max, min) = (active.iter().max().unwrap(), active.iter().min().unwrap());
    assert!(max - min <= 1, "{active:?}");
    assert_eq!(active.iter().sum::<u64>(), 8);
    drop(conns);
}

fn keys(v: &serde_json::Value) -> Vec<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

#[test]
fn stats_and_config_formats_match_arm_a() {
    let b = arm_b::start(&cfg(2)).unwrap();
    let a = arm_a::start(&Config {
        arm: Arm::A,
        ..cfg(2)
    })
    .unwrap();
    let sa = serde_json::to_value(stats::snapshot("a", 1, &a.stats, true, None)).unwrap();
    let sb = serde_json::to_value(stats::snapshot("b", 1, &b.stats, true, None)).unwrap();
    assert_eq!(keys(&sa), keys(&sb));
    assert_eq!(keys(&sa["per_worker"][0]), keys(&sb["per_worker"][0]));
    assert_eq!(keys(&sa["total"]), keys(&sb["total"]));
    assert_eq!(keys(&sa["skew"]), keys(&sb["skew"]));
    let (ca, cb) = (
        cfg(2),
        Config {
            arm: Arm::A,
            ..cfg(2)
        },
    );
    assert_eq!(limits::golden_lines(&ca), limits::golden_lines(&cb));
    assert!(limits::golden_lines(&ca).contains("max_connections = 10000\n"));
    assert!(limits::golden_lines(&ca).contains("read_timeout_ms = 30000\n"));
}

#[test]
fn drop_releases_listener_and_threads() {
    let cfg = per_core_spike::cli::parse(
        ["--arm", "b", "--workers", "2", "--bind", "127.0.0.1:0"]
            .iter()
            .map(|s| s.to_string()),
        None,
    )
    .unwrap();
    let run = arm_b::start(&cfg).unwrap();
    let addr = run.local_addr;
    drop(run);
    // drop は join まで行うため、戻った時点で listener は閉じている。
    assert!(std::net::TcpStream::connect(addr).is_err());
}

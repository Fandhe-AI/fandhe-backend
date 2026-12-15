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

/// 生レスポンスをステータス行・ヘッダ・ボディへ分け、ステータス・Content-Type・
/// Content-Length（ボディ長と一致）・ボディの全てを検証する（AGENTS.md「アサーション網羅性」）。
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

#[test]
fn serves_fixed_responses_and_counts() {
    let run = arm_a::start(&cfg(2)).unwrap();
    let n = 64u64;
    for _ in 0..n {
        let r = get(run.local_addr, "/health");
        assert_wire(&r, "HTTP/1.1 200 OK", None, "OK");
    }
    assert_wire(
        &get(run.local_addr, "/users/42"),
        "HTTP/1.1 200 OK",
        Some("application/json"),
        r#"{"id":42,"name":"User 42"}"#,
    );
    assert_wire(
        &get(run.local_addr, "/missing"),
        "HTTP/1.1 404 Not Found",
        None,
        "",
    );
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

/// `--ac13` でも `--count-requests on` が効き、AC13 のハンドラが処理した件数を数える。
#[test]
fn ac13_counts_requests_when_enabled() {
    let on = Config {
        ac13: true,
        count_requests: true,
        ..cfg(2)
    };
    let run = arm_a::start(&on).unwrap();
    let n = 16u64;
    for _ in 0..n {
        assert_wire(
            &get(run.local_addr, "/health"),
            "HTTP/1.1 200 OK",
            None,
            "OK",
        );
    }
    let req: u64 = run
        .stats
        .iter()
        .map(|s| s.requests.load(Ordering::Relaxed))
        .sum();
    assert_eq!(req, n);
    drop(run);
    // off のときは数えない（従来どおり）。
    let off = Config {
        ac13: true,
        count_requests: false,
        ..cfg(2)
    };
    let run = arm_a::start(&off).unwrap();
    get(run.local_addr, "/health");
    let req: u64 = run
        .stats
        .iter()
        .map(|s| s.requests.load(Ordering::Relaxed))
        .sum();
    assert_eq!(req, 0);
}

/// 生のバイト列で GET し、(ヘッダ部（小文字化）, 本文) を返す。圧縮応答の本文は UTF-8 でないため `read_to_end` で受ける。
fn get_bytes(addr: std::net::SocketAddr, path: &str, extra: &str) -> (String, Vec<u8>) {
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\n{extra}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("head/body separator");
    let head = String::from_utf8(raw[..sep].to_vec())
        .unwrap()
        .to_ascii_lowercase();
    (head, raw[sep + 4..].to_vec())
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .filter_map(|l| l.split_once(": "))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// AC13 の `/slow`: 25 ms 以上待ってから 200・本文 `OK`・Content-Length 2 を返す。
#[test]
fn ac13_slow_waits_and_returns_ok() {
    let run = arm_a::start(&Config {
        ac13: true,
        ..cfg(2)
    })
    .unwrap();
    let t0 = std::time::Instant::now();
    let (head, body) = get_bytes(run.local_addr, "/slow", "");
    assert!(t0.elapsed() >= std::time::Duration::from_millis(25));
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert_eq!(header(&head, "content-type"), None, "{head}");
    assert_eq!(header(&head, "content-length"), Some("2"), "{head}");
    assert_eq!(body, b"OK");
}

/// AC13 の `/compress`: 128 KiB の `text/plain`。圧縮を要求しなければそのまま、gzip を許可すれば gzip で返る。
#[test]
fn ac13_compress_body_and_gzip() {
    let run = arm_a::start(&Config {
        ac13: true,
        ..cfg(2)
    })
    .unwrap();
    let (head, body) = get_bytes(run.local_addr, "/compress", "");
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert_eq!(header(&head, "content-type"), Some("text/plain"), "{head}");
    assert_eq!(header(&head, "content-encoding"), None, "{head}");
    assert_eq!(body.len(), 128 * 1024);
    assert_eq!(
        header(&head, "content-length"),
        Some(body.len().to_string().as_str()),
        "{head}"
    );

    let (head, gz) = get_bytes(run.local_addr, "/compress", "Accept-Encoding: gzip\r\n");
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert_eq!(header(&head, "content-encoding"), Some("gzip"), "{head}");
    assert_eq!(header(&head, "content-type"), Some("text/plain"), "{head}");
    assert_eq!(
        header(&head, "content-length"),
        Some(gz.len().to_string().as_str()),
        "{head}"
    );
    assert!(gz.len() < 128 * 1024 / 4, "圧縮されていない: {}", gz.len());
    assert_eq!(&gz[..2], &[0x1f, 0x8b], "gzip のマジックでない");
    // gzip の末尾 4 バイト（ISIZE）は展開後のバイト数（下位 32 ビット、リトルエンディアン）。
    let isize = u32::from_le_bytes(gz[gz.len() - 4..].try_into().unwrap());
    assert_eq!(isize as usize, 128 * 1024);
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

#[test]
fn drop_stops_workers_and_releases_listeners() {
    let run = arm_a::start(&cfg(3)).unwrap();
    let addr = run.local_addr;
    assert_wire(&get(addr, "/health"), "HTTP/1.1 200 OK", None, "OK");
    drop(run);
    assert!(TcpStream::connect(addr).is_err());
}

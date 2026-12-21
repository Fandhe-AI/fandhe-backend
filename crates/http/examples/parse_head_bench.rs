//! `parse_request_head` のプロセス内時間計測（合成リクエストのみ使用）。
//!
//! 使い方: `cargo run --release -p fandhe-backend-http --example parse_head_bench`。
//! 各シナリオを `ITERS` 回ずつ `ROUNDS` ラウンド実行し、ns/parse の中央値を出す。
#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use fandhe_backend_http::request::parse_request_head;

const ITERS: u32 = 200_000;
const ROUNDS: usize = 9;

fn browser_like() -> Vec<u8> {
    let mut s = String::from("GET /static/app.js?v=12 HTTP/1.1\r\nHost: h\r\n");
    for (n, v) in [
        ("Host", "example.com"),
        (
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/120.0",
        ),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        ),
        ("Accept-Language", "ja,en-US;q=0.7,en;q=0.3"),
        ("Accept-Encoding", "gzip, deflate, br"),
        ("Connection", "keep-alive"),
        ("Cookie", "session=abcdef0123456789; theme=dark"),
        ("Upgrade-Insecure-Requests", "1"),
        ("Sec-Fetch-Dest", "document"),
        ("Sec-Fetch-Mode", "navigate"),
        ("Sec-Fetch-Site", "none"),
        ("Sec-Fetch-User", "?1"),
        ("Cache-Control", "max-age=0"),
        ("X-Request-Id", "0123456789abcdef"),
        ("Referer", "https://example.com/index.html"),
    ] {
        s.push_str(&format!("{n}: {v}\r\n"));
    }
    s.push_str("\r\n");
    s.into_bytes()
}

fn main() {
    let scenarios: Vec<(&str, Vec<u8>)> = vec![
        ("get_health", b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec()),
        (
            "get_users_id",
            b"GET /users/42 HTTP/1.1\r\nHost: localhost\r\nAccept: */*\r\n\r\n".to_vec(),
        ),
        (
            "post_echo",
            b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello"
                .to_vec(),
        ),
        ("browser_15h", browser_like()),
    ];
    for (name, buf) in &scenarios {
        let mut samples: Vec<f64> = (0..ROUNDS)
            .map(|_| {
                let t = Instant::now();
                for _ in 0..ITERS {
                    black_box(parse_request_head(black_box(buf)).is_ok());
                }
                t.elapsed().as_nanos() as f64 / f64::from(ITERS)
            })
            .collect();
        samples.sort_by(|a, b| a.total_cmp(b));
        println!("{name}\t{:.1}", samples[ROUNDS / 2]);
    }
}

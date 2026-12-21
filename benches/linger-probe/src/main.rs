//! 閉じる前の探り読みの影響を測る計測サーバ（イシュー #1495、`benches/bench-linger-probe.sh`）。
//!
//! `LINGER_PROBE=on` はライブラリの既定（読み捨てあり）、`off` は `linger_timeout(0)`（探り読みなし）。
//! 値が不正なら既定に倒さず終了コード 2 で止める（腕の取り違え防止）。
//! `BIND_ADDR` はループバックのみ受け付ける（計測専用で外部公開しない）。

#![forbid(unsafe_code)]

use fandhe_backend_core::{Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

/// 読み捨ての腕。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    On,
    Off,
}

impl Mode {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// ループバックの `SocketAddr` だけを受け付ける。
fn parse_loopback(value: &str) -> Option<SocketAddr> {
    let addr: SocketAddr = value.parse().ok()?;
    addr.ip().is_loopback().then_some(addr)
}

/// `GET /health` → 200 `OK`、それ以外は 404。
struct Probe;

impl Handler for Probe {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let response = if head.method() == "GET" && head.target() == "/health" {
            Response::new(200, b"OK".to_vec()).with_content_type("text/plain; charset=utf-8")
        } else {
            Response::empty(404)
        };
        Box::pin(std::future::ready(response))
    }
}

fn build(mode: Mode) -> Server {
    let server = Server::new().handler(Probe);
    match mode {
        Mode::On => server,
        Mode::Off => server.linger_timeout(Duration::ZERO),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let Some(mode) = std::env::var("LINGER_PROBE")
        .ok()
        .as_deref()
        .and_then(Mode::parse)
    else {
        eprintln!("エラー: LINGER_PROBE は on か off を指定してください");
        return ExitCode::from(2);
    };
    let raw = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3020".to_string());
    let Some(addr) = parse_loopback(&raw) else {
        eprintln!("エラー: BIND_ADDR はループバックのアドレスに限ります");
        return ExitCode::from(2);
    };
    let bound = match build(mode).bind(addr).await {
        Ok(bound) => bound,
        Err(err) => {
            eprintln!("エラー: bind に失敗しました: {err}");
            return ExitCode::from(1);
        }
    };
    match bound.local_addr() {
        Ok(local) => println!(
            "linger-probe-server mode={} listening on {local}",
            mode.name()
        ),
        Err(err) => {
            eprintln!("エラー: アドレスの取得に失敗しました: {err}");
            return ExitCode::from(1);
        }
    }
    match bound.run_until(std::future::pending::<()>()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("エラー: 実行に失敗しました: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    #[test]
    fn mode_parse() {
        assert_eq!(Mode::parse("on"), Some(Mode::On));
        assert_eq!(Mode::parse("off"), Some(Mode::Off));
        assert_eq!(Mode::parse(""), None);
        assert_eq!(Mode::parse("ON"), None);
    }

    #[test]
    fn loopback_only() {
        assert!(parse_loopback("127.0.0.1:3020").is_some());
        assert!(parse_loopback("[::1]:3020").is_some());
        assert!(parse_loopback("0.0.0.0:3020").is_none());
        assert!(parse_loopback("192.0.2.1:3020").is_none());
        assert!(parse_loopback("localhost:3020").is_none());
    }

    #[tokio::test]
    async fn close_request_gets_200_and_closes_in_both_modes() {
        for mode in [Mode::On, Mode::Off] {
            let bound = build(mode).bind("127.0.0.1:0").await.expect("bind");
            let addr = bound.local_addr().expect("addr");
            let task = tokio::spawn(bound.run_until(std::future::pending::<()>()));
            let mut stream = TcpStream::connect(addr).await.expect("connect");
            stream
                .write_all(b"GET /health HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
                .await
                .expect("write");
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await.expect("read");
            let text = String::from_utf8_lossy(&buf).to_string();
            let (head, body) = text.split_once("\r\n\r\n").expect("ヘッダと本文の区切り");
            let lower = head.to_ascii_lowercase();
            assert!(lower.starts_with("http/1.1 200"), "{mode:?}: {head}");
            assert!(lower.contains("connection: close"), "{mode:?}: {head}");
            assert!(lower.contains("content-length: 2"), "{mode:?}: {head}");
            assert!(
                lower.contains("content-type: text/plain"),
                "{mode:?}: {head}"
            );
            assert_eq!(body, "OK", "{mode:?}");
            task.abort();
        }
    }
}

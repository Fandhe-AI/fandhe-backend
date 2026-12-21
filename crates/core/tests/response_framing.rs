//! HTTP/1.0 の接続維持の応答と、本文を送らない 205 の応答の統合テスト。
//!
//! 同じ接続へ 2 つの要求を続けて送り、受信バイト列の全体一致で確かめる。

use fandhe_backend_core::Interceptor;
use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_core::server::{Handler, Server, handle_connection};
use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const KEEP: &str = "Connection: keep-alive\r\n";
const CLOSE: &str = "Connection: close\r\n";

/// `/{status}` は一括、`/stream/{status}` はストリーミングで、どちらも本文 "body" を返す。
struct App;

impl Handler for App {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let status = head.path()[1..].parse().unwrap();
        let res = Response::new(status, b"body".to_vec()).with_content_type("text/plain");
        Box::pin(std::future::ready(res))
    }

    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        let status = head.path().strip_prefix("/stream/")?.parse().unwrap();
        let (response, writer) = StreamingResponse::channel(status, Some("text/plain"), 1);
        tokio::spawn(async move {
            let _ = writer.send(b"body".to_vec()).await;
            let _ = writer.finish().await;
        });
        Some(response)
    }
}

/// `/deny` を 403 で拒否する。
struct Deny;

impl RequestGate for Deny {
    fn name(&self) -> &'static str {
        "deny"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        if head.path() == "/deny" {
            GateOutcome::Reject {
                response: Response::empty(403),
            }
        } else {
            GateOutcome::Allow
        }
    }
}

/// `X-Map` ヘッダの数値へステータスだけを変える。
struct Rewrite;

impl Interceptor for Rewrite {
    fn name(&self) -> &'static str {
        "rewrite"
    }
    fn map_response(&self, head: &RequestHead, mut response: Response) -> Response {
        if let Some(status) = head.header("x-map").and_then(|v| v.parse().ok()) {
            response.status = status;
        }
        response
    }
}

fn server() -> Server {
    Server::new().handler(App).gate(Deny).interceptor(Rewrite)
}

/// 要求をまとめて送り、`Date` 行を除いた受信バイト列全体を返す。
async fn roundtrip(server: &Server, request: &str) -> String {
    let (mut client, stream) = tokio::io::duplex(64 * 1024);
    client.write_all(request.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out)
        .unwrap()
        .split_inclusive("\r\n")
        .filter(|line| !line.starts_with("Date: "))
        .collect()
}

#[tokio::test]
async fn http10_persistent_responses_announce_keep_alive() {
    for (path, method, line, body) in [
        (
            "/200",
            "GET",
            "200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4",
            "body",
        ),
        (
            "/200",
            "HEAD",
            "200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4",
            "",
        ),
        (
            "/204",
            "GET",
            "204 No Content\r\nContent-Type: text/plain",
            "",
        ),
        ("/deny", "GET", "403 Forbidden\r\nContent-Length: 0", ""),
        (
            "/stream/101",
            "GET",
            "500 Internal Server Error\r\nContent-Length: 0",
            "",
        ),
    ] {
        let raw = format!(
            "{method} {path} HTTP/1.0\r\nConnection: keep-alive\r\n\r\n{method} {path} HTTP/1.0\r\n\r\n"
        );
        assert_eq!(
            roundtrip(&server(), &raw).await,
            format!("HTTP/1.1 {line}\r\n{KEEP}\r\n{body}HTTP/1.1 {line}\r\n{CLOSE}\r\n{body}"),
            "{method} {path}"
        );
    }
}

/// HTTP/1.0 のストリーミングは接続を閉じて終端するため、維持を求められても `close` を返す。
#[tokio::test]
async fn http10_streaming_and_disabled_keep_alive_still_close() {
    let raw = "GET /stream/200 HTTP/1.0\r\nConnection: keep-alive\r\n\r\n";
    assert_eq!(
        roundtrip(&server(), raw).await,
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n{CLOSE}\r\nbody")
    );
    let raw = "GET /deny HTTP/1.0\r\nConnection: keep-alive\r\n\r\n";
    assert_eq!(
        roundtrip(&server().keep_alive(false), raw).await,
        format!("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n{CLOSE}\r\n")
    );
}

/// HTTP/1.1 では、要求に `keep-alive` があっても応答に `Connection` を付けない。
#[tokio::test]
async fn http11_persistent_response_has_no_connection_header() {
    let raw = "GET /deny HTTP/1.1\r\nHost: h\r\nConnection: keep-alive\r\n\r\n\
               GET /deny HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let head = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n";
    assert_eq!(
        roundtrip(&server(), raw).await,
        format!("{head}\r\n{head}{CLOSE}\r\n")
    );
}

#[tokio::test]
async fn status_205_has_zero_length_and_no_body_on_every_path() {
    let head = "HTTP/1.1 205 Reset Content\r\nContent-Type: text/plain\r\nContent-Length: 0\r\n";
    for (version, keep) in [("1.0", KEEP), ("1.1", "")] {
        for method in ["GET", "HEAD"] {
            for (path, extra) in [
                ("/205", ""),
                ("/stream/205", ""),
                ("/stream/200", "X-Map: 205\r\n"),
            ] {
                let request = |connection: &str| {
                    format!(
                        "{method} {path} HTTP/{version}\r\nHost: h\r\n{extra}Connection: {connection}\r\n\r\n"
                    )
                };
                let raw = request("keep-alive") + &request("close");
                assert_eq!(
                    roundtrip(&server(), &raw).await,
                    format!("{head}{keep}\r\n{head}{CLOSE}\r\n"),
                    "{method} {path} {version}"
                );
            }
        }
    }
}

/// 送らない本文を圧縮せず、`Content-Encoding` も付けない。
#[cfg(feature = "compression")]
#[tokio::test]
async fn status_205_is_not_compressed() {
    use fandhe_backend_core::plugin_compression::CompressionConfig;
    for path in ["/205", "/stream/205"] {
        let config = CompressionConfig::builder()
            .min_size(1)
            .compress_streaming(true)
            .build();
        let raw = format!(
            "GET {path} HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            roundtrip(&server().compression(config), &raw).await,
            format!(
                "HTTP/1.1 205 Reset Content\r\nContent-Type: text/plain\r\nContent-Length: 0\r\n{CLOSE}\r\n"
            ),
            "{path}"
        );
    }
}

//! 本文を送ってはならない応答（`HEAD` への応答と 304）の統合テスト（RFC 9110 9.3.2・15.4.5）。
//!
//! 同じ keep-alive 接続へ対象の要求と `GET /ok` を続けて送り、受信バイト列の全体一致で、本文が
//! 1 バイトも流れず次の応答の境界が保たれることを確かめる。静的ファイルは `plugin_static_head.rs`。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::extension::{
    GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate,
};
use fandhe_backend_core::server::{Handler, Server, handle_connection};
use fandhe_backend_core::streaming::{StreamClosed, StreamingResponse};
use fandhe_backend_core::{BodyWriter, Interceptor};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{HandlerFuture, Router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

/// 漏れると次の応答と紛らわしい本文。
const BODY: &str = "HTTP/1.1 500 leak\r\n\r\n";

/// `/ok` は 200 "ok"、`/not-modified` は本文付きの 304、`/empty-304` は空の 304、`/big` は圧縮で縮む本文、それ以外は本文付きの 200。
struct App;

impl Handler for App {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let res = match head.path() {
            "/ok" => Response::new(200, b"ok".to_vec()),
            "/not-modified" => Response::new(304, BODY.into()),
            "/empty-304" => Response::empty(304),
            "/big" => Response::new(200, BODY.repeat(50).into()).with_content_type("text/plain"),
            _ => Response::new(200, BODY.into()).with_content_type("text/plain"),
        };
        Box::pin(std::future::ready(res))
    }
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
        .filter(|l| !l.starts_with("Date: "))
        .collect()
}

/// `request_line` の応答がヘッダ部 `head` だけで、続く `GET /ok` の応答が正しく読めること。
async fn assert_head_only(server: &Server, request_line: &str, head: &str) {
    let raw = format!(
        "{request_line} HTTP/1.1\r\nHost: h\r\n\r\nGET /ok HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n"
    );
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
    assert_eq!(
        roundtrip(server, &raw).await,
        format!("{head}\r\n{ok}"),
        "{request_line}"
    );
}

/// `GET` の応答（本文付き）のバイト列が従来のままであること。
async fn assert_get(server: &Server, path: &str, head: &str, body: &str) {
    let raw = format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n");
    assert_eq!(
        roundtrip(server, &raw).await,
        format!("{head}\r\n{body}"),
        "{path}"
    );
}

const OK_HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 21\r\n";

#[tokio::test]
async fn head_to_custom_handler_sends_no_body() {
    let server = Server::new().handler(App);
    assert_head_only(&server, "HEAD /a", OK_HEAD).await;
    assert_get(&server, "/a", OK_HEAD, BODY).await;
}

#[tokio::test]
async fn head_to_router_sends_no_body() {
    let text = |_h: &RequestHead, _b: &[u8]| Response::new(200, BODY.into());
    let router = Router::new()
        .route("GET", "/a", text)
        .route("GET", "/ok", |_h, _b| Response::new(200, b"ok".to_vec()))
        .fallback(|_h, _b| Response::new(404, b"custom".to_vec()));
    let server = Server::new().handler(router);
    let head = "HTTP/1.1 200 OK\r\nContent-Length: 21\r\n";
    assert_head_only(&server, "HEAD /a", head).await;
    assert_get(&server, "/a", head, BODY).await;
    let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 6\r\n";
    assert_head_only(&server, "HEAD /missing", missing).await;
    assert_get(&server, "/missing", missing, "custom").await;
}

#[tokio::test]
async fn not_modified_sends_no_body_for_any_method() {
    let server = Server::new().handler(App);
    let head = "HTTP/1.1 304 Not Modified\r\nContent-Length: 21\r\n";
    for method in ["GET", "HEAD"] {
        assert_head_only(&server, &format!("{method} /not-modified"), head).await;
    }
}

/// 本文が空の 304 は、200 のときの長さが分からないため `Content-Length` を出さない（RFC 9110 8.6）。
#[tokio::test]
async fn empty_not_modified_has_no_content_length_on_any_path() {
    let server = Server::new().gate(Deny).handler(App);
    for method in ["GET", "HEAD"] {
        for path in ["/empty-304", "/denied-empty-304"] {
            let head = "HTTP/1.1 304 Not Modified\r\n";
            assert_head_only(&server, &format!("{method} {path}"), head).await;
        }
    }
}

/// `/intercepted` に `intercept` で答え、`/mapped` の本文を `map_response` で差し替える。
struct Rewrite;

impl Interceptor for Rewrite {
    fn name(&self) -> &'static str {
        "rewrite"
    }
    fn intercept(&self, head: &RequestHead, _body: &[u8]) -> Option<Response> {
        (head.path() == "/intercepted").then(|| Response::new(403, b"denied".to_vec()))
    }
    fn map_response(&self, head: &RequestHead, response: Response) -> Response {
        match head.path() {
            "/mapped" => Response::new(200, b"mapped".to_vec()),
            "/mapped-304" => Response::new(304, b"mapped".to_vec()),
            _ => response,
        }
    }
}

#[tokio::test]
async fn interceptor_responses_to_head_send_no_body() {
    let server = Server::new().interceptor(Rewrite).handler(App);
    for (path, status) in [("/intercepted", "403 Forbidden"), ("/mapped", "200 OK")] {
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: 6\r\n");
        assert_head_only(&server, &format!("HEAD {path}"), &head).await;
        let body = if path == "/mapped" {
            "mapped"
        } else {
            "denied"
        };
        assert_get(&server, path, &head, body).await;
    }
    let head = "HTTP/1.1 304 Not Modified\r\nContent-Length: 6\r\n";
    assert_head_only(&server, "GET /mapped-304", head).await;
}

/// `/denied` を本文付きの 401、`/denied-304` を本文付きの 304、`/denied-empty-304` を空の 304 で拒否する。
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
        match head.path() {
            "/denied" => GateOutcome::reject(401, b"denied".to_vec()),
            "/denied-304" => GateOutcome::reject(304, b"denied".to_vec()),
            "/denied-empty-304" => GateOutcome::reject(304, Vec::new()),
            _ => GateOutcome::Allow,
        }
    }
}

#[tokio::test]
async fn gate_rejections_to_head_send_no_body() {
    let server = Server::new().gate(Deny).handler(App);
    let head = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 6\r\n";
    assert_head_only(&server, "HEAD /denied", head).await;
    assert_get(&server, "/denied", head, "denied").await;
    let head = "HTTP/1.1 304 Not Modified\r\nContent-Length: 6\r\n";
    assert_head_only(&server, "GET /denied-304", head).await;
}

type Producer = Arc<Mutex<Option<oneshot::Receiver<Result<(), StreamClosed>>>>>;

/// `/stream` を、チャネル容量 1 に 3 チャンクを送る producer で返す。producer の結果は `done` に入る。
struct Streaming {
    done: Producer,
}

async fn produce(writer: BodyWriter) -> Result<(), StreamClosed> {
    for _ in 0..3 {
        writer.send(b"chunk".to_vec()).await?;
    }
    writer.finish().await
}

impl Handler for Streaming {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        App.handle(head, body)
    }
    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        if head.path() != "/stream" {
            return None;
        }
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 1);
        let (tx, rx) = oneshot::channel();
        *self.done.lock().unwrap() = Some(rx);
        tokio::spawn(async move {
            let _ = tx.send(produce(writer).await);
        });
        Some(response)
    }
}

/// 直近の producer が終わるまで待ち、その結果を返す（詰まっていればタイムアウトで落ちる）。
async fn producer_result(done: &Producer) -> Result<(), StreamClosed> {
    let rx = done.lock().unwrap().take().expect("producer が起動済み");
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .expect("producer が詰まっている")
        .unwrap()
}

const STREAM_HEAD: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n";

#[tokio::test]
async fn streaming_head_sends_headers_only_and_releases_the_producer() {
    let done = Producer::default();
    let server = Server::new().handler(Streaming { done: done.clone() });
    assert_head_only(&server, "HEAD /stream", STREAM_HEAD).await;
    assert_eq!(producer_result(&done).await, Err(StreamClosed));

    let chunks = "5\r\nchunk\r\n".repeat(3) + "0\r\n\r\n";
    assert_get(&server, "/stream", STREAM_HEAD, &chunks).await;
    assert_eq!(producer_result(&done).await, Ok(()));
}

#[tokio::test]
async fn http10_streaming_head_sends_headers_only_and_closes() {
    let done = Producer::default();
    let server = Server::new().handler(Streaming { done: done.clone() });
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n";
    let out = roundtrip(&server, "HEAD /stream HTTP/1.0\r\n\r\n").await;
    assert_eq!(out, head);
    assert_eq!(producer_result(&done).await, Err(StreamClosed));
    let out = roundtrip(&server, "GET /stream HTTP/1.0\r\n\r\n").await;
    assert_eq!(out, format!("{head}chunkchunkchunk"));
}

/// `on_request` と `on_response_with_status` の呼び出しを記録する。
#[derive(Clone, Default)]
struct Record(Arc<Mutex<Vec<String>>>);

impl Middleware for Record {
    fn name(&self) -> &'static str {
        "record"
    }
    fn on_request(&self, head: &RequestHead) {
        let line = format!("> {} {}", head.method(), head.path());
        self.0.lock().unwrap().push(line);
    }
    fn on_response_with_status(&self, head: &RequestHead, status: u16, _elapsed: Duration) {
        let line = format!("< {} {} {status}", head.method(), head.path());
        self.0.lock().unwrap().push(line);
    }
}

#[tokio::test]
async fn middleware_sees_each_head_request_exactly_once() {
    let record = Record::default();
    let server = Server::new()
        .middleware(record.clone())
        .gate(Deny)
        .handler(Streaming {
            done: Producer::default(),
        });
    for (path, status, head) in [
        ("/a", 200, OK_HEAD),
        ("/stream", 200, STREAM_HEAD),
        (
            "/denied",
            401,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 6\r\n",
        ),
    ] {
        let out = roundtrip(&server, &format!("HEAD {path} HTTP/1.1\r\nHost: h\r\n\r\n")).await;
        assert_eq!(out, format!("{head}\r\n"), "{path}");
        let seen = std::mem::take(&mut *record.0.lock().unwrap());
        assert_eq!(
            seen,
            [format!("> HEAD {path}"), format!("< HEAD {path} {status}")]
        );
    }
}

#[cfg(feature = "cors")]
#[tokio::test]
async fn cors_headers_are_added_to_head_responses() {
    use fandhe_backend_core::plugin_cors::CorsConfig;
    let cors = CorsConfig::builder()
        .allow_origin("https://app.example")
        .build()
        .unwrap();
    let server = Server::new()
        .handler(Streaming {
            done: Producer::default(),
        })
        .cors(cors);
    for (path, framing) in [
        ("/a", "Content-Length: 21"),
        ("/stream", "Transfer-Encoding: chunked"),
    ] {
        let raw = format!(
            "HEAD {path} HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            roundtrip(&server, &raw).await,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
                 Access-Control-Allow-Origin: https://app.example\r\nVary: Origin\r\n\
                 {framing}\r\nConnection: close\r\n\r\n"
            )
        );
    }
}

#[cfg(feature = "compression")]
#[tokio::test]
async fn compressed_head_matches_get_headers() {
    use fandhe_backend_core::plugin_compression::CompressionConfig;
    let compression = CompressionConfig::builder()
        .min_size(1)
        .compress_streaming(true)
        .build();
    let server = Server::new()
        .handler(Streaming {
            done: Producer::default(),
        })
        .compression(compression);
    for (path, want) in [("/big", BODY.repeat(50)), ("/stream", "chunk".repeat(3))] {
        let mut responses = Vec::new();
        for method in ["HEAD", "GET"] {
            let (mut client, stream) = tokio::io::duplex(64 * 1024);
            let raw = format!(
                "{method} {path} HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n"
            );
            client.write_all(raw.as_bytes()).await.unwrap();
            handle_connection(&server, stream).await;
            let mut out = Vec::new();
            client.read_to_end(&mut out).await.unwrap();
            let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let body = out.split_off(end);
            let head: String = String::from_utf8(out)
                .unwrap()
                .split_inclusive("\r\n")
                .filter(|l| !l.starts_with("Date: "))
                .collect();
            responses.push((head, body));
        }
        let [(head, head_body), (get, get_body)] = &responses[..] else {
            unreachable!()
        };
        let framing = if path == "/big" {
            format!("Content-Length: {}", get_body.len())
        } else {
            "Transfer-Encoding: chunked".to_owned()
        };
        assert_eq!(
            *get,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nVary: Accept-Encoding\r\n\
                 Content-Encoding: gzip\r\n{framing}\r\nConnection: close\r\n\r\n"
            )
        );
        assert_eq!(head, get, "{path}");
        assert!(head_body.is_empty(), "{path}");
        let gzip = if path == "/big" {
            get_body.clone()
        } else {
            dechunk(get_body)
        };
        let mut decoded = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&gzip[..]), &mut decoded)
            .unwrap();
        assert_eq!(decoded, want, "{path}");
    }
}

/// chunked 本文を連結する。終端チャンクの後に余分なバイトがあれば落ちる。
#[cfg(feature = "compression")]
fn dechunk(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let eol = rest.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = usize::from_str_radix(std::str::from_utf8(&rest[..eol]).unwrap(), 16).unwrap();
        rest = &rest[eol + 2..];
        out.extend_from_slice(&rest[..size]);
        assert_eq!(&rest[size..size + 2], b"\r\n");
        rest = &rest[size + 2..];
        if size == 0 {
            assert!(rest.is_empty());
            return out;
        }
    }
}

//! `crates/core/examples/core-bench.rs` の `BenchHandler` と同一の 4 エンドポイント。
//! core-bench を変更したらここも同じ変更を入れる（比較差を実行モデルだけに保つため）。

use crate::stats::WorkerStats;
use fandhe_backend_core::Handler;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Debug, Serialize, Deserialize)]
struct EchoBody {
    message: String,
}

#[derive(Debug, Serialize)]
struct UserResponse {
    id: u64,
    name: String,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

/// core-bench と同一のルーティング（`Router` を介さない手書きプレフィックス照合）。
pub struct BenchHandler;

fn json_bytes<T: Serialize>(v: &T) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec())
}

fn single_segment_after<'a>(target: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = target.strip_prefix(prefix)?;
    if rest.is_empty() || rest.contains('/') {
        None
    } else {
        Some(rest)
    }
}

fn err_json(status: u16, msg: &str) -> Response {
    let body = json_bytes(&ErrorBody {
        error: msg.to_string(),
    });
    Response::new(status, body).with_content_type("application/json")
}

fn route(head: &RequestHead, body: &[u8]) -> Response {
    let method = head.method();
    let target = head.target();
    let only = |m: &str, f: &dyn Fn() -> Response| {
        if method == m {
            f()
        } else {
            Response::empty(405)
        }
    };

    if target == "/health" {
        return only("GET", &|| Response::new(200, b"OK".to_vec()));
    }
    if let Some(name) = single_segment_after(target, "/hello/") {
        return only("GET", &|| {
            Response::new(200, format!("Hello, {name}!").into_bytes())
        });
    }
    if let Some(id_str) = single_segment_after(target, "/users/") {
        return only("GET", &|| match id_str.parse::<u64>() {
            Ok(id) => {
                let b = json_bytes(&UserResponse {
                    id,
                    name: format!("User {id}"),
                });
                Response::new(200, b).with_content_type("application/json")
            }
            Err(_) => err_json(400, "invalid id"),
        });
    }
    if target == "/echo" {
        return only("POST", &|| {
            match serde_json::from_slice::<EchoBody>(body) {
                // 生転写せず再直列化する（core-bench と同方針）。
                Ok(p) => Response::new(200, json_bytes(&p)).with_content_type("application/json"),
                Err(_) => err_json(400, "invalid json body"),
            }
        });
    }
    Response::empty(404)
}

impl Handler for BenchHandler {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(route(head, body)))
    }
}

/// 処理件数をワーカ別に数えてから委譲するラッパー。
pub struct CountingHandler<H> {
    inner: H,
    stats: Arc<WorkerStats>,
}

impl<H> CountingHandler<H> {
    pub fn new(inner: H, stats: Arc<WorkerStats>) -> Self {
        Self { inner, stats }
    }
}

impl<H: Handler> Handler for CountingHandler<H> {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        self.stats.requests.fetch_add(1, Ordering::Relaxed);
        self.inner.handle(head, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    fn head_of(raw: &str) -> RequestHead {
        match parse_request_head(raw.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("incomplete"),
        }
    }

    /// ステータス・Content-Type・Content-Length・ボディの 4 点を検証する
    /// （AGENTS.md「アサーション網羅性」）。Content-Length は直列化結果で確かめる。
    fn assert_response(r: &Response, status: u16, content_type: Option<&str>, body: &[u8]) {
        assert_eq!(r.status, status);
        assert_eq!(r.header("Content-Type"), content_type);
        assert_eq!(r.body.as_slice(), body);
        let wire = String::from_utf8(r.serialize(true)).unwrap();
        assert!(wire.starts_with(&format!("HTTP/1.1 {status} ")), "{wire}");
        assert!(
            wire.contains(&format!("Content-Length: {}\r\n", body.len())),
            "{wire}"
        );
    }

    #[test]
    fn health_ok() {
        let r = route(&head_of("GET /health HTTP/1.1\r\n\r\n"), b"");
        assert_response(&r, 200, None, b"OK");
    }

    #[test]
    fn hello_greets() {
        let r = route(&head_of("GET /hello/bob HTTP/1.1\r\n\r\n"), b"");
        assert_response(&r, 200, None, b"Hello, bob!");
    }

    #[test]
    fn users_json_and_404_and_405() {
        let r = route(&head_of("GET /users/42 HTTP/1.1\r\n\r\n"), b"");
        assert_response(
            &r,
            200,
            Some("application/json"),
            br#"{"id":42,"name":"User 42"}"#,
        );
        let r = route(&head_of("GET /users/x HTTP/1.1\r\n\r\n"), b"");
        assert_response(
            &r,
            400,
            Some("application/json"),
            br#"{"error":"invalid id"}"#,
        );
        let r = route(&head_of("GET /nope HTTP/1.1\r\n\r\n"), b"");
        assert_response(&r, 404, None, b"");
        let r = route(&head_of("POST /health HTTP/1.1\r\n\r\n"), b"");
        assert_response(&r, 405, None, b"");
    }

    #[test]
    fn echo_roundtrip_and_invalid() {
        let h = head_of("POST /echo HTTP/1.1\r\n\r\n");
        let r = route(&h, br#"{"message":"hi"}"#);
        assert_response(&r, 200, Some("application/json"), br#"{"message":"hi"}"#);
        let r = route(&h, b"x");
        assert_response(
            &r,
            400,
            Some("application/json"),
            br#"{"error":"invalid json body"}"#,
        );
    }
}

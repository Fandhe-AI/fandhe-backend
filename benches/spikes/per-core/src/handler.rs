//! `crates/core/examples/core-bench.rs` の `BenchHandler` と同一の 4 エンドポイント。
//! core-bench を変更したらここも同じ変更を入れる（比較差を実行モデルだけに保つため）。

use crate::cli::{Arm, Config};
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

/// `--ac13` 用: 通常の 4 エンドポイントに、AC13 の負荷条件用の 2 つを足す。
/// - `GET /slow`: 非同期に 25 ms 待ってから 200（遅い非同期ハンドラ）
/// - `GET /compress`: 128 KiB の圧縮しやすい本文（`spawn_blocking` 圧縮のしきい値 64 KiB を超える）
pub struct Ac13Handler;

/// 圧縮しやすい 128 KiB の本文。
fn compress_body() -> Vec<u8> {
    let line = b"the quick brown fox jumps over the lazy dog 0123456789\n";
    let mut v = Vec::with_capacity(128 * 1024);
    while v.len() < 128 * 1024 {
        v.extend_from_slice(line);
    }
    v.truncate(128 * 1024);
    v
}

impl Handler for Ac13Handler {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        match (head.method(), head.target()) {
            ("GET", "/slow") => Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                Response::new(200, b"OK".to_vec())
            }),
            // 計測用の補助（#1238）。`/wid` は応答したワーカのスレッド名（偏りの計測で接続の行き先を知る）、
            // `/spawn`・`/spawn4` はハンドラ内の `tokio::spawn`（1 本・4 本を join）。
            ("GET", "/wid") => {
                let name = std::thread::current().name().unwrap_or("?").to_string();
                Box::pin(std::future::ready(Response::new(200, name.into_bytes())))
            }
            // `spawn_blocking` スレッドが許される CPU 一覧（`Cpus_allowed_list`）。ワーカの固定が blocking スレッドへ継承されるかの確認用。
            ("GET", "/baff") => Box::pin(async {
                let body = tokio::task::spawn_blocking(|| {
                    let name = std::thread::current().name().unwrap_or("?").to_string();
                    let allowed = std::fs::read_to_string("/proc/thread-self/status")
                        .ok()
                        .and_then(|s| {
                            s.lines()
                                .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
                                .map(|v| v.trim().to_string())
                        })
                        .unwrap_or_default();
                    format!("{name} {allowed}")
                })
                .await
                .unwrap_or_default();
                Response::new(200, body.into_bytes())
            }),
            ("GET", "/spawn") => Box::pin(async {
                let _ = tokio::spawn(async { 1u8 }).await;
                Response::new(200, b"OK".to_vec())
            }),
            ("GET", "/spawn4") => Box::pin(async {
                let hs: Vec<_> = (0..4u8).map(|i| tokio::spawn(async move { i })).collect();
                for h in hs {
                    let _ = h.await;
                }
                Response::new(200, b"OK".to_vec())
            }),
            ("GET", "/compress") => Box::pin(async {
                Response::new(200, compress_body()).with_content_type("text/plain")
            }),
            _ => Box::pin(std::future::ready(route(head, body))),
        }
    }
}

/// 起動する腕が実際に使う `Server`。設定ダンプ（`limits.rs`）も、ここで作ったものから上限を読む。
///
/// baseline だけが `Server` の接続上限を使う（腕 (a)・(b) は自前のセマフォで強制する）。
pub fn server_for(cfg: &Config, st: Arc<WorkerStats>) -> fandhe_backend_core::Server {
    let server = build_server(cfg.ac13, cfg.count_requests, st);
    match cfg.max_connections {
        Some(n) if cfg.arm == Arm::Baseline => server.max_connections(n),
        _ => server,
    }
}

/// 3 腕共通の `Server` 組み立て。上限系の設定メソッドは呼ばず既定値を使う
/// （`benches/lib/baseline_2host.py` がこの関数の本文を見て確かめる）。
/// `ac13` のときだけ WebSocket（`/ws`、既定のエコー）と圧縮（既定設定）を登録する。
pub fn build_server(ac13: bool, count: bool, st: Arc<WorkerStats>) -> fandhe_backend_core::Server {
    use fandhe_backend_core::Server;
    if ac13 {
        // 件数の計数は AC13 でも `count` に従う（Ac13Handler を CountingHandler で包む）。
        let s = if count {
            Server::new().handler(CountingHandler::new(Ac13Handler, st))
        } else {
            Server::new().handler(Ac13Handler)
        };
        return s
            .websocket(
                fandhe_backend_core::plugin_websocket::WebSocketConfig::default().with_path("/ws"),
            )
            .compression(
                fandhe_backend_core::plugin_compression::CompressionConfig::builder().build(),
            );
    }
    if count {
        Server::new().handler(CountingHandler::new(BenchHandler, st))
    } else {
        Server::new().handler(BenchHandler)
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
        let r = route(&head_of("GET /health HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(&r, 200, None, b"OK");
    }

    #[test]
    fn hello_greets() {
        let r = route(&head_of("GET /hello/bob HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(&r, 200, None, b"Hello, bob!");
    }

    #[test]
    fn users_json_and_404_and_405() {
        let r = route(&head_of("GET /users/42 HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(
            &r,
            200,
            Some("application/json"),
            br#"{"id":42,"name":"User 42"}"#,
        );
        let r = route(&head_of("GET /users/x HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(
            &r,
            400,
            Some("application/json"),
            br#"{"error":"invalid id"}"#,
        );
        let r = route(&head_of("GET /nope HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(&r, 404, None, b"");
        let r = route(&head_of("POST /health HTTP/1.1\r\nHost: h\r\n\r\n"), b"");
        assert_response(&r, 405, None, b"");
    }

    #[test]
    fn echo_roundtrip_and_invalid() {
        let h = head_of("POST /echo HTTP/1.1\r\nHost: h\r\n\r\n");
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

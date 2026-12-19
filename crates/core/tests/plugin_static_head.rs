//! 静的ファイルへの `HEAD` の統合テスト（RFC 9110 9.3.2）。
//!
//! 実ソケットの keep-alive 接続で同じパスへ `HEAD`・`GET` を続けて送り、ヘッダ部が一致し、
//! `HEAD` の後に本文のバイトが 1 つも流れないことを確かめる（流れると次の応答の解析が壊れる）。

#![cfg(feature = "static")]

use fandhe_backend_core::Server;
use fandhe_backend_core::interceptor::Interceptor;
use fandhe_backend_core::plugin_static::{StaticFilesConfig, StaticFilesConfigBuilder};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "fandhe-core-static-head-{label}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(path.join("docs")).unwrap();
        std::fs::write(path.join("index.html"), b"<h1>root</h1>").unwrap();
        std::fs::write(path.join("docs/index.html"), b"<h1>docs</h1>").unwrap();
        std::fs::write(path.join("app.js"), "let a = 1;\r\n\r\n".repeat(400)).unwrap();
        std::fs::write(path.join("big.bin"), vec![b'x'; 10_000]).unwrap();
        std::fs::write(path.join(".env"), b"secret").unwrap();
        Self(path)
    }

    fn config(&self, mount: &str) -> StaticFilesConfigBuilder {
        StaticFilesConfig::builder(mount, &self.0).max_file_bytes(8_000)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Client(TcpStream);

impl Client {
    async fn start(server: Server) -> Self {
        let bound = server.bind("127.0.0.1:0").await.unwrap();
        let addr = bound.local_addr().unwrap();
        tokio::spawn(bound.run());
        Self(TcpStream::connect(addr).await.unwrap())
    }

    /// 1 要求を送り、ヘッダ部（`Date` 行を除く）と本文を返す。本文は `HEAD` なら読まない。
    async fn send(&mut self, method: &str, path: &str, extra: &str) -> (String, Vec<u8>) {
        let raw = format!("{method} {path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n");
        self.0.write_all(raw.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(self.0.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap();
        assert!(
            head.starts_with("HTTP/1.1 "),
            "応答の境界がずれている: {head:?}"
        );
        let len: Option<usize> = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .map(|v| v.parse().unwrap());
        // 204 だけは Content-Length を持たない（RFC 9110 8.6）。
        assert_eq!(len.is_none(), head.starts_with("HTTP/1.1 204 "), "{head:?}");
        let len = len.unwrap_or(0);
        let mut body = vec![0; if method == "HEAD" { 0 } else { len }];
        self.0.read_exact(&mut body).await.unwrap();
        let head = head
            .lines()
            .filter(|l| !l.starts_with("Date: "))
            .collect::<Vec<_>>()
            .join("\n");
        (head, body)
    }

    /// 同じ接続で `HEAD`・`GET`・`HEAD` を送り、ヘッダ部が一致することを確かめて返す。
    async fn head_matches_get(&mut self, path: &str, extra: &str) -> (String, Vec<u8>) {
        let (first, _) = self.send("HEAD", path, extra).await;
        let (get, body) = self.send("GET", path, extra).await;
        let (second, _) = self.send("HEAD", path, extra).await;
        assert_eq!(first, get, "{path}");
        assert_eq!(second, get, "{path}");
        (get, body)
    }

    /// 接続を半分閉じ、余分なバイトが残っていないことを確かめる。
    async fn assert_drained(mut self) {
        self.0.shutdown().await.unwrap();
        let mut rest = Vec::new();
        self.0.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty(), "{rest:?}");
    }
}

/// 本文ありの 200 応答のヘッダ部（`Date` 行を除く）の期待値。
fn ok_head(content_type: &str, len: usize) -> String {
    format!(
        "HTTP/1.1 200 OK\nContent-Type: {content_type}\nX-Content-Type-Options: nosniff\nContent-Length: {len}\n"
    )
}

const HTML: &str = "text/html; charset=utf-8";
const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\nContent-Length: 0\n";

#[tokio::test]
async fn head_returns_get_headers_without_body() {
    let dir = TempDir::new("basic");
    let server = Server::new().static_files(dir.config("/static").build().unwrap());
    let mut c = Client::start(server).await;

    let js = "let a = 1;\r\n\r\n".repeat(400);
    for (path, content_type, want) in [
        (
            "/static/app.js",
            "text/javascript; charset=utf-8",
            js.as_str(),
        ),
        ("/static", HTML, "<h1>root</h1>"),
        ("/static/", HTML, "<h1>root</h1>"),
        ("/static/docs/", HTML, "<h1>docs</h1>"),
    ] {
        let (head, body) = c.head_matches_get(path, "").await;
        assert_eq!(head, ok_head(content_type, want.len()), "{path}");
        assert_eq!(body, want.as_bytes(), "{path}");
    }
    // 未検出・サイズ上限・ドットファイル・トラバーサルは GET と同じ 404。
    for path in [
        "/static/missing",
        "/static/big.bin",
        "/static/.env",
        "/static/../index.html",
        "/static/%2e%2e/index.html",
        "/static//app.js",
        "/static/app.js/",
    ] {
        let (head, body) = c.head_matches_get(path, "").await;
        assert_eq!(head, NOT_FOUND, "{path}");
        assert!(body.is_empty(), "{path}");
    }
    c.assert_drained().await;
}

#[tokio::test]
async fn fallthrough_on_miss_passes_head_to_the_router() {
    let dir = TempDir::new("fallthrough");
    let config = dir.config("/").fallthrough_on_miss(true).build().unwrap();
    let router = Router::new().route("HEAD", "/healthz", |_h, _b| Response::empty(204));
    let mut c = Client::start(Server::new().static_files(config).handler(router)).await;

    let (head, body) = c.head_matches_get("/index.html", "").await;
    assert_eq!(head, ok_head(HTML, 13));
    assert_eq!(body, b"<h1>root</h1>");
    let (head, _) = c.send("HEAD", "/healthz", "").await;
    assert_eq!(head, "HTTP/1.1 204 No Content\n");
    let (head, _) = c.send("HEAD", "/missing", "").await;
    assert_eq!(head, NOT_FOUND);
    c.assert_drained().await;
}

/// `map_response` が本文を差し替えても、`HEAD` には本文を送らず長さだけが追随する。
#[tokio::test]
async fn map_response_rewrite_is_reflected_without_body() {
    struct Custom404;
    impl Interceptor for Custom404 {
        fn name(&self) -> &'static str {
            "custom-404"
        }
        fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
            if response.status == 404 {
                Response::new(404, b"custom".to_vec())
            } else {
                response
            }
        }
    }
    let dir = TempDir::new("map");
    let server = Server::new()
        .interceptor(Custom404)
        .static_files(dir.config("/static").build().unwrap());
    let mut c = Client::start(server).await;
    let (head, body) = c.head_matches_get("/static/missing", "").await;
    assert_eq!(head, "HTTP/1.1 404 Not Found\nContent-Length: 6\n");
    assert_eq!(body, b"custom");
    c.assert_drained().await;
}

#[cfg(feature = "compression")]
#[tokio::test]
async fn head_matches_get_with_compression() {
    use fandhe_backend_core::plugin_compression::CompressionConfig;
    let dir = TempDir::new("gzip");
    // 同期圧縮と `spawn_blocking` の両経路。
    for threshold in [1, usize::MAX] {
        let compression = CompressionConfig::builder()
            .blocking_threshold(threshold)
            .build();
        let server = Server::new()
            .compression(compression)
            .static_files(dir.config("/static").build().unwrap());
        let mut c = Client::start(server).await;
        let (head, body) = c
            .head_matches_get("/static/app.js", "Accept-Encoding: gzip\r\n")
            .await;
        assert!(head.contains("Content-Encoding: gzip"), "{head}");
        assert!(body.len() < 14 * 400);
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
        let (head, _) = c.head_matches_get("/static/app.js", "").await;
        assert!(!head.contains("Content-Encoding"), "{head}");
        assert!(head.contains("Content-Length: 5600"), "{head}");
        c.assert_drained().await;
    }
}

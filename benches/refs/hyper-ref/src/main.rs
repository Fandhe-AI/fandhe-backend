//! hyper 素実装を横並び性能比較用の参照実装として運用するバイナリ。
//!
//! 出典: hyper v1.13.1（commit 16ac4b5f42b0933d95ae9782c635d5d4c7173afc）の
//! `examples/hello.rs`（MIT）。マルチスレッド tokio・accept ループ・接続ごとの
//! `tokio::spawn`・`http1::Builder` の構成を踏襲し、ハンドラだけを 4 エンドポイント
//! （`GET /health` / `GET /hello/{name}` / `GET /users/{id}` / `POST /echo`）へ差し替えた。
//! body スキーマとエラー応答は axum-ref と同一。
//!
//! 出典との差分: (1) ルーティングは `(method, path)` の手書き照合、(2) `/echo` の body 収集に
//! 1 MiB 上限を課す（素の hyper には上限がなく、fandhe の `MAX_BODY_BYTES` に合わせる）。
//!
//! 既定バインドはループバック `127.0.0.1:3005`（`BIND_ADDR` で変更）。

use std::convert::Infallible;
use std::net::SocketAddr;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

/// `/echo` の body 上限（fandhe-backend の `MAX_BODY_BYTES` と同値）。
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// `POST /echo` のリクエスト/レスポンス body（axum-ref と同一スキーマ）。
#[derive(Debug, Serialize, Deserialize)]
struct EchoBody {
    message: String,
}

/// `GET /users/{id}` の正常応答 body。
#[derive(Debug, Serialize)]
struct UserResponse {
    id: u64,
    name: String,
}

/// 異常系の共通エラー body。
#[derive(Debug, Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// `Content-Type` なしの応答（`/health`・`/hello`・404・405 は fandhe と同じく付けない）。
fn plain(status: StatusCode, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(body.into()));
    *resp.status_mut() = status;
    resp
}

/// 大応答軸（#1091）の固定 JSON 本文（約 3 KB）。全比較実装で同じ生成手順・同じバイト列にする。
fn large_body() -> String {
    let mut s = String::from("[");
    for i in 0..24u32 {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            r#"{{"id":{i},"name":"item-{i:03}","description":"fixed payload for the large response axis","tags":["alpha","beta","gamma"],"active":true,"score":{}.5}}"#,
            i * 7
        ));
    }
    s.push(']');
    s
}

/// 大応答軸（#1091）の追加レスポンスヘッダ 10 本。全比較実装で同一。
const LARGE_HEADERS: [(&str, &str); 10] = [
    ("cache-control", "public, max-age=300"),
    ("etag", "\"bench-large-v1\""),
    ("vary", "Accept-Encoding"),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("strict-transport-security", "max-age=31536000"),
    ("content-security-policy", "default-src 'none'"),
    ("permissions-policy", "geolocation=()"),
    ("x-request-id", "0123456789abcdef0123456789abcdef"),
];

/// 大応答の本文キャッシュ。起動後 1 回だけ生成する。
static LARGE_BODY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// `GET /bench/large`: 約 3 KB の JSON + 追加ヘッダ 10 本（#1091 の大応答軸）。
fn large() -> Response<Full<Bytes>> {
    let mut resp = plain(
        StatusCode::OK,
        Bytes::from_static(LARGE_BODY.get_or_init(large_body).as_bytes()),
    );
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    for (name, value) in LARGE_HEADERS {
        h.insert(
            hyper::header::HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    resp
}

/// `application/json` 応答。
fn json<T: Serialize>(status: StatusCode, value: &T) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(value).unwrap_or_default();
    let mut resp = plain(status, body);
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    resp
}

/// 先頭 `prefix` の後ろが空でなく `/` を含まない単一セグメントなら返す。
fn single_segment<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let seg = path.strip_prefix(prefix)?;
    (!seg.is_empty() && !seg.contains('/')).then_some(seg)
}

/// ルーティングと各ハンドラ（core-bench と同じ意味論: 既知パスでメソッド不一致は 405）。
async fn handle(req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let get = req.method() == Method::GET;
    let post = req.method() == Method::POST;
    let path = req.uri().path().to_owned();
    let not_allowed = || plain(StatusCode::METHOD_NOT_ALLOWED, Bytes::new());

    let resp = if path == "/health" {
        if get {
            plain(StatusCode::OK, "OK")
        } else {
            not_allowed()
        }
    } else if path == "/bench/large" {
        if get { large() } else { not_allowed() }
    } else if let Some(name) = single_segment(&path, "/hello/") {
        if get {
            plain(StatusCode::OK, format!("Hello, {name}!"))
        } else {
            not_allowed()
        }
    } else if let Some(id_str) = single_segment(&path, "/users/") {
        if !get {
            not_allowed()
        } else {
            match id_str.parse::<u64>() {
                Ok(id) => json(
                    StatusCode::OK,
                    &UserResponse {
                        id,
                        name: format!("User {id}"),
                    },
                ),
                Err(_) => json(
                    StatusCode::BAD_REQUEST,
                    &ErrorBody {
                        error: "invalid id",
                    },
                ),
            }
        }
    } else if path == "/echo" {
        if !post {
            not_allowed()
        } else {
            echo(req).await
        }
    } else {
        plain(StatusCode::NOT_FOUND, Bytes::new())
    };
    Ok(resp)
}

/// body を上限付きで収集して JSON として検証・再直列化する。
async fn echo(req: Request<Incoming>) -> Response<Full<Bytes>> {
    let invalid = || {
        json(
            StatusCode::BAD_REQUEST,
            &ErrorBody {
                error: "invalid json body",
            },
        )
    };
    let Ok(collected) = Limited::new(req.into_body(), MAX_BODY_BYTES)
        .collect()
        .await
    else {
        return invalid();
    };
    match serde_json::from_slice::<EchoBody>(&collected.to_bytes()) {
        Ok(body) => json(StatusCode::OK, &body),
        Err(_) => invalid(),
    }
}

/// accept ループ。接続ごとに HTTP/1.1 を `tokio::spawn` で処理する（出典の構成）。
async fn serve(listener: TcpListener) -> std::io::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let io = TokioIo::new(stream);
        tokio::spawn(async move {
            // 接続単位のエラー（切断等）はその接続だけを閉じる。
            let _ = http1::Builder::new()
                .serve_connection(io, service_fn(handle))
                .await;
        });
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let addr: SocketAddr = std::env::var("BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:3005".to_string())
        .parse()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let listener = TcpListener::bind(addr).await?;
    println!("hyper-ref listening on {addr}");
    serve(listener).await
}

#[cfg(test)]
mod tests {
    //! 実ソケットで 4 エンドポイントの機能等価性を、ステータス・ヘッダ・ボディの 3 点で検証する。
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// 生の HTTP/1.1 要求を送り、(ステータス, 小文字ヘッダ一覧, body) を返す。
    async fn request(raw: &str) -> (u16, Vec<(String, String)>, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(serve(listener));
        let mut s = TcpStream::connect(addr).await.expect("connect");
        s.write_all(raw.as_bytes()).await.expect("write");
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.expect("read");
        server.abort();
        let text = String::from_utf8(buf).expect("utf-8");
        let (head, body) = text.split_once("\r\n\r\n").expect("head/body");
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .and_then(|c| c.parse().ok())
            .expect("status");
        let headers = lines
            .filter_map(|l| l.split_once(": "))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
            .collect();
        (status, headers, body.to_string())
    }

    fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
        h.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn get(path: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
    }

    fn post(path: &str, body: &str) -> String {
        format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn large_has_json_body_and_extra_headers() {
        let (st, h, b) = request(&get("/bench/large")).await;
        assert_eq!(st, 200);
        assert_eq!(b, large_body());
        assert_eq!(header(&h, "content-type"), Some("application/json"));
        // Content-Length は実際の本文のバイト数と一致する
        let expected_len = large_body().len().to_string();
        assert_eq!(header(&h, "content-length"), Some(expected_len.as_str()));
        for (name, value) in LARGE_HEADERS {
            assert_eq!(header(&h, name), Some(value), "{name}");
        }
        assert!(header(&h, "date").is_some());
    }

    #[tokio::test]
    async fn health_has_date_and_no_content_type() {
        let (st, h, b) = request(&get("/health")).await;
        assert_eq!((st, b.as_str()), (200, "OK"));
        assert_eq!(header(&h, "content-type"), None);
        assert_eq!(header(&h, "content-length"), Some("2"));
        assert!(header(&h, "date").is_some());
    }

    #[tokio::test]
    async fn hello_greets() {
        let (st, h, b) = request(&get("/hello/world")).await;
        assert_eq!((st, b.as_str()), (200, "Hello, world!"));
        assert_eq!(header(&h, "content-type"), None);
    }

    #[tokio::test]
    async fn users_valid_and_invalid() {
        let (st, h, b) = request(&get("/users/42")).await;
        assert_eq!((st, b.as_str()), (200, r#"{"id":42,"name":"User 42"}"#));
        assert_eq!(header(&h, "content-type"), Some("application/json"));
        let (st, h, b) = request(&get("/users/abc")).await;
        assert_eq!((st, b.as_str()), (400, r#"{"error":"invalid id"}"#));
        assert_eq!(header(&h, "content-type"), Some("application/json"));
    }

    #[tokio::test]
    async fn echo_valid_invalid_and_oversize() {
        let (st, h, b) = request(&post("/echo", r#"{"message":"hi"}"#)).await;
        assert_eq!((st, b.as_str()), (200, r#"{"message":"hi"}"#));
        assert_eq!(header(&h, "content-type"), Some("application/json"));
        let (st, h, b) = request(&post("/echo", "not json")).await;
        assert_eq!((st, b.as_str()), (400, r#"{"error":"invalid json body"}"#));
        assert_eq!(header(&h, "content-type"), Some("application/json"));
        let big = format!(r#"{{"message":"{}"}}"#, "a".repeat(MAX_BODY_BYTES));
        let (st, h, b) = request(&post("/echo", &big)).await;
        assert_eq!((st, b.as_str()), (400, r#"{"error":"invalid json body"}"#));
        assert_eq!(header(&h, "content-type"), Some("application/json"));
    }

    #[tokio::test]
    async fn unknown_path_404_and_wrong_method_405() {
        let (st, h, b) = request(&get("/nope")).await;
        assert_eq!((st, b.as_str()), (404, ""));
        assert_eq!(header(&h, "content-type"), None);
        let (st, h, b) = request(&post("/health", "")).await;
        assert_eq!((st, b.as_str()), (405, ""));
        assert_eq!(header(&h, "content-type"), None);
    }
}

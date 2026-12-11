//! may-minihttp を横並び性能比較用の参照実装として運用するバイナリ。
//!
//! `benches/bench-compare.sh` の計測対象の 1 つ。`crates/axum-ref` と機能等価な 4
//! エンドポイント（`GET /health` / `GET /hello/{name}` / `GET /users/{id}` /
//! `POST /echo`）を提供する。body スキーマとエラー応答（400 / 404）は axum-ref と同一に
//! 保つ。受け入れ判定（`benches/bench-accept.sh`）の baseline は axum-ref のままで、
//! 本クレートは関与しない。
//!
//! # 出典と逸脱
//!
//! - 出典: `Xudong-Huang/may_minihttp` v0.1.11 の `examples/techempower_no_db.rs`
//!   （`HttpService::call` で `req.path()` を直接 match する最小ルータ）と
//!   `examples/post.rs`（`req.body()` で body を読む）。crates.io の同版
//!   （`.cargo_vcs_info.json` の sha1 `562d87e54710bf2c9300027c85c59be85ea0ed8d`）を固定使用
//! - 逸脱: 上流例には `/hello/{name}`・`/users/{id}`・`/echo`・400 応答が無いため追加した
//!   （ルーティングと body スキーマのみ。サーバ構成は上流の既定のまま）
//! - 採らなかった差分: TechEmpower 版の `set_pool_capacity` / `set_stack_size` 調整は
//!   適用しない（フレームワーク既定どうしの比較方針）
//!
//! # ハーネスとの契約
//!
//! `BIND_ADDR=host:port` で起動し `GET /health` が 200 を返せば起動完了。既定バインドは
//! ループバック `127.0.0.1:3007`（計測専用のため外部公開しない）。
//!
//! # 実行モデルと既知の制約
//!
//! - may のスタックフルコルーチン（ワーカ数は既定の論理コア数、`may::config()` は未変更）
//! - `Server: M` と `Date` を常に付与する。上限は最大ヘッダ数 16・body 上限なし
//!   （`Content-Length` 分のみ読む）。`Content-Length` が不正な値だと上流は panic しうる
//! - 未対応メソッド・未定義パスはいずれも 404（actix-ref と同じ）

#![forbid(unsafe_code)]

use std::io::{self, Read};

use may_minihttp::{HttpServer, HttpService, Request, Response};
use serde::{Deserialize, Serialize};

/// `POST /echo` のリクエスト/レスポンス body（axum-ref と同一スキーマ）。
#[derive(Debug, Serialize, Deserialize)]
struct EchoBody {
    message: String,
}

/// `GET /users/{id}` の正常応答 body（axum-ref と同一スキーマ）。
#[derive(Debug, Serialize)]
struct UserResponse {
    id: u64,
    name: String,
}

const TEXT: &str = "Content-Type: text/plain; charset=utf-8";
const JSON: &str = "Content-Type: application/json";
const INVALID_ID: &str = r#"{"error":"invalid id"}"#;
const INVALID_JSON: &str = r#"{"error":"invalid json body"}"#;

/// 応答の body。固定文字列は確保なしで返す。
#[derive(Debug, PartialEq, Eq)]
enum Body {
    Static(&'static str),
    Owned(Vec<u8>),
}

/// フレームワーク非依存の応答表現。ルーティングをテストしやすくするための中間形。
#[derive(Debug, PartialEq, Eq)]
struct Reply {
    status: usize,
    reason: &'static str,
    /// `Content-Type` ヘッダ行全体。`None` ならヘッダを付けない。
    header: Option<&'static str>,
    body: Body,
}

impl Reply {
    fn ok(header: &'static str, body: Body) -> Self {
        Self {
            status: 200,
            reason: "Ok",
            header: Some(header),
            body,
        }
    }

    fn bad_request(body: &'static str) -> Self {
        Self {
            status: 400,
            reason: "Bad Request",
            header: Some(JSON),
            body: Body::Static(body),
        }
    }

    fn not_found() -> Self {
        Self {
            status: 404,
            reason: "Not Found",
            header: None,
            body: Body::Static(""),
        }
    }
}

/// JSON 直列化。対象は単純な構造体のみで失敗しないが、失敗時は空 body にフェイルクローズする。
fn to_json<T: Serialize>(value: &T) -> Body {
    Body::Owned(serde_json::to_vec(value).unwrap_or_default())
}

/// パーセントデコード（`%XX`）して UTF-8 として検証する。不正な `%` 列・非 UTF-8 は `None`
/// （axum の `Path` 抽出と同じく 400 側へフェイルクローズさせる）。`+` は空白にしない。
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `POST /echo` 以外の振り分け（body を読まない経路）。
fn route(method: &str, path: &str) -> Reply {
    let path = path.split('?').next().unwrap_or(path);
    if method != "GET" {
        return Reply::not_found();
    }
    if path == "/health" {
        return Reply::ok(TEXT, Body::Static("OK"));
    }
    if let Some(name) = path.strip_prefix("/hello/")
        && !name.is_empty()
        && !name.contains('/')
    {
        return match percent_decode(name) {
            Some(name) => Reply::ok(TEXT, Body::Owned(format!("Hello, {name}!").into_bytes())),
            None => Reply::bad_request(INVALID_ID),
        };
    }
    if let Some(id) = path.strip_prefix("/users/")
        && !id.is_empty()
        && !id.contains('/')
    {
        return match percent_decode(id).and_then(|d| d.parse::<u64>().ok()) {
            Some(id) => Reply::ok(
                JSON,
                to_json(&UserResponse {
                    id,
                    name: format!("User {id}"),
                }),
            ),
            None => Reply::bad_request(INVALID_ID),
        };
    }
    Reply::not_found()
}

/// `POST /echo` の処理。不正 JSON は 400 で拒否する。
fn echo(body: &[u8]) -> Reply {
    match serde_json::from_slice::<EchoBody>(body) {
        Ok(payload) => Reply::ok(JSON, to_json(&payload)),
        Err(_) => Reply::bad_request(INVALID_JSON),
    }
}

/// 中間形を may-minihttp の `Response` へ書き出す。
fn write_reply(reply: Reply, rsp: &mut Response) {
    if reply.status != 200 {
        rsp.status_code(reply.status, reply.reason);
    }
    if let Some(header) = reply.header {
        rsp.header(header);
    }
    match reply.body {
        Body::Static(s) => rsp.body(s),
        Body::Owned(v) => rsp.body_vec(v),
    }
}

#[derive(Clone)]
struct Service;

impl HttpService for Service {
    fn call(&mut self, req: Request, rsp: &mut Response) -> io::Result<()> {
        let is_echo = req.method() == "POST" && req.path().split('?').next() == Some("/echo");
        let reply = if is_echo {
            let mut buf = Vec::new();
            req.body().read_to_end(&mut buf)?;
            echo(&buf)
        } else {
            route(req.method(), req.path())
        };
        write_reply(reply, rsp);
        Ok(())
    }
}

fn main() -> io::Result<()> {
    // 既定でループバックのみにバインドし、計測専用バイナリを外部公開しない。
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3007".to_string());
    let server = HttpServer(Service).start(&addr)?;
    println!("may-minihttp-ref listening on {addr}");
    // コルーチンの join 失敗（panic）は入出力エラーとして返す。
    server
        .join()
        .map_err(|_| io::Error::other("server coroutine panicked"))
}

#[cfg(test)]
mod tests {
    //! ルーティングの機能等価性をステータス・`Content-Type`・ボディの 3 点で検証し、
    //! 実サーバへの TCP 結合テストでヘッダ付与・ボディ読み取りまで確認する。
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};

    fn check(reply: Reply, status: usize, header: Option<&str>, body: &str) {
        assert_eq!(reply.status, status);
        assert_eq!(reply.header, header);
        let actual = match reply.body {
            Body::Static(s) => s.as_bytes().to_vec(),
            Body::Owned(v) => v,
        };
        assert_eq!(String::from_utf8(actual).expect("utf-8 body"), body);
    }

    #[test]
    fn routes_health() {
        check(route("GET", "/health"), 200, Some(TEXT), "OK");
    }

    #[test]
    fn routes_hello() {
        check(
            route("GET", "/hello/world"),
            200,
            Some(TEXT),
            "Hello, world!",
        );
    }

    #[test]
    fn routes_users_valid_id() {
        check(
            route("GET", "/users/42"),
            200,
            Some(JSON),
            r#"{"id":42,"name":"User 42"}"#,
        );
    }

    #[test]
    fn routes_users_invalid_id() {
        check(route("GET", "/users/abc"), 400, Some(JSON), INVALID_ID);
    }

    #[test]
    fn routes_echo_valid_json() {
        check(
            echo(br#"{"message":"hi"}"#),
            200,
            Some(JSON),
            r#"{"message":"hi"}"#,
        );
    }

    #[test]
    fn routes_echo_invalid_json() {
        check(echo(b"not json"), 400, Some(JSON), INVALID_JSON);
    }

    #[test]
    fn routes_decode_percent_encoding() {
        check(route("GET", "/hello/A%20B"), 200, Some(TEXT), "Hello, A B!");
        check(
            route("GET", "/users/%34%32"),
            200,
            Some(JSON),
            r#"{"id":42,"name":"User 42"}"#,
        );
        check(route("GET", "/hello/%FF"), 400, Some(JSON), INVALID_ID);
        check(route("GET", "/users/%4"), 400, Some(JSON), INVALID_ID);
    }

    #[test]
    fn routes_unknown_path() {
        check(route("GET", "/nope"), 404, None, "");
    }

    /// 1 リクエストを送り、サーバが接続を閉じるまでの応答全体を返す。
    fn exchange(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .expect("timeout");
        s.write_all(request.as_bytes()).expect("write");
        let mut out = Vec::new();
        let mut chunk = [0u8; 1024];
        // keep-alive のため EOF は来ない。応答が揃うまで読み、タイムアウトで打ち切る。
        while let Ok(n) = s.read(&mut chunk) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        String::from_utf8(out).expect("utf-8 response")
    }

    #[test]
    fn serves_over_tcp() {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        let _server = HttpServer(Service)
            .start(("127.0.0.1", port))
            .expect("start");

        let r = exchange(port, "GET /health HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 200 Ok\r\n"), "{r}");
        assert!(r.contains("Content-Type: text/plain; charset=utf-8"), "{r}");
        assert!(r.contains("Date: "), "{r}");
        assert!(r.contains("Content-Length: 2\r\n"), "{r}");
        assert!(r.ends_with("\r\n\r\nOK"), "{r}");

        let req = "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                   Content-Length: 16\r\n\r\n{\"message\":\"hi\"}";
        let r = exchange(port, req);
        assert!(r.starts_with("HTTP/1.1 200 Ok\r\n"), "{r}");
        assert!(r.contains("Content-Type: application/json"), "{r}");
        assert!(r.contains("Content-Length: 16\r\n"), "{r}");
        assert!(r.ends_with("\r\n\r\n{\"message\":\"hi\"}"), "{r}");

        let r = exchange(port, "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 404 Not Found\r\n"), "{r}");
    }
}

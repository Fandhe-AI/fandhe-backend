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
//! - **リクエストヘッドの上限が無い（上流）**: 上流 0.1.11 の `HttpServer::start` は受信
//!   バッファを 32 KiB 単位で際限なく伸長し（`Service::call` 到達前）、設定・フックも
//!   公開されていない。このため既定では前段に防御層（`guard`、TCP 中継）を置き、ヘッドを
//!   16 KiB（fandhe の `MAX_HEADER_BYTES` と同値）に制限して超過・曖昧な入力は上流へ渡さず
//!   接続を閉じる。上流は `127.0.0.1` の空きポートへ束縛し外部から直接到達できない。
//!   防御層は 1 ホップ分の遅延を足すため、数値は「防御層付き」の条件になる（`benches/README.md`）。
//!   防御層なしの素の計測は `MAY_HEAD_GUARD=off`（ループバック束縛のみ許可）で行える。
//!   いずれの場合も `BIND_ADDR` がループバック以外なら起動を拒否する（`is_loopback_addr`）
//! - may のスタックフルコルーチン（ワーカ数は既定の論理コア数、`may::config()` は未変更）
//! - `Server: M` と `Date` を常に付与する。上限は最大ヘッダ数 16。ヘッド・body の上限は
//!   上流に無い（`Content-Length` が不正な値だと上流は panic しうる）
//! - `POST /echo` のみ body を 1 MiB（fandhe の `MAX_BODY_BYTES`）に制限する。宣言長と
//!   読み取り量の両方を検査し、超過時は本文を読まず `Err` を返す（上流が 500 応答に
//!   変換する。Vec への無制限な蓄積を防ぐ。接続の強制切断は上流 API 上できない）
//! - 未対応メソッド・未定義パスはいずれも 404（actix-ref と同じ）

#![forbid(unsafe_code)]

mod guard;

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
/// `POST /echo` の body 上限（fandhe の `MAX_BODY_BYTES` と同値）。
const MAX_BODY_BYTES: usize = 1024 * 1024;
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
            // from_str_radix は先頭の `+` を受理するため 16 進数字を先に検証する。
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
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

/// `Content-Type` が JSON（`application/json` または `+json`、パラメータ可）か。
fn is_json_content_type(value: Option<&[u8]>) -> bool {
    let Some(v) = value.and_then(|v| std::str::from_utf8(v).ok()) else {
        return false;
    };
    let essence = v
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    // `type "/" subtype` の構文を検証し、`application` 型の `json` / `+json` のみ受理する
    // （axum の `Json` 抽出と同じ。`text/example+json` や `/` なしの値は拒否）。
    let Some((ty, sub)) = essence.split_once('/') else {
        return false;
    };
    let is_token = |t: &str| {
        !t.is_empty()
            && t.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$&-^_.+%*'`|~".contains(&c))
    };
    ty == "application" && is_token(sub) && (sub == "json" || sub.ends_with("+json"))
}

/// `BIND_ADDR` がループバックか。上流にヘッド上限が無く（下記の既知の制約）、非ループバックへ
/// 公開すると単一の巨大ヘッダでメモリを枯渇させられるため、ループバック以外は起動時に拒否する。
fn is_loopback_addr(addr: &str) -> bool {
    addr.parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback())
}

/// `POST /echo` の処理。JSON 以外の `Content-Type`・不正 JSON は 400 で拒否する
/// （axum-ref の `Json` 拒否と同一応答）。
fn echo(content_type: Option<&[u8]>, body: &[u8]) -> Reply {
    if !is_json_content_type(content_type) {
        return Reply::bad_request(INVALID_JSON);
    }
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
            let find = |name: &str| {
                req.headers()
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case(name))
                    .map(|h| h.value)
            };
            // 宣言長が上限超過・解釈不能なら本文を読まない（上流が `Err` を 500 応答にする）。
            if let Some(v) = find("content-length") {
                let len = std::str::from_utf8(v)
                    .ok()
                    .and_then(|v| v.trim().parse::<usize>().ok());
                if len.is_none_or(|l| l > MAX_BODY_BYTES) {
                    return Err(io::Error::other("content-length rejected"));
                }
            }
            let content_type = find("content-type").map(<[u8]>::to_vec);
            let mut buf = Vec::new();
            // 宣言長に依らず読み取り量自体も制限する。
            req.body()
                .take(MAX_BODY_BYTES as u64 + 1)
                .read_to_end(&mut buf)?;
            if buf.len() > MAX_BODY_BYTES {
                return Err(io::Error::other("body too large"));
            }
            echo(content_type.as_deref(), &buf)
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
    if !is_loopback_addr(&addr) {
        return Err(io::Error::other(format!(
            "BIND_ADDR={addr} はループバックではない（上流にヘッド上限が無いため拒否）"
        )));
    }
    if std::env::var("MAY_HEAD_GUARD").is_ok_and(|v| v == "off") {
        let server = HttpServer(Service).start(&addr)?;
        println!("may-minihttp-ref listening on {addr} (head guard off)");
        // コルーチンの join 失敗（panic）は入出力エラーとして返す。
        return server
            .join()
            .map_err(|_| io::Error::other("server coroutine panicked"));
    }
    // 既定: 上流は空きポートのループバックへ束縛し、公開側は防御層が受ける。
    let listener = std::net::TcpListener::bind(&addr)?;
    let upstream = free_loopback_addr()?;
    let _upstream_server = HttpServer(Service).start(upstream)?;
    println!(
        "may-minihttp-ref listening on {addr} (head guard {} B)",
        guard::MAX_HEAD_BYTES
    );
    guard::serve(&listener, upstream);
    Ok(())
}

/// 空きポートのループバックアドレスを得る（束縛して即解放。計測専用のため競合は許容）。
fn free_loopback_addr() -> io::Result<std::net::SocketAddr> {
    std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()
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
            echo(Some(b"application/json"), br#"{"message":"hi"}"#),
            200,
            Some(JSON),
            r#"{"message":"hi"}"#,
        );
    }

    #[test]
    fn routes_echo_invalid_json() {
        check(
            echo(Some(b"application/json"), b"not json"),
            400,
            Some(JSON),
            INVALID_JSON,
        );
    }

    #[test]
    fn routes_echo_rejects_non_json_content_type() {
        let body = br#"{"message":"hi"}"#;
        for ct in [Some(&b"text/plain"[..]), None] {
            check(echo(ct, body), 400, Some(JSON), INVALID_JSON);
        }
        check(
            echo(Some(b"Application/JSON; charset=utf-8"), body),
            200,
            Some(JSON),
            r#"{"message":"hi"}"#,
        );
    }

    #[test]
    fn json_content_type_requires_application_type() {
        let ok = |v: &str| is_json_content_type(Some(v.as_bytes()));
        assert!(ok("application/json"));
        assert!(ok("application/vnd.api+json; charset=utf-8"));
        for bad in [
            "text/example+json",
            "example+json",
            "application/",
            "application/x/json",
            "/json",
            "application/jsonx",
            "application/ json",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn loopback_only_bind() {
        assert!(is_loopback_addr("127.0.0.1:3007"));
        assert!(is_loopback_addr("[::1]:3007"));
        assert!(!is_loopback_addr("0.0.0.0:3007"));
        assert!(!is_loopback_addr("localhost"));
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
        check(route("GET", "/hello/%+a"), 400, Some(JSON), INVALID_ID);
    }

    #[test]
    fn routes_unknown_path() {
        check(route("GET", "/nope"), 404, None, "");
    }

    /// 1 リクエストを送り、ヘッドと `Content-Length` 分の本文が揃うまで読んで返す。
    /// 上流は `Connection: close` を扱わないため、読み取りタイムアウトは異常時の保険のみ。
    fn exchange(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("timeout");
        s.write_all(request.as_bytes()).expect("write");
        let mut out = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let n = s.read(&mut chunk).expect("read");
            assert_ne!(n, 0, "closed before full response");
            out.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&out);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .map(|v| v.trim().parse::<usize>().expect("content-length"))
                    .expect("Content-Length header");
                if body.len() >= len {
                    break;
                }
            }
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
        assert!(!r.contains("Content-Type:"), "{r}");
        assert!(r.contains("Content-Length: 0\r\n"), "{r}");
        assert!(r.ends_with("\r\n\r\n"), "{r}");

        // 上限超過の宣言長は本文を読まずに拒否される（上流の 500 応答）。
        let big = format!(
            "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let mut c = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        c.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("timeout");
        c.write_all(big.as_bytes()).expect("write");
        // 応答全体（ヘッドと `Content-Length` 分の本文）を読んで検証する。
        let mut out = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let n = c.read(&mut chunk).expect("read");
            assert_ne!(n, 0, "closed before full response");
            out.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&out);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .map(|v| v.trim().parse::<usize>().expect("content-length"))
                    .expect("Content-Length header");
                if body.len() >= len {
                    break;
                }
            }
        }
        let r = String::from_utf8(out).expect("utf-8 response");
        assert!(
            r.starts_with("HTTP/1.1 500 Internal Server Error\r\n"),
            "{r}"
        );
        assert!(!r.contains("Content-Type:"), "{r}");
        let (head, body) = r.split_once("\r\n\r\n").expect("head/body");
        let len: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .expect("Content-Length")
            .trim()
            .parse()
            .expect("len");
        assert_eq!(body.len(), len, "{r}");
        assert_eq!(len, 23, "{r}");
        assert_eq!(body, "content-length rejected", "{r}");
        assert!(
            head.contains("Server: M\r\n") && head.contains("Date: "),
            "{r}"
        );
    }

    #[test]
    fn guard_relays_normal_and_closes_oversized_head() {
        let upstream_port = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        let upstream: std::net::SocketAddr = ([127, 0, 0, 1], upstream_port).into();
        let _server = HttpServer(Service).start(upstream).expect("start");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || guard::serve(&listener, upstream));

        let r = exchange(port, "GET /health HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 200 Ok\r\n"), "{r}");
        assert!(r.ends_with("\r\n\r\nOK"), "{r}");

        // 空行の来ない巨大ヘッダは上流へ渡らず、接続が閉じられる（応答なし）。
        let mut c = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        c.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("timeout");
        let _ = c.write_all(b"GET / HTTP/1.1\r\nX: ");
        let chunk = vec![b'a'; 4096];
        for _ in 0..(guard::MAX_HEAD_BYTES / 4096 + 2) {
            if c.write_all(&chunk).is_err() {
                break;
            }
        }
        let mut sink = Vec::new();
        let _ = c.read_to_end(&mut sink);
        assert!(sink.is_empty(), "unexpected response: {sink:?}");
    }
}

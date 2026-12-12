//! xitca-web を横並び性能比較用の参照実装として運用するバイナリ。
//!
//! `benches/bench-compare.sh` の計測対象の 1 つ。`crates/axum-ref` と機能等価な 4
//! エンドポイント（`GET /health` / `GET /hello/{name}` / `GET /users/{id}` /
//! `POST /echo`）を提供する。body スキーマとエラー応答（400 / 404）は axum-ref と同一に
//! 保つ。受け入れ判定（`benches/bench-accept.sh`）の baseline は axum-ref のままで、
//! 本クレートは関与しない。
//!
//! # 出典と逸脱
//!
//! - 出典: `HFQR/xitca-web` の `web` クレート v0.8.3（crates.io 同版、
//!   `.cargo_vcs_info.json` の sha1 `71c0e95c7e8bf150dfd1a9f4e7a3a1ee355a8a2e`）の
//!   公式 Quick start 形（`App::new().at(.., get(handler_service(..))).serve().bind(..)`）
//! - 逸脱: 上流の例には 4 エンドポイントが無いため、`json` / `params` 拡張の
//!   extractor・responder で追加した。サーバ構成は上流の既定のまま
//! - 採らなかった差分: TechEmpower 版の独自アロケータ・`io-uring`・ワーカ数調整は
//!   適用しない（フレームワーク既定どうしの比較方針）。feature は既定の `http1` に
//!   `json` / `params` を足しただけで、h2 / h3 / TLS は無効
//!
//! # ハーネスとの契約
//!
//! `BIND_ADDR=host:port` で起動し `GET /health` が 200 を返せば起動完了。既定バインドは
//! ループバック `127.0.0.1:3008`（計測専用のため外部公開しない）。
//!
//! # 実行モデルと既定の上限
//!
//! worker スレッドごとに単一スレッドのランタイム（既定は論理コア数、変更しない）。
//! 上限の既定は最大ヘッダ数 64・リクエストヘッド/読み取りバッファ 1 MiB・
//! keep-alive / ヘッド受信タイムアウト 各 5 秒。`Json` extractor の body 上限は
//! 既定の 1 MiB。
#![forbid(unsafe_code)]

use std::{io, net::TcpListener};

use serde::{Deserialize, Serialize};
use xitca_web::{
    App, WebContext,
    handler::{handler_service, json::Json, params::Params},
    http::StatusCode,
    route::{get, post},
};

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

/// 異常系（400 Bad Request）の共通エラー body（axum-ref と同一スキーマ）。
#[derive(Debug, Serialize)]
struct ErrorBody {
    error: &'static str,
}

#[derive(Deserialize)]
struct NameParam {
    name: String,
}

#[derive(Deserialize)]
struct IdParam {
    id: String,
}

/// ヘルスチェック用エンドポイント。ハーネスの起動完了検知にも使われる。
async fn health() -> &'static str {
    "OK"
}

async fn hello(Params(NameParam { name }): Params<NameParam>) -> String {
    format!("Hello, {name}!")
}

/// `id` のパース失敗は 400 で拒否する（入力検証、axum-ref と同一の意味論）。
async fn get_user(
    Params(IdParam { id }): Params<IdParam>,
) -> (StatusCode, Json<serde_json::Value>) {
    match id.parse::<u64>() {
        Ok(id) => (
            StatusCode::OK,
            Json(serde_json::json!(UserResponse {
                id,
                name: format!("User {id}"),
            })),
        ),
        Err(_) => bad_request("invalid id"),
    }
}

fn bad_request(error: &'static str) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!(ErrorBody { error })),
    )
}

/// 不正 JSON は extractor エラーを 400 に整形し直す（body スキーマを axum-ref と揃えるため）。
async fn echo(ctx: &WebContext<'_>) -> (StatusCode, Json<serde_json::Value>) {
    match ctx.extract::<Json<EchoBody>>().await {
        Ok(Json(payload)) => (StatusCode::OK, Json(serde_json::json!(payload))),
        Err(_) => bad_request("invalid json body"),
    }
}

/// ルートを組み立てて `listener` で serve する。`main` とテストの共通の入口（HTTP/1.1 のみ）。
fn serve(listener: TcpListener) -> io::Result<()> {
    App::new()
        .at("/health", get(handler_service(health)))
        .at("/hello/{name}", get(handler_service(hello)))
        .at("/users/{id}", get(handler_service(get_user)))
        .at("/echo", post(handler_service(echo)))
        .serve()
        .listen(listener)?
        .run()
        .wait()
}

fn main() -> io::Result<()> {
    // 既定でループバックのみにバインドし、計測専用バイナリを外部公開しない。
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3008".to_string());
    let listener = TcpListener::bind(&addr)?;
    println!("xitca-ref listening on {addr}");
    serve(listener)
}

#[cfg(test)]
mod tests {
    //! 実サーバへ TCP で接続し、4 エンドポイントと 400 / 404 をステータス・`Content-Type`・
    //! ボディの 3 点で検証する（axum-ref との機能等価性の担保）。
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    /// 空きポートでサーバをスレッド起動する（プロセス終了で停止）。
    fn start() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            let _ = serve(listener);
        });
        port
    }

    /// `Connection: close` 付きで 1 リクエストを送り、`(head, body)` を返す。
    fn raw(port: u16, method: &str, path: &str, body: &str) -> (String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).expect("write");
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).expect("read");
        let text = String::from_utf8(raw).expect("utf-8 response");
        let (head, body) = text.split_once("\r\n\r\n").expect("head/body");
        (head.to_string(), body.to_string())
    }

    /// `(status, content-type, body)` を返す。
    fn request(port: u16, method: &str, path: &str, body: &str) -> (u16, Option<String>, String) {
        let (head, body) = raw(port, method, path, body);
        let status = head
            .split(' ')
            .nth(1)
            .expect("status")
            .parse()
            .expect("code");
        let content_type = head
            .lines()
            .find_map(|l| l.strip_prefix("content-type: "))
            .map(str::to_string);
        // 本文ありの応答は Content-Length が実 body 長と一致すること（axum-ref と同等の framing）。
        let content_length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .map(|v| v.trim().parse::<usize>().expect("content-length"));
        if !body.is_empty() {
            assert_eq!(content_length, Some(body.len()), "{head}");
        }
        (status, content_type, body)
    }

    #[test]
    fn serves_all_endpoints() {
        let port = start();
        let text = Some("text/plain; charset=utf-8".to_string());
        let json = Some("application/json".to_string());

        assert_eq!(
            request(port, "GET", "/health", ""),
            (200, text.clone(), "OK".into())
        );
        assert_eq!(
            request(port, "GET", "/hello/world", ""),
            (200, text, "Hello, world!".into())
        );
        assert_eq!(
            request(port, "GET", "/users/42", ""),
            (200, json.clone(), r#"{"id":42,"name":"User 42"}"#.into())
        );
        assert_eq!(
            request(port, "GET", "/users/abc", ""),
            (400, json.clone(), r#"{"error":"invalid id"}"#.into())
        );
        assert_eq!(
            request(port, "POST", "/echo", r#"{"message":"hi"}"#),
            (200, json.clone(), r#"{"message":"hi"}"#.into())
        );
        assert_eq!(
            request(port, "POST", "/echo", "not json"),
            (400, json, r#"{"error":"invalid json body"}"#.into())
        );
        // 404 は Content-Type なし・空本文・Content-Length 0（省略可）。
        let (head, body) = raw(port, "GET", "/nope", "");
        assert!(head.starts_with("HTTP/1.1 404"), "{head}");
        assert!(!head.to_lowercase().contains("content-type:"), "{head}");
        assert!(
            head.to_lowercase().contains("content-length: 0")
                || !head.to_lowercase().contains("content-length:"),
            "{head}"
        );
        assert_eq!(body, "");
    }
}

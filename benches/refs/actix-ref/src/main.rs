//! actix-web を横並び性能比較用の参照実装として運用するバイナリ。
//!
//! `benches/bench-compare.sh` の計測対象の 1 つ。`crates/axum-ref` と機能等価な 4
//! エンドポイント（`GET /health` / `GET /hello/{name}` / `GET /users/{id}` /
//! `POST /echo`）を actix-web で提供し、RPS・レイテンシ・RSS・バイナリサイズを同一
//! ハーネスで比較する。body スキーマ（`EchoBody` / `UserResponse` / `ErrorBody`）と
//! エラー応答（400 / 404）は axum-ref と同一に保つ。受け入れ判定
//! （`benches/bench-accept.sh`、REQ-1 / NFR-1 / NFR-2）の baseline は axum-ref のままで、
//! 本クレートは関与しない。
//!
//! # ハーネスとの契約
//!
//! `benches/lib/common.sh` は `BIND_ADDR=host:port` で起動し、`GET /health` が 200 を
//! 返した時点で起動完了と判定する。既定バインドはループバック `127.0.0.1:3003`
//! （axum-ref 3001・core-bench 3002 と衝突回避。計測専用のため外部公開しない）。
//!
//! # axum-ref との実行モデル差
//!
//! actix-web は worker スレッドごとに単一スレッドのランタイム（actix-rt）を持つ
//! （axum / fandhe-backend は tokio マルチスレッド）。worker 数は既定（論理コア数）の
//! まま変更せず、比較では「フレームワーク既定構成どうし」の差として扱う。

use actix_web::{App, HttpResponse, HttpServer, Responder, web};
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

/// 異常系（400 Bad Request）の共通エラー body（axum-ref と同一スキーマ）。
#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

/// ヘルスチェック用エンドポイント。ハーネスの起動完了検知にも使われる。
async fn health() -> &'static str {
    "OK"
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
async fn large() -> HttpResponse {
    let mut res = HttpResponse::Ok();
    res.content_type("application/json");
    for (name, value) in LARGE_HEADERS {
        res.insert_header((name, value));
    }
    res.body(LARGE_BODY.get_or_init(large_body).as_str())
}

/// 挨拶文字列を返すだけの軽量エンドポイント（RPS 計測のベースライン用）。
async fn hello(name: web::Path<String>) -> String {
    format!("Hello, {name}!")
}

/// パスパラメータの数値パースを経る JSON 応答エンドポイント。
///
/// `id` のパース失敗は 400 で拒否する（入力検証、axum-ref と同一の意味論）。
async fn get_user(id_str: web::Path<String>) -> impl Responder {
    match id_str.parse::<u64>() {
        Ok(id) => HttpResponse::Ok().json(UserResponse {
            id,
            name: format!("User {id}"),
        }),
        Err(_) => HttpResponse::BadRequest().json(ErrorBody {
            error: "invalid id".to_string(),
        }),
    }
}

/// JSON body の受信・再エコーエンドポイント（POST 経路・body 抽出の計測用）。
///
/// 不正 JSON は 400 で拒否する。actix-web の既定は extractor エラーを 400 として
/// 返すが、body スキーマを axum-ref と揃えるため `Result` で受けて明示的に整形する。
async fn echo(body: Result<web::Json<EchoBody>, actix_web::Error>) -> impl Responder {
    match body {
        Ok(payload) => HttpResponse::Ok().json(payload.into_inner()),
        Err(_) => HttpResponse::BadRequest().json(ErrorBody {
            error: "invalid json body".to_string(),
        }),
    }
}

/// ルート定義。本体（`main`）とテストの両方から呼ばれる共通の組み立て口。
fn configure(cfg: &mut web::ServiceConfig) {
    cfg.route("/health", web::get().to(health))
        .route("/bench/large", web::get().to(large))
        .route("/hello/{name}", web::get().to(hello))
        .route("/users/{id}", web::get().to(get_user))
        .route("/echo", web::post().to(echo));
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // 既定でループバックのみにバインドし、計測専用バイナリを外部公開しない。
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3003".to_string());
    // actix-web 4.19 以降は平文 TCP でも HTTP/2（h2c）を自動検出する。h2c を無効にして
    // HTTP/1.1 のみ受ける。4.15 以前の `bind()` と同じ挙動で、負荷生成（oha）も HTTP/1.1
    // のため比較条件は変わらず、脆弱な h2 のフレーム処理へ到達する経路も無くなる。
    let server = HttpServer::new(|| App::new().configure(configure))
        .auto_h2c(false)
        .bind(&addr)?;
    println!("actix-ref listening on {addr}");
    server.run().await
}

#[cfg(test)]
mod tests {
    //! axum-ref と同じ 4 エンドポイントの機能等価性を、AGENTS.md「アサーション網羅性」に
    //! 従いステータス・`Content-Type`・ボディの 3 点で検証する（比較条件の担保）。
    use super::*;
    use actix_web::body::{BodySize, MessageBody};
    use actix_web::dev::ServiceResponse;
    use actix_web::http::StatusCode;
    use actix_web::http::header::CONTENT_TYPE;
    use actix_web::test;

    /// レスポンスのステータス・`Content-Type`・ボディを一括検証する。
    /// `expected_content_type` が `None` のときは `Content-Type` ヘッダが無いことを検証する。
    async fn assert_response(
        resp: ServiceResponse,
        status: StatusCode,
        expected_content_type: Option<&str>,
        body: &str,
    ) {
        assert_eq!(resp.status(), status);
        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .map(|v| v.to_str().expect("content-type is ascii").to_string());
        assert_eq!(content_type.as_deref(), expected_content_type);
        let actual = test::read_body(resp).await;
        assert_eq!(std::str::from_utf8(&actual).expect("utf-8 body"), body);
    }

    #[actix_web::test]
    async fn routes_large_has_json_body_and_extra_headers() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp = test::call_service(
            &app,
            test::TestRequest::get().uri("/bench/large").to_request(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        for (name, value) in LARGE_HEADERS {
            let actual = resp.headers().get(name).expect(name).to_str().unwrap();
            assert_eq!(actual, value, "{name}");
        }
        // Content-Length は送出時に本文の既知サイズから付くため、プロセス内の応答では
        // ヘッダ値でなく本文サイズ（`BodySize::Sized`）が実際の本文のバイト数と一致することで検証する
        let expected_len = large_body().len() as u64;
        assert!(matches!(
            resp.response().body().size(),
            BodySize::Sized(n) if n == expected_len
        ));
        assert_response_body(resp, &large_body()).await;
    }

    /// 実際に bind したサーバへ生ソケットで GET し、応答ヘッダの `Content-Length` が本文のバイト数と一致することを確かめる。
    /// プロセス内の `test::call_service` は送出前なので `Content-Length` ヘッダを持たない。
    #[actix_web::test]
    async fn large_content_length_header_matches_body_on_the_wire() {
        use std::io::{Read, Write};
        let server = HttpServer::new(|| App::new().configure(configure))
            .workers(1)
            .bind(("127.0.0.1", 0))
            .expect("bind");
        let addr = server.addrs()[0];
        let server = server.run();
        let handle = server.handle();
        actix_web::rt::spawn(server);
        let raw = actix_web::rt::task::spawn_blocking(move || {
            let mut s = std::net::TcpStream::connect(addr).expect("connect");
            s.write_all(b"GET /bench/large HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("write");
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).expect("read");
            buf
        })
        .await
        .expect("join");
        handle.stop(true).await;
        let text = String::from_utf8(raw).expect("utf-8 response");
        let (head, body) = text.split_once("\r\n\r\n").expect("head/body");
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        let content_type = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.trim().to_string());
        assert_eq!(content_type.as_deref(), Some("application/json"));
        let content_length = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .map(|(_, v)| v.trim().to_string());
        assert_eq!(content_length, Some(body.len().to_string()));
        assert_eq!(body, large_body());
    }

    async fn assert_response_body(resp: ServiceResponse, body: &str) {
        assert_eq!(
            resp.headers().get(CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let actual = test::read_body(resp).await;
        assert_eq!(std::str::from_utf8(&actual).expect("utf-8 body"), body);
    }

    #[actix_web::test]
    async fn routes_health() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp =
            test::call_service(&app, test::TestRequest::get().uri("/health").to_request()).await;
        assert_response(
            resp,
            StatusCode::OK,
            Some("text/plain; charset=utf-8"),
            "OK",
        )
        .await;
    }

    #[actix_web::test]
    async fn routes_hello() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp = test::call_service(
            &app,
            test::TestRequest::get().uri("/hello/world").to_request(),
        )
        .await;
        assert_response(
            resp,
            StatusCode::OK,
            Some("text/plain; charset=utf-8"),
            "Hello, world!",
        )
        .await;
    }

    #[actix_web::test]
    async fn routes_users_valid_id() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp =
            test::call_service(&app, test::TestRequest::get().uri("/users/42").to_request()).await;
        assert_response(
            resp,
            StatusCode::OK,
            Some("application/json"),
            r#"{"id":42,"name":"User 42"}"#,
        )
        .await;
    }

    #[actix_web::test]
    async fn routes_users_invalid_id() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp = test::call_service(
            &app,
            test::TestRequest::get().uri("/users/abc").to_request(),
        )
        .await;
        assert_response(
            resp,
            StatusCode::BAD_REQUEST,
            Some("application/json"),
            r#"{"error":"invalid id"}"#,
        )
        .await;
    }

    #[actix_web::test]
    async fn routes_echo_valid_json() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/echo")
                .insert_header(("content-type", "application/json"))
                .set_payload(r#"{"message":"hi"}"#)
                .to_request(),
        )
        .await;
        assert_response(
            resp,
            StatusCode::OK,
            Some("application/json"),
            r#"{"message":"hi"}"#,
        )
        .await;
    }

    #[actix_web::test]
    async fn routes_echo_invalid_json() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/echo")
                .insert_header(("content-type", "application/json"))
                .set_payload("not json")
                .to_request(),
        )
        .await;
        assert_response(
            resp,
            StatusCode::BAD_REQUEST,
            Some("application/json"),
            r#"{"error":"invalid json body"}"#,
        )
        .await;
    }

    /// 未定義パスは 404・空ボディ（actix-web 既定）。axum-ref と同じく `Content-Type` なし。
    #[actix_web::test]
    async fn routes_unknown_path() {
        let app = test::init_service(App::new().configure(configure)).await;
        let resp =
            test::call_service(&app, test::TestRequest::get().uri("/nope").to_request()).await;
        assert_response(resp, StatusCode::NOT_FOUND, None, "").await;
    }
}

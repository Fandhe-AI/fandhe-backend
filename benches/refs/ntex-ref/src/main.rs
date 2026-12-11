//! ntex を横並び性能比較用の参照実装として運用するバイナリ。
//!
//! 出典: ntex 4.12.4（commit 973836a5bdcf72951683a3eb182632e613d5261d、MIT OR Apache-2.0）の
//! `ntex/examples/basic.rs`。`web::App` + `HttpServer` + `SharedCfg` の構成を踏襲し、
//! ハンドラを 4 エンドポイント（`GET /health` / `GET /hello/{name}` / `GET /users/{id}` /
//! `POST /echo`）へ差し替えた。body スキーマとエラー応答は axum-ref と同一。
//!
//! 出典との差分: Logger / DefaultHeaders middleware と keep-alive 無効・worker 数 1 の設定を外し、
//! worker 数・keep-alive・body 上限（`Bytes` extractor 既定 256 KiB）は ntex 既定のまま。
//! ランタイムは `tokio` feature（fandhe / axum / hyper-ref と揃える）。
//! `HttpResponse` を明示的に組み立て、`&str` 返却が付ける `text/plain` を出さない。
//!
//! 既定バインドはループバック `127.0.0.1:3006`（`BIND_ADDR` で変更）。

use ntex::SharedCfg;
use ntex::util::Bytes;
use ntex::web::{self, App, HttpResponse, HttpServer};
use serde::{Deserialize, Serialize};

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

/// 異常系（400）の共通エラー body。
#[derive(Debug, Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// `application/json` 応答。
fn json<T: Serialize>(mut builder: ntex::web::HttpResponseBuilder, value: &T) -> HttpResponse {
    builder
        .content_type("application/json")
        .body(serde_json::to_vec(value).unwrap_or_default())
}

/// ヘルスチェック（起動完了検知にも使われる）。`Content-Type` は付けない。
async fn health() -> HttpResponse {
    HttpResponse::Ok().body("OK")
}

/// 挨拶文字列を返す軽量エンドポイント。`Content-Type` は付けない。
async fn hello(name: web::types::Path<String>) -> HttpResponse {
    HttpResponse::Ok().body(format!("Hello, {name}!"))
}

/// `id` の数値パースを経る JSON 応答。パース失敗は 400。
async fn get_user(id_str: web::types::Path<String>) -> HttpResponse {
    match id_str.parse::<u64>() {
        Ok(id) => json(
            HttpResponse::Ok(),
            &UserResponse {
                id,
                name: format!("User {id}"),
            },
        ),
        Err(_) => json(
            HttpResponse::BadRequest(),
            &ErrorBody {
                error: "invalid id",
            },
        ),
    }
}

/// body を受けて JSON として検証・再直列化する。不正 JSON は 400。
async fn echo(body: Bytes) -> HttpResponse {
    match serde_json::from_slice::<EchoBody>(&body) {
        Ok(payload) => json(HttpResponse::Ok(), &payload),
        Err(_) => json(
            HttpResponse::BadRequest(),
            &ErrorBody {
                error: "invalid json body",
            },
        ),
    }
}

/// 既知パスのメソッド不一致は 405（空 body）。
async fn method_not_allowed() -> HttpResponse {
    HttpResponse::MethodNotAllowed().build()
}

/// 未定義パスは 404（空 body）。
async fn not_found() -> HttpResponse {
    HttpResponse::NotFound().build()
}

/// ルート定義。`main` とテストの共通の組み立て口（`App::service` 後の型が名前付けできないためマクロ）。
macro_rules! build_app {
    () => {
        App::new()
            .service(
                web::resource("/health")
                    .route(web::get().to(health))
                    .default_service(web::route().to(method_not_allowed)),
            )
            .service(
                web::resource("/hello/{name}")
                    .route(web::get().to(hello))
                    .default_service(web::route().to(method_not_allowed)),
            )
            .service(
                web::resource("/users/{id}")
                    .route(web::get().to(get_user))
                    .default_service(web::route().to(method_not_allowed)),
            )
            .service(
                web::resource("/echo")
                    .route(web::post().to(echo))
                    .default_service(web::route().to(method_not_allowed)),
            )
            .default_service(web::route().to(not_found))
    };
}

#[ntex::main]
async fn main() -> std::io::Result<()> {
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3006".to_string());
    println!("ntex-ref listening on {addr}");
    HttpServer::new(async |_| build_app!())
        .bind(&addr, SharedCfg::new("ntex-ref"))?
        .run()
        .await
}

#[cfg(test)]
mod tests {
    //! 4 エンドポイントの機能等価性を、ステータス・`Content-Type`・ボディの 3 点で検証する。
    use super::*;
    use ntex::http::StatusCode;
    use ntex::http::header::CONTENT_TYPE;
    use ntex::web::test::{self, TestRequest};

    /// `expected_content_type` が `None` のときは `Content-Type` ヘッダが無いことを検証する。
    async fn check(
        req: ntex::http::Request,
        status: StatusCode,
        expected_content_type: Option<&str>,
        body: &str,
    ) {
        let app = test::init_service(build_app!()).await;
        let resp = test::call_service(&app, req).await;
        assert_eq!(resp.status(), status);
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .map(|v| v.to_str().expect("ascii").to_string());
        assert_eq!(ct.as_deref(), expected_content_type);
        let actual = test::read_body(resp).await;
        assert_eq!(std::str::from_utf8(&actual).expect("utf-8"), body);
    }

    #[ntex::test]
    async fn routes_health() {
        let req = TestRequest::get().uri("/health").to_request();
        check(req, StatusCode::OK, None, "OK").await;
    }

    #[ntex::test]
    async fn routes_hello() {
        let req = TestRequest::get().uri("/hello/world").to_request();
        check(req, StatusCode::OK, None, "Hello, world!").await;
    }

    #[ntex::test]
    async fn routes_users() {
        let req = TestRequest::get().uri("/users/42").to_request();
        check(
            req,
            StatusCode::OK,
            Some("application/json"),
            r#"{"id":42,"name":"User 42"}"#,
        )
        .await;
        let req = TestRequest::get().uri("/users/abc").to_request();
        check(
            req,
            StatusCode::BAD_REQUEST,
            Some("application/json"),
            r#"{"error":"invalid id"}"#,
        )
        .await;
    }

    #[ntex::test]
    async fn routes_echo() {
        let req = TestRequest::post()
            .uri("/echo")
            .header("content-type", "application/json")
            .payload(r#"{"message":"hi"}"#)
            .to_request();
        check(
            req,
            StatusCode::OK,
            Some("application/json"),
            r#"{"message":"hi"}"#,
        )
        .await;
        let req = TestRequest::post()
            .uri("/echo")
            .header("content-type", "application/json")
            .payload("not json")
            .to_request();
        check(
            req,
            StatusCode::BAD_REQUEST,
            Some("application/json"),
            r#"{"error":"invalid json body"}"#,
        )
        .await;
    }

    #[ntex::test]
    async fn unknown_path_404_and_wrong_method_405() {
        let req = TestRequest::get().uri("/nope").to_request();
        check(req, StatusCode::NOT_FOUND, None, "").await;
        let req = TestRequest::post().uri("/health").to_request();
        check(req, StatusCode::METHOD_NOT_ALLOWED, None, "").await;
    }
}

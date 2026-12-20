//! `cors` feature（イシュー #305）配線の統合テスト（feature 有効側）。
//!
//! 2 層構成（`crates/plugin-cors/src/lib.rs` の crate doc を参照）の両方を
//! `tokio::io::duplex` で駆動する `handle_connection` を通して検証する:
//!
//! 1. プリフライト: `fandhe_backend_routes::Router::options_fallback`
//!    （イシュー #304）へ `fandhe_backend_plugin_cors::preflight_response` を
//!    直接配線し、`OPTIONS` + `Origin` + `Access-Control-Request-Method` が
//!    204 + CORS ヘッダで応答されることを確認する
//! 2. 実リクエストへのヘッダ付与: `Server::cors` に登録した設定が
//!    `crate::plugin::finalize_response`（非公開シーム）経由で `Router` の
//!    通常応答（`impl Handler for Router`）へ CORS ヘッダを付与することを
//!    確認する
//!
//! 明示登録 OPTIONS ルートが `options_fallback` より優先される既存契約
//! （イシュー #304）の回帰がないことも併せて確認する。
//!
//! feature 無効時の陰性対照は `plugin_cors_boundary_disabled.rs` を参照。

#![cfg(feature = "cors")]

use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_cors::{CorsConfig, preflight_response};
use fandhe_backend_routes::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `GET`/`POST /todos` を静的登録し、OPTIONS プリフライトを CORS プラグインへ
/// 委譲する `Router`（`crates/plugin-cors` の crate doc の 2 点配線例）。
fn build_router(config: CorsConfig) -> Router {
    Router::new()
        .route("GET", "/todos", |_head, _body| {
            Response::new(200, b"[]".to_vec())
        })
        .route("POST", "/todos", |_head, _body| Response::empty(201))
        .options_fallback(move |head, allow, _body| preflight_response(head, allow, &config))
}

async fn roundtrip(server: &Server, request: &[u8]) -> String {
    let (mut client, server_stream) = tokio::io::duplex(8192);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();

    handle_connection(server, server_stream).await;

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

fn allowed_origin_config() -> CorsConfig {
    CorsConfig::builder()
        .allow_origin("https://app.example.com")
        .build()
        .unwrap()
}

#[tokio::test]
async fn preflight_from_allowed_origin_returns_204_with_cors_headers() {
    let config = allowed_origin_config();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request = b"OPTIONS /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    // PoC-9 教訓: ステータスのみでなく reason phrase・ヘッダ・body 全件を検証する
    // （`crates/core/tests/plugin_graphql_boundary.rs` と同一原則）。
    assert!(response.starts_with("HTTP/1.1 204 No Content\r\n"));
    assert!(response.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
    assert!(response.contains("Access-Control-Allow-Methods:"));
    assert!(response.contains("Vary: Origin\r\n"));
    // 204 は Content-Length もボディも持たない（RFC 9110 8.6）。
    assert!(!response.contains("Content-Length"), "{response:?}");
    assert!(!response.contains("Transfer-Encoding"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n"), "{response:?}");
    assert_eq!(response.matches("\r\n\r\n").count(), 1, "{response:?}");
}

#[tokio::test]
async fn preflight_from_disallowed_origin_returns_403_without_cors_headers() {
    let config = allowed_origin_config();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request = b"OPTIONS /todos HTTP/1.1\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 403 Forbidden\r\n"));
    assert!(!response.contains("Access-Control-Allow-Origin"));
}

/// 小文字・混在の `options` はプリフライトではない（メソッドは大文字小文字を区別する）。
/// `options_fallback` に届かず 405 になり、実リクエストとして CORS ヘッダが付く。
#[tokio::test]
async fn non_uppercase_options_is_not_a_preflight() {
    let config = allowed_origin_config();
    let server = Server::new()
        .handler(build_router(config.clone()))
        .cors(config);

    for method in ["options", "Options"] {
        let request = format!(
            "{method} /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n"
        );
        let response = roundtrip(&server, request.as_bytes()).await;

        let (head, body) = response
            .split_once("\r\n\r\n")
            .expect("head/body separator");
        let values = |name: &str| -> Vec<&str> {
            head.lines()
                .skip(1)
                .filter_map(|line| line.split_once(": "))
                .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, value)| value)
                .collect()
        };

        assert!(
            head.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"),
            "{response}"
        );
        assert_eq!(
            values("Access-Control-Allow-Origin"),
            ["https://app.example.com"],
            "{response}"
        );
        assert!(
            values("Access-Control-Allow-Methods").is_empty(),
            "{response}"
        );
        assert!(values("Content-Type").is_empty(), "{response}");
        assert_eq!(values("Content-Length"), ["0"], "{response}");
        assert_eq!(body, "", "{response}");
    }
}

#[tokio::test]
async fn actual_request_from_allowed_origin_gets_cors_headers() {
    let config = allowed_origin_config();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request =
        b"GET /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
    assert!(response.contains("Vary: Origin\r\n"));
    assert!(response.ends_with("[]"));
}

#[tokio::test]
async fn actual_request_from_disallowed_origin_gains_only_vary() {
    let config = allowed_origin_config();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request =
        b"GET /todos HTTP/1.1\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    // 不許可オリジンに足すのは `Vary: Origin` だけ（フェイルクローズ、ブラウザ側でブロックさせる設計）。
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_eq!(response.matches("Vary: Origin\r\n").count(), 1);
    assert!(!response.contains("Access-Control-Allow-Origin"));
}

#[tokio::test]
async fn request_without_origin_header_gains_only_vary() {
    // Origin ヘッダなし（同一オリジンリクエスト）の応答に足すのは `Vary: Origin` だけ。
    let config = allowed_origin_config();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request = b"GET /todos HTTP/1.1\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(!response.contains("Access-Control-Allow-Origin"));
    assert_eq!(response.matches("Vary: Origin\r\n").count(), 1);
}

#[tokio::test]
async fn cors_unregistered_leaves_all_responses_unmodified() {
    // `Server::cors` 未登録（`cors` feature は有効）は他プラグインと同じ
    // 設定登録型パターンにより完全フォールスルーする
    // （`crate::plugin::finalize_response` の doc を参照）。
    let config = allowed_origin_config();
    let router = build_router(config);
    let server = Server::new().handler(router);

    let request =
        b"GET /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(!response.contains("Access-Control-Allow-Origin"));
}

#[tokio::test]
async fn explicit_options_route_still_wins_over_options_fallback() {
    // イシュー #304 の契約（明示登録 OPTIONS ルートが `options_fallback` より
    // 常に優先される）の回帰がないことを確認する。
    let config = allowed_origin_config();
    let router = build_router(config.clone()).route("OPTIONS", "/todos", |_head, _body| {
        Response::new(299, b"explicit".to_vec())
    });
    let server = Server::new().handler(router).cors(config);

    let request = b"OPTIONS /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 299"));
    assert!(response.ends_with("explicit"));
}

#[tokio::test]
async fn config_built_via_core_reexport_applies_cors_headers() {
    // イシュー #435: `fandhe_backend_core::plugin_cors::CorsConfig`
    // （プラグインクレートへの直接依存を追加しない再エクスポート経路）
    // 経由で構築した設定でも、直接依存経路（上のテスト）と同一の配線・
    // 応答になることを確認する（`plugin_static_boundary.rs` の
    // `config_built_via_core_reexport_serves_file` と同型パターン、
    // イシュー #421）。
    let config = fandhe_backend_core::plugin_cors::CorsConfig::builder()
        .allow_origin("https://app.example.com")
        .build()
        .unwrap();
    let router = build_router(config.clone());
    let server = Server::new().handler(router).cors(config);

    let request =
        b"GET /todos HTTP/1.1\r\nOrigin: https://app.example.com\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
}

// --- ストリーミング応答ヘッドへの CORS ヘッダ付与（イシュー #451） ---

/// `handle_streaming` で単一チャンクを返すトイハンドラ。`Handler::handle`
/// （通常応答経路）は呼ばれない前提で固定 599 応答を返す（`interceptor.rs`
/// テストの `StreamingOkHandler` と同じ識別用パターン）。
struct StreamingOkHandler;
impl Handler for StreamingOkHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::empty(599)))
    }

    fn handle_streaming(&self, _head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
        tokio::spawn(async move {
            let _ = writer.send(b"chunk".to_vec()).await;
            let _ = writer.finish().await;
        });
        Some(response)
    }
}

#[tokio::test]
async fn streaming_response_head_gains_cors_headers_for_allowed_origin() {
    // `Server::cors` 登録済みでストリーミングハンドラを呼ぶ経路
    // （`crate::plugin::finalize_streaming_head`、イシュー #451）が
    // `write_streaming_response` のヘッドへ CORS ヘッダを付与し、
    // chunked framing・body は無傷であることを確認する（受け入れ基準 2）。
    let config = allowed_origin_config();
    let server = Server::new().handler(StreamingOkHandler).cors(config);

    let request = b"GET / HTTP/1.1\r\nOrigin: https://app.example.com\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    // PoC-9 教訓: ステータスのみでなくヘッダ・body 全件を検証する。
    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );
    assert!(
        response.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"),
        "response: {response}"
    );
    assert!(
        response.contains("Vary: Origin\r\n"),
        "response: {response}"
    );
    assert!(
        response.contains("Transfer-Encoding: chunked\r\n"),
        "response: {response}"
    );
    assert!(response.contains("5\r\nchunk\r\n"), "response: {response}");
    assert!(response.ends_with("0\r\n\r\n"), "response: {response}");
}

#[tokio::test]
async fn streaming_response_without_origin_header_gains_only_vary() {
    // `Origin` ヘッダなし（同一オリジンリクエスト）は `apply_cors_headers`
    // の契約により `Vary: Origin` だけが付く（配線確認、`plugin_cors_boundary.rs` の
    // `request_without_origin_header_gains_only_vary` と同一原則）。
    let config = allowed_origin_config();
    let server = Server::new().handler(StreamingOkHandler).cors(config);

    let request = b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );
    assert_eq!(
        response.matches("Vary: Origin\r\n").count(),
        1,
        "response: {response}"
    );
    assert!(
        !response.contains("Access-Control-Allow-Origin"),
        "response: {response}"
    );
    assert!(response.contains("5\r\nchunk\r\n"), "response: {response}");
}

#[tokio::test]
async fn streaming_response_from_disallowed_origin_gains_only_vary() {
    // 不許可オリジンに付くのは `Vary: Origin` だけ（フェイルクローズ、ブラウザ側でブロックさせる
    // 設計、`plugin_cors_boundary.rs` の
    // `actual_request_from_disallowed_origin_gains_only_vary` と同一原則）。
    let config = allowed_origin_config();
    let server = Server::new().handler(StreamingOkHandler).cors(config);

    let request = b"GET / HTTP/1.1\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );
    assert_eq!(
        response.matches("Vary: Origin\r\n").count(),
        1,
        "response: {response}"
    );
    assert!(
        !response.contains("Access-Control-Allow-Origin"),
        "response: {response}"
    );
}

#[tokio::test]
async fn streaming_response_with_cors_unregistered_is_unmodified() {
    // `Server::cors` 未登録（`cors` feature は有効）は他の設定登録型
    // プラグインと同じくフォールスルーする
    // （`crate::plugin::finalize_streaming_head` の doc を参照）。
    let server = Server::new().handler(StreamingOkHandler);

    let request = b"GET / HTTP/1.1\r\nOrigin: https://app.example.com\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );
    assert!(
        !response.contains("Access-Control-Allow-Origin"),
        "response: {response}"
    );
}

/// ハンドラと同じ値の `Access-Control-Allow-Origin` を、どちらの経路の応答にも付ける。
struct AllowOriginInterceptor;
impl fandhe_backend_core::interceptor::Interceptor for AllowOriginInterceptor {
    fn name(&self) -> &'static str {
        "allow-origin"
    }

    fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
        response
            .with_header("Access-Control-Allow-Origin", "*")
            .unwrap()
    }
}

/// 既に付いている `Access-Control-Allow-Origin` は、リスト内のオリジンへの応答では 1 行にまとめ、
/// それ以外の応答ではそのまま残す。
#[tokio::test]
async fn existing_allow_origin_is_not_duplicated_on_either_path() {
    for streaming in [false, true] {
        for (origin_line, want) in [
            (
                "Origin: https://app.example.com\r\n",
                "https://app.example.com",
            ),
            ("Origin: https://other.example\r\n", "*"),
            ("", "*"),
        ] {
            let config = allowed_origin_config();
            let server = if streaming {
                Server::new().handler(StreamingOkHandler)
            } else {
                Server::new().handler(build_router(config.clone()))
            }
            .interceptor(AllowOriginInterceptor)
            .cors(config);
            let request = format!("GET /todos HTTP/1.1\r\n{origin_line}Connection: close\r\n\r\n");
            let response = roundtrip(&server, request.as_bytes()).await;

            let values: Vec<&str> = response
                .lines()
                .filter_map(|l| l.strip_prefix("Access-Control-Allow-Origin: "))
                .collect();
            assert_eq!(values, [want], "{response}");
            assert_eq!(
                response.matches("Vary: Origin\r\n").count(),
                1,
                "{response}"
            );
        }
    }
}

//! `JwtGate::exempt_cors_preflight` と CORS・CSRF・DPoP の併用テスト（実 HTTP 経路）。
//!
//! 免除が認証の迂回にならないこと（厳密なプリフライト以外は 401、免除された要求が利用者の
//! 通常のハンドラへ届かないこと）を確かめる。

use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_cors::{CorsConfig, preflight_response};
use fandhe_backend_plugin_csrf::CsrfGate;
use fandhe_backend_plugin_jwt::*;
use fandhe_backend_routes::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const APP: &str = "Origin: https://app.example";
const PUT: &str = "Access-Control-Request-Method: PUT";

fn gate() -> JwtGate {
    let policy = JwtPolicy::new(
        Issuer::new("https://issuer.example").unwrap(),
        Audiences::single("api").unwrap(),
        AllowedAlgorithms::only(Algorithm::Es256),
        TokenType::AccessToken,
    );
    JwtGate::new(JwtAuthenticator::builder(SharedKeySet::new(KeySet::empty()), policy).build())
}

/// 利用者のハンドラ。届いたら `REACHED` を返す。
fn reached(_h: &RequestHead, _b: &[u8]) -> Response {
    Response::new(200, b"REACHED".to_vec())
}

fn routes() -> Router {
    Router::new()
        .route("PUT", "/todos", reached)
        .route("PUT", "/explicit", reached)
        .route("OPTIONS", "/explicit", reached)
        .fallback(reached)
}

fn cors_routes() -> Router {
    let config = CorsConfig::builder()
        .allow_origin("https://app.example")
        .build()
        .unwrap();
    routes().options_fallback(move |h, allow, _b| preflight_response(h, allow, &config))
}

async fn send(server: &Server, line: &str, headers: &[&str]) -> String {
    let raw = format!(
        "{line} HTTP/1.1\r\nHost: x\r\n{}\r\nConnection: close\r\n\r\n",
        headers.join("\r\n")
    );
    let (mut client, stream) = tokio::io::duplex(32 * 1024);
    client.write_all(raw.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

/// ステータス・`Content-Type`（`None` は不在）・`Content-Length`・本文をすべて検証する。
fn assert_response(r: &str, status: u16, content_type: Option<&str>, body: &str) {
    let (head, actual) = r.split_once("\r\n\r\n").expect("head/body separator");
    let values = |name: &str| -> Vec<String> {
        head.lines()
            .skip(1)
            .filter_map(|l| l.split_once(": "))
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.to_owned())
            .collect()
    };
    assert!(head.starts_with(&format!("HTTP/1.1 {status} ")), "{r}");
    assert_eq!(values("Content-Type"), Vec::from_iter(content_type), "{r}");
    // 204 は Content-Length を持たない（RFC 9110 8.6）。
    let length = (status != 204).then(|| body.len().to_string());
    assert_eq!(values("Content-Length"), Vec::from_iter(length), "{r}");
    assert_eq!(actual, body, "{r}");
}

/// 401 はゲートの固定本文、それ以外は空の本文を期待する（利用者のハンドラに届けば本文が違う）。
fn assert_status(r: &str, status: u16) {
    if status == 401 {
        let body = r#"{"error":"invalid_token"}"#;
        assert_response(r, 401, Some("application/json"), body);
    } else {
        assert_response(r, status, None, "");
    }
}

#[tokio::test]
async fn default_still_rejects_preflight() {
    let s = Server::new().gate(gate()).handler(cors_routes());
    assert_status(&send(&s, "OPTIONS /todos", &[APP, PUT]).await, 401);
}

#[tokio::test]
async fn exempted_preflight_gets_the_cors_answer() {
    let s = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(cors_routes());
    let r = send(&s, "OPTIONS /todos", &[APP, PUT]).await;
    assert_status(&r, 204);
    assert!(
        r.contains("Access-Control-Allow-Origin: https://app.example\r\n"),
        "{r}"
    );
    assert!(r.contains("Access-Control-Allow-Methods: PUT\r\n"), "{r}");
}

#[tokio::test]
async fn only_strict_preflights_are_exempted() {
    let s = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(cors_routes());
    let cases: &[(&str, &[&str])] = &[
        ("OPTIONS /todos", &["X: y"]),
        ("OPTIONS /todos", &[APP]),
        ("OPTIONS /todos", &[PUT]),
        ("OPTIONS /todos", &["Origin:", PUT]),
        ("OPTIONS /todos", &[APP, "Access-Control-Request-Method:"]),
        ("OPTIONS /todos", &[APP, APP, PUT]),
        ("OPTIONS /todos", &[APP, PUT, PUT]),
        ("options /todos", &[APP, PUT]),
        ("Options /todos", &[APP, PUT]),
        ("PUT /todos", &[APP, PUT]),
        ("GET /todos", &[APP, PUT]),
        (
            "GET /todos",
            &[APP, PUT, "Upgrade: websocket", "Sec-WebSocket-Version: 13"],
        ),
        ("OPTIONS /todos", &[APP, PUT, "Upgrade: websocket"]),
        ("OPTIONS /todos", &[APP, PUT, "Authorization: Bearer bad"]),
        ("OPTIONS /todos", &[APP, PUT, "DPoP: bad"]),
        ("OPTIONS /todos", &[APP, PUT, "Cookie: session=x"]),
        (
            "OPTIONS /todos",
            &[APP, PUT, "X-HTTP-Method-Override: PUT", "DPoP:"],
        ),
        ("OPTIONS *", &[APP, PUT]),
    ];
    for (line, headers) in cases {
        let r = send(&s, line, headers).await;
        assert_status(&r, 401);
    }
}

/// 許可しないオリジン・CORS 未配線・明示登録の OPTIONS・未登録パスのどれでも、
/// 利用者の通常のハンドラには届かない。
#[tokio::test]
async fn exempted_preflight_never_reaches_user_handlers() {
    let evil = "Origin: https://evil.example";
    let with_cors = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(cors_routes());
    assert_status(&send(&with_cors, "OPTIONS /todos", &[evil, PUT]).await, 403);
    assert_status(
        &send(&with_cors, "OPTIONS /explicit", &[evil, PUT]).await,
        403,
    );
    assert_status(
        &send(&with_cors, "OPTIONS /explicit", &[APP, PUT]).await,
        204,
    );
    assert_status(
        &send(&with_cors, "OPTIONS /missing", &[APP, PUT]).await,
        404,
    );

    let without_cors = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(routes());
    for (line, status) in [
        ("OPTIONS /todos", 403),
        ("OPTIONS /explicit", 403),
        ("OPTIONS /missing", 404),
    ] {
        let r = send(&without_cors, line, &[APP, PUT]).await;
        assert_status(&r, status);
        assert!(!r.contains("\r\nAllow:"), "{r}");
    }
}

/// 独自の `Handler::handle` には届かず 403。受け口を実装しても認証済みとは扱われない
/// （`verified` が `NotAdmitted`）。
#[tokio::test]
async fn custom_handler_needs_to_opt_in_and_sees_no_identity() {
    struct Plain;
    impl Handler for Plain {
        fn handle(&self, head: &RequestHead, b: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(reached(head, b)))
        }
    }
    struct OptIn;
    impl Handler for OptIn {
        fn handle(&self, head: &RequestHead, b: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            Plain.handle(head, b)
        }
        fn handle_exempt_preflight(
            &self,
            head: &RequestHead,
        ) -> Option<fandhe_backend_routes::HandlerFuture> {
            let body = match JwtGate::<NoExtraClaims>::verified(head) {
                Ok(_) => "admitted",
                Err(NotAdmitted) => "not-admitted",
            };
            Some(Box::pin(std::future::ready(Response::new(
                200,
                body.into(),
            ))))
        }
    }
    let s = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(Plain);
    assert_status(&send(&s, "OPTIONS /todos", &[APP, PUT]).await, 403);
    let s = Server::new()
        .gate(gate().exempt_cors_preflight())
        .handler(OptIn);
    let r = send(&s, "OPTIONS /todos", &[APP, PUT]).await;
    assert_response(&r, 200, None, "not-admitted");
}

/// CSRF ゲートの `exempt_path` は CSRF の検査だけを外し、認証の免除と互いに影響しない。
#[tokio::test]
async fn csrf_exempt_path_and_preflight_exemption_are_independent() {
    for exempt in [false, true] {
        let jwt = if exempt {
            gate().exempt_cors_preflight()
        } else {
            gate()
        };
        let csrf = CsrfGate::builder().exempt_path("/todos").build().unwrap();
        let s = Server::new().gate(csrf).gate(jwt).handler(cors_routes());
        assert_status(&send(&s, "PUT /todos", &[APP]).await, 401);
        assert_status(&send(&s, "OPTIONS /todos", &["X: y"]).await, 401);
        let want = if exempt { 204 } else { 401 };
        assert_status(&send(&s, "OPTIONS /todos", &[APP, PUT]).await, want);
    }
}

/// 2 つのゲートが両方免除しても衝突しない。片方だけなら残りのゲートが 401 にする。
#[tokio::test]
async fn every_gate_must_opt_in() {
    let both = Server::new()
        .gate(gate().exempt_cors_preflight())
        .gate(gate().exempt_cors_preflight())
        .handler(cors_routes());
    assert_status(&send(&both, "OPTIONS /todos", &[APP, PUT]).await, 204);
    let one = Server::new()
        .gate(gate().exempt_cors_preflight())
        .gate(gate())
        .handler(cors_routes());
    assert_status(&send(&one, "OPTIONS /todos", &[APP, PUT]).await, 401);
}

#[cfg(feature = "dpop")]
#[tokio::test]
async fn dpop_gate_exempts_preflight_but_not_requests_with_proofs() {
    use fandhe_backend_plugin_jwt::dpop::{DpopConfig, DpopMode, PublicOrigin};
    let policy = JwtPolicy::new(
        Issuer::new("https://issuer.example").unwrap(),
        Audiences::single("api").unwrap(),
        AllowedAlgorithms::only(Algorithm::Es256),
        TokenType::AccessToken,
    );
    let dpop = DpopConfig::new(
        DpopMode::Required,
        PublicOrigin::new("https://api.example").unwrap(),
        AllowedAlgorithms::only(Algorithm::Es256),
    );
    let auth =
        JwtAuthenticator::<NoExtraClaims>::builder(SharedKeySet::new(KeySet::empty()), policy)
            .dpop(dpop)
            .build();
    let s = Server::new()
        .gate(JwtGate::new(auth).exempt_cors_preflight())
        .handler(cors_routes());
    let want = "Access-Control-Request-Headers: authorization, dpop";
    assert_status(&send(&s, "OPTIONS /todos", &[APP, PUT, want]).await, 204);
    for extra in ["DPoP: x", "Authorization: DPoP x"] {
        let r = send(&s, "OPTIONS /todos", &[APP, PUT, extra]).await;
        assert_status(&r, 401);
        assert!(r.contains("WWW-Authenticate: DPoP"), "{r}");
    }
    assert_status(&send(&s, "PUT /todos", &[APP]).await, 401);
}

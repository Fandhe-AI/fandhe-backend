//! 認証を免除されたプリフライト（`CorsPreflight` 付き）を `Router` が `options_fallback`
//! 以外の利用者ハンドラへ渡さないことのテスト。

use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{FallbackPolicy, Router};

fn preflight(target: &str, marked: bool) -> RequestHead {
    let raw = format!(
        "OPTIONS {target} HTTP/1.1\r\nOrigin: https://app.example\r\nAccess-Control-Request-Method: PUT\r\n\r\n"
    );
    let ParseOutcome::Complete { mut head, .. } = parse_request_head(raw.as_bytes()).unwrap()
    else {
        panic!("incomplete")
    };
    if marked {
        let p = CorsPreflight::detect(&head).unwrap();
        head.extensions_mut().insert(p).unwrap();
    }
    head
}

fn user() -> Response {
    Response::new(200, b"user".to_vec())
}

fn router() -> Router {
    Router::new()
        .route("PUT", "/a", |_h, _b| user())
        .route("OPTIONS", "/a", |_h, _b| user())
        .route_param("PUT", "/p/{id}", |_h, _p, _b| user())
        .unwrap()
        .route_param("OPTIONS", "/p/{id}", |_h, _p, _b| user())
        .unwrap()
        .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_h, _b| user())
}

#[tokio::test]
async fn unmarked_requests_keep_existing_precedence() {
    for target in ["/a", "/p/1", "/missing"] {
        let res = router().dispatch(&preflight(target, false), &[]).await;
        assert_eq!(
            (res.status, res.body.as_slice()),
            (200, &b"user"[..]),
            "{target}"
        );
    }
}

#[tokio::test]
async fn marked_requests_never_reach_user_handlers_without_options_fallback() {
    for (target, status) in [("/a", 403), ("/p/1", 403), ("/missing", 404)] {
        let res = router().dispatch(&preflight(target, true), &[]).await;
        assert_eq!(res.status, status, "{target}");
        assert!(res.body.is_empty(), "{target}");
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Allow"), "{text}");
    }
}

#[tokio::test]
async fn marked_requests_go_to_options_fallback_with_registered_methods() {
    let router =
        router().options_fallback(|_h, allow, _b| Response::empty(204).with_allow(allow.clone()));
    for (target, status) in [("/a", 204), ("/p/1", 204), ("/missing", 404)] {
        let res = router.dispatch(&preflight(target, true), &[]).await;
        assert_eq!(res.status, status, "{target}");
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert_eq!(
            text.contains("Allow: OPTIONS, PUT\r\n"),
            status == 204,
            "{text}"
        );
    }
}

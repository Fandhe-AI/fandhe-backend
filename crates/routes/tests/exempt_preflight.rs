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

/// 直列化した応答全体を期待値と比べる（ステータス・全ヘッダ・本文）。
fn assert_wire(res: &Response, want: &str, target: &str) {
    let text = String::from_utf8(res.serialize(true)).unwrap();
    assert_eq!(text, want, "{target}");
}

const FORBIDDEN: &str = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";

#[tokio::test]
async fn unmarked_requests_keep_existing_precedence() {
    for target in ["/a", "/p/1", "/missing"] {
        let res = router().dispatch(&preflight(target, false), &[]).await;
        let want = "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nuser";
        assert_wire(&res, want, target);
    }
}

#[tokio::test]
async fn marked_requests_never_reach_user_handlers_without_options_fallback() {
    for (target, want) in [
        ("/a", FORBIDDEN),
        ("/p/1", FORBIDDEN),
        ("/missing", NOT_FOUND),
    ] {
        let res = router().dispatch(&preflight(target, true), &[]).await;
        assert_wire(&res, want, target);
    }
}

#[tokio::test]
async fn marked_requests_go_to_options_fallback_with_registered_methods() {
    let router =
        router().options_fallback(|_h, allow, _b| Response::empty(204).with_allow(allow.clone()));
    let allowed = "HTTP/1.1 204 No Content\r\nAllow: OPTIONS, PUT\r\nContent-Length: 0\r\n\r\n";
    for (target, want) in [("/a", allowed), ("/p/1", allowed), ("/missing", NOT_FOUND)] {
        let res = router.dispatch(&preflight(target, true), &[]).await;
        assert_wire(&res, want, target);
    }
}

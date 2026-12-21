//! 静的ルート登録時の path 検査（`try_route` / `try_route_async` / `route` / `route_async`）の
//! 統合テスト。

use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{RoutePathError, Router};

fn head(method: &str, target: &str) -> RequestHead {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
    match parse_request_head(raw.as_bytes()).expect("parse should succeed") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => panic!("expected Complete"),
    }
}

/// `Router` は `Debug` を持たないため `unwrap_err` の代わりに取り出す。
fn err_of(result: Result<Router, RoutePathError>) -> RoutePathError {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn ok_handler(_h: &RequestHead, _b: &[u8]) -> Response {
    Response::empty(200)
}

#[test]
fn try_route_rejects_invalid_paths() {
    let cases = [
        ("", RoutePathError::MissingLeadingSlash),
        ("health", RoutePathError::MissingLeadingSlash),
        ("/users/{id}", RoutePathError::PatternSyntax),
        ("/a/}", RoutePathError::PatternSyntax),
        ("/a?x=1", RoutePathError::QueryOrFragment),
        ("/a#frag", RoutePathError::QueryOrFragment),
        // 検査の順番は先頭 `/` → 波括弧 → `?` / `#`。
        ("{x}?", RoutePathError::MissingLeadingSlash),
        ("/{x}?", RoutePathError::PatternSyntax),
    ];
    for (path, expected) in cases {
        assert_eq!(
            err_of(Router::new().try_route("GET", path, ok_handler)),
            expected,
            "path = {path:?}"
        );
    }
}

#[tokio::test]
async fn try_route_accepts_reachable_paths() {
    // 空セグメント・末尾 `/`・asterisk-form は従来どおり登録できる。
    let router = Router::new()
        .try_route("GET", "/", ok_handler)
        .ok()
        .unwrap()
        .try_route("GET", "/a//b", ok_handler)
        .ok()
        .unwrap()
        .try_route("GET", "/dir/", ok_handler)
        .ok()
        .unwrap()
        .try_route("OPTIONS", "*", ok_handler)
        .ok()
        .unwrap();
    for (method, target) in [
        ("GET", "/"),
        ("GET", "/a//b"),
        ("GET", "/dir/"),
        ("OPTIONS", "*"),
    ] {
        assert_eq!(
            router.dispatch(&head(method, target), &[]).await.status,
            200,
            "{method} {target}"
        );
    }
}

#[tokio::test]
async fn try_route_async_validates_and_registers() {
    let err =
        Router::new().try_route_async("GET", "/a/{id}", |_h, _b| async { Response::empty(200) });
    assert_eq!(err_of(err), RoutePathError::PatternSyntax);

    let router = Router::new()
        .try_route_async("GET", "/slow", |_h, _b| async { Response::empty(201) })
        .ok()
        .unwrap();
    assert_eq!(
        router.dispatch(&head("GET", "/slow"), &[]).await.status,
        201
    );
}

#[test]
fn route_error_display_guides_to_route_param() {
    let msg = RoutePathError::PatternSyntax.to_string();
    assert!(msg.contains("route_param"), "{msg}");
}

#[cfg(debug_assertions)]
mod debug_panics {
    use super::*;

    #[test]
    #[should_panic(expected = "try_route")]
    fn route_panics_on_missing_leading_slash() {
        let _ = Router::new().route("GET", "health", ok_handler);
    }

    #[test]
    #[should_panic(expected = "route_param")]
    fn route_panics_on_braces() {
        let _ = Router::new().route("GET", "/users/{id}", ok_handler);
    }

    #[test]
    #[should_panic(expected = "try_route")]
    fn route_panics_on_query() {
        let _ = Router::new().route("GET", "/a?b", ok_handler);
    }

    #[test]
    #[should_panic(expected = "try_route")]
    fn route_async_panics_on_invalid_path() {
        let _ = Router::new().route_async("GET", "/a#b", |_h, _b| async { Response::empty(200) });
    }
}

#[cfg(not(debug_assertions))]
#[tokio::test]
async fn route_registers_literally_without_validation_in_release() {
    let router = Router::new().route("GET", "/users/{id}", ok_handler);
    assert_eq!(
        router
            .dispatch(&head("GET", "/users/{id}"), &[])
            .await
            .status,
        200
    );
}

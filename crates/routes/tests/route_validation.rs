//! 静的ルート登録時の path 検査（`try_route` / `try_route_async` / `try_route_streaming_erased` / `route` / `route_async`）の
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

/// ステータスに加え、ボディが空・`Content-Type` なし・`Content-Length: 0` で送られることを確かめる。
fn assert_empty_200(res: &Response, ctx: &str) {
    assert_eq!(res.status, 200, "{ctx}");
    assert!(res.body.is_empty(), "{ctx}");
    assert_eq!(res.header("content-type"), None, "{ctx}");
    let wire = String::from_utf8(res.serialize(true)).unwrap();
    assert!(wire.contains("Content-Length: 0\r\n"), "{ctx}: {wire}");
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
    // 空セグメント・末尾 `/`・asterisk-form は登録できる。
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
        let res = router.dispatch(&head(method, target), &[]).await;
        assert_empty_200(&res, &format!("{method} {target}"));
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
    let res = router.dispatch(&head("GET", "/slow"), &[]).await;
    assert_eq!(res.status, 201);
    assert!(res.body.is_empty());
    assert_eq!(res.header("content-type"), None);
    let wire = String::from_utf8(res.serialize(true)).unwrap();
    assert!(wire.contains("Content-Length: 0\r\n"), "{wire}");
}

#[test]
fn route_error_display_guides_to_route_param() {
    let msg = RoutePathError::PatternSyntax.to_string();
    assert!(msg.contains("route_param"), "{msg}");
}

/// 不正な path でも `route` / `route_async` は panic せず（debug では警告のみ）、
/// リテラルとして登録する。
#[cfg(debug_assertions)]
mod debug_warning {
    use super::*;

    #[tokio::test]
    async fn route_does_not_panic_on_invalid_paths() {
        let router = Router::new()
            .route("GET", "health", |_h, _b| Response::new(200, b"a".to_vec()))
            .route("GET", "/users/{id}", |_h, _b| {
                Response::new(200, b"b".to_vec())
            })
            .route("GET", "/a?b", |_h, _b| Response::new(200, b"c".to_vec()))
            .route_async("GET", "/a#b", |_h, _b| async {
                Response::new(200, b"d".to_vec())
            });
        let res = router.dispatch(&head("GET", "/users/{id}"), &[]).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"b".to_vec());
        assert_eq!(res.header("content-type"), None);
        let wire = String::from_utf8(res.serialize(true)).unwrap();
        assert!(wire.contains("Content-Length: 1\r\n"), "{wire}");
    }
}

#[cfg(not(debug_assertions))]
#[tokio::test]
async fn route_registers_literally_without_validation_in_release() {
    let router = Router::new().route("GET", "/users/{id}", ok_handler);
    let res = router.dispatch(&head("GET", "/users/{id}"), &[]).await;
    assert_empty_200(&res, "GET /users/{id}");
}

fn streaming_stub() -> fandhe_backend_routes::StreamingRouteHandler {
    Box::new(|_h, _p, _b| Box::new(()))
}

#[test]
fn try_route_streaming_erased_rejects_invalid_paths() {
    let cases = [
        ("", RoutePathError::MissingLeadingSlash),
        ("health", RoutePathError::MissingLeadingSlash),
        ("/users/{id}", RoutePathError::PatternSyntax),
        ("/a/}", RoutePathError::PatternSyntax),
        ("/a?x=1", RoutePathError::QueryOrFragment),
        ("/a#frag", RoutePathError::QueryOrFragment),
        ("{x}?", RoutePathError::MissingLeadingSlash),
        ("/{x}?", RoutePathError::PatternSyntax),
    ];
    for (path, expected) in cases {
        let router = Router::new().try_route_streaming_erased("GET", path, streaming_stub());
        assert_eq!(err_of(router), expected, "path = {path:?}");
    }
}

#[test]
fn try_route_streaming_erased_accepts_reachable_paths() {
    let mut router = Router::new();
    for (method, path) in [
        ("GET", "/"),
        ("GET", "/a//b"),
        ("GET", "/dir/"),
        ("OPTIONS", "*"),
    ] {
        router = router
            .try_route_streaming_erased(method, path, streaming_stub())
            .ok()
            .unwrap();
    }
    for (method, target) in [
        ("GET", "/"),
        ("GET", "/a//b"),
        ("GET", "/dir/"),
        ("OPTIONS", "*"),
    ] {
        let payload = router
            .dispatch_streaming(&head(method, target), &[])
            .unwrap_or_else(|| panic!("{method} {target}"));
        assert!(payload.downcast::<()>().is_ok(), "{method} {target}");
    }
}

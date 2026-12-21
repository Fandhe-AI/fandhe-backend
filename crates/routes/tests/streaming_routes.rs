//! ストリーミングルート（`route_streaming_erased` / `route_param_streaming_erased` /
//! `dispatch_streaming`）が、通常のルートと同じ解決規則に従うことのテスト。
//! payload は `&'static str` や `String` で識別し、`downcast` で確かめる。

use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{
    PathParams, Router, RouterMergeError, StreamingPayload, StreamingRouteHandler,
};

fn head(method: &str, target: &str) -> RequestHead {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
    match parse_request_head(raw.as_bytes()).expect("valid request") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("complete request"),
    }
}

fn tag(name: &'static str) -> StreamingRouteHandler {
    Box::new(move |_h, _p, _b| Box::new(name))
}

fn stream_tag(router: &Router, method: &str, target: &str) -> Option<&'static str> {
    router
        .dispatch_streaming(&head(method, target), &[])
        .map(|p| *p.downcast::<&'static str>().expect("payload is &str"))
}

fn run(router: &Router, method: &str, target: &str) -> Response {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(router.dispatch(&head(method, target), &[]))
}

fn wire(res: &Response) -> String {
    String::from_utf8(res.serialize(false)).unwrap()
}

fn ok() -> Response {
    Response::new(200, b"buffered".to_vec())
}

#[test]
fn static_streaming_route_is_dispatched_and_buffered_dispatch_returns_500() {
    let router = Router::new().route_streaming_erased("GET", "/events", tag("sse"));
    assert_eq!(stream_tag(&router, "GET", "/events"), Some("sse"));
    assert_eq!(run(&router, "GET", "/events").status, 500);
}

#[test]
fn param_streaming_route_binds_named_and_wildcard() {
    let to_string: fn(&PathParams<'_>, &str) -> String =
        |p, k| p.get(k).unwrap_or("<none>").to_owned();
    let router = Router::new()
        .route_param_streaming_erased(
            "GET",
            "/logs/{id}",
            Box::new(move |_h, p, _b| -> StreamingPayload { Box::new(to_string(p, "id")) }),
        )
        .unwrap()
        .route_param_streaming_erased(
            "GET",
            "/files/{*rest}",
            Box::new(move |_h, p, _b| -> StreamingPayload { Box::new(to_string(p, "rest")) }),
        )
        .unwrap();
    let get = |t: &str| -> String {
        *router
            .dispatch_streaming(&head("GET", t), &[])
            .unwrap()
            .downcast::<String>()
            .unwrap()
    };
    assert_eq!(get("/logs/7"), "7");
    assert_eq!(get("/files/a/b/c.txt"), "a/b/c.txt");
    assert!(
        router
            .dispatch_streaming(&head("GET", "/logs"), &[])
            .is_none()
    );
}

#[test]
fn streaming_handler_receives_body() {
    let router = Router::new().route_streaming_erased(
        "POST",
        "/up",
        Box::new(|_h, _p, b| Box::new(b.len())),
    );
    let h = head("POST", "/up");
    let n = router.dispatch_streaming(&h, b"abcd").unwrap();
    assert_eq!(*n.downcast::<usize>().unwrap(), 4);
}

#[test]
fn static_buffered_beats_param_streaming_on_same_path() {
    let router = Router::new()
        .route("GET", "/a/x", |_h, _b| ok())
        .route_param_streaming_erased("GET", "/a/{id}", tag("param"))
        .unwrap();
    assert_eq!(stream_tag(&router, "GET", "/a/x"), None);
    assert_eq!(run(&router, "GET", "/a/x").status, 200);
    assert_eq!(stream_tag(&router, "GET", "/a/y"), Some("param"));
}

#[test]
fn static_streaming_beats_param_buffered() {
    let router = Router::new()
        .route_streaming_erased("GET", "/a/x", tag("static"))
        .route_param("GET", "/a/{id}", |_h, _p, _b| ok())
        .unwrap();
    assert_eq!(stream_tag(&router, "GET", "/a/x"), Some("static"));
    assert_eq!(stream_tag(&router, "GET", "/a/y"), None);
    assert_eq!(run(&router, "GET", "/a/y").status, 200);
}

#[test]
fn param_routes_resolve_by_registration_order_across_kinds() {
    let streaming_first = Router::new()
        .route_param_streaming_erased("GET", "/p/{a}", tag("stream"))
        .unwrap()
        .route_param("GET", "/p/{b}", |_h, _p, _b| ok())
        .unwrap();
    assert_eq!(stream_tag(&streaming_first, "GET", "/p/1"), Some("stream"));

    let buffered_first = Router::new()
        .route_param("GET", "/p/{b}", |_h, _p, _b| ok())
        .unwrap()
        .route_param_streaming_erased("GET", "/p/{a}", tag("stream"))
        .unwrap();
    assert_eq!(stream_tag(&buffered_first, "GET", "/p/1"), None);
    assert_eq!(run(&buffered_first, "GET", "/p/1").status, 200);
}

#[test]
fn explicit_buffered_head_beats_get_streaming() {
    let router = Router::new()
        .route_streaming_erased("GET", "/s", tag("get"))
        .route("HEAD", "/s", |_h, _b| ok());
    assert_eq!(stream_tag(&router, "HEAD", "/s"), None);
    assert_eq!(run(&router, "HEAD", "/s").status, 200);
}

#[test]
fn head_falls_back_to_get_streaming_static_and_param() {
    let router = Router::new()
        .route_streaming_erased("GET", "/s", tag("static"))
        .route_param_streaming_erased("GET", "/p/{id}", tag("param"))
        .unwrap();
    assert_eq!(stream_tag(&router, "HEAD", "/s"), Some("static"));
    assert_eq!(stream_tag(&router, "HEAD", "/p/1"), Some("param"));
}

#[test]
fn method_mismatch_405_allow_includes_streaming_methods() {
    let router = Router::new()
        .route_streaming_erased("GET", "/s", tag("s"))
        .route_param_streaming_erased("PUT", "/s/{id}", tag("p"))
        .unwrap();
    assert_eq!(stream_tag(&router, "DELETE", "/s"), None);
    let res = run(&router, "DELETE", "/s");
    assert_eq!(res.status, 405);
    assert!(
        wire(&res).contains("Allow: GET, HEAD\r\n"),
        "{}",
        wire(&res)
    );
    let res = run(&router, "DELETE", "/s/1");
    assert_eq!(res.status, 405);
    assert!(wire(&res).contains("Allow: PUT\r\n"), "{}", wire(&res));
}

#[test]
fn options_fallback_receives_streaming_methods() {
    let router = Router::new()
        .route_streaming_erased("GET", "/s", tag("s"))
        .options_fallback(|_h, allow, _b| Response::empty(204).with_allow(allow.clone()));
    assert_eq!(stream_tag(&router, "OPTIONS", "/s"), None);
    let res = run(&router, "OPTIONS", "/s");
    assert_eq!(res.status, 204);
    assert!(
        wire(&res).contains("Allow: GET, HEAD\r\n"),
        "{}",
        wire(&res)
    );
}

#[test]
fn unmatched_returns_none_and_404_or_fallback() {
    let router = Router::new().route_streaming_erased("GET", "/s", tag("s"));
    assert_eq!(stream_tag(&router, "GET", "/missing"), None);
    assert_eq!(run(&router, "GET", "/missing").status, 404);
    let with_fb = Router::new()
        .route_streaming_erased("GET", "/s", tag("s"))
        .fallback(|_h, _b| Response::new(200, b"fb".to_vec()));
    assert_eq!(stream_tag(&with_fb, "GET", "/missing"), None);
    assert_eq!(run(&with_fb, "GET", "/missing").body, b"fb".to_vec());
}

#[test]
fn preflight_marked_request_never_reaches_streaming_handler() {
    let router = Router::new()
        .route_streaming_erased("OPTIONS", "/s", tag("s"))
        .route_param_streaming_erased("OPTIONS", "/p/{id}", tag("p"))
        .unwrap();
    for target in ["/s", "/p/1"] {
        let raw = format!(
            "OPTIONS {target} HTTP/1.1\r\nHost: h\r\nOrigin: https://a.example\r\nAccess-Control-Request-Method: PUT\r\n\r\n"
        );
        let ParseOutcome::Complete { mut head, .. } = parse_request_head(raw.as_bytes()).unwrap()
        else {
            panic!("incomplete")
        };
        let mark = CorsPreflight::detect(&head).unwrap();
        head.extensions_mut().insert(mark).unwrap();
        assert!(router.dispatch_streaming(&head, &[]).is_none(), "{target}");
    }
}

#[test]
fn merge_detects_duplicates_across_kinds() {
    let a = Router::new().route("GET", "/s", |_h, _b| ok());
    let b = Router::new().route_streaming_erased("GET", "/s", tag("s"));
    assert!(matches!(
        a.merge(b),
        Err(RouterMergeError::DuplicateRoute { .. })
    ));

    let a = Router::new()
        .route_param("GET", "/p/{id}", |_h, _p, _b| ok())
        .unwrap();
    let b = Router::new()
        .route_param_streaming_erased("GET", "/p/{x}", tag("p"))
        .unwrap();
    assert!(matches!(
        a.merge(b),
        Err(RouterMergeError::DuplicateParamRoute { .. })
    ));
}

#[test]
fn merge_keeps_streaming_routes_from_either_side() {
    let plain = Router::new().route("GET", "/a", |_h, _b| ok());
    let streaming = Router::new().route_streaming_erased("GET", "/s", tag("s"));
    let left = plain.merge(streaming).unwrap();
    assert_eq!(stream_tag(&left, "GET", "/s"), Some("s"));

    let streaming = Router::new().route_streaming_erased("GET", "/s", tag("s"));
    let plain = Router::new().route("GET", "/a", |_h, _b| ok());
    let right = streaming.merge(plain).unwrap();
    assert_eq!(stream_tag(&right, "GET", "/s"), Some("s"));
    assert_eq!(run(&right, "GET", "/a").status, 200);
}

#[test]
fn re_registering_with_other_kind_is_last_wins() {
    let to_buffered = Router::new()
        .route_streaming_erased("GET", "/s", tag("s"))
        .route("GET", "/s", |_h, _b| ok());
    assert_eq!(stream_tag(&to_buffered, "GET", "/s"), None);
    assert_eq!(run(&to_buffered, "GET", "/s").status, 200);

    let to_streaming = Router::new()
        .route("GET", "/s", |_h, _b| ok())
        .route_streaming_erased("GET", "/s", tag("s"));
    assert_eq!(stream_tag(&to_streaming, "GET", "/s"), Some("s"));
}

#[test]
fn invalid_pattern_is_rejected() {
    let err = Router::new().route_param_streaming_erased("GET", "/p/{a-b}", tag("p"));
    assert!(err.is_err());
}

#[test]
fn router_without_streaming_routes_returns_none() {
    let router = Router::new().route("GET", "/a", |_h, _b| ok());
    assert!(router.dispatch_streaming(&head("GET", "/a"), &[]).is_none());
}

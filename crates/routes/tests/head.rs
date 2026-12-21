//! `HEAD` を `GET` のルートへ委譲する解決順と `Allow` の統合テスト（RFC 9110 9.3.2）。
//!
//! 本文を落とすのは送信側（`crates/core`）なので、ここでは `GET` と同じ本文が返る。

use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{FallbackPolicy, Router};

fn parse(raw: &str) -> RequestHead {
    match parse_request_head(raw.as_bytes()).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => panic!("incomplete"),
    }
}

/// `label` と、ハンドラが見た method を本文に入れて返す。
fn tag(label: &str, head: &RequestHead) -> Response {
    let body = format!("{label}:{}", head.method());
    Response::new(200, body.into_bytes()).with_content_type("text/plain")
}

/// `tag` の応答の直列化結果。
fn tagged(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";

fn not_allowed(allow: &str) -> String {
    format!("HTTP/1.1 405 Method Not Allowed\r\nAllow: {allow}\r\nContent-Length: 0\r\n\r\n")
}

/// 応答全体（ステータス・全ヘッダ・本文）を期待値と比べる。
async fn assert_wire(router: &Router, method: &str, path: &str, want: &str) {
    let head = parse(&format!("{method} {path} HTTP/1.1\r\nHost: h\r\n\r\n"));
    let res = router.dispatch(&head, &[]).await;
    let got = String::from_utf8(res.serialize(true)).unwrap();
    assert_eq!(got, want, "{method} {path}");
}

#[tokio::test]
async fn head_uses_the_get_route_and_keeps_its_method() {
    let router = Router::new()
        .route("GET", "/s", |h, _b| tag("static", h))
        .route_async("GET", "/async", |h, _b| {
            let res = tag("async", h);
            async move { res }
        })
        .route("GET", "/p/fixed", |h, _b| tag("fixed", h))
        .route_param("GET", "/p/{id}", |h, p, _b| {
            tag(&format!("param-{}", p.get("id").unwrap()), h)
        })
        .unwrap()
        .route_param("GET", "/p/{*rest}", |h, p, _b| {
            tag(&format!("rest-{}", p.get("rest").unwrap()), h)
        })
        .unwrap();
    for (path, label) in [
        ("/s", "static"),
        ("/s?q=1", "static"),
        ("/async", "async"),
        ("/p/fixed", "fixed"),
        ("/p/1", "param-1"),
        ("/p/1/2", "rest-1/2"),
    ] {
        for method in ["HEAD", "GET"] {
            let want = tagged(&format!("{label}:{method}"));
            assert_wire(&router, method, path, &want).await;
        }
    }
    for path in ["/missing", "/p/..", "*"] {
        assert_wire(&router, "HEAD", path, NOT_FOUND).await;
    }
    // method は大文字小文字を区別する。
    assert_wire(&router, "head", "/s", &not_allowed("GET, HEAD")).await;
}

#[tokio::test]
async fn explicit_head_routes_win_over_every_get_route() {
    let router = Router::new()
        .route("GET", "/s", |h, _b| tag("get", h))
        .route("HEAD", "/s", |h, _b| tag("head", h))
        // パラメータの HEAD は、静的な GET と先に登録したパラメータの GET に勝つ。
        .route("GET", "/p/fixed", |h, _b| tag("get-fixed", h))
        .route_param("GET", "/p/{id}", |h, _p, _b| tag("get-param", h))
        .unwrap()
        .route_param("HEAD", "/p/{*rest}", |h, _p, _b| tag("head-rest", h))
        .unwrap();
    for (method, path, body) in [
        ("HEAD", "/s", "head:HEAD"),
        ("GET", "/s", "get:GET"),
        ("HEAD", "/p/fixed", "head-rest:HEAD"),
        ("GET", "/p/fixed", "get-fixed:GET"),
        ("HEAD", "/p/1", "head-rest:HEAD"),
        ("GET", "/p/1", "get-param:GET"),
    ] {
        assert_wire(&router, method, path, &tagged(body)).await;
    }
}

#[tokio::test]
async fn allow_lists_head_once_only_where_get_exists() {
    let router = Router::new()
        .route("GET", "/get", |h, _b| tag("x", h))
        .route("GET", "/both", |h, _b| tag("x", h))
        .route("HEAD", "/both", |h, _b| tag("x", h))
        .route("POST", "/post", |h, _b| tag("x", h))
        .route("get", "/lower", |h, _b| tag("x", h))
        .route("POST", "/mixed/1", |h, _b| tag("x", h))
        .route_param("GET", "/mixed/{id}", |h, _p, _b| tag("x", h))
        .unwrap();
    for (path, allow) in [
        ("/get", "GET, HEAD"),
        ("/both", "GET, HEAD"),
        ("/post", "POST"),
        ("/lower", "get"),
        ("/mixed/1", "GET, HEAD, POST"),
        ("/mixed/2", "GET, HEAD"),
    ] {
        assert_wire(&router, "DELETE", path, &not_allowed(allow)).await;
    }
    // GET も HEAD も無いパスへの HEAD は 405 のまま。
    assert_wire(&router, "HEAD", "/post", &not_allowed("POST")).await;
    assert_wire(&router, "HEAD", "/lower", &not_allowed("get")).await;

    let router =
        router.options_fallback(|_h, allow, _b| Response::empty(204).with_allow(allow.clone()));
    let want = "HTTP/1.1 204 No Content\r\nAllow: GET, HEAD, POST\r\n\r\n";
    assert_wire(&router, "OPTIONS", "/mixed/1", want).await;
}

#[tokio::test]
async fn fallback_policies_only_see_head_without_a_get_route() {
    for policy in [
        FallbackPolicy::NotFoundOnly,
        FallbackPolicy::IncludeMethodNotAllowed,
    ] {
        let router = Router::new()
            .route("GET", "/get", |h, _b| tag("get", h))
            .route_param("GET", "/p/{id}", |h, _p, _b| tag("param", h))
            .unwrap()
            .route("POST", "/post", |h, _b| tag("post", h))
            .fallback_with(policy, |h, _b| tag("fallback", h));
        assert_wire(&router, "HEAD", "/get", &tagged("get:HEAD")).await;
        assert_wire(&router, "HEAD", "/p/1", &tagged("param:HEAD")).await;
        assert_wire(&router, "HEAD", "/missing", &tagged("fallback:HEAD")).await;
        let post = match policy {
            FallbackPolicy::NotFoundOnly => not_allowed("POST"),
            FallbackPolicy::IncludeMethodNotAllowed => tagged("fallback:HEAD"),
        };
        assert_wire(&router, "HEAD", "/post", &post).await;
    }
}

/// 片方に `GET`、他方に `HEAD` を登録しても衝突せず、明示登録の `HEAD` が勝つ。
#[tokio::test]
async fn merged_routers_resolve_head_in_the_same_order() {
    let gets = Router::new()
        .route("GET", "/a", |h, _b| tag("get-a", h))
        .route("GET", "/b", |h, _b| tag("get-b", h))
        .route_param("GET", "/p/{id}", |h, _p, _b| tag("get-p", h))
        .unwrap()
        .route_param("GET", "/q/{id}", |h, _p, _b| tag("get-q", h))
        .unwrap();
    let heads = Router::new()
        .route("HEAD", "/a", |h, _b| tag("head-a", h))
        .route("POST", "/b", |h, _b| tag("post-b", h))
        .route_param("HEAD", "/p/{name}", |h, _p, _b| tag("head-p", h))
        .unwrap();
    let router = gets.merge(heads).unwrap();
    for (path, body) in [
        ("/a", "head-a:HEAD"),
        ("/b", "get-b:HEAD"),
        ("/p/1", "head-p:HEAD"),
        ("/q/1", "get-q:HEAD"),
    ] {
        assert_wire(&router, "HEAD", path, &tagged(body)).await;
    }
    assert_wire(&router, "DELETE", "/a", &not_allowed("GET, HEAD")).await;
    assert_wire(&router, "DELETE", "/b", &not_allowed("GET, HEAD, POST")).await;
}

/// 免除の印がある要求は、method が何であっても `GET` のハンドラと `fallback` に届かない。
#[tokio::test]
async fn exempt_requests_never_reach_the_get_route() {
    let router = || {
        Router::new()
            .route("GET", "/s", |h, _b| tag("user", h))
            .route_param("GET", "/p/{id}", |h, _p, _b| tag("user", h))
            .unwrap()
            .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |h, _b| {
                tag("user", h)
            })
    };
    let wired =
        router().options_fallback(|_h, allow, _b| Response::empty(204).with_allow(allow.clone()));
    let preflight = parse(
        "OPTIONS /s HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example\r\nAccess-Control-Request-Method: HEAD\r\n\r\n",
    );
    let forbidden = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
    let allowed = "HTTP/1.1 204 No Content\r\nAllow: GET, HEAD\r\n\r\n";
    for path in ["/s", "/p/1"] {
        for (router, method, want) in [
            (&router(), "OPTIONS", forbidden),
            (&router(), "HEAD", forbidden),
            (&wired, "OPTIONS", allowed),
            (&wired, "HEAD", forbidden),
        ] {
            let mut head = parse(&format!("{method} {path} HTTP/1.1\r\nHost: h\r\n\r\n"));
            let mark = CorsPreflight::detect(&preflight).unwrap();
            head.extensions_mut().insert(mark).unwrap();
            let res = router.dispatch(&head, &[]).await;
            let got = String::from_utf8(res.serialize(true)).unwrap();
            assert_eq!(got, want, "{method} {path}");
        }
    }
}

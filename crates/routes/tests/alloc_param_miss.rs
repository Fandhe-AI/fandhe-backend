//! 一致しないパラメータ付きルートの照合が、ヒープ確保を起こさないことを固定する常設テスト。
//!
//! 静的ルートだけのルータ A と、A に一致しないパラメータ付きルートを多数足したルータ B で、
//! 同じ要求の `dispatch` が起こす確保（回数・バイト数）が一致することを確かめる。
//! 束縛（`{name}` の値の保持）は、そのルートに一致すると決まった後にだけ行う契約である。
//! 測り方は `common` を参照。
mod common;

use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;
use std::task::{Context, Poll, Waker};

const MISS_ROUTES: usize = 40;

fn head(method: &str, target: &str) -> RequestHead {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
    match parse_request_head(raw.as_bytes()).expect("valid request") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("complete request"),
    }
}

fn static_router() -> Router {
    Router::new()
        .route("GET", "/health", |_h, _b| Response::empty(200))
        .route("GET", "/about", |_h, _b| Response::empty(200))
}

/// A に、一致しないパラメータ付きルートを足す。束縛が先に起きてから不一致になる形を含める。
fn router_with_misses(mut router: Router) -> Router {
    for n in 0..MISS_ROUTES {
        router = router
            .route_param("GET", format!("/a/{{x}}/zzz{n}"), |_h, _p, _b| {
                Response::empty(200)
            })
            .expect("pattern")
            .route_param("GET", format!("/c{n}/{{x}}"), |_h, _p, _b| {
                Response::empty(200)
            })
            .expect("pattern");
    }
    router
        .route_param("GET", "/a/{x}/{y}/{z}", |_h, _p, _b| Response::empty(200))
        .expect("pattern")
        .route_param("GET", "/w/{x}/{*rest}", |_h, _p, _b| Response::empty(200))
        .expect("pattern")
}

/// `dispatch` と返った future の完了までの確保（回数, バイト数）と、応答の status を返す。
fn dispatch_cost(router: &Router, head: &RequestHead) -> (usize, usize, u16) {
    let mut status = 0;
    let (count, bytes) = common::measure(|| {
        let mut fut = router.dispatch(head, &[]);
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(res) = fut.as_mut().poll(&mut cx) else {
            panic!("handler future must be ready");
        };
        status = res.status;
    });
    (count, bytes, status)
}

fn main() {
    common::run(
        "unmatched_param_routes_do_not_allocate_during_matching",
        unmatched_param_routes_do_not_allocate_during_matching,
    );
}

fn unmatched_param_routes_do_not_allocate_during_matching() {
    let a = static_router();
    let b = router_with_misses(static_router());

    // 一致しない要求（404）。`/a/{x}/zzz{n}` は束縛位置を過ぎてからリテラルで不一致になる。
    let miss_get = head("GET", "/a/1/b");
    let miss_head = head("HEAD", "/a/1/b");
    // `/w/{x}/{*rest}` は末尾 `..` で不一致、`/a/{x}/{y}/{z}` はセグメント数が違う。
    let miss_dotdot = head("GET", "/w/1/..");
    let miss_count = head("GET", "/a/1");

    for h in [&miss_get, &miss_head, &miss_dotdot, &miss_count] {
        let base = dispatch_cost(&a, h);
        let with_misses = dispatch_cost(&b, h);
        assert_eq!(base.2, 404, "{} {}", h.method(), h.path());
        assert_eq!(
            base,
            with_misses,
            "{} {}: 不一致ルートの件数で確保が増えてはならない",
            h.method(),
            h.path()
        );
    }

    // 一致する場合: 手前に不一致ルートが多数あっても、確保は一致するルートだけを
    // 登録した場合と同じ（束縛の `Vec` 1 回のみ）。
    let only_hit = Router::new()
        .route_param("GET", "/hit/{id}", |_h, _p, _b| Response::empty(200))
        .expect("pattern");
    let hit_after_misses = router_with_misses(Router::new())
        .route_param("GET", "/hit/{id}", |_h, _p, _b| Response::empty(200))
        .expect("pattern");
    let hit = head("GET", "/hit/42");
    let expected = dispatch_cost(&only_hit, &hit);
    let actual = dispatch_cost(&hit_after_misses, &hit);
    assert_eq!(expected.2, 200);
    assert_eq!(
        expected, actual,
        "一致するルートの前の不一致ルートが確保を増やしてはならない"
    );

    // 手前に同じ形で method の違うルートがある場合: 増える確保は method を控える `Vec` 1 回だけで、
    // 405 を返さない限り method の文字列は複製しない。
    let mut hit_after_same_shape = Router::new();
    for method in ["DELETE", "PATCH", "PUT"] {
        hit_after_same_shape = hit_after_same_shape
            .route_param(method, "/hit/{id}", |_h, _p, _b| Response::empty(204))
            .expect("pattern");
    }
    let hit_after_same_shape = hit_after_same_shape
        .route_param("GET", "/hit/{id}", |_h, _p, _b| Response::empty(200))
        .expect("pattern");
    let actual = dispatch_cost(&hit_after_same_shape, &hit);
    assert_eq!(actual.2, 200);
    assert_eq!(
        actual.0,
        expected.0 + 1,
        "一致するルートの前の同じ形のルートが method を複製してはならない"
    );
}

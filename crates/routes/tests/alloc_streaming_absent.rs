//! ストリーミングルートを使わない要求が、`dispatch_streaming` の確保も、`dispatch`・
//! `dispatch_with_streaming`（core の `Handler::respond` が通る経路）の確保の増加も起こさないことを
//! 固定する常設テスト。
//!
//! `#[global_allocator]` はプロセス全体で共有されるため、`#[test]` は 1 個だけ置く
//! （`alloc_param_miss.rs` と同じ方針）。計測専用の `stats_alloc`（dev-dependency）に委ね、
//! 本クレートに `unsafe` は持ち込まない。
use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{RouteDispatch, Router};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;
use std::task::{Context, Poll, Waker};

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

fn head(method: &str, target: &str) -> RequestHead {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
    match parse_request_head(raw.as_bytes()).expect("valid request") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("complete request"),
    }
}

fn plain() -> Router {
    Router::new()
        .route("GET", "/health", |_h, _b| Response::empty(200))
        .route_param("GET", "/u/{id}", |_h, _p, _b| Response::empty(200))
        .expect("pattern")
}

fn with_streaming() -> Router {
    plain()
        .route_streaming_erased("GET", "/events", Box::new(|_h, _p, _b| Box::new(1u8)))
        .route_param_streaming_erased("GET", "/s/{id}", Box::new(|_h, _p, _b| Box::new(1u8)))
        .expect("pattern")
}

fn count(f: impl FnOnce()) -> (usize, usize) {
    let region = Region::new(ALLOCATOR);
    f();
    let c = region.change();
    (c.allocations + c.reallocations, c.bytes_allocated)
}

fn dispatch_cost(router: &Router, head: &RequestHead) -> (usize, usize, u16) {
    let mut status = 0;
    let (n, bytes) = count(|| {
        let mut fut = router.dispatch(head, &[]);
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(res) = fut.as_mut().poll(&mut cx) else {
            panic!("handler future must be ready");
        };
        status = res.status;
    });
    (n, bytes, status)
}

/// `dispatch_with_streaming` が `Buffered` を返し、その future を完了させるまでの確保。
fn with_streaming_cost(router: &Router, head: &RequestHead) -> (usize, usize, u16) {
    let mut status = 0;
    let (n, bytes) = count(|| {
        let mut fut = match router.dispatch_with_streaming(head, &[]) {
            RouteDispatch::Buffered(fut) => fut,
            _ => panic!("non-streaming request must be buffered"),
        };
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(res) = fut.as_mut().poll(&mut cx) else {
            panic!("handler future must be ready");
        };
        status = res.status;
    });
    (n, bytes, status)
}

fn stream_cost(router: &Router, head: &RequestHead) -> (usize, usize) {
    count(|| {
        assert!(router.dispatch_streaming(head, &[]).is_none());
    })
}

#[test]
fn non_streaming_requests_pay_no_extra_allocation() {
    let a = plain();
    let b = with_streaming();
    let targets = [
        head("GET", "/health"),
        head("HEAD", "/health"),
        head("GET", "/u/42"),
        head("GET", "/missing"),
    ];
    // ウォームアップ（初回のみの遅延初期化を計測から外す）。
    for h in &targets {
        let _ = dispatch_cost(&a, h);
        let _ = dispatch_cost(&b, h);
        let _ = stream_cost(&a, h);
        let _ = stream_cost(&b, h);
        let _ = with_streaming_cost(&a, h);
        let _ = with_streaming_cost(&b, h);
    }
    for h in &targets {
        // ストリーミングルートが無い Router は照合も確保もしない。
        assert_eq!(stream_cost(&a, h), (0, 0), "{} {}", h.method(), h.path());
        // ある Router でも、通常ルート・未一致の要求は確保しない。
        assert_eq!(stream_cost(&b, h), (0, 0), "{} {}", h.method(), h.path());
        // `dispatch` の確保はストリーミングルートの有無で変わらない。
        assert_eq!(
            dispatch_cost(&a, h),
            dispatch_cost(&b, h),
            "{} {}",
            h.method(),
            h.path()
        );
        // `dispatch_with_streaming` の確保は、ストリーミングルートの有無によらず `dispatch` と同じ。
        let plain_dispatch = dispatch_cost(&a, h);
        assert_eq!(
            with_streaming_cost(&a, h),
            plain_dispatch,
            "{} {}",
            h.method(),
            h.path()
        );
        assert_eq!(
            with_streaming_cost(&b, h),
            plain_dispatch,
            "{} {}",
            h.method(),
            h.path()
        );
    }
}

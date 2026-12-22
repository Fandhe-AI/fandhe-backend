//! `parse_request_head` のリクエストあたりヒープアロケーション回数が、ヘッダ本数 N に
//! 依存しない定数個であることを固定する常設テスト。
//!
//! `RequestHead` はヘッド部を 1 個の所有バッファ（`Box<str>`）へコピーし、method / target /
//! 各ヘッダ名・値はそのバッファへの `Range<usize>` として保持する
//! （`docs/design/zero-copy-request-head.md` 案 B）。N=1 と N=30 で確保の回数が一致すること
//! （N 非依存）と、その回数が 2 回であることを確かめる。測り方は `common` を参照。
mod common;

use common::measure;
use fandhe_backend_http::request::parse_request_head;

/// `n` 本のヘッダを持つリクエストヘッドのバイト列を組み立てる。
fn build_request(n: usize) -> Vec<u8> {
    let mut buf = b"GET /path HTTP/1.1\r\nHost: h\r\n".to_vec();
    for i in 0..n {
        buf.extend_from_slice(format!("X-Header-{i}: value-{i}\r\n").as_bytes());
    }
    buf.extend_from_slice(b"\r\n");
    buf
}

/// `request` を 1 回パースするときの確保の回数を返す。
fn parse_allocations(request: &[u8]) -> usize {
    let (count, _) = measure(|| {
        let outcome = parse_request_head(request).expect("parse should succeed");
        std::hint::black_box(&outcome);
    });
    count
}

fn main() {
    common::run(
        "parse_request_head_alloc_count_is_independent_of_header_count",
        parse_request_head_alloc_count_is_independent_of_header_count,
    );
}

fn parse_request_head_alloc_count_is_independent_of_header_count() {
    let small = parse_allocations(&build_request(1));
    let large = parse_allocations(&build_request(30));

    assert_eq!(
        small, large,
        "alloc count must not depend on header count N (N=1: {small}, N=30: {large})"
    );

    // `RequestHead::buf`（`Box<str>`）と `headers`（事前確保した `Vec`）の 2 回だけ。
    assert_eq!(small, 2, "alloc count per request must be 2, got {small}");
}

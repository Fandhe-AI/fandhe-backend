//! `parse_request_head` がヘッダ本数の事前確保（`Vec::with_capacity`）を
//! `MAX_HEADER_COUNT` 以下に抑えることを固定する常設テスト。
//!
//! 事前確保に使う本数は、`MAX_HEADER_COUNT` の検査より前に、受け取ったヘッド部（最大 16 KiB）の
//! `\r\n` を数えた値である。そのまま使うと、`TooManyHeaders` で拒否する要求にも上限を超える容量を
//! 確保してしまう。ヘッダ本数が上限を大きく超えても確保のバイト数が変わらないことを確かめる。
//! 測り方は `common` を参照。
mod common;

use common::min_allocations;
use fandhe_backend_http::request::{MAX_HEADER_COUNT, ParseError, parse_request_head};
use std::ops::Range;

/// `n` 本の最小ヘッダ（`A:1\r\n`、5 バイト）を持つリクエストヘッドのバイト列を組み立てる。
///
/// `n > MAX_HEADER_COUNT` なら `parse_request_head` は `TooManyHeaders` を返し、
/// `RequestHead::buf` を作らない。確保は `headers: Vec<_>` の 1 回だけになる。
fn build_request(n: usize) -> Vec<u8> {
    let mut buf = b"GET / HTTP/1.1\r\nHost: h\r\n".to_vec();
    for _ in 0..n {
        buf.extend_from_slice(b"A:1\r\n");
    }
    buf.extend_from_slice(b"\r\n");
    assert!(
        buf.len() < 16 * 1024,
        "test fixture must fit within MAX_HEADER_BYTES"
    );
    buf
}

/// `request` を `TooManyHeaders` で拒否するまでに確保するバイト数を返す。
fn rejected_bytes(request: &[u8]) -> usize {
    let (_, bytes) = min_allocations(|| {
        let outcome = parse_request_head(request);
        assert_eq!(outcome, Err(ParseError::TooManyHeaders));
        std::hint::black_box(&outcome);
    });
    bytes
}

#[test]
fn header_vec_capacity_is_clamped_to_max_header_count() {
    let just_over = MAX_HEADER_COUNT + 10;
    let far_over = just_over * 10;
    let small = rejected_bytes(&build_request(just_over));
    let large = rejected_bytes(&build_request(far_over));

    let max_expected = MAX_HEADER_COUNT * std::mem::size_of::<(Range<usize>, Range<usize>)>();
    assert!(
        small <= max_expected,
        "headers Vec allocation ({small} bytes, N={just_over}) exceeds \
         MAX_HEADER_COUNT-bounded capacity ({max_expected} bytes)"
    );
    assert_eq!(
        small, large,
        "headers Vec allocation bytes must not scale with header count N \
         (N={just_over}: {small} bytes, N={far_over}: {large} bytes)"
    );
}

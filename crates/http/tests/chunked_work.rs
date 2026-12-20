//! チャンク数の上限を `max_body_bytes` に合わせて増やしても、本文の上限 1 バイトあたりの
//! 確保の回数が増えないことを固定する。
//!
//! `#[global_allocator]` はプロセス全体で共有されるため、このファイルにはテストを 1 つだけ置く。

use fandhe_backend_http::chunked::{ChunkedDecoder, DecodeOutcome, max_chunk_count};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// 1 バイトのチャンクを上限の数だけ並べ、各行を行長の上限まで拡張で埋めた本文。
fn smallest_chunks_at_limit(max_body_bytes: u64) -> Vec<u8> {
    let count = usize::try_from(max_chunk_count(max_body_bytes)).unwrap();
    let mut line = b"1;".to_vec();
    line.resize(fandhe_backend_http::chunked::MAX_CHUNK_LINE_BYTES - 1, b'x');
    line.extend_from_slice(b"\r\nA\r\n");
    let mut raw = line.repeat(count);
    raw.extend_from_slice(b"0\r\n\r\n");
    raw
}

/// 復号 1 回の確保の回数。出力の確保を除くため、出力は先に確保しておく。
fn allocations(max_body_bytes: u64, raw: &[u8]) -> usize {
    let mut out = Vec::with_capacity(usize::try_from(max_chunk_count(max_body_bytes)).unwrap());
    let region = Region::new(ALLOCATOR);
    let mut decoder = ChunkedDecoder::with_max_body_bytes(max_body_bytes);
    let outcome = decoder.decode(raw, &mut out).unwrap();
    let change = region.change();
    assert_eq!(
        outcome,
        DecodeOutcome::Complete {
            consumed: raw.len()
        }
    );
    change.allocations + change.reallocations
}

#[test]
fn allocations_per_body_limit_byte_do_not_grow_with_the_limit() {
    let per_chunk: Vec<u64> = [1u64 << 20, 4 << 20, 16 << 20]
        .into_iter()
        .map(|max_body_bytes| {
            let raw = smallest_chunks_at_limit(max_body_bytes);
            let allocs = allocations(max_body_bytes, &raw) as u64;
            let count = max_chunk_count(max_body_bytes);
            // 行バッファの伸長は 1 行あたり高々 log2(MAX_CHUNK_LINE_BYTES) + 1 回。
            assert!(allocs <= 9 * count + 1, "{max_body_bytes}: {allocs}");
            allocs / count
        })
        .collect();
    // チャンク 1 つあたりの確保の回数は上限によらない。チャンク数は本文の上限に比例するので、
    // 本文の上限 1 バイトあたりの確保の回数も一定になる。
    assert!(per_chunk.windows(2).all(|w| w[0] == w[1]), "{per_chunk:?}");
}

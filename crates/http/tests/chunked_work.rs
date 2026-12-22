//! チャンク数の上限を本文の上限に合わせて明示的に上げても、本文の上限 1 バイトあたりの
//! 確保の回数が増えないことを固定する（`docs/design/chunked-limits.md`）。
//!
//! 確保の計数はプロセス全体で共有されるため、このファイルにはテストを 1 つだけ置く。試験の実行基盤の
//! 本体のスレッドの確保（数回・約 1 KB）は混ざり得るが、チャンク数で割って比べるので判定に響かない。

use fandhe_backend_http::chunked::{ChunkedDecoder, DecodeOutcome, MAX_CHUNK_LINE_BYTES};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// 1 バイトのチャンクを `count` 個並べ、各行を行長の上限まで拡張で埋めた本文。
fn smallest_chunks(count: u64) -> Vec<u8> {
    let mut line = b"1;".to_vec();
    line.resize(MAX_CHUNK_LINE_BYTES - 1, b'x');
    line.extend_from_slice(b"\r\nA\r\n");
    let mut raw = line.repeat(usize::try_from(count).unwrap());
    raw.extend_from_slice(b"0\r\n\r\n");
    raw
}

/// 本文の上限 `max_body_bytes`・チャンク数の上限 `count` で 1 回復号したときの確保の回数。
/// 出力の確保を除くため、出力は先に確保しておく。
fn allocations(max_body_bytes: u64, count: u64, raw: &[u8]) -> usize {
    let mut out = Vec::with_capacity(usize::try_from(count).unwrap());
    let region = Region::new(ALLOCATOR);
    let mut decoder = ChunkedDecoder::with_max_body_bytes(max_body_bytes).max_chunk_count(count);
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
            // 本文の上限 64 バイトあたり 1 つのチャンクまで上げ、上限ちょうどの数を送る。
            let count = max_body_bytes / 64;
            let allocs = allocations(max_body_bytes, count, &smallest_chunks(count)) as u64;
            // 行バッファの伸長は 1 行あたり高々 log2(MAX_CHUNK_LINE_BYTES) + 1 回。
            assert!(allocs <= 9 * count + 1, "{max_body_bytes}: {allocs}");
            allocs / count
        })
        .collect();
    // チャンク 1 つあたりの確保の回数は上限によらない。チャンク数を本文の上限に比例させれば、
    // 本文の上限 1 バイトあたりの確保の回数も一定になる。
    assert!(per_chunk.windows(2).all(|w| w[0] == w[1]), "{per_chunk:?}");
}

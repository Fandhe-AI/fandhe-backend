//! `parse_request_head` のリクエストあたりヒープアロケーション回数が、ヘッダ本数 N に
//! 依存しない定数個であることを固定する常設テスト。
//!
//! `RequestHead` はヘッド部を 1 個の所有バッファ（`Box<str>`）へコピーし、method / target /
//! 各ヘッダ名・値はそのバッファへの `Range<usize>` として保持する
//! （`docs/design/zero-copy-request-head.md` 案 B）。退行を防ぐため、カウンティング
//! `#[global_allocator]` を常設し、N=1 と N=30 で alloc 回数が一致すること（N 非依存）と
//! その回数が小さな定数であることを直接検証する。
//!
//! 本ファイル 1 個 = 1 テストに限定する。`#[global_allocator]` はプロセス全体で共有され、
//! cargo test のスレッド並列実行下では他テストの alloc が計測値に混入しうるが、integration
//! test は 1 ファイル = 1 バイナリのため、テストを 1 個だけ置くことで測定対象を隔離する。
//!
//! カウンティングアロケータは自前で書かず、計測専用 crate `stats_alloc`（dev-dependency）に
//! 委ねる。`GlobalAlloc` 実装は `stats_alloc` 内部に閉じ、本ファイルにも `crates/http` 本体
//! （unsafe 不使用方針、`docs/design/zero-copy-request-head.md` 6.3 節）にも unsafe を導入
//! しないため、workspace lint（`unsafe_code = "warn"`）を緩める必要がない。
use fandhe_backend_http::request::parse_request_head;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// `n` 本のヘッダを持つリクエストヘッドのバイト列を組み立てる。
fn build_request(n: usize) -> Vec<u8> {
    let mut buf = b"GET /path HTTP/1.1\r\nHost: h\r\n".to_vec();
    for i in 0..n {
        buf.extend_from_slice(format!("X-Header-{i}: value-{i}\r\n").as_bytes());
    }
    buf.extend_from_slice(b"\r\n");
    buf
}

/// `f` の実行前後の `allocations`（alloc/alloc_zeroed の呼び出し回数）差分を返す。
/// `realloc` はゼロ確保回避のため事前確保が効いていれば発生しない想定だが、
/// 発生した場合も別途 `reallocations` として計測できるよう `Region` の全量
/// スナップショットを経由する（本テストでは `allocations` のみを比較対象とする）。
fn alloc_delta<F: FnOnce()>(f: F) -> usize {
    let region = Region::new(ALLOCATOR);
    f();
    region.change().allocations
}

#[test]
fn parse_request_head_alloc_count_is_independent_of_header_count() {
    // ウォームアップ呼び出し: 初回のみ発生しうる遅延初期化コスト（アロケータ
    // 内部のスレッドローカルキャッシュ構築等）を計測対象から除外する。
    let warmup = build_request(1);
    let outcome = parse_request_head(&warmup).expect("warmup parse should succeed");
    drop(outcome);

    let small_request = build_request(1);
    let small_delta = alloc_delta(|| {
        let outcome = parse_request_head(&small_request).expect("parse should succeed");
        std::hint::black_box(&outcome);
    });

    let large_request = build_request(30);
    let large_delta = alloc_delta(|| {
        let outcome = parse_request_head(&large_request).expect("parse should succeed");
        std::hint::black_box(&outcome);
    });

    // N（ヘッダ本数）非依存性: N=1 と N=30 で alloc 回数が完全一致すること。
    // `RequestHead::buf`（`Box<str>` 1 回）+ `headers`（`Vec::with_capacity`
    // による事前確保 1 回）の定数 2 alloc/req 設計（イシュー #591）であれば、
    // ヘッダ本数が増えても再確保が発生しないため一致するはずである。
    assert_eq!(
        small_delta, large_delta,
        "alloc count must not depend on header count N (N=1: {small_delta}, N=30: {large_delta})"
    );

    // 小さな定数（設計文書 5.1 節の見込み値 2 に対し、実装差分の余地を見て
    // 上限 3 とする）であることも併せて固定する。
    assert!(
        small_delta <= 3,
        "alloc count per request should be a small constant, got {small_delta}"
    );
}

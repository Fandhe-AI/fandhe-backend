//! ヒープの確保を数える試験の実行と計数。`Cargo.toml` で `harness = false` にして使う。
//!
//! `stats_alloc` の計数はプロセス全体で共有される。標準の実行基盤（libtest）は、試験を別スレッドで
//! 動かしている間に本体のスレッドでも確保するので、計数に混ざる。ここでは `main` のスレッドから
//! 直接測る。標準ライブラリは自分ではスレッドを起こさず、OS が作るスレッドは Rust の
//! アロケータを通らないので、数えるのは測る処理の確保だけになり、1 回測った値を厳密に比べられる。
//!
//! `crates/http` と `crates/routes` の `tests/common/mod.rs` は同じ内容にする。変更するときは両方を揃える。

#![allow(missing_docs)]

use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// `f` を 1 回実行し、その間の確保の（回数, バイト数）を返す。回数は `realloc` を含む。
pub fn measure(f: impl FnOnce()) -> (usize, usize) {
    let region = Region::new(ALLOCATOR);
    f();
    let change = region.change();
    (
        change.allocations + change.reallocations,
        change.bytes_allocated,
    )
}

/// 試験 `name` を 1 個だけ持つ実行ファイルの `main`。失敗は panic（非 0 の終了コード）で伝える。
///
/// `cargo test` と cargo-nextest（<https://nexte.st/docs/design/custom-test-harnesses/>）が渡す引数に
/// 応える。対応しない引数は、試験を飛ばしたまま成功しないように panic にする。
pub fn run(name: &str, test: fn()) {
    let (mut list, mut exact, mut ignored) = (false, false, false);
    let mut filters = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let (key, value) = match arg.split_once('=') {
            Some((key, value)) if key.starts_with('-') => (key, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match (key, value) {
            ("--list", None) => list = true,
            ("--exact", None) => exact = true,
            ("--ignored", None) => ignored = true,
            // 出力を取り込まず、除外する試験も無いので、指定されても動作は変わらない。
            ("--nocapture" | "--no-capture" | "--show-output" | "--include-ignored", None) => {}
            ("--format", value) => {
                let value = value.or_else(|| args.next());
                assert_eq!(value.as_deref(), Some("terse"), "未対応の --format");
            }
            // 試験は 1 個なので、並列の数は値だけ確かめる。
            ("--test-threads", value) => {
                let threads = value.or_else(|| args.next()).and_then(|v| v.parse().ok());
                assert!(threads.is_some_and(|n: usize| n > 0), "不正な {arg}");
            }
            _ if arg.starts_with('-') => panic!("未対応の引数: {arg}"),
            _ => filters.push(arg),
        }
    }
    let matches = |f: &String| if exact { name == f } else { name.contains(f) };
    // 除外（`#[ignore]` 相当）の試験は無いので、`--ignored` には何も該当しない。
    if ignored || !(filters.is_empty() || filters.iter().any(matches)) {
        return;
    }
    if list {
        println!("{name}: test");
        return;
    }
    let known = measure(|| drop(std::hint::black_box(Vec::<u8>::with_capacity(64))));
    assert_eq!(known, (1, 64), "確保を数えられていない");
    test();
    println!("test {name} ... ok");
}

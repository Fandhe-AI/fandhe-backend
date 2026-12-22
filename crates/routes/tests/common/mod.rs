//! ヒープの確保を数える試験の実行と計数。`Cargo.toml` で `harness = false` にして使う。
//!
//! `stats_alloc` の計数はプロセス全体で共有される。標準の実行基盤（libtest）は、試験を別スレッドで
//! 動かしている間に本体のスレッドでも確保するので、計数に混ざる。ここでは `main` のスレッドから
//! 直接測る。標準ライブラリは自分ではスレッドを起こさず、OS が作るスレッドは Rust の
//! アロケータを通らないので、数えるのは測る処理の確保だけになり、値を厳密に比べられる。
//!
//! `crates/http` と `crates/routes` の `tests/common/mod.rs` は同じ内容にする。変更するときは両方を揃える。

#![allow(missing_docs)]

use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// 同じ処理を続けて測る回数。これより長い周期で起きる確保は見えないことがある。
const ROUNDS: usize = 10;

/// `f` を [`ROUNDS`] 回測り、1 回あたりの確保の（回数, バイト数）を返す。回数は `realloc` を含む。
///
/// 初回だけの確保や、何回かに 1 回の確保を見落とさないよう、1 回目を含むすべての回が同じ値で
/// なければ panic にする。戻り値を期待値と比べれば、すべての回を比べたことになる。
pub fn measure(mut f: impl FnMut()) -> (usize, usize) {
    let mut rounds = [(0, 0); ROUNDS];
    for round in &mut rounds {
        let region = Region::new(ALLOCATOR);
        f();
        let change = region.change();
        *round = (
            change.allocations + change.reallocations,
            change.bytes_allocated,
        );
    }
    assert!(
        rounds.iter().all(|round| *round == rounds[0]),
        "確保が回によって違う: {rounds:?}"
    );
    rounds[0]
}

/// `harness = false` が外れると、libtest は `main` を呼ばず、試験が 0 件のまま成功する。そのときだけ
/// 実行されて失敗する。
#[test]
fn requires_harness_false() {
    panic!("Cargo.toml の [[test]] に harness = false が必要");
}

/// 試験 `name` を 1 個だけ持つ実行ファイルの `main`。失敗は panic（非 0 の終了コード）で伝える。
///
/// `cargo test` と cargo-nextest（<https://nexte.st/docs/design/custom-test-harnesses/>）が渡す引数に
/// 応える。対応しない引数は、試験を飛ばしたまま成功しないように panic にする。
pub fn run(name: &str, test: fn()) {
    let (mut list, mut exact, mut ignored) = (false, false, false);
    let (mut filters, mut skips) = (Vec::new(), Vec::new());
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
            ("--skip", value) => skips.push(value.or_else(|| args.next()).expect("--skip の値")),
            // 出力の取り込みと除外する試験が無く、出力の形も 1 つなので、以下は動作を変えない。
            ("--nocapture" | "--no-capture" | "--show-output" | "--include-ignored", None) => {}
            ("-q" | "--quiet", None) => {}
            ("--color" | "--format", value) => {
                let value = value.or_else(|| args.next()).unwrap_or_default();
                let known: &[&str] = match key {
                    "--color" => &["auto", "always", "never"],
                    _ => &["pretty", "terse"],
                };
                assert!(known.contains(&value.as_str()), "未対応の {key}: {value}");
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
    let selected = filters.is_empty() || filters.iter().any(matches);
    if ignored || !selected || skips.iter().any(matches) {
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

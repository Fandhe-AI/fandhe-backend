//! ヒープの確保を数える試験に共通の測り方。
//!
//! `stats_alloc`（dev-dependency）の計数はプロセス全体で共有される。使う試験ファイルには
//! `#[test]` を 1 個だけ置き、ほかの試験の確保が並行して混ざらないようにする。それでも、試験の
//! 実行基盤（libtest）の本体のスレッドは、試験のスレッドを起こした後に管理用の確保を行うので、
//! 測定の区間に混ざることがある。そのため、くり返し測った最小値を使う。

#![allow(missing_docs)]

use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// くり返す回数。本体のスレッドの確保は数回（実測で 5 回）で終わり、1 件が回数・バイト数の
/// それぞれを増やすのは高々 1 つの区間なので、これより十分に多ければ混ざらない区間が必ず残る。
const ROUNDS: usize = 32;

/// `f` を [`ROUNDS`] 回測り、1 回あたりの確保の（回数, バイト数）の最小値を返す。
///
/// 混入は値を増やすだけで、`f` が毎回行う確保はすべての区間に現れるので、最小値は `f` 自身の
/// 確保になる。1 件の確保の回数とバイト数が別の区間に分かれて混ざることもあるので、最小値は
/// 別々に取る。回数は `realloc` を含む。`f` は毎回同じ処理をし、結果の破棄まで中で終えること。
pub fn min_allocations(mut f: impl FnMut()) -> (usize, usize) {
    let mut min = (usize::MAX, usize::MAX);
    for _ in 0..ROUNDS {
        let region = Region::new(ALLOCATOR);
        f();
        let change = region.change();
        min.0 = min.0.min(change.allocations + change.reallocations);
        min.1 = min.1.min(change.bytes_allocated);
    }
    min
}

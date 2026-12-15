//! グローバルアロケータ比較用の計測バイナリ（イシュー #1140）。
//!
//! `crates/core/examples/core-bench.rs`（build.rs が複製）をそのまま使い、`#[global_allocator]`
//! だけを feature で選ぶ。feature なしはシステムアロケータ（対照）。どれも `benches/refs` の
//! 独立 workspace に閉じ、公開クレートの依存グラフ・`Cargo.lock` には現れない。
//! 利用者向けの推奨は「自分のバイナリで同じ 1 行を書く」形で、`benches/reports/issue1140-allocator.md` に記す。
#![forbid(unsafe_code)]

#[cfg(all(feature = "mimalloc", feature = "jemalloc"))]
compile_error!("mimalloc と jemalloc は同時に有効にできない（対照は feature なし）");

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "jemalloc")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

include!(concat!(env!("OUT_DIR"), "/core_bench.rs"));

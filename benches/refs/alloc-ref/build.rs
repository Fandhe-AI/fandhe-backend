//! `crates/core/examples/core-bench.rs` を `OUT_DIR` へ複製して `include!` できる形にする。
//!
//! 先頭の `//!`（内側 doc comment）は `include!` の位置では置けないため取り除く。ほかは 1 バイトも
//! 変えない。これでハンドラ・ランタイム構成を core-bench と同一に保ち、アロケータだけを差にする。

use std::{env, fs, path::PathBuf};

fn main() {
    let src = PathBuf::from("../../../crates/core/examples/core-bench.rs");
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed=build.rs");
    let text = fs::read_to_string(&src).expect("core-bench.rs を読めない");
    let body: String = text
        .split_inclusive('\n')
        .filter(|l| !l.starts_with("//!"))
        .collect();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("core_bench.rs");
    fs::write(out, body).expect("core_bench.rs を書けない");
}

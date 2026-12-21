//! docs/guide・docs/api の Rust のコード例をコンパイル検査する非公開クレート（イシュー #1444）。
//!
//! 検査の本体は `build.rs` が生成して `tests/doc_examples.rs` が取り込むコード。このライブラリは、
//! 走査・照合（`scan`）と登録表（`manifest`）を `build.rs` と単体テストで共有するために公開する。

pub mod manifest;
pub mod scan;

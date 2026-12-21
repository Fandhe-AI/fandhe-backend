//! `build.rs` が文書の Rust の例から生成したコードを取り込む（イシュー #1444）。

include!(concat!(env!("OUT_DIR"), "/doc_examples.rs"));

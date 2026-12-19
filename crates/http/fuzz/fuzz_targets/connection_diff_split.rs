//! 接続レベルの分割比較 fuzz（イシュー #1124）。
//!
//! 同じバイト列を 1 バイトずつ・一括・任意の分割で `handle_connection` へ与え、要求列・応答バイト・
//! 接続を閉じる時点が一致することを確かめる。許可リストは持たない。
//! 入力形式は `ConnCase::from_bytes`、比較の規則は `assert_split_invariant` を参照。

#![no_main]

use fandhe_backend_core::__fuzz::{ConnCase, assert_split_invariant};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    assert_split_invariant(&ConnCase::from_bytes(data));
});

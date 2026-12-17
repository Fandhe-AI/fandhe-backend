//! 接続レベルの差分 fuzz（イシュー #1124、AC9）。
//!
//! 同じバイト列を任意に分割して新経路（`handle_connection`）と凍結した旧経路
//! （`legacy_connection`）へ与え、要求列・応答バイト・接続を閉じる時点が一致することを確かめる。
//! 許可リストは持たない。入力形式は `ConnCase::from_bytes` を参照。

#![no_main]

use fandhe_backend_core::__fuzz::{ConnCase, assert_equivalent};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    assert_equivalent(&ConnCase::from_bytes(data));
});

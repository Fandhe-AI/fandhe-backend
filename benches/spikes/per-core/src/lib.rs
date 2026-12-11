//! S1 腕 (a)（`current_thread` × N + `SO_REUSEPORT`）・腕 (b)（1 か所で accept しワーカへ配る）スパイク。使い方は README.md。
#![forbid(unsafe_code)]

pub mod arm_a;
pub mod arm_b;
pub mod baseline;
pub mod cli;
pub mod handler;
pub mod handoff;
pub mod limits;
pub mod stats;

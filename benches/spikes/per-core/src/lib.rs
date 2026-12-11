//! S1 腕 (a)（`current_thread` × N + `SO_REUSEPORT`）スパイク。使い方は README.md。
#![forbid(unsafe_code)]

pub mod arm_a;
pub mod baseline;
pub mod cli;
pub mod handler;
pub mod limits;
pub mod stats;

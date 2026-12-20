//! `fandhe-backend-http`: fandhe-backend の最小 HTTP コア。
//!
//! # workspace 内での依存方向
//!
//! workspace 全体の依存方向は次の一方向を維持する（`docs/spec/archive/04-requirements.pre-behavior.md` REQ-1）:
//!
//! ```text
//! server → routes → http::*
//! ```
//!
//! 本クレートはこのグラフの末端で、上位層（ルーティング・プラグイン）のシンボルには
//! 一切依存しない（`scripts/dep-direction-check.sh` が機械検証する）。
//!
//! # モジュール構成
//!
//! - リクエスト解析・検証: [`request`]・[`body`]・[`chunked`]・[`query`]・[`percent`]・[`form`]・
//!   [`cookie`]・[`location`]・[`extensions`]・[`preflight`]
//! - 接続処理: [`connection`]・[`buffer`]・[`socket`]（feature `net`）
//! - レスポンス: [`response`]・[`date`]・[`error`]
//!
//! 実行時依存は tokio の `io-util` のみ（pay-for-what-you-use。`crates/http/Cargo.toml` 参照）。
//! feature `net` を有効化すると tokio `net` が追加され、[`socket`] が公開される。
//! エラー型は依存最小化のため `thiserror` 等を使わず手実装している。

#![forbid(unsafe_code)]

pub mod body;
pub mod buffer;
pub mod chunked;
pub mod connection;
pub mod cookie;
pub mod date;
pub mod error;
pub mod extensions;
pub mod form;
mod host;
pub mod location;
pub mod percent;
pub mod preflight;
pub mod query;
pub mod request;
pub mod response;
#[cfg(feature = "net")]
pub mod socket;

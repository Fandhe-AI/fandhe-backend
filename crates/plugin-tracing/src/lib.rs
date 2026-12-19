//! fandhe-backend の可観測性（トレーシング）プラグイン（REQ-10）。
//!
//! 拡張点対応: Middleware
//! （拡張点定義: `crates/core/src/extension.rs`）
//!
//! PoC-10（`docs/spec/archive/04-requirements.pre-behavior.md` REQ-10）の実測では、サンプリングなしだと RPS が最大 63.0%
//! 劣化し、非同期 I/O 化のみでも RPS が 31.6% 劣化・p95 が 61.7% 悪化した。このためサンプリング前提のオプトインとし、[`Sampler`]
//! の決定的サンプリング・[`TracingConfig::exclude_path`] による高頻度パスの除外・[`init_tracing`] の
//! 非同期・バッファ済み I/O を既定とする（AGENTS.md「規約: ミドルウェア非同期 I/O 必須化」）。
//!
//! 3 緩和策の適用後は `GET /health` 相当の高頻度パスで RPS 劣化 3.34%・p95 悪化 2.77% となり、REQ-10 の成功基準
//! （RPS 劣化 5% 以内・p95 悪化 110% 以内）を満たす。計測は `benches/tracing-nfr-bench.sh`・
//! `scripts/accept/tracing-accept.sh`、判定は `benches/reports/task-10.4-tracing-performance.md` を参照。
//!
//! 接続契約（`.claude/rules/pay-for-what-you-use.md`）: `crates/core` に依存しない。`Middleware`
//! アダプタ（`TracingMiddleware`）はコア側（`crates/core/src/server.rs`、`tracing` feature 限定）に
//! 置き、本クレートは `RequestHead` の参照と `tracing` 系への委譲だけを提供する。feature 無効時は
//! `tracing` 系クレートが `cargo tree -p fandhe-backend-core` に現れない
//! （依存方向: server → routes → http::*。`scripts/dep-direction-check.sh` が検証）。
//!
//! # セキュリティ
//!
//! [`TracingLayer::record_response`] が記録するのは method・path・status（送出したステータスコード）・elapsed_ms の 4 つだけ。ヘッダ値
//! （`Authorization` / `Cookie` 等）・ボディ・クエリ文字列は一切記録しない（機密情報・PII 漏洩の防止）。

mod config;
mod init;
mod layer;
mod sampler;

pub use config::TracingConfig;
pub use init::{TracingOutput, init_tracing};
pub use layer::TracingLayer;
pub use sampler::Sampler;

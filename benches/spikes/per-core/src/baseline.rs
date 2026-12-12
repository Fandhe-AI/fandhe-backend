//! 対照: tokio multi-thread + 現行の `Server::bind().run()`。同一バイナリ・同一ハンドラで
//! 動かし、ビルド設定とハンドラの差を比較へ持ち込まない。ワーカ別の区別はできない。

use crate::cli::Config;
use crate::handler::{BenchHandler, CountingHandler};
use crate::stats::WorkerStats;
use fandhe_backend_core::Server;
use std::io;
use std::sync::Arc;

pub const NOTE: &str =
    "baseline: multi-thread runtime, per-worker breakdown unavailable (single series)";

pub fn build_runtime(cfg: &Config) -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cfg.workers)
        .enable_all()
        .build()
}

pub async fn run(cfg: &Config, stats: Arc<WorkerStats>) -> io::Result<()> {
    let server = if cfg.count_requests {
        Server::new().handler(CountingHandler::new(BenchHandler, stats))
    } else {
        Server::new().handler(BenchHandler)
    };
    let bound = server.bind(&cfg.bind).await?;
    eprintln!("baseline listening on {}", bound.local_addr()?);
    bound.run().await
}

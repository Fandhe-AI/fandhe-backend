//! 対照: tokio multi-thread + 現行の `Server::bind().run()`。同一バイナリ・同一ハンドラで
//! 動かし、ビルド設定とハンドラの差を比較へ持ち込まない。ワーカ別の区別はできない。

use crate::cli::Config;
use crate::stats::WorkerStats;
use std::io;
use std::sync::Arc;

pub const NOTE: &str =
    "baseline: multi-thread runtime, per-worker breakdown unavailable (single series)";

pub fn build_runtime(cfg: &Config) -> io::Result<tokio::runtime::Runtime> {
    let mut b = tokio::runtime::Builder::new_multi_thread();
    b.worker_threads(cfg.workers).enable_all();
    if let Some(n) = cfg.blocking_threads {
        b.max_blocking_threads(n);
    }
    b.build()
}

pub async fn run(cfg: &Config, stats: Arc<WorkerStats>) -> io::Result<()> {
    let mut server = crate::handler::build_server(cfg.ac13, cfg.count_requests, stats);
    if let Some(n) = cfg.max_connections {
        server = server.max_connections(n);
    }
    let bound = server.bind(&cfg.bind).await?;
    eprintln!("baseline listening on {}", bound.local_addr()?);
    bound.run().await
}

//! `unstable-per-core` の専有機受入計測用サーバ（計測専用 example、イシュー #1128）。
//!
//! `benches/per-core-acceptance.sh` が起動する。同じ `Server` 構成で入口だけを切り替える。
//!
//! - `FANDHE_MODE`: `default`（既定経路）/ `per-core`（既定）
//! - `BIND_ADDR`: 既定 `127.0.0.1:3005`（ループバックのみ。外部公開は呼び出し側の責任）
//! - `PER_CORE_WORKERS` / `PER_CORE_LOOP_LAG_MS`: 任意（per-core のみ）
//! - `PER_CORE_STATS_INTERVAL_MS`: 指定すると統計を stderr へ定期出力（HTTP では公開しない）
//! - `PER_CORE_ALLOW_PANIC=1`: このときだけ `/panic` が有効
//!
//! `/health`・`/wid`（実行スレッド名）・`/hello`・`/block?ms=N`・`/sleep?ms=N`（上限 2000ms）・
//! `/ws`（`websocket` feature 時のエコー）。SIGTERM / SIGINT で graceful shutdown する。

use std::num::NonZeroUsize;
use std::time::Duration;

use fandhe_backend_core::per_core::PerCoreConfig;
use fandhe_backend_core::{Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::sync::oneshot;

const MAX_MS: u64 = 2000;

struct AcceptHandler {
    allow_panic: bool,
}

/// `ms=N` を読み、`MAX_MS` へクランプする。不正値は 0。
fn ms_param(head: &RequestHead) -> u64 {
    head.query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("ms=")))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        .min(MAX_MS)
}

fn text(body: impl Into<Vec<u8>>) -> Response {
    Response::new(200, body.into()).with_content_type("text/plain")
}

impl Handler for AcceptHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let name = std::thread::current().name().unwrap_or("?").to_owned();
        match head.path() {
            "/health" => Box::pin(std::future::ready(text("ok\n"))),
            "/wid" => Box::pin(std::future::ready(text(name))),
            "/block" => {
                std::thread::sleep(Duration::from_millis(ms_param(head)));
                Box::pin(std::future::ready(text(name)))
            }
            "/sleep" => {
                let ms = ms_param(head);
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    text(name)
                })
            }
            "/panic" if self.allow_panic => panic!("計測用の意図的な panic"),
            "/hello" => Box::pin(std::future::ready(text("hello\n"))),
            _ => Box::pin(std::future::ready(Response::new(
                404,
                b"not found\n".to_vec(),
            ))),
        }
    }
}

fn env_u64(key: &str) -> Option<u64> {
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}

/// 専用スレッドで SIGTERM / SIGINT を待ち、届いたら `tx` へ通知する。
fn spawn_signal_thread(tx: oneshot::Sender<()>) {
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                let (Ok(mut term), Ok(mut int)) = (
                    signal(SignalKind::terminate()),
                    signal(SignalKind::interrupt()),
                ) else {
                    return;
                };
                tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            }
            // 非 unix（Windows の all-features ビルド用）は Ctrl-C だけを待つ。
            #[cfg(not(unix))]
            {
                if tokio::signal::ctrl_c().await.is_err() {
                    return;
                }
            }
            let _ = tx.send(());
        });
    });
}

fn build_server() -> Server {
    let server = Server::new()
        .handler(AcceptHandler {
            allow_panic: std::env::var("PER_CORE_ALLOW_PANIC").as_deref() == Ok("1"),
        })
        .max_connections(20_000);
    #[cfg(feature = "websocket")]
    let server = server.websocket(fandhe_backend_plugin_websocket::WebSocketConfig::default());
    server
}

fn main() -> std::io::Result<()> {
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3005".to_owned());
    let mode = std::env::var("FANDHE_MODE").unwrap_or_else(|_| "per-core".to_owned());
    let (tx, rx) = oneshot::channel::<()>();
    spawn_signal_thread(tx);
    let shutdown = async move {
        let _ = rx.await;
    };

    match mode.as_str() {
        "default" => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(async {
                let bound = build_server().bind(addr.as_str()).await?;
                println!("listening on http://{} (default)", bound.local_addr()?);
                bound.run_until(shutdown).await
            })
        }
        "per-core" => {
            let mut config = PerCoreConfig::new();
            if let Some(n) = env_u64("PER_CORE_WORKERS").and_then(|n| NonZeroUsize::new(n as usize))
            {
                config = config.workers(n);
            }
            if let Some(ms) = env_u64("PER_CORE_LOOP_LAG_MS") {
                config = config.loop_lag_threshold(Duration::from_millis(ms));
            }
            let bound = build_server().bind_per_core(addr.as_str(), config)?;
            println!("listening on http://{} (per-core)", bound.local_addr()?);
            if let Some(ms) = env_u64("PER_CORE_STATS_INTERVAL_MS").filter(|ms| *ms > 0) {
                let stats = bound.stats_handle();
                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(ms));
                        eprintln!("{}", stats.snapshot());
                    }
                });
            }
            bound.run_until(shutdown)
        }
        other => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("FANDHE_MODE は default か per-core（{other}）"),
        )),
    }
}

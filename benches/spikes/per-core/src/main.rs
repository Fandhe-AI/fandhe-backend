#![forbid(unsafe_code)]

use per_core_spike::cli::{self, Arm, Config};
use per_core_spike::stats::{self, Snapshot, WorkerStats};
use per_core_spike::{arm_a, arm_b, baseline, handoff, limits};
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn wait_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut t), Ok(mut i)) => tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} },
            _ => std::future::pending::<()>().await,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn emit(cfg: &Config, snap: &Snapshot, extra: Option<String>) {
    let Ok(line) = serde_json::to_string(snap) else {
        return;
    };
    let mut lines = vec![line];
    lines.extend(extra);
    let text = lines.join("\n");
    println!("{text}");
    let _ = std::io::stdout().flush();
    if let Some(path) = &cfg.stats_file {
        // 一時ファイルへ書いてから rename し、読み手に書きかけを見せない。
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        if let Err(e) =
            std::fs::write(&tmp, format!("{text}\n")).and_then(|()| std::fs::rename(&tmp, path))
        {
            eprintln!("stats-file write failed: {e}");
        }
    }
}

/// 周期出力・シグナル・ワーカ障害を待つ。戻り値は終了コード。
async fn supervise(
    cfg: &Config,
    stats: &[Arc<WorkerStats>],
    conn_stats: bool,
    note: Option<String>,
    extra: &dyn Fn(u128) -> Option<String>,
    mut failed: impl FnMut() -> Option<String>,
) -> i32 {
    let started = Instant::now();
    let snap = || {
        stats::snapshot(
            cfg.arm.as_str(),
            started.elapsed().as_millis(),
            stats,
            conn_stats,
            note.clone(),
        )
    };
    let mut last = Instant::now();
    let sig = wait_signal();
    tokio::pin!(sig);
    loop {
        tokio::select! {
            _ = &mut sig => { emit(cfg, &snap(), extra(started.elapsed().as_millis())); return 0; }
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if let Some(why) = failed() {
                    eprintln!("fatal: {why}");
                    emit(cfg, &snap(), extra(started.elapsed().as_millis()));
                    return 1;
                }
                if cfg.stats_interval_secs > 0 && last.elapsed() >= Duration::from_secs(cfg.stats_interval_secs) {
                    last = Instant::now();
                    emit(cfg, &snap(), extra(started.elapsed().as_millis()));
                }
            }
        }
    }
}

fn real_main() -> Result<i32, String> {
    let cfg = cli::parse(std::env::args().skip(1), std::env::var("BIND_ADDR").ok())
        .map_err(|e| format!("{e}\n{}", cli::USAGE))?;
    if cfg.print_config {
        print!("{}", limits::render_text(&cfg));
        return Ok(0);
    }
    match cfg.arm {
        Arm::A => {
            let running = arm_a::start(&cfg).map_err(|e| format!("start failed: {e}"))?;
            // config 行は起動成功後に 1 回だけ出す（pin の成否が分かってから）。
            let pin_applied = running
                .stats
                .iter()
                .all(|s| s.pinned.load(std::sync::atomic::Ordering::Relaxed));
            println!(
                "{}",
                limits::render_json(&cfg, Some(cfg.pin && pin_applied))
            );
            eprintln!(
                "per-core-spike arm a listening on {} ({} workers)",
                running.local_addr, cfg.workers
            );
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            let failure = &running.failure;
            Ok(rt.block_on(supervise(
                &cfg,
                &running.stats,
                true,
                None,
                &|_| None,
                || failure.try_recv().ok(),
            )))
        }
        Arm::B => {
            let running = arm_b::start(&cfg).map_err(|e| format!("start failed: {e}"))?;
            let pin_applied = running
                .stats
                .iter()
                .all(|s| s.pinned.load(std::sync::atomic::Ordering::Relaxed));
            println!(
                "{}",
                limits::render_json(&cfg, Some(cfg.pin && pin_applied))
            );
            eprintln!(
                "per-core-spike arm b listening on {} ({} workers, {})",
                running.local_addr,
                cfg.workers,
                cfg.dispatch.as_str()
            );
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            let failure = &running.failure;
            let extra = |ms: u128| {
                serde_json::to_string(&handoff::snapshot(ms, &running.acceptor, &running.handoff))
                    .ok()
            };
            Ok(
                rt.block_on(supervise(&cfg, &running.stats, true, None, &extra, || {
                    failure.try_recv().ok()
                })),
            )
        }
        Arm::Baseline => {
            println!("{}", limits::render_json(&cfg, None));
            let rt = baseline::build_runtime(&cfg).map_err(|e| e.to_string())?;
            let st = WorkerStats::new();
            let all = [Arc::clone(&st)];
            Ok(rt.block_on(async {
                let (tx, mut rx) = tokio::sync::oneshot::channel::<String>();
                let cfg2 = cfg.clone();
                tokio::spawn(async move {
                    let r = baseline::run(&cfg2, st).await;
                    let _ = tx.send(format!("server stopped: {r:?}"));
                });
                supervise(
                    &cfg,
                    &all,
                    false,
                    Some(baseline::NOTE.to_string()),
                    &|_| None,
                    move || rx.try_recv().ok(),
                )
                .await
            }))
        }
    }
}

fn main() {
    match real_main() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}

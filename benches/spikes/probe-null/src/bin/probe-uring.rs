//! monoio `IoUringDriver` 版の固定応答サーバ（スレッドごとの実行枠 + `SO_REUSEPORT`）。
//!
//! 接続処理は `probe_null::per_core` で epoll 版・io_uring 版と共通。ワーカ数は
//! `--workers N` / `PROBE_WORKERS`。`--check` はドライバが使えるかだけ確認して終了する
//! （使えなければ理由付きで非 0 終了、黙って別ドライバへ落とさない）。
//!
//! io_uring は Linux 専用。Linux 以外では `monoio::IoUringDriver` が存在せず、本バイナリは
//! 「Linux 専用」と表示して非 0 で終了するだけの stub になる（他のバイナリのビルドを
//! 妨げないため、`compile_error!` ではなく `cfg` で分岐する）。
#![forbid(unsafe_code)]

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("probe-uring は Linux 専用です（io_uring ドライバは Linux でのみ使えます）");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
use std::process::ExitCode;

#[cfg(target_os = "linux")]
use monoio::IoUringDriver;
#[cfg(target_os = "linux")]
use probe_null::{bind_addr, is_check_mode, per_core, workers};

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    if is_check_mode() {
        return match per_core::check::<IoUringDriver>() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("IoUringDriver を使えません: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let n = match workers() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("エラー: {e}");
            return ExitCode::FAILURE;
        }
    };
    match per_core::run::<IoUringDriver>(&bind_addr(), n) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("エラー: {e}");
            ExitCode::FAILURE
        }
    }
}

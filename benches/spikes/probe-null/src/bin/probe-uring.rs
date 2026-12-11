//! monoio `IoUringDriver` 版の固定応答サーバ（スレッドごとの実行枠 + `SO_REUSEPORT`）。
//!
//! 接続処理は `probe_null::per_core` で epoll 版・io_uring 版と共通。ワーカ数は
//! `--workers N` / `PROBE_WORKERS`。`--check` はドライバが使えるかだけ確認して終了する
//! （使えなければ理由付きで非 0 終了、黙って別ドライバへ落とさない）。
#![forbid(unsafe_code)]

use std::process::ExitCode;

use monoio::IoUringDriver;
use probe_null::{bind_addr, is_check_mode, per_core, workers};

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

//! M5 計測対象サーバ。テスト用ゲート（`TestRejectGate`）と `HealthHandler` を登録して起動する。
//!
//! `BIND_ADDR`（既定 `127.0.0.1:3010`）は loopback のみ受け付ける。
//! accept ループは tokio の worker 上で回し、起動時に `accept loop thread: <名前>` を出す。
//! `--print-limits` は上限値を JSON 1 行で出して終了する（結果 JSON の `targets[].limits` 用）。

use fandhe_backend_core::Server;
use fandhe_backend_http::{body::MAX_BODY_BYTES, request};
use reject_bench::{HealthHandler, TestRejectGate, is_loopback_addr, run_on_worker};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--print-limits") {
        println!(
            "{{\"max_body_bytes\":{},\"max_header_bytes\":{},\"max_header_count\":{}}}",
            MAX_BODY_BYTES,
            request::MAX_HEADER_BYTES,
            request::MAX_HEADER_COUNT
        );
        return Ok(());
    }
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3010".to_string());
    if !is_loopback_addr(&addr) {
        eprintln!("エラー: BIND_ADDR は loopback のリテラル IP のみ指定できます");
        std::process::exit(2);
    }
    let bound = Server::new()
        .gate(TestRejectGate)
        .handler(HealthHandler)
        .bind(&addr)
        .await?;
    println!("reject-server listening on {}", bound.local_addr()?);
    // accept ループは worker 上で回す（main スレッドだと 413・400 の再接続で vCPU が空く、#1202）。
    run_on_worker(bound.run(), |name| {
        println!("accept loop thread: {}", name.unwrap_or("unnamed"));
    })
    .await
}

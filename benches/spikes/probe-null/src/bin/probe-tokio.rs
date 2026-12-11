//! tokio multi-thread 版の固定応答サーバ（fandhe と同じ土台。fandhe との差 = フレームワーク税の上限）。
//!
//! 1 か所で accept し、接続ごとに `tokio::spawn`（fandhe と同じ構造）。read 1 回 + `write_all`
//! 1 回、`TCP_NODELAY` 有効。ワーカ数は `--workers N` / `PROBE_WORKERS`。
#![forbid(unsafe_code)]

use std::process::ExitCode;

use probe_null::{MAX_HEAD, READ_BUF, RESPONSE, bind_addr, request_len, workers};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn serve(mut stream: TcpStream) {
    let mut buf: Vec<u8> = Vec::with_capacity(READ_BUF);
    loop {
        if buf.capacity() - buf.len() < 1024 {
            if buf.len() >= MAX_HEAD {
                return;
            }
            buf.reserve(READ_BUF);
        }
        match stream.read_buf(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        while let Some(n) = request_len(&buf) {
            buf.drain(..n);
            if stream.write_all(RESPONSE).await.is_err() {
                return;
            }
        }
    }
}

fn main() -> ExitCode {
    let n = match workers() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("エラー: {e}");
            return ExitCode::FAILURE;
        }
    };
    let addr = bind_addr();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(n)
        .enable_io()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("エラー: ランタイムを構築できません: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result: std::io::Result<()> = rt.block_on(async move {
        let listener = TcpListener::bind(&addr).await?;
        loop {
            let (stream, _) = listener.accept().await?;
            let _ = stream.set_nodelay(true);
            tokio::spawn(serve(stream));
        }
    });
    if let Err(e) = result {
        eprintln!("エラー: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

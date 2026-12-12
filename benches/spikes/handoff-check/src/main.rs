//! 受け渡しの最小再現。`cargo run --locked` で 1 接続を LocalRuntime ワーカへ渡して echo を確認する。
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use handoff_check::{MSG_LEN, accept_and_detach, spawn_local_runtime_worker};
use tokio::net::TcpListener;

fn main() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let l = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = l.local_addr().unwrap();
    let (tx, worker) = spawn_local_runtime_worker(4);
    let c = std::thread::spawn(move || {
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.write_all(b"hello").unwrap();
        let mut b = [0u8; MSG_LEN];
        c.read_exact(&mut b).unwrap();
        b
    });
    rt.block_on(async {
        let s = tokio::time::timeout(Duration::from_secs(10), accept_and_detach(&l))
            .await
            .unwrap()
            .unwrap();
        tx.send(s).await.unwrap();
    });
    println!(
        "handoff ok: echo={:?}",
        String::from_utf8_lossy(&c.join().unwrap())
    );
    drop(tx);
    worker.join().unwrap().unwrap();
}

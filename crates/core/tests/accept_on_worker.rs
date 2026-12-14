//! `BoundServer::run` / `run_until` を `block_on` の本体で直接 await しても、accept ループが
//! 呼び出しスレッドではなく tokio の worker で回ることの回帰テスト（イシュー #1203）。
//!
//! スレッド名の観測は診断シンクの通知が別 OS スレッドになる経路があり使えないため、挙動で確かめる。
//! 呼び出しスレッド（`block_on` を回すテストスレッド）を `std::thread::sleep` で塞いだ間に、
//! 別 OS スレッドのクライアントが接続して応答を受け取れれば、accept が呼び出しスレッドの外で
//! 回っている。accept が呼び出し側の Future 内で回る実装では、塞いでいる間 accept できず失敗する。

use fandhe_backend_core::{Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::time::Duration;
use tokio::sync::oneshot;

struct FixedHandler;
impl Handler for FixedHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(Response::empty(200)))
    }
}

/// 別 OS スレッドから 1 リクエストを送り、応答の先頭行が得られたかを返す。
fn client_get_ok(addr: SocketAddr) -> mpsc::Receiver<bool> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        let ok = (|| -> std::io::Result<bool> {
            let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
            s.set_read_timeout(Some(Duration::from_millis(1500)))?;
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")?;
            let mut buf = [0u8; 12];
            s.read_exact(&mut buf)?;
            Ok(&buf == b"HTTP/1.1 200")
        })()
        .unwrap_or(false);
        let _ = tx.send(ok);
    });
    rx
}

fn run_case(use_run_until: bool) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let served = rt.block_on(async move {
        let bound = Server::new()
            .handler(FixedHandler)
            .bind("127.0.0.1:0")
            .await
            .unwrap();
        let addr = bound.local_addr().unwrap();
        let rx = client_get_ok(addr);
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let mut served = false;
        let server = async move {
            if use_run_until {
                bound
                    .run_until(async {
                        let _ = stop_rx.await;
                    })
                    .await
            } else {
                // `run` は終了しないため、検証後は select の別枝で drop（abort）する。
                let _keep = stop_rx;
                bound.run().await
            }
        };
        tokio::pin!(server);
        tokio::select! {
            biased;
            r = &mut server => panic!("サーバが早期終了した: {r:?}"),
            () = async {
                // 先に server を 1 度 poll させてから、呼び出しスレッドを同期スリープで塞ぐ。
                tokio::time::sleep(Duration::from_millis(100)).await;
                std::thread::sleep(Duration::from_millis(1800));
                served = rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false);
            } => {}
        }
        let _ = stop_tx.send(());
        if use_run_until {
            server.await.unwrap();
        }
        served
    });
    assert!(
        served,
        "呼び出しスレッドが塞がれている間に accept・応答できなかった（accept が呼び出しスレッドで回っている）"
    );
}

#[test]
fn run_until_accepts_while_caller_thread_is_blocked() {
    run_case(true);
}

#[test]
fn run_accepts_while_caller_thread_is_blocked() {
    run_case(false);
}

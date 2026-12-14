//! `BoundServer::run` / `run_until` を `block_on` の本体で直接 await しても、accept ループが
//! 呼び出しスレッドではなく tokio の worker で回ることの回帰テスト（イシュー #1203）。
//!
//! スレッド名の観測は診断シンクの通知が別 OS スレッドになる経路があり使えないため、挙動で確かめる。
//! 呼び出しスレッド（`block_on` を回すテストスレッド）を mpsc の `recv_timeout` で塞いだ間に、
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

const BODY: &[u8] = b"hello-1203";

struct FixedHandler;
impl Handler for FixedHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        Box::pin(std::future::ready(
            Response::new(200, BODY.to_vec()).with_content_type("text/plain"),
        ))
    }
}

/// `start` を受けてから別 OS スレッドで 1 リクエストを送り、EOF まで読んだ応答全体を検証した結果を返す。
fn spawn_client(addr: SocketAddr, start: mpsc::Receiver<()>) -> mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            start.recv().map_err(|e| e.to_string())?;
            let e = |e: std::io::Error| e.to_string();
            let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(e)?;
            s.set_read_timeout(Some(Duration::from_secs(5)))
                .map_err(e)?;
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .map_err(e)?;
            let mut raw = Vec::new();
            s.read_to_end(&mut raw).map_err(e)?;
            let text = String::from_utf8(raw).map_err(|e| e.to_string())?;
            let (head, body) = text.split_once("\r\n\r\n").ok_or("ヘッド終端なし")?;
            let mut lines = head.split("\r\n");
            if lines.next() != Some("HTTP/1.1 200 OK") {
                return Err(format!("ステータス行が不正: {head}"));
            }
            let has = |name: &str, value: &str| {
                head.split("\r\n").skip(1).any(|l| {
                    l.split_once(':')
                        .is_some_and(|(n, v)| n.eq_ignore_ascii_case(name) && v.trim() == value)
                })
            };
            if !has("content-type", "text/plain") {
                return Err(format!("Content-Type が不正: {head}"));
            }
            if !has("content-length", &BODY.len().to_string()) {
                return Err(format!("Content-Length が不正: {head}"));
            }
            if body.as_bytes() != BODY {
                return Err(format!("ボディが不正: {body}"));
            }
            Ok(())
        })();
        let _ = tx.send(result);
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
        let (start_tx, start_rx) = mpsc::channel::<()>();
        let rx = spawn_client(addr, start_rx);
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let mut served = Err("未実行".to_owned());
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
                // biased により server は上で 1 度 poll 済み（accept タスク spawn 済み）。
                // クライアントへ開始を通知し、呼び出しスレッドを結果が出るまで直接ブロックする。
                start_tx.send(()).unwrap();
                served = rx
                    .recv_timeout(Duration::from_secs(15))
                    .unwrap_or_else(|e| Err(e.to_string()));
            } => {}
        }
        let _ = stop_tx.send(());
        if use_run_until {
            server.await.unwrap();
        }
        served
    });
    if let Err(why) = served {
        panic!(
            "呼び出しスレッドを塞いだ間に accept・応答できなかった（accept が呼び出しスレッドで回っている）: {why}"
        );
    }
}

#[test]
fn run_until_accepts_while_caller_thread_is_blocked() {
    run_case(true);
}

#[test]
fn run_accepts_while_caller_thread_is_blocked() {
    run_case(false);
}

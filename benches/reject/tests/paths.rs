//! 経路表（期待ステータス・接続寿命）の結合テスト。ハーネスの前提が壊れたときの検知点。

use fandhe_backend_core::Server;
use reject_bench::{
    ALL_PATHS, HeadParse, HealthHandler, Lifetime, RejectPath, TestRejectGate, parse_response_head,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn start() -> std::net::SocketAddr {
    let bound = Server::new()
        .gate(TestRejectGate)
        .handler(HealthHandler)
        .bind("127.0.0.1:0")
        .await
        .unwrap();
    let addr = bound.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = bound.run().await;
    });
    addr
}

/// 応答 1 件のヘッド（小文字化したテキスト）・解析結果・ボディ。
struct Resp {
    head: reject_bench::ResponseHead,
    text: String,
    body: Vec<u8>,
}

impl Resp {
    /// ステータス・Content-Length・ボディを検証する（本サーバは Content-Type を付けない）。
    fn check(&self, status: u16, expect_body: &[u8], name: &str) {
        assert_eq!(self.head.status, status, "{name}");
        assert!(
            self.text.contains("\r\ncontent-length:"),
            "{name}: {}",
            self.text
        );
        assert!(
            !self.text.contains("\r\ncontent-type:"),
            "{name}: Content-Type は付かない契約: {}",
            self.text
        );
        assert_eq!(self.body.len(), self.head.content_length, "{name}");
        assert_eq!(self.body, expect_body, "{name} のボディ");
    }
}

/// 応答 1 件を読む。空行（CRLF CRLF）まで読み切ってからヘッドを検証し、
/// `Content-Length` 分のボディを読み切る。余剰バイトがあれば失敗させる。
async fn read_response(s: &mut TcpStream) -> Resp {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let HeadParse::Complete(h) = parse_response_head(&buf)
            && buf.len() >= h.head_len + h.content_length
        {
            assert_eq!(buf.len(), h.head_len + h.content_length, "余剰バイト");
            let body = buf[h.head_len..].to_vec();
            let text = String::from_utf8_lossy(&buf[..h.head_len]).to_ascii_lowercase();
            return Resp {
                head: h,
                text,
                body,
            };
        }
        let n = s.read(&mut chunk).await.unwrap();
        assert!(n > 0, "応答の途中で EOF");
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// サーバが接続を閉じた（EOF）かを短時間で判定する。
async fn is_closed(s: &mut TcpStream) -> bool {
    let mut b = [0u8; 1];
    matches!(
        tokio::time::timeout(std::time::Duration::from_millis(300), s.read(&mut b)).await,
        Ok(Ok(0))
    )
}

#[tokio::test]
async fn every_path_returns_expected_status_and_lifetime() {
    let addr = start().await;
    for p in ALL_PATHS {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&p.request_bytes(false)).await.unwrap();
        let r = read_response(&mut s).await;
        let expect: &[u8] = if p == RejectPath::Healthy { b"OK" } else { b"" };
        r.check(p.expected_status(), expect, p.name());
        let h = &r.head;
        match p.natural_lifetime() {
            Lifetime::ReconnectEach => {
                assert!(h.close, "{} は Connection: close のはず", p.name());
                assert!(
                    is_closed(&mut s).await,
                    "{} はサーバが接続を閉じるはず",
                    p.name()
                );
            }
            Lifetime::KeepAlive => {
                assert!(!h.close, "{} は keep-alive のはず", p.name());
                // 同じ接続でもう 1 往復できる。
                s.write_all(&p.request_bytes(false)).await.unwrap();
                let r2 = read_response(&mut s).await;
                r2.check(p.expected_status(), expect, p.name());
            }
        }
    }
}

#[tokio::test]
async fn gate_headers_are_present() {
    let addr = start().await;
    for (p, name) in [
        (RejectPath::Gate401, "www-authenticate: bearer"),
        (RejectPath::Gate429, "retry-after: 1"),
    ] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&p.request_bytes(false)).await.unwrap();
        let r = read_response(&mut s).await;
        r.check(p.expected_status(), b"", p.name());
        assert!(r.text.contains(name), "{}: {}", p.name(), r.text);
    }
}

#[tokio::test]
async fn healthy_with_connection_close_is_closed_by_server() {
    let addr = start().await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(&RejectPath::Healthy.request_bytes(true))
        .await
        .unwrap();
    let r = read_response(&mut s).await;
    r.check(200, b"OK", "healthy");
    assert!(r.head.close);
}

/// `run_on_worker` に渡した Future とコールバックが、呼び出し元（テストスレッド）とは別の
/// tokio worker 上で動く（#1202）。ヘルパー内の `tokio::spawn` を外すと落ちる。
/// 外側で spawn せず、テストスレッドから直接 await する。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accept_loop_runs_on_worker_thread() {
    use std::sync::{Arc, Mutex};
    type Seen = Vec<(&'static str, std::thread::ThreadId, Option<String>)>;
    let caller = std::thread::current().id();
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let (s1, s2) = (seen.clone(), seen.clone());
    reject_bench::run_on_worker(
        async move {
            let t = std::thread::current();
            s1.lock()
                .unwrap()
                .push(("future", t.id(), t.name().map(str::to_owned)));
            Ok(())
        },
        move |name| {
            s2.lock().unwrap().push((
                "callback",
                std::thread::current().id(),
                name.map(str::to_owned),
            ));
        },
    )
    .await
    .unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for (what, id, name) in seen.iter() {
        assert_ne!(*id, caller, "{what} が呼び出し元スレッドで動いた");
        let name = name.as_deref().expect("worker スレッドは名前を持つ");
        assert!(
            name.starts_with("tokio") && name.contains("worker"),
            "{what}: {name}"
        );
    }
}

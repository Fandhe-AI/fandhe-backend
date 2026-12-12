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

/// 応答 1 件（ヘッド + ボディ）を読む。
async fn read_response(s: &mut TcpStream) -> (reject_bench::ResponseHead, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let HeadParse::Complete(h) = parse_response_head(&buf)
            && buf.len() >= h.head_len + h.content_length
        {
            let body = buf[h.head_len..h.head_len + h.content_length].to_vec();
            return (h, body);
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
        let (h, body) = read_response(&mut s).await;
        assert_eq!(h.status, p.expected_status(), "{}", p.name());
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
                let (h2, _) = read_response(&mut s).await;
                assert_eq!(h2.status, p.expected_status());
            }
        }
        assert_eq!(body.len(), h.content_length, "{}", p.name());
        if p == RejectPath::Healthy {
            assert_eq!(body, b"OK");
        } else {
            assert!(body.is_empty(), "{} の拒否応答のボディは空のはず", p.name());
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
        let mut buf = vec![0u8; 2048];
        let n = s.read(&mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        assert!(text.contains(name), "{}: {text}", p.name());
    }
}

#[tokio::test]
async fn healthy_with_connection_close_is_closed_by_server() {
    let addr = start().await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(&RejectPath::Healthy.request_bytes(true))
        .await
        .unwrap();
    let (h, body) = read_response(&mut s).await;
    assert_eq!(h.status, 200);
    assert!(h.close);
    assert_eq!(body, b"OK");
}

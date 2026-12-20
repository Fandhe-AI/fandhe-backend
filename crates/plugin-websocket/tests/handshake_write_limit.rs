//! ハンドシェイクの応答の送信が、30 秒の上限で終わることのテスト（仮想時間）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::handler::{
    WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
};
use fandhe_backend_plugin_websocket::{
    BoxFuture, WebSocketConfig, WsError, handle_upgrade_with_peer_addr,
};
use tokio::io::{AsyncReadExt, DuplexStream};
use tokio::time::Instant;

const LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Default)]
struct Opened(Arc<AtomicBool>);

impl WsMessageHandler for Opened {
    fn name(&self) -> &'static str {
        "opened"
    }
    fn on_open(&self, _: WsOpenContext) {
        self.0.store(true, Ordering::SeqCst);
    }
    fn on_message(&self, _: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(std::future::ready(Ok(WsOutcome::Reply(Vec::new()))))
    }
}

/// 101・426・400・フックによる拒否の順。
fn cases(opened: &Opened) -> Vec<(&'static str, &'static str, &'static str, WebSocketConfig)> {
    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
    let config = || WebSocketConfig::default().with_handler(opened.clone());
    vec![
        ("101", "13", KEY, config()),
        ("426", "12", KEY, config()),
        ("400", "13", "short", config()),
        (
            "403",
            "13",
            KEY,
            config().with_handshake_check(
                |_: &fandhe_backend_plugin_websocket::WsHandshakeContext<'_>| {
                    Err(Response::empty(403))
                },
            ),
        ),
    ]
}

async fn upgrade(
    stream: DuplexStream,
    version: &str,
    key: &str,
    config: &WebSocketConfig,
) -> Result<(), WsError> {
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: {version}\r\n\r\n"
    );
    let head = match parse_request_head(request.as_bytes()).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("the request head is complete"),
    };
    let cancel = std::future::pending::<()>();
    let run = handle_upgrade_with_peer_addr(stream, &head, Vec::new(), config, cancel, None);
    tokio::time::timeout(Duration::from_secs(100_000), run)
        .await
        .expect("上限の時間で終わらない")
}

#[tokio::test(start_paused = true)]
async fn unread_handshake_response_times_out() {
    let opened = Opened::default();
    for (status, version, key, config) in cases(&opened) {
        let (near, mut far) = tokio::io::duplex(16);
        let started = Instant::now();
        let result = upgrade(near, version, key, &config).await;
        match result {
            Err(WsError::Io(e)) => assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{status}"),
            other => panic!("{status}: {other:?}"),
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed >= LIMIT && elapsed <= LIMIT + Duration::from_millis(5),
            "{status}: {elapsed:?}"
        );
        let mut got = Vec::new();
        far.read_to_end(&mut got).await.unwrap();
        assert!(got.starts_with(format!("HTTP/1.1 {status}").as_bytes()));
        assert_eq!(got.len(), 16, "{status}");
    }
    assert!(!opened.0.load(Ordering::SeqCst));
}

/// 上限の直前に受信すれば、応答は最後まで届く。
#[tokio::test(start_paused = true)]
async fn handshake_response_read_just_before_the_limit_is_complete() {
    let opened = Opened::default();
    for (status, version, key, config) in cases(&opened) {
        let (near, mut far) = tokio::io::duplex(16);
        let client = async {
            tokio::time::sleep(LIMIT - Duration::from_millis(10)).await;
            let mut got = Vec::new();
            let mut byte = [0u8; 1];
            while !got.ends_with(b"\r\n\r\n") {
                assert_eq!(far.read(&mut byte).await.unwrap(), 1, "{status}");
                got.push(byte[0]);
            }
            if status != "101" {
                // 拒否は接続が閉じるまで読み、本文が無いことを確かめる。101 の後はフレームなので読まない。
                let mut body = Vec::new();
                far.read_to_end(&mut body).await.unwrap();
                assert!(body.is_empty(), "{status}: {body:?}");
            }
            drop(far);
            String::from_utf8(got).unwrap()
        };
        let (result, got) = tokio::join!(upgrade(near, version, key, &config), client);
        assert!(!got.contains("Content-Type"), "{got}");
        let wanted: &[&str] = match status {
            "101" => &[
                "HTTP/1.1 101 Switching Protocols\r\n",
                "\r\nUpgrade: websocket\r\n",
                "\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n",
            ],
            "426" => &[
                "HTTP/1.1 426 Upgrade Required\r\n",
                "\r\nSec-WebSocket-Version: 13\r\n",
                "\r\nContent-Length: 0\r\n",
            ],
            "400" => &["HTTP/1.1 400 Bad Request\r\n", "\r\nContent-Length: 0\r\n"],
            _ => &["HTTP/1.1 403 Forbidden\r\n", "\r\nContent-Length: 0\r\n"],
        };
        assert!(got.starts_with(wanted[0]), "{got}");
        for part in wanted {
            assert!(got.contains(part), "{part:?} が無い: {got}");
        }
        match (status, result) {
            ("426", Err(WsError::UnsupportedVersion))
            | ("400", Err(WsError::InvalidHandshake(_)))
            | ("403", Ok(()))
            // 確立後に相手が閉じた結果。ここでは問わない。
            | ("101", _) => {}
            (_, other) => panic!("{status}: {other:?}"),
        }
    }
    assert!(opened.0.load(Ordering::SeqCst));
}

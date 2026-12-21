//! サブプロトコル選択（`WebSocketConfig::with_subprotocols`、イシュー #1431）の統合テスト。
//!
//! `tokio::io::duplex` で `handle_upgrade_with_peer_addr` を駆動し、101 応答の
//! `Sec-WebSocket-Protocol` と接続コンテキストの `subprotocol()` を確かめる。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::handler::{
    CloseReason, WsConnContext, WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext,
    WsOutcome,
};
use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
use futures_util::SinkExt;
use futures_util::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const PLAIN_101: &str = "HTTP/1.1 101 Switching Protocols\r\n\
    Upgrade: websocket\r\n\
    Connection: Upgrade\r\n\
    Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\
    \r\n";

/// 選択成功時の 101 応答全体（ステータス行と全ヘッダ）。
fn protocol_101(name: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\
         Sec-WebSocket-Protocol: {name}\r\n\
         \r\n"
    )
}

fn request(extra: &str) -> Vec<u8> {
    format!(
        "GET /ws HTTP/1.1\r\n\
         Host: example.com\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\
         {extra}\r\n"
    )
    .into_bytes()
}

async fn read_until_blank<S: AsyncRead + Unpin>(stream: &mut S) -> String {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).await.expect("read");
        assert_ne!(n, 0, "closed before terminator");
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8(buf).expect("utf-8")
}

#[derive(Default)]
struct Seen {
    open: Mutex<Option<Option<String>>>,
    close: Mutex<Option<Option<String>>>,
}

struct Recorder(Arc<Seen>);

impl WsMessageHandler for Recorder {
    fn name(&self) -> &'static str {
        "recorder"
    }
    fn on_message(&self, _msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async { Ok(WsOutcome::Reply(Vec::new())) })
    }
    fn on_open(&self, ctx: WsOpenContext) {
        *self.0.open.lock().unwrap() = Some(ctx.subprotocol().map(str::to_owned));
    }
    fn on_close(&self, ctx: &WsConnContext, _reason: CloseReason) {
        *self.0.close.lock().unwrap() = Some(ctx.subprotocol().map(str::to_owned));
    }
}

/// 要求を処理して 101（または拒否）応答の文字列と、セッション終了後の記録を返す。
async fn run(config: WebSocketConfig, extra: &str, close_cleanly: bool) -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let config = config.with_handler(Recorder(Arc::clone(&seen)));
    let ParseOutcome::Complete { head, .. } = parse_request_head(&request(extra)).unwrap() else {
        panic!("incomplete")
    };
    let (server_side, mut client_side) = tokio::io::duplex(4096);
    let task = tokio::spawn(async move {
        handle_upgrade_with_peer_addr(
            server_side,
            &head,
            Vec::new(),
            &config,
            std::future::pending::<()>(),
            None,
        )
        .await
    });
    let response = read_until_blank(&mut client_side).await;
    if close_cleanly && response.starts_with("HTTP/1.1 101") {
        let mut ws = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
        ws.send(Message::Close(None)).await.unwrap();
        let mut rest = ws;
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            futures_util::StreamExt::next(&mut rest),
        )
        .await;
    }
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("server task finishes")
        .expect("join")
        .expect("handler ok");
    (response, seen)
}

fn with(list: &[&str]) -> WebSocketConfig {
    WebSocketConfig::default()
        .with_subprotocols(list.iter().copied())
        .unwrap()
}

fn count_protocol_lines(response: &str) -> usize {
    response.matches("Sec-WebSocket-Protocol:").count()
}

#[tokio::test]
async fn selects_first_server_preference_and_exposes_it() {
    let (resp, seen) = run(
        with(&["chat.v2", "chat.v1"]),
        "Sec-WebSocket-Protocol: chat.v1, chat.v2\r\n",
        true,
    )
    .await;
    assert_eq!(count_protocol_lines(&resp), 1);
    assert_eq!(resp, protocol_101("chat.v2"));
    assert_eq!(*seen.open.lock().unwrap(), Some(Some("chat.v2".into())));
    assert_eq!(*seen.close.lock().unwrap(), Some(Some("chat.v2".into())));
}

#[tokio::test]
async fn no_match_omits_header_and_still_connects() {
    let (resp, seen) = run(
        with(&["chat.v2"]),
        "Sec-WebSocket-Protocol: other\r\n",
        true,
    )
    .await;
    assert_eq!(resp, PLAIN_101);
    assert_eq!(*seen.open.lock().unwrap(), Some(None));
}

#[tokio::test]
async fn unconfigured_ignores_client_header() {
    let (resp, seen) = run(
        WebSocketConfig::default(),
        "Sec-WebSocket-Protocol: chat.v1\r\n",
        true,
    )
    .await;
    assert_eq!(resp, PLAIN_101);
    assert_eq!(*seen.open.lock().unwrap(), Some(None));
}

#[tokio::test]
async fn client_without_header_gets_none() {
    let (resp, seen) = run(with(&["chat.v1"]), "", true).await;
    assert_eq!(resp, PLAIN_101);
    assert_eq!(*seen.open.lock().unwrap(), Some(None));
}

#[tokio::test]
async fn header_split_across_lines_is_matched() {
    let (resp, _) = run(
        with(&["chat.v1"]),
        "Sec-WebSocket-Protocol: x\r\nSec-WebSocket-Protocol: chat.v1\r\n",
        true,
    )
    .await;
    assert_eq!(resp, protocol_101("chat.v1"));
}

#[tokio::test]
async fn rejected_by_handshake_check_has_no_protocol_header() {
    let config = with(&["chat.v1"]).with_handshake_check(
        |_ctx: &fandhe_backend_plugin_websocket::WsHandshakeContext<'_>| Err(Response::empty(403)),
    );
    let (resp, seen) = run(config, "Sec-WebSocket-Protocol: chat.v1\r\n", false).await;
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    assert!(resp.contains("Content-Length: 0\r\n"), "{resp}");
    assert!(!resp.contains("Content-Type:"), "{resp}");
    assert!(resp.ends_with("\r\n\r\n"), "{resp}");
    assert_eq!(count_protocol_lines(&resp), 0);
    assert_eq!(*seen.open.lock().unwrap(), None);
}

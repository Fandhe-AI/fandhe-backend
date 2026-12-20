//! E2E テスト: 受信バッファの大きさ（`WebSocketConfig::with_read_buffer_size`）。
//!
//! 最小の受信バッファでも、バッファより大きいメッセージ・連続した小さいメッセージ・
//! サイズ上限の拒否がこれまでどおり動くことと、設定がセッションの読み取りに
//! 届いていることを、実ハンドシェイク経由で確かめる。

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_plugin_websocket::{
    MIN_READ_BUFFER_SIZE, WebSocketConfig, WsError, handle_upgrade_with_peer_addr,
};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, DuplexStream, ReadBuf};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{CloseCode, Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig as ClientConfig};
use tokio_tungstenite::tungstenite::{Error, Message};

/// 各テスト全体の上限。詰まったときに失敗させるためだけの値。
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// バッファ（1,024 バイト）よりずっと大きいメッセージの長さ。
const LARGE_LEN: usize = 200_000;

/// サーバ側の 1 回の read に渡されたバッファの最大長を記録するストリーム。
struct RecordingStream {
    inner: DuplexStream,
    max_read_len: Arc<AtomicUsize>,
}

impl AsyncRead for RecordingStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.max_read_len
            .fetch_max(buf.remaining(), Ordering::SeqCst);
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for RecordingStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// ハンドシェイク済みのクライアントと、サーバ側の観測口。
struct Session {
    client: WebSocketStream<DuplexStream>,
    server: JoinHandle<Result<(), WsError>>,
    max_read_len: Arc<AtomicUsize>,
}

/// ハンドシェイクを成立させる（既定の `EchoHandler` で動く）。
async fn spawn_session(config: WebSocketConfig) -> Session {
    let request = b"GET /ws HTTP/1.1\r\n\
        Host: example.com\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
        Sec-WebSocket-Version: 13\r\n\
        \r\n";
    let head = match parse_request_head(request).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("the request head is complete"),
    };
    let (inner, mut client_side) = tokio::io::duplex(64 * 1024);
    let max_read_len = Arc::new(AtomicUsize::new(0));
    let stream = RecordingStream {
        inner,
        max_read_len: Arc::clone(&max_read_len),
    };
    let server = tokio::spawn(async move {
        handle_upgrade_with_peer_addr(
            stream,
            &head,
            Vec::new(),
            &config,
            std::future::pending::<()>(),
            None,
        )
        .await
    });

    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        response.push(client_side.read_u8().await.expect("read response byte"));
    }
    assert!(response.starts_with(b"HTTP/1.1 101 Switching Protocols\r\n"));

    let client =
        WebSocketStream::from_raw_socket(client_side, Role::Client, Some(ClientConfig::default()))
            .await;
    Session {
        client,
        server,
        max_read_len,
    }
}

/// 最小の受信バッファを使う設定。
fn min_buffer_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .with_read_buffer_size(MIN_READ_BUFFER_SIZE)
        .unwrap()
}

/// 位置ごとに値が変わるバイト列（欠落・重複・入れ替わりを内容の比較で検出する）。
fn patterned(len: usize, seed: usize) -> Vec<u8> {
    (0..len).map(|i| ((i + seed) % 251) as u8).collect()
}

/// `messages` を送りながら `expected` を順に受け取り、正常に閉じる。
///
/// 送信と受信を並行させるのは、片方向 64 KiB の duplex で双方が書き込み待ちになるのを避けるため。
async fn assert_echo(session: Session, messages: Vec<Message>, expected: Vec<Vec<u8>>) {
    let Session { client, server, .. } = session;
    let (mut sink, mut stream) = client.split();
    let exchange = async {
        let send = async {
            for message in messages {
                sink.send(message).await.expect("send");
            }
        };
        let receive = async {
            for (index, want) in expected.iter().enumerate() {
                let got = stream
                    .next()
                    .await
                    .expect("stream should not end")
                    .expect("frame should not error");
                let Message::Binary(got) = got else {
                    panic!("message {index}: expected binary, got {got:?}");
                };
                // 長いバイト列を失敗時に出力しないよう `assert_eq!` を使わない。
                assert!(got.as_ref() == want.as_slice(), "message {index} differs");
            }
        };
        tokio::join!(send, receive);
        sink.send(Message::Close(None)).await.expect("close");
        while stream.next().await.is_some_and(|item| item.is_ok()) {}
        server.await.unwrap()
    };
    let result = tokio::time::timeout(TEST_TIMEOUT, exchange)
        .await
        .expect("exchange should finish");
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

#[tokio::test]
async fn echoes_large_single_frame_with_min_buffer() {
    let payload = patterned(LARGE_LEN, 0);
    let session = spawn_session(min_buffer_config()).await;
    let messages = vec![Message::Binary(payload.clone().into())];
    assert_echo(session, messages, vec![payload]).await;
}

/// `payload` を `chunk` バイトごとの断片（Binary + Continue）に分ける。
fn fragments(payload: &[u8], chunk: usize) -> Vec<Message> {
    let last = payload.len().div_ceil(chunk) - 1;
    payload
        .chunks(chunk)
        .enumerate()
        .map(|(i, part)| {
            let opcode = if i == 0 { Data::Binary } else { Data::Continue };
            let frame = Frame::message(part.to_vec(), OpCode::Data(opcode), i == last);
            Message::Frame(frame)
        })
        .collect()
}

#[tokio::test]
async fn echoes_large_fragmented_message_with_min_buffer() {
    let payload = patterned(LARGE_LEN, 0);
    let session = spawn_session(min_buffer_config()).await;
    let messages = fragments(&payload, 30_000);
    assert!(messages.len() > 1);
    assert_echo(session, messages, vec![payload]).await;
}

/// 長さを 0〜1,100 バイトで変え、フレームの境界がバッファの端をまたぐ並びを作る。
#[tokio::test]
async fn echoes_consecutive_small_messages_in_order_with_min_buffer() {
    let payloads: Vec<Vec<u8>> = (0..1_000).map(|i| patterned(i * 7 % 1_101, i)).collect();
    let session = spawn_session(min_buffer_config()).await;
    let messages = payloads
        .iter()
        .map(|p| Message::Binary(p.clone().into()))
        .collect();
    assert_echo(session, messages, payloads).await;
}

/// `messages` を送ると close code 1009 で拒否され、サーバが `Capacity` エラーで終わることを確かめる。
async fn assert_rejected_with_1009(config: WebSocketConfig, messages: Vec<Message>) {
    let Session {
        mut client, server, ..
    } = spawn_session(config).await;
    let exchange = async {
        for message in messages {
            client.send(message).await.expect("send");
        }
        let received = client
            .next()
            .await
            .expect("stream should yield a message")
            .expect("close frame should be readable");
        let Message::Close(Some(frame)) = received else {
            panic!("expected Close(Some(1009)), got {received:?}");
        };
        assert_eq!(frame.code, CloseCode::Size);
        // サーバの読み捨てに EOF を見せ、`close_grace` を待たずに終わらせる。
        drop(client);
        server.await.unwrap()
    };
    let result = tokio::time::timeout(TEST_TIMEOUT, exchange)
        .await
        .expect("exchange should finish");
    assert!(
        matches!(result, Err(WsError::Protocol(Error::Capacity(_)))),
        "expected a capacity error, got {result:?}"
    );
}

#[tokio::test]
async fn rejects_oversized_frame_with_min_buffer() {
    let config = min_buffer_config().with_max_frame_size(4_096);
    let messages = vec![Message::Binary(patterned(4_097, 0).into())];
    assert_rejected_with_1009(config, messages).await;
}

/// 各断片は `max_frame_size` 以内で、合計だけが `max_message_size` を超える。
#[tokio::test]
async fn rejects_oversized_message_with_min_buffer() {
    let config = min_buffer_config()
        .with_max_frame_size(4_096)
        .with_max_message_size(8_192);
    let messages = fragments(&patterned(8_193, 0), 4_096);
    assert_rejected_with_1009(config, messages).await;
}

/// 設定した大きさが、セッションの 1 回の read に渡るバッファ長として現れる。
#[tokio::test]
async fn configured_size_reaches_the_session() {
    let default_size = WebSocketConfig::default().read_buffer_size();
    for (config, expected) in [
        (min_buffer_config(), MIN_READ_BUFFER_SIZE),
        (WebSocketConfig::default(), default_size),
    ] {
        let session = spawn_session(config).await;
        let max_read_len = Arc::clone(&session.max_read_len);
        let payload = patterned(16, 0);
        let messages = vec![Message::Binary(payload.clone().into())];
        assert_echo(session, messages, vec![payload]).await;
        assert_eq!(max_read_len.load(Ordering::SeqCst), expected);
    }
}

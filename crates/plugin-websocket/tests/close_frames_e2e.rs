//! 相手の Close への応答と、エラーで終えるときの Close フレームの統合テスト（イシュー #1403）。
//!
//! 相手役は生のストリームを直接扱い、届いたバイト列をそのまま比べる（RFC 6455 5.5.1・7.1.7・7.4.1）。
//! 時間は仮想時間（`start_paused`）で進める。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_plugin_websocket::handler::{
    BoxFuture, CloseReason, FailureKind, WsConnContext, WsHandlerError, WsMessage,
    WsMessageHandler, WsOpenContext, WsOutcome, WsSender,
};
use fandhe_backend_plugin_websocket::{WebSocketConfig, WsError, handle_upgrade_with_peer_addr};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

const PIPE: usize = 1024;
/// 相手が閉じないときに、Close フレームの後の読み捨てを打ち切るまでの時間（無通信）。
const LINGER_IDLE: Duration = Duration::from_secs(2);

const REQUEST: &[u8] = b"GET /ws HTTP/1.1\r\n\
    Host: example.com\r\n\
    Upgrade: websocket\r\n\
    Connection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    Sec-WebSocket-Version: 13\r\n\
    \r\n";

/// `REQUEST` が送る `Sec-WebSocket-Key`。
const REQUEST_KEY: &[u8] = b"dGhlIHNhbXBsZSBub25jZQ==";

/// 101 応答のステータス行と、`Upgrade`・`Connection`・`Sec-WebSocket-Accept` の値を確かめる。
///
/// `Sec-WebSocket-Accept` は送った鍵から計算した値と一致することを確かめる
/// （RFC 6455 4.2.2 の例の値とも一致する）。
fn assert_101_response(response: &[u8]) {
    let text = std::str::from_utf8(response).expect("101 応答は ASCII");
    let mut lines = text.split("\r\n");
    let status = lines.next().unwrap_or_default();
    assert!(
        status.starts_with("HTTP/1.1 101 "),
        "ステータス行: {status:?}"
    );
    let header = |name: &str| -> String {
        let mut values = text
            .split("\r\n")
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_owned());
        let value = values
            .next()
            .unwrap_or_else(|| panic!("{name} がない: {text:?}"));
        assert!(values.next().is_none(), "{name} が複数ある: {text:?}");
        value
    };
    assert!(header("Upgrade").eq_ignore_ascii_case("websocket"));
    assert!(
        header("Connection")
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    );
    let accept = header("Sec-WebSocket-Accept");
    assert_eq!(accept, derive_accept_key(REQUEST_KEY));
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[derive(Default)]
struct Shared {
    closes: Mutex<Vec<CloseReason>>,
    sender: Mutex<Option<WsSender>>,
}

/// 受け取ったテキストに応じて動くハンドラ。
struct Scripted(Arc<Shared>);

impl WsMessageHandler for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn on_open(&self, ctx: WsOpenContext) {
        *self.0.sender.lock().unwrap() = Some(ctx.sender().clone());
    }

    fn on_message(&self, _msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        unreachable!("on_message_with_ctx を実装しているため呼ばれない")
    }

    fn on_message_with_ctx<'a>(
        &'a self,
        ctx: &'a WsConnContext,
        msg: WsMessage,
    ) -> BoxFuture<'a, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move {
            match msg {
                WsMessage::Text(text) if text == "close" => Ok(WsOutcome::Close),
                WsMessage::Text(text) if text == "fail" => {
                    Err(WsHandlerError::new("internal detail"))
                }
                WsMessage::Text(text) if text == "push-fail" => {
                    ctx.sender()
                        .send(WsMessage::Text("queued".into()))
                        .await
                        .unwrap();
                    Err(WsHandlerError::new("internal detail"))
                }
                other => Ok(WsOutcome::Reply(vec![other])),
            }
        })
    }

    fn on_close(&self, _ctx: &WsConnContext, reason: CloseReason) {
        self.0.closes.lock().unwrap().push(reason);
    }
}

struct Session {
    peer: DuplexStream,
    task: JoinHandle<Result<(), WsError>>,
    shared: Arc<Shared>,
    cancel: oneshot::Sender<()>,
}

impl Session {
    async fn start(config: WebSocketConfig) -> Self {
        let shared = Arc::new(Shared::default());
        let config = config.with_handler(Scripted(Arc::clone(&shared)));
        let head = match parse_request_head(REQUEST).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!(),
        };
        let (server, mut peer) = tokio::io::duplex(PIPE);
        let (cancel, cancelled) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let cancel = async move {
                if cancelled.await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            handle_upgrade_with_peer_addr(server, &head, Vec::new(), &config, cancel, None).await
        });

        let mut response = Vec::new();
        while !response.ends_with(b"\r\n\r\n") {
            response.push(peer.read_u8().await.expect("101 応答を読める"));
        }
        assert_101_response(&response);
        Self {
            peer,
            task,
            shared,
            cancel,
        }
    }

    fn sender(&self) -> WsSender {
        let sender = self.shared.sender.lock().unwrap();
        sender.clone().expect("on_open 済み")
    }

    /// `input` を送り、接続が閉じられるまでに届いたバイト列と終了の結果を返す。
    async fn exchange(mut self, input: &[u8]) -> (Vec<u8>, CloseReason, Result<(), WsError>) {
        self.peer.write_all(input).await.unwrap();
        let mut received = Vec::new();
        self.peer.read_to_end(&mut received).await.unwrap();
        // 相手も閉じる。
        drop(self.peer);
        let (reason, result) = finish(self.task, &self.shared).await;
        (received, reason, result)
    }
}

/// セッションの終了を待ち、`on_close` がちょうど 1 回呼ばれたことを確かめて理由を返す。
async fn finish(
    task: JoinHandle<Result<(), WsError>>,
    shared: &Shared,
) -> (CloseReason, Result<(), WsError>) {
    let result = tokio::time::timeout(Duration::from_secs(3600), task)
        .await
        .expect("セッションが終わる")
        .expect("panic しない");
    let closes = shared.closes.lock().unwrap();
    assert_eq!(closes.len(), 1, "on_close はちょうど 1 回: {closes:?}");
    (closes[0], result)
}

/// クライアントのフレーム（マスクの鍵は 0。payload は 125 バイト以下）。
fn client_frame(first_byte: u8, payload: &[u8]) -> Vec<u8> {
    let len = u8::try_from(payload.len()).expect("payload は 125 バイト以下");
    assert!(len <= 125, "payload は 125 バイト以下: {len}");
    let mut bytes = vec![first_byte, 0x80 | len, 0, 0, 0, 0];
    bytes.extend_from_slice(payload);
    bytes
}

/// サーバーが送る Close フレーム（理由は 123 バイト以下）。
fn server_close(code: u16, reason: &str) -> Vec<u8> {
    let len = u8::try_from(2 + reason.len()).expect("理由は 123 バイト以下");
    assert!(len <= 125, "理由は 123 バイト以下: {}", reason.len());
    let mut bytes = vec![0x88, len];
    bytes.extend_from_slice(&code.to_be_bytes());
    bytes.extend_from_slice(reason.as_bytes());
    bytes
}

const FIN_TEXT: u8 = 0x81;
const FIN_CLOSE: u8 = 0x88;

#[track_caller]
fn assert_about(elapsed: Duration, expected: Duration) {
    assert!(
        elapsed >= expected && elapsed < expected + Duration::from_secs(1),
        "expected about {expected:?}, got {elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn peer_close_is_answered_with_the_same_code() {
    let session = Session::start(WebSocketConfig::default()).await;
    let (received, reason, result) = session
        .exchange(&client_frame(FIN_CLOSE, &1000u16.to_be_bytes()))
        .await;
    assert_eq!(received, [0x88, 0x02, 0x03, 0xe8]);
    assert_eq!(reason, CloseReason::ClientClose);
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test(start_paused = true)]
async fn peer_close_without_code_is_answered_without_code() {
    let session = Session::start(WebSocketConfig::default()).await;
    let (received, reason, _) = session.exchange(&client_frame(FIN_CLOSE, b"")).await;
    assert_eq!(received, [0x88, 0x00]);
    assert_eq!(reason, CloseReason::ClientClose);
}

/// 応答を受け取らない相手でも `close_grace` で終わる。
#[tokio::test(start_paused = true)]
async fn close_reply_is_bounded_by_close_grace() {
    let config = WebSocketConfig::default().with_close_grace(Duration::from_secs(4));
    let mut session = Session::start(config).await;
    // ヘッダ 4 バイトと合わせて、ちょうど `PIPE` を埋める push。送信自体は終わる。
    let sender = session.sender();
    sender
        .send(WsMessage::Binary(vec![0; PIPE - 4]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;

    let started = Instant::now();
    let close = client_frame(FIN_CLOSE, &1000u16.to_be_bytes());
    session.peer.write_all(&close).await.unwrap();
    // 応答の送信を待つ間も、送信キューは閉じている。
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert!(sender.send(WsMessage::Text("late".into())).await.is_err());
    let (reason, result) = finish(session.task, &session.shared).await;
    assert_eq!(reason, CloseReason::ClientClose);
    assert!(result.is_ok(), "{result:?}");
    assert_about(started.elapsed(), Duration::from_secs(4));
}

#[tokio::test(start_paused = true)]
async fn protocol_violation_is_reported_as_1002() {
    let unmasked = vec![FIN_TEXT, 1, b'a'];
    let cases = [
        ("予約ビット", client_frame(FIN_TEXT | 0x40, b"a")),
        ("未定義の opcode", client_frame(0x83, b"a")),
        ("先頭のない継続フレーム", client_frame(0x80, b"a")),
        ("マスクなし", unmasked),
        ("1 バイトの Close", client_frame(FIN_CLOSE, b"a")),
    ];
    for (name, input) in cases {
        let session = Session::start(WebSocketConfig::default()).await;
        let (received, reason, result) = session.exchange(&input).await;
        assert_eq!(received, server_close(1002, "protocol error"), "{name}");
        assert_eq!(reason, CloseReason::Failed(FailureKind::Protocol), "{name}");
        assert!(matches!(result, Err(WsError::Protocol(_))), "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn invalid_utf8_is_reported_as_1007() {
    let cases = [
        ("テキスト", client_frame(FIN_TEXT, &[0xff])),
        ("Close の理由", client_frame(FIN_CLOSE, &[0x03, 0xe8, 0xff])),
    ];
    for (name, input) in cases {
        let session = Session::start(WebSocketConfig::default()).await;
        let (received, reason, result) = session.exchange(&input).await;
        assert_eq!(received, server_close(1007, "invalid utf-8"), "{name}");
        assert_eq!(reason, CloseReason::Failed(FailureKind::Protocol), "{name}");
        assert!(matches!(result, Err(WsError::Protocol(_))), "{name}");
    }
}

/// 理由は固定の文字列で、ハンドラのエラーの内容を含まない。キュー済みの push は Close より先に届く。
#[tokio::test(start_paused = true)]
async fn handler_error_is_reported_as_1011_after_queued_pushes() {
    let close = server_close(1011, "internal error");
    let queued = [&[FIN_TEXT, 6][..], b"queued", &close].concat();
    for (input, expected) in [("fail", close), ("push-fail", queued)] {
        let session = Session::start(WebSocketConfig::default()).await;
        let (received, reason, result) = session
            .exchange(&client_frame(FIN_TEXT, input.as_bytes()))
            .await;
        assert_eq!(received, expected, "{input}");
        assert_eq!(reason, CloseReason::Failed(FailureKind::Handler));
        assert!(matches!(result, Err(WsError::Handler(_))), "{result:?}");
    }
}

/// Close を受け取っても閉じない相手は、短い読み捨ての後に打ち切る（`close_grace` まで待たない）。
#[tokio::test(start_paused = true)]
async fn error_close_does_not_wait_for_a_silent_peer() {
    for input in [
        client_frame(FIN_TEXT, b"fail"),
        client_frame(FIN_TEXT, &[0xff]),
    ] {
        let mut session = Session::start(WebSocketConfig::default()).await;
        let started = Instant::now();
        session.peer.write_all(&input).await.unwrap();
        // push の送信側は、読み捨ての終わりを待たずに切断を知る。
        session.sender().closed().await;
        assert_about(started.elapsed(), Duration::ZERO);
        let (reason, _) = finish(session.task, &session.shared).await;
        assert!(matches!(reason, CloseReason::Failed(_)), "{reason:?}");
        assert_about(started.elapsed(), LINGER_IDLE);
    }
}

/// 受信しない相手への Close は `close_grace` で打ち切る。
#[tokio::test(start_paused = true)]
async fn handler_error_with_a_blocked_peer_ends_at_close_grace() {
    let config = WebSocketConfig::default().with_close_grace(Duration::from_secs(4));
    let mut session = Session::start(config).await;
    session
        .sender()
        .send(WsMessage::Binary(vec![0; PIPE - 4]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;
    let started = Instant::now();
    let input = client_frame(FIN_TEXT, b"fail");
    session.peer.write_all(&input).await.unwrap();
    let (reason, _) = finish(session.task, &session.shared).await;
    assert_eq!(reason, CloseReason::Failed(FailureKind::Handler));
    assert_about(started.elapsed(), Duration::from_secs(4));
}

/// Close なしに切断した相手には何も送らない。
#[tokio::test(start_paused = true)]
async fn eof_without_close_sends_nothing() {
    let mut session = Session::start(WebSocketConfig::default()).await;
    session.peer.shutdown().await.unwrap();
    let (received, reason, _) = session.exchange(b"").await;
    assert!(received.is_empty(), "{received:?}");
    assert_eq!(reason, CloseReason::Eof);
}

/// `Duration::MAX` を渡しても、どの終了経路でも panic しない。
#[tokio::test(start_paused = true)]
async fn max_durations_do_not_panic() {
    let config = WebSocketConfig::default()
        .with_idle_timeout(Duration::MAX)
        .with_close_grace(Duration::MAX);

    let cases = [
        (
            client_frame(FIN_CLOSE, &1000u16.to_be_bytes()),
            CloseReason::ClientClose,
        ),
        (client_frame(FIN_TEXT, b"close"), CloseReason::HandlerClose),
        (
            client_frame(FIN_TEXT, b"fail"),
            CloseReason::Failed(FailureKind::Handler),
        ),
        (
            client_frame(FIN_TEXT, &[0xff]),
            CloseReason::Failed(FailureKind::Protocol),
        ),
    ];
    for (input, expected) in cases {
        let mut session = Session::start(config.clone()).await;
        // 受信のたびにアイドルの期限を計算し直す経路も通す。
        let echo = client_frame(FIN_TEXT, b"hi");
        session.peer.write_all(&echo).await.unwrap();
        let mut reply = [0; 4];
        session.peer.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, [FIN_TEXT, 2, b'h', b'i']);
        let (_, reason, _) = session.exchange(&input).await;
        assert_eq!(reason, expected);
    }

    let close_reply = client_frame(FIN_CLOSE, &1000u16.to_be_bytes());
    let session = Session::start(config.clone()).await;
    session.sender().close(1000, "bye").await.unwrap();
    let (_, reason, _) = session.exchange(&close_reply).await;
    assert_eq!(reason, CloseReason::SenderClose);

    let mut session = Session::start(config).await;
    let (unused, _) = oneshot::channel();
    std::mem::replace(&mut session.cancel, unused)
        .send(())
        .unwrap();
    let mut close = vec![0; server_close(1001, "going away").len()];
    session.peer.read_exact(&mut close).await.unwrap();
    assert_eq!(close, server_close(1001, "going away"));
    let (_, reason, _) = session.exchange(&close_reply).await;
    assert_eq!(reason, CloseReason::Cancelled);
}

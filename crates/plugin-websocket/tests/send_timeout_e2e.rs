//! セッション中の送信にかける時間の上限（`WebSocketConfig::with_send_timeout`）の統合テスト（イシュー #1402）。
//!
//! `tokio::io::duplex` と仮想時間（`start_paused`）で駆動し、実時間の待ちは使わない。相手役は生のストリームを
//! 直接扱い、受信する量と速さを決める。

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

/// 送る側・受ける側それぞれの duplex の容量。
const PIPE: usize = 1024;
/// `PIPE` に収まらない送信の大きさ。
const LARGE: usize = 64 * 1024;
/// 既定の上限。
const DEFAULT_LIMIT: Duration = Duration::from_secs(120);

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

/// メッセージを受け取ったときの動作。
#[derive(Clone, Copy)]
enum OnMessage {
    /// `LARGE` バイトを返信する。
    Reply,
    /// 受け取ったものをそのまま返信する。
    Echo,
    /// `LARGE` バイトを push してから、`WsOutcome::Close` を返す。
    PushAndClose,
    /// `LARGE` バイトを push してから、`Err` を返す。
    PushAndFail,
    /// `LARGE` バイトの push と `WsSender::close` の後に返信する。
    PushSenderCloseAndReply,
    /// ハンドラの中から `LARGE` バイトを push し、そのまま戻らない。
    PushAndWait,
}

#[derive(Default)]
struct Shared {
    closes: Mutex<Vec<CloseReason>>,
    sender: Mutex<Option<WsSender>>,
}

struct Probe {
    shared: Arc<Shared>,
    on_message: OnMessage,
}

fn large() -> WsMessage {
    WsMessage::Binary(vec![7; LARGE])
}

impl WsMessageHandler for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn on_open(&self, ctx: WsOpenContext) {
        *self.shared.sender.lock().unwrap() = Some(ctx.sender().clone());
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
            match self.on_message {
                OnMessage::Reply => Ok(WsOutcome::Reply(vec![large()])),
                OnMessage::Echo => Ok(WsOutcome::Reply(vec![msg])),
                OnMessage::PushAndClose => {
                    ctx.sender().try_send(large()).unwrap();
                    Ok(WsOutcome::Close)
                }
                OnMessage::PushAndFail => {
                    ctx.sender().try_send(large()).unwrap();
                    Err(WsHandlerError::new("failed"))
                }
                OnMessage::PushSenderCloseAndReply => {
                    ctx.sender().try_send(large()).unwrap();
                    ctx.sender().close(1000, "bye").await.unwrap();
                    Ok(WsOutcome::Reply(vec![msg]))
                }
                OnMessage::PushAndWait => {
                    let _ = ctx.sender().send(large()).await;
                    std::future::pending().await
                }
            }
        })
    }

    fn on_close(&self, _ctx: &WsConnContext, reason: CloseReason) {
        self.shared.closes.lock().unwrap().push(reason);
    }
}

struct Session {
    peer: DuplexStream,
    task: JoinHandle<Result<(), WsError>>,
    shared: Arc<Shared>,
    cancel: oneshot::Sender<()>,
}

impl Session {
    /// 101 応答を読み終えた状態のセッションを始める。
    async fn start(config: WebSocketConfig, on_message: OnMessage) -> Self {
        let shared = Arc::new(Shared::default());
        let config = config.with_handler(Probe {
            shared: Arc::clone(&shared),
            on_message,
        });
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
        self.shared
            .sender
            .lock()
            .unwrap()
            .clone()
            .expect("on_open 済み")
    }

    /// セッションの終了を待ち、`on_close` に渡った理由を返す。ちょうど 1 回であることも確かめる。
    async fn finish(self) -> (CloseReason, Result<(), WsError>) {
        // 仮想時間なので、待つ長さは実行時間に影響しない。
        let result = tokio::time::timeout(Duration::from_secs(24 * 3600), self.task)
            .await
            .expect("送信の上限でセッションが終わる")
            .expect("panic しない");
        let closes = self.shared.closes.lock().unwrap();
        assert_eq!(closes.len(), 1, "on_close はちょうど 1 回: {closes:?}");
        (closes[0], result)
    }
}

/// クライアントのフレーム（マスクの鍵は 0。payload は 125 バイト以下）。
fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let len = u8::try_from(payload.len()).unwrap();
    assert!(len <= 125);
    let mut bytes = vec![0x80 | opcode, 0x80 | len, 0, 0, 0, 0];
    bytes.extend_from_slice(payload);
    bytes
}

const TEXT: u8 = 0x1;
const PING: u8 = 0x9;

/// Pong の送信が待ちになるまで Ping を書き、書けたフレームの数を返す。
async fn write_pings_until_blocked(peer: &mut DuplexStream, max: usize) -> usize {
    let ping = frame(PING, &[b'p'; 125]);
    for sent in 0..max {
        if tokio::time::timeout(Duration::from_secs(1), peer.write_all(&ping))
            .await
            .is_err()
        {
            return sent;
        }
    }
    max
}

#[track_caller]
fn assert_about(elapsed: Duration, expected: Duration) {
    assert!(
        elapsed >= expected && elapsed < expected + Duration::from_secs(1),
        "expected about {expected:?}, got {elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn reply_is_bounded_by_default() {
    let mut session = Session::start(WebSocketConfig::default(), OnMessage::Reply).await;
    session.peer.write_all(&frame(TEXT, b"go")).await.unwrap();
    let started = Instant::now();
    let (reason, result) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert!(result.is_ok(), "{result:?}");
    assert_about(started.elapsed(), DEFAULT_LIMIT);
}

#[tokio::test(start_paused = true)]
async fn push_is_bounded_by_default() {
    let session = Session::start(WebSocketConfig::default(), OnMessage::Reply).await;
    let started = Instant::now();
    session.sender().send(large()).await.unwrap();
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert_about(started.elapsed(), DEFAULT_LIMIT);
}

#[tokio::test(start_paused = true)]
async fn push_inside_handler_is_bounded_by_default() {
    let mut session = Session::start(WebSocketConfig::default(), OnMessage::PushAndWait).await;
    session.peer.write_all(&frame(TEXT, b"go")).await.unwrap();
    let started = Instant::now();
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert_about(started.elapsed(), DEFAULT_LIMIT);
}

/// Pong を送り終えてから次の受信へ進み、Pong の送信にも上限が付く。
#[tokio::test(start_paused = true)]
async fn pong_is_sent_before_reading_next_frame_and_is_bounded() {
    let mut session = Session::start(WebSocketConfig::default(), OnMessage::Reply).await;
    let started = Instant::now();
    let sent = write_pings_until_blocked(&mut session.peer, 10_000).await;
    // 受信バッファ（既定 128 KiB）と両方向の duplex（各 1 KiB）に入る数より大きい値と比べる。
    assert!(sent < 2_000, "{sent} フレームを書けた");
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert_about(started.elapsed(), DEFAULT_LIMIT);
}

/// 受信している相手には、Ping の数だけ順に Pong が届く。
#[tokio::test(start_paused = true)]
async fn every_ping_is_answered_in_order() {
    let mut session = Session::start(WebSocketConfig::default(), OnMessage::Reply).await;
    for i in 0..100u8 {
        session.peer.write_all(&frame(PING, &[i])).await.unwrap();
    }
    for i in 0..100u8 {
        let mut pong = [0; 3];
        session.peer.read_exact(&mut pong).await.unwrap();
        assert_eq!(pong, [0x8a, 1, i]);
    }
}

/// 読み続けていても、1 回の送信の全体が上限を超えたら終わる。
#[tokio::test(start_paused = true)]
async fn slow_reader_is_cut_at_the_total_limit() {
    let session = Session::start(WebSocketConfig::default(), OnMessage::Reply).await;
    let started = Instant::now();
    session.sender().send(large()).await.unwrap();
    let Session {
        mut peer,
        task,
        shared,
        cancel,
    } = session;
    let reader = tokio::spawn(async move {
        // 毎秒 1 バイト。
        while peer.read_u8().await.is_ok() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let session = Session {
        peer: tokio::io::duplex(1).0,
        task,
        shared,
        cancel,
    };
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert_about(started.elapsed(), DEFAULT_LIMIT);
    reader.abort();
}

/// 遅くても上限までに読み終える相手には、全体が届いてセッションが続く。
#[tokio::test(start_paused = true)]
async fn slow_reader_within_the_limit_receives_everything() {
    // 相手は何も送らないので、アイドルの上限は外す。
    let config = WebSocketConfig::default().without_idle_timeout();
    let mut session = Session::start(config, OnMessage::Reply).await;
    for _ in 0..2 {
        session.sender().send(large()).await.unwrap();
        // ヘッダ 10 バイト + 本体を、約 64 秒かけて読む。
        let mut message = vec![0; 10 + LARGE];
        for chunk in message.chunks_mut(1024) {
            session.peer.read_exact(chunk).await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(message[..2], [0x82, 127]);
        assert!(message[10..].iter().all(|&b| b == 7));
    }
    assert!(!session.task.is_finished());
}

#[tokio::test(start_paused = true)]
async fn send_timeout_is_configurable() {
    let config = WebSocketConfig::default()
        .with_send_timeout(Duration::from_secs(5))
        .unwrap();
    let session = Session::start(config, OnMessage::Reply).await;
    let started = Instant::now();
    session.sender().send(large()).await.unwrap();
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert_about(started.elapsed(), Duration::from_secs(5));
}

/// 極小の上限でも、すぐ終わる返信と Pong は届く。待ちになる送信は `SendTimeout` で終わる。
#[tokio::test(start_paused = true)]
async fn tiny_send_timeout_only_affects_sends_that_wait() {
    let config = WebSocketConfig::default()
        .with_send_timeout(Duration::from_nanos(1))
        .unwrap();
    let mut session = Session::start(config, OnMessage::Echo).await;
    session.peer.write_all(&frame(TEXT, b"hi")).await.unwrap();
    session.peer.write_all(&frame(PING, b"p")).await.unwrap();
    let mut received = [0; 7];
    session.peer.read_exact(&mut received).await.unwrap();
    assert_eq!(&received, b"\x81\x02hi\x8a\x01p");

    let started = Instant::now();
    session.sender().send(large()).await.unwrap();
    let (reason, result) = session.finish().await;
    assert_eq!(reason, CloseReason::SendTimeout);
    assert!(result.is_ok(), "{result:?}");
    assert_about(started.elapsed(), Duration::ZERO);
}

/// `Duration::MAX` は panic せず、1 日待っても打ち切らない。
#[tokio::test(start_paused = true)]
async fn max_send_timeout_does_not_panic_or_fire() {
    let config = WebSocketConfig::default()
        .with_send_timeout(Duration::MAX)
        .unwrap();
    let session = Session::start(config, OnMessage::Reply).await;
    session.sender().send(large()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
    assert!(!session.task.is_finished());
}

/// 実時間のランタイムでも、`Duration::MAX` の上限で待ちに入った送信は、相手が読めば最後まで届く。
#[tokio::test]
async fn max_limits_work_on_a_real_clock() {
    let hour = Duration::from_secs(3600);
    for config in [
        WebSocketConfig::default()
            .with_send_timeout(Duration::MAX)
            .unwrap(),
        WebSocketConfig::default()
            .with_ping_interval(hour, Duration::MAX)
            .unwrap(),
    ] {
        let mut session = Session::start(config, OnMessage::Reply).await;
        session.sender().send(large()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!session.task.is_finished());
        let mut message = vec![0; 10 + LARGE];
        tokio::time::timeout(
            Duration::from_secs(10),
            session.peer.read_exact(&mut message),
        )
        .await
        .expect("送信が再開する")
        .unwrap();
        assert!(message[10..].iter().all(|&b| b == 7));
    }
}

/// `WsSender::close` の前に積んだ push の送信は、`send_timeout` と `close_grace` の早い方で打ち切る。
/// 終了理由は、先に達した上限で決まる。受信待ちでもハンドラの中でも同じ。
#[tokio::test(start_paused = true)]
async fn push_before_sender_close_is_bounded_by_the_earlier_limit() {
    let (short, long) = (Duration::from_secs(2), Duration::from_secs(8));
    for (send_timeout, close_grace, expected) in [
        (short, long, CloseReason::SendTimeout),
        (long, short, CloseReason::SenderClose),
    ] {
        let config = WebSocketConfig::default()
            .with_send_timeout(send_timeout)
            .unwrap()
            .with_close_grace(close_grace);

        let session = Session::start(config.clone(), OnMessage::Reply).await;
        let started = Instant::now();
        session.sender().send(large()).await.unwrap();
        session.sender().close(1000, "bye").await.unwrap();
        let (reason, _) = session.finish().await;
        assert_eq!(reason, expected);
        assert_about(started.elapsed(), short);

        let mut session = Session::start(config, OnMessage::PushSenderCloseAndReply).await;
        let started = Instant::now();
        session.peer.write_all(&frame(TEXT, b"go")).await.unwrap();
        let (reason, _) = session.finish().await;
        assert_eq!(reason, expected);
        assert_about(started.elapsed(), short);
    }
}

/// ハンドラが `WsOutcome::Close`・`Err` を返した後の排出は、`send_timeout` が短くても `close_grace` が上限になる。
#[tokio::test(start_paused = true)]
async fn drain_after_handler_end_is_bounded_by_close_grace_only() {
    let close_grace = Duration::from_secs(8);
    let config = WebSocketConfig::default()
        .with_send_timeout(Duration::from_secs(2))
        .unwrap()
        .with_close_grace(close_grace);
    for (on_message, expected) in [
        (OnMessage::PushAndClose, CloseReason::HandlerClose),
        (
            OnMessage::PushAndFail,
            CloseReason::Failed(FailureKind::Handler),
        ),
    ] {
        let mut session = Session::start(config.clone(), on_message).await;
        let started = Instant::now();
        session.peer.write_all(&frame(TEXT, b"go")).await.unwrap();
        let (reason, _) = session.finish().await;
        assert_eq!(reason, expected);
        assert_about(started.elapsed(), close_grace);
    }
}

/// Ping keepalive を設定すると、設定の順序によらず `pong_timeout` が上限になる。Pong の送信も同じ。
#[tokio::test(start_paused = true)]
async fn pong_timeout_takes_precedence_when_ping_is_configured() {
    let interval = Duration::from_secs(3600);
    let pong_timeout = Duration::from_secs(10);
    let send_timeout = Duration::from_secs(3);
    let configs = [
        WebSocketConfig::default()
            .with_send_timeout(send_timeout)
            .unwrap()
            .with_ping_interval(interval, pong_timeout)
            .unwrap(),
        WebSocketConfig::default()
            .with_ping_interval(interval, pong_timeout)
            .unwrap()
            .with_send_timeout(send_timeout)
            .unwrap(),
    ];
    for config in configs {
        let session = Session::start(config.clone(), OnMessage::Reply).await;
        let started = Instant::now();
        session.sender().send(large()).await.unwrap();
        let (reason, _) = session.finish().await;
        assert_eq!(reason, CloseReason::PongTimeout);
        assert_about(started.elapsed(), pong_timeout);

        let mut session = Session::start(config, OnMessage::Reply).await;
        let started = Instant::now();
        write_pings_until_blocked(&mut session.peer, 10_000).await;
        let (reason, _) = session.finish().await;
        assert_eq!(reason, CloseReason::PongTimeout);
        assert_about(started.elapsed(), pong_timeout);
    }
}

/// Pong を送っている間もキャンセルが効く（Close の送信は `close_grace` が上限）。
#[tokio::test(start_paused = true)]
async fn cancel_interrupts_pong() {
    let config = WebSocketConfig::default().with_close_grace(Duration::from_secs(4));
    let mut session = Session::start(config, OnMessage::Reply).await;
    write_pings_until_blocked(&mut session.peer, 10_000).await;
    let started = Instant::now();
    let (unused, _) = oneshot::channel();
    std::mem::replace(&mut session.cancel, unused)
        .send(())
        .unwrap();
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::Cancelled);
    assert_about(started.elapsed(), Duration::from_secs(4));
}

/// Pong を送っている間も `WsSender::close` が効き、要求から `close_grace` で終わる。
#[tokio::test(start_paused = true)]
async fn sender_close_bounds_pong() {
    let config = WebSocketConfig::default().with_close_grace(Duration::from_secs(4));
    let mut session = Session::start(config, OnMessage::Reply).await;
    write_pings_until_blocked(&mut session.peer, 10_000).await;
    let started = Instant::now();
    session.sender().close(1000, "bye").await.unwrap();
    let (reason, _) = session.finish().await;
    assert_eq!(reason, CloseReason::SenderClose);
    assert_about(started.elapsed(), Duration::from_secs(4));
}

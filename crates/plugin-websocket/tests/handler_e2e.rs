//! E2E テスト（Issue #179、親 #91）: ユーザー定義 `WsMessageHandler` の委譲・
//! `WsOutcome::Reply`（複数/空返信）・`WsOutcome::Close`・ハンドラエラー・
//! 既定エコー回帰・サイズ上限維持を、`handshake_e2e.rs` と同型
//! （`tokio::io::duplex` + tokio-tungstenite クライアント）で検証する。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_plugin_websocket::handler::{
    WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
};
use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use tokio::io::AsyncReadExt;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

/// 有効な `GET /ws` アップグレードリクエストの生バイト列を返す
/// （`handshake_e2e.rs` と同一のテスト用固定リクエスト）。
fn handshake_request_bytes() -> &'static [u8] {
    b"GET /ws HTTP/1.1\r\n\
      Host: example.com\r\n\
      Upgrade: websocket\r\n\
      Connection: Upgrade\r\n\
      Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
      Sec-WebSocket-Version: 13\r\n\
      \r\n"
}

async fn read_http_response_line<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> String {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).await.expect("read response byte");
        assert_ne!(n, 0, "stream closed before response terminator");
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8(buf).expect("response must be valid utf-8")
}

/// Text メッセージを反転して返す（Binary はそのまま返す）カスタムハンドラ。
struct ReverseHandler;

impl WsMessageHandler for ReverseHandler {
    fn name(&self) -> &'static str {
        "reverse"
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move {
            let reply = match msg {
                WsMessage::Text(t) => WsMessage::Text(t.chars().rev().collect()),
                other => other,
            };
            Ok(WsOutcome::Reply(vec![reply]))
        })
    }
}

/// 受信 1 件につき複数返信を返すハンドラ（順序保証の検証用）。
struct MultiReplyHandler;

impl WsMessageHandler for MultiReplyHandler {
    fn name(&self) -> &'static str {
        "multi-reply"
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move {
            let WsMessage::Text(t) = msg else {
                return Ok(WsOutcome::Reply(vec![]));
            };
            Ok(WsOutcome::Reply(vec![
                WsMessage::Text(format!("{t}-1")),
                WsMessage::Text(format!("{t}-2")),
            ]))
        })
    }
}

/// 受信メッセージが `"silent"` のときは無返信で継続し、それ以外はエコーする
/// ハンドラ（`WsOutcome::Reply(vec![])` 後も次メッセージを処理できることの
/// 検証用）。
struct SilentThenEchoHandler;

impl WsMessageHandler for SilentThenEchoHandler {
    fn name(&self) -> &'static str {
        "silent-then-echo"
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move {
            if matches!(&msg, WsMessage::Text(t) if t == "silent") {
                Ok(WsOutcome::Reply(vec![]))
            } else {
                Ok(WsOutcome::Reply(vec![msg]))
            }
        })
    }
}

/// 受信するとサーバ起点で Close するハンドラ。
struct CloseOnMessageHandler;

impl WsMessageHandler for CloseOnMessageHandler {
    fn name(&self) -> &'static str {
        "close-on-message"
    }

    fn on_message(&self, _msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Close) })
    }
}

/// `on_open` で受け取った `WsSender` をクローンして `tokio::spawn` した
/// タスクから push するハンドラ（イシュー #671）。
struct PushOnOpenHandler;

impl WsMessageHandler for PushOnOpenHandler {
    fn name(&self) -> &'static str {
        "push-on-open"
    }

    fn on_open(&self, ctx: WsOpenContext) {
        let sender = ctx.sender().clone();
        tokio::spawn(async move {
            let _ = sender
                .send(WsMessage::Text("push from on_open".to_string()))
                .await;
        });
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// `on_open` の呼び出し回数を数えるハンドラ（1 セッションにつき 1 回のみ
/// 呼ばれることを検証する）。
struct CountingOnOpenHandler {
    count: Arc<AtomicUsize>,
}

impl WsMessageHandler for CountingOnOpenHandler {
    fn name(&self) -> &'static str {
        "counting-on-open"
    }

    fn on_open(&self, _ctx: WsOpenContext) {
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// `on_open` が呼ばれたら `flag` を立てるハンドラ（呼ばれない経路の検証用）。
struct FlagOnOpenHandler {
    flag: Arc<AtomicBool>,
}

impl WsMessageHandler for FlagOnOpenHandler {
    fn name(&self) -> &'static str {
        "flag-on-open"
    }

    fn on_open(&self, _ctx: WsOpenContext) {
        self.flag.store(true, Ordering::SeqCst);
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// `on_open` で `ctx.params()` を全件記録するハンドラ（イシュー #676）。
/// セッション終了後にテストが記録内容を検証できるよう `Arc<Mutex<_>>` へ
/// 保持する。
struct CapturingParamsHandler {
    captured: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

impl WsMessageHandler for CapturingParamsHandler {
    fn name(&self) -> &'static str {
        "capturing-params"
    }

    fn on_open(&self, ctx: WsOpenContext) {
        let params: Vec<(String, String)> = ctx
            .params()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        *self.captured.lock().unwrap() = params;
    }

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// 常にエラーを返すハンドラ（`WsError::Handler` への変換・接続クローズを
/// 検証する）。
struct FailingHandler;

impl WsMessageHandler for FailingHandler {
    fn name(&self) -> &'static str {
        "failing"
    }

    fn on_message(&self, _msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Err(WsHandlerError::new("boom")) })
    }
}

/// テスト共通: ハンドシェイクを成立させ、クライアント側 `WebSocketStream` と
/// サーバ側の `handle_upgrade_with_peer_addr` タスクを返す。
async fn spawn_session(
    config: WebSocketConfig,
) -> (
    WebSocketStream<tokio::io::DuplexStream>,
    tokio::task::JoinHandle<Result<(), fandhe_backend_plugin_websocket::WsError>>,
) {
    let head = match parse_request_head(handshake_request_bytes()).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!(),
    };
    let (server_side, mut client_side) = tokio::io::duplex(64 * 1024);
    let server_task = tokio::spawn(async move {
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

    let response = read_http_response_line(&mut client_side).await;
    assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));

    let client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    (client, server_task)
}

/// `spawn_session` の可変パス版（イシュー #676）。`request_target`
/// （例: `/devtools/page/XYZ` や `/devtools/page/XYZ?token=abc`）を含む
/// リクエストでハンドシェイクを成立させる。
async fn spawn_session_with_request_target(
    config: WebSocketConfig,
    request_target: &str,
) -> (
    WebSocketStream<tokio::io::DuplexStream>,
    tokio::task::JoinHandle<Result<(), fandhe_backend_plugin_websocket::WsError>>,
) {
    let request = format!(
        "GET {request_target} HTTP/1.1\r\n\
         Host: example.com\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\
         \r\n"
    );
    let head = match parse_request_head(request.as_bytes()).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!(),
    };
    let (server_side, mut client_side) = tokio::io::duplex(64 * 1024);
    let server_task = tokio::spawn(async move {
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

    let response = read_http_response_line(&mut client_side).await;
    // AGENTS.md「アサーション網羅性」節: ステータス行だけでなく、101 応答が
    // 契約する必須ヘッダ（`Upgrade`/`Connection`/`Sec-WebSocket-Accept`）と
    // ボディなし条件（ヘッダ終端 `\r\n\r\n` 直後で応答が終わること）も検証する
    // （固定テスト鍵 `dGhlIHNhbXBsZSBub25jZQ==` に対する `Sec-WebSocket-Accept`
    // 値は `handshake_e2e.rs`・`handshake.rs` の RFC 6455 4.2.2 既知ベクタと同値）。
    assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    assert!(response.contains("Upgrade: websocket\r\n"));
    assert!(response.contains("Connection: Upgrade\r\n"));
    assert!(response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
    assert!(
        response.ends_with("\r\n\r\n"),
        "101 応答はヘッダ終端直後にボディなしで終わる: {response:?}"
    );

    let client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    (client, server_task)
}

/// ケース 1: カスタムハンドラ（Text 反転）が Text/Binary 双方で反映される。
#[tokio::test]
async fn custom_handler_transforms_text_and_passes_through_binary() {
    let config = WebSocketConfig::default().with_handler(ReverseHandler);
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("hello".into()))
        .await
        .expect("send text");
    let echoed = client.next().await.expect("reply").expect("no error");
    assert_eq!(echoed, Message::Text("olleh".into()));

    client
        .send(Message::Binary(vec![9, 8, 7].into()))
        .await
        .expect("send binary");
    let echoed = client.next().await.expect("reply").expect("no error");
    assert_eq!(echoed, Message::Binary(vec![9, 8, 7].into()));

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

/// ケース 2: `WsOutcome::Reply(vec![...])` の複数返信が順序どおり届く。
#[tokio::test]
async fn multiple_replies_are_delivered_in_order() {
    let config = WebSocketConfig::default().with_handler(MultiReplyHandler);
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("x".into()))
        .await
        .expect("send text");

    let first = client.next().await.expect("first reply").expect("no error");
    let second = client
        .next()
        .await
        .expect("second reply")
        .expect("no error");
    assert_eq!(first, Message::Text("x-1".into()));
    assert_eq!(second, Message::Text("x-2".into()));

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

/// ケース 3: `WsOutcome::Reply(vec![])`（無返信継続）後も次メッセージを
/// 処理できる。
#[tokio::test]
async fn empty_reply_keeps_session_alive_for_next_message() {
    let config = WebSocketConfig::default().with_handler(SilentThenEchoHandler);
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("silent".into()))
        .await
        .expect("send silent");
    client
        .send(Message::Text("audible".into()))
        .await
        .expect("send audible");

    // "silent" には返信がないため、次に届くのは "audible" のエコーのみ。
    let echoed = client.next().await.expect("reply").expect("no error");
    assert_eq!(echoed, Message::Text("audible".into()));

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

/// ケース 4: `WsOutcome::Close` でサーバ起点の Close ハンドシェイクが完了する。
#[tokio::test]
async fn server_initiated_close_completes_handshake() {
    let config = WebSocketConfig::default().with_handler(CloseOnMessageHandler);
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("anything".into()))
        .await
        .expect("send text");

    // サーバが Close フレームを送出する。クライアント側の tokio-tungstenite
    // は Close 受信時に自動で Close 応答を返す（tungstenite の既定動作）。
    let closed = client.next().await;
    match closed {
        Some(Ok(Message::Close(_))) | None => {}
        other => panic!("expected close frame or stream end, got {other:?}"),
    }

    let result = server_task.await.unwrap();
    assert!(
        result.is_ok(),
        "server-initiated close should end cleanly: {result:?}"
    );
}

/// ケース 5: ハンドラ `Err` で接続がクローズされ `handle_upgrade_with_peer_addr` が
/// `WsError::Handler` を返す。
#[tokio::test]
async fn handler_error_closes_connection_as_handler_error() {
    let config = WebSocketConfig::default().with_handler(FailingHandler);
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("trigger".into()))
        .await
        .expect("send text");

    // サーバはハンドラエラーで接続を閉じるため、クライアント側の以降の
    // 受信はエラーまたはストリーム終端になる。
    let _ = client.next().await;

    let result = server_task.await.unwrap();
    match result {
        Err(fandhe_backend_plugin_websocket::WsError::Handler(_)) => {}
        other => panic!("expected WsError::Handler, got {other:?}"),
    }
}

/// ケース 6（回帰）: `WebSocketConfig::default()`（ハンドラ未指定）で従来
/// どおりエコーする。
#[tokio::test]
async fn default_config_still_echoes() {
    let config = WebSocketConfig::default();
    assert_eq!(config.handler_name(), "echo");
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("regression".into()))
        .await
        .expect("send text");
    let echoed = client.next().await.expect("reply").expect("no error");
    assert_eq!(echoed, Message::Text("regression".into()));

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

/// ケース 7（回帰）: サイズ上限超過メッセージがハンドラへ届く前に拒否される
/// （既存 DoS 上限の維持）。ハンドラが呼ばれていれば `WsOutcome::Reply` で
/// 巨大メッセージがそのまま返るはずだが、上限超過はプロトコルエラーとして
/// tungstenite 側で拒否されるため、クライアントはエコーではなく Close
/// 1009（イシュー #719。詳細な検証は `tests/message_too_big.rs` を参照）を
/// 観測する。
#[tokio::test]
async fn oversized_message_is_rejected_before_reaching_handler() {
    let config = WebSocketConfig::default()
        .with_max_message_size(16)
        .with_handler(ReverseHandler);
    let (mut client, server_task) = spawn_session(config).await;

    // max_message_size(16) を超える 32 バイトの Text を送る。
    let oversized = "a".repeat(32);
    client
        .send(Message::Text(oversized.clone().into()))
        .await
        .expect("send oversized text");

    // ReverseHandler が呼ばれていれば逆順文字列がエコーされるはずだが、
    // 上限超過はハンドラ到達前に拒否されるため、そのメッセージ内容の
    // エコーは届かず Close 1009 を観測する。
    let next = client.next().await;
    let reversed: String = oversized.chars().rev().collect();
    match next {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(
                frame.code,
                tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Size,
                "oversized message must be rejected with close code 1009"
            );
        }
        Some(Ok(Message::Text(text))) => {
            assert_ne!(
                text.as_str(),
                reversed,
                "oversized message must not reach the handler"
            );
        }
        _ => {}
    }
    // クライアント側を drop し、サーバーの有界読み捨て（lingering close）が
    // `close_grace`（既定 10 秒）満了を待たず即座に EOF を観測できるように
    // する（本テストは `server_task.await` を無期限に待つため、drop なしだと
    // 常にテストが 10 秒かかってしまう）。
    drop(client);

    let result = server_task.await.unwrap();
    assert!(
        result.is_err(),
        "oversized message should be rejected as a protocol error: {result:?}"
    );
}

/// ケース 8（イシュー #671）: `on_open` で受け取った `WsSender` を使い、
/// クライアントが何も送らないうちにサーバー起点で push できる。
#[tokio::test]
async fn on_open_pushes_message_before_client_sends_anything() {
    let config = WebSocketConfig::default().with_handler(PushOnOpenHandler);
    let (mut client, server_task) = spawn_session(config).await;

    let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
        .await
        .expect("push should arrive within timeout")
        .expect("stream should not end")
        .expect("frame should not error");
    assert_eq!(msg, Message::Text("push from on_open".into()));

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
}

/// ケース 9（イシュー #671）: `on_open` は 1 セッションにつき 1 回だけ
/// 呼ばれる。
#[tokio::test]
async fn on_open_is_called_exactly_once_per_session() {
    let count = Arc::new(AtomicUsize::new(0));
    let config = WebSocketConfig::default().with_handler(CountingOnOpenHandler {
        count: Arc::clone(&count),
    });
    let (mut client, server_task) = spawn_session(config).await;

    client
        .send(Message::Text("hi".into()))
        .await
        .expect("send text");
    let _ = client.next().await;

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// ケース 10（イシュー #671、フェイルクローズ回帰）: ハンドシェイク検証が
/// 失敗した接続（`Sec-WebSocket-Version` 不一致、426 応答）では `on_open`
/// が呼ばれない。確立していないセッションへ `WsSender` を渡さない契約の
/// 検証。
#[tokio::test]
async fn on_open_is_not_called_when_handshake_fails() {
    let flag = Arc::new(AtomicBool::new(false));
    let config = WebSocketConfig::default().with_handler(FlagOnOpenHandler {
        flag: Arc::clone(&flag),
    });

    let bytes = b"GET /ws HTTP/1.1\r\n\
        Host: example.com\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
        Sec-WebSocket-Version: 8\r\n\
        \r\n";
    let head = match parse_request_head(bytes).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!(),
    };

    let (server_side, mut client_side) = tokio::io::duplex(4096);
    let result = handle_upgrade_with_peer_addr(
        server_side,
        &head,
        Vec::new(),
        &config,
        std::future::pending::<()>(),
        None,
    )
    .await;
    assert!(result.is_err(), "unsupported version must be rejected");

    let response = read_http_response_line(&mut client_side).await;
    assert!(response.starts_with("HTTP/1.1 426 Upgrade Required\r\n"));
    // `handshake::serialize_426` の固定応答（RFC 6455 4.4）を全項目検証する。
    // `Sec-WebSocket-Version: 13` はクライアントが再試行すべきバージョンを、
    // `Content-Length: 0` は空ボディであることを明示する契約。
    assert!(response.contains("Sec-WebSocket-Version: 13\r\n"));
    assert!(response.contains("Content-Length: 0\r\n"));
    assert!(
        response.ends_with("\r\n\r\n"),
        "426 応答はヘッダ終端直後にボディなしで終わる: {response:?}"
    );
    assert!(
        !flag.load(Ordering::SeqCst),
        "on_open must not be called for a failed handshake"
    );
}

/// ケース A（イシュー #676、受け入れ基準 1）: `with_path_pattern` 登録済み
/// パターンから抽出したパラメータが `on_open` の `WsOpenContext::param` 経由
/// でハンドラへ届く。
#[tokio::test]
async fn on_open_receives_single_path_param_from_pattern() {
    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    let config = WebSocketConfig::default()
        .with_path_pattern("/devtools/page/{id}")
        .unwrap()
        .with_handler(CapturingParamsHandler {
            captured: Arc::clone(&captured),
        });

    let (mut client, server_task) =
        spawn_session_with_request_target(config, "/devtools/page/XYZ").await;

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");

    let params = captured.lock().unwrap().clone();
    assert_eq!(params, vec![("id".to_string(), "XYZ".to_string())]);
}

/// ケース B（イシュー #676）: 複数パラメータ（`{id}`/`{post_id}`）がいずれも
/// 正しく抽出される。
#[tokio::test]
async fn on_open_receives_multiple_path_params_from_pattern() {
    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    let config = WebSocketConfig::default()
        .with_path_pattern("/users/{id}/posts/{post_id}")
        .unwrap()
        .with_handler(CapturingParamsHandler {
            captured: Arc::clone(&captured),
        });

    let (mut client, server_task) =
        spawn_session_with_request_target(config, "/users/42/posts/99").await;

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");

    let params = captured.lock().unwrap().clone();
    assert_eq!(
        params,
        vec![
            ("id".to_string(), "42".to_string()),
            ("post_id".to_string(), "99".to_string()),
        ]
    );
}

/// ケース C（イシュー #676、受け入れ基準 2）: `WebSocketConfig::default()`
/// （パターン未登録、`/ws` 完全一致）では `on_open` に渡る `WsOpenContext` の
/// パラメータが常に空。既存ハンドラ（`ReverseHandler` 等）が無改修のまま
/// 動く回帰確認は本ファイル冒頭の既存テスト群がすでに緑のまま担保する。
#[tokio::test]
async fn on_open_has_no_params_for_exact_match_config() {
    let captured = Arc::new(std::sync::Mutex::new(vec![(
        "sentinel".to_string(),
        "unset".to_string(),
    )]));
    let config = WebSocketConfig::default().with_handler(CapturingParamsHandler {
        captured: Arc::clone(&captured),
    });

    let (mut client, server_task) = spawn_session(config).await;

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");

    let params = captured.lock().unwrap().clone();
    assert!(
        params.is_empty(),
        "exact-match config must yield no path params, got {params:?}"
    );
}

/// クエリ文字列付きリクエストでもパターン照合・パラメータ抽出が機能する
/// ことを確認する（`handshake.rs` の `matches_ignores_query_string_when_
/// comparing_path` と対になる統合テスト、イシュー #676）。
#[tokio::test]
async fn on_open_receives_path_param_when_query_string_present() {
    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    let config = WebSocketConfig::default()
        .with_path_pattern("/devtools/page/{id}")
        .unwrap()
        .with_handler(CapturingParamsHandler {
            captured: Arc::clone(&captured),
        });

    let (mut client, server_task) =
        spawn_session_with_request_target(config, "/devtools/page/XYZ?token=abc").await;

    client.close(None).await.expect("close");
    let result = server_task.await.unwrap();
    assert!(result.is_ok(), "session should end cleanly: {result:?}");

    let params = captured.lock().unwrap().clone();
    assert_eq!(params, vec![("id".to_string(), "XYZ".to_string())]);
}

//! `websocket` feature（TASK-4.1 / #22）配線の統合テスト（feature 有効側）。
//!
//! `crates/core/src/plugin.rs` の非公開 `try_handle_upgrade` シームが実際に
//! `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` へ委譲し、`GET /ws`（既定パス）への
//! アップグレードが `UpgradeHandler` 拡張点経由で成立することを、モック
//! クライアントを生 TCP + 手書きフレームで駆動する `handle_connection` を
//! 通して検証する。
//!
//! コアの dev-dependencies に `tokio-tungstenite` を増やさない方針
//! （Issue #22 実装計画 5 節）のため、クライアント側フレームは RFC 6455 の
//! マスク規則に従い最小限（Text/Close のみ）を手書きする。
//!
//! feature 無効時の陰性対照は `websocket_upgrade_disabled.rs` を参照。

#![cfg(feature = "websocket")]

use fandhe_backend_core::{
    GateContext, GateOutcome, Handler, RequestGate, Server, handle_connection,
};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::WebSocketConfig;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// `Handler::handle` が呼ばれたら panic するトイハンドラ。
///
/// `UpgradeHandler` がマッチした接続は既定 `Handler` へ到達しない契約
/// （`crates/core/src/server.rs` の `handle_connection` を参照）の証跡に使う。
struct NotCalledHandler;
impl Handler for NotCalledHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        panic!("UpgradeHandler がマッチしたのに既定 Handler が呼ばれた");
    }
}

/// 常に拒否する `RequestGate`（評価順 `RequestGate` → `UpgradeHandler` の
/// 固定確認用、フェイルクローズ、`.claude/rules/security.md`）。
struct DenyAllGate;
impl RequestGate for DenyAllGate {
    fn name(&self) -> &'static str {
        "deny-all"
    }
    fn check(
        &self,
        _head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut fandhe_backend_core::extension::RequestExtensions,
    ) -> GateOutcome {
        GateOutcome::reject(403, Vec::new())
    }
}

/// `127.0.0.1:0` に bind した実サーバへ `handle_connection` を 1 接続ずつ
/// spawn する最小 accept ループ。テスト全体で生 TCP を使う理由は Issue #22
/// 実装計画 5 節（コアの dev-dependencies にクライアント実装を増やさないため）。
async fn spawn_server(server: Server) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::sync::Arc::new(server);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let server = server.clone();
            tokio::spawn(async move { handle_connection(&server, stream).await });
        }
    });
    addr
}

const VALID_HANDSHAKE_REQUEST: &[u8] = b"GET /ws HTTP/1.1\r\n\
    Host: example.com\r\n\
    Upgrade: websocket\r\n\
    Connection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    Sec-WebSocket-Version: 13\r\n\
    \r\n";

/// `\r\n\r\n` までを読み切り、応答ヘッド部分を文字列として返す。
async fn read_response_head(stream: &mut TcpStream) -> String {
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
    String::from_utf8(buf).expect("response head must be valid utf-8")
}

/// マスク付き Text フレーム（RFC 6455 5.2・5.3）を組み立てる。
/// クライアント→サーバのフレームはマスク必須。
fn masked_text_frame(payload: &[u8]) -> Vec<u8> {
    let mask = [0x12, 0x34, 0x56, 0x78];
    let mut frame = vec![0x81, 0x80 | (payload.len() as u8)];
    frame.extend_from_slice(&mask);
    for (i, byte) in payload.iter().enumerate() {
        frame.push(byte ^ mask[i % 4]);
    }
    frame
}

/// マスク付き Close フレーム（payload なし）を組み立てる。
fn masked_close_frame() -> Vec<u8> {
    let mask = [0x00, 0x00, 0x00, 0x00];
    vec![0x88, 0x80, mask[0], mask[1], mask[2], mask[3]]
}

/// サーバから届く 1 フレームを読み取り、opcode とペイロードを返す
/// （サーバ→クライアントはマスクなし、RFC 6455 5.1）。
async fn read_server_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.unwrap();
    let opcode = header[0] & 0x0f;
    let len = (header[1] & 0x7f) as usize;
    assert_eq!(header[1] & 0x80, 0, "server frames must not be masked");
    // テストで使う payload は 125 バイト未満のみ（拡張長は扱わない）。
    let mut payload = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut payload).await.unwrap();
    }
    (opcode, payload)
}

#[tokio::test]
async fn upgrade_succeeds_and_echoes_text_frame() {
    let server = Server::new()
        .websocket(WebSocketConfig::default())
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(VALID_HANDSHAKE_REQUEST).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    assert!(response_head.contains("Upgrade: websocket\r\n"));
    assert!(response_head.contains("Connection: Upgrade\r\n"));
    // RFC 6455 4.2.2 の既知ベクタ（`crates/plugin-websocket` 単体テストと同一値）。
    assert!(response_head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));

    stream.write_all(&masked_text_frame(b"hi")).await.unwrap();
    let (opcode, payload) = read_server_frame(&mut stream).await;
    assert_eq!(opcode, 0x1, "expected Text opcode echoed back");
    assert_eq!(payload, b"hi");

    stream.write_all(&masked_close_frame()).await.unwrap();
    // Close 応答を待ってから接続が閉じることを確認する（EOF まで読み切る）。
    let mut trailing = Vec::new();
    let _ = stream.read_to_end(&mut trailing).await;
}

/// ハンドシェイクと同じ書き込みで届いたフレームも、受信バッファの残りとしてセッションへ渡り、応答が返る。
///
/// 1 回の read に収まるよう、`duplex` へまとめて書いてから接続を処理する。
#[tokio::test]
async fn frame_sent_with_the_handshake_reaches_the_session() {
    let server = Server::new()
        .websocket(WebSocketConfig::default())
        .handler(NotCalledHandler);
    let (mut client, server_side) = tokio::io::duplex(4096);
    let mut input = VALID_HANDSHAKE_REQUEST.to_vec();
    input.extend_from_slice(&masked_text_frame(b"early"));
    client.write_all(&input).await.unwrap();
    handle_connection(&server, server_side).await;

    // 101 のヘッドの直後に、マスクなしの Text フレームが続く。
    let read = async {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(client.read_u8().await.unwrap());
        }
        let mut frame = [0u8; 7];
        client.read_exact(&mut frame).await.unwrap();
        (head, frame)
    };
    let (head, frame) = tokio::time::timeout(std::time::Duration::from_secs(10), read)
        .await
        .expect("先に届いたフレームへの応答が無い");
    let head = String::from_utf8(head).expect("response head must be valid utf-8");
    assert!(head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    assert!(head.contains("Upgrade: websocket\r\n"));
    assert!(head.contains("Connection: Upgrade\r\n"));
    assert!(head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
    assert_eq!(&frame, b"\x81\x05early");
}

/// イシュー #719 の実 TCP 回帰: 受信フレームサイズ上限
/// （`WebSocketConfig::max_frame_size`）を超えるフレームを送ると、コア経由の
/// 実接続でも close code 1009（Message Too Big）が届いてから接続が閉じる
/// こと。`crates/plugin-websocket/tests/message_too_big.rs` は
/// `tokio::io::duplex` 越しの単体クレートテストだが、本テストは
/// `crates/core` の `UpgradeHandler` 拡張点配線（`try_handle_upgrade`）を
/// 経由した実ソケット上でも同じ挙動になることを確認する（生ソケットの
/// 半閉鎖・読み捨てが `tokio::net::TcpStream` に対しても機能することの
/// 回帰防止。`crates/plugin-websocket` 側は `tokio::io::duplex` でしか
/// 検証していないため）。
#[tokio::test]
async fn oversized_frame_closes_with_1009_over_real_tcp() {
    let server = Server::new()
        .websocket(WebSocketConfig::default().with_max_frame_size(16))
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(VALID_HANDSHAKE_REQUEST).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));

    // max_frame_size(16) を超える 32 バイトの Text フレームを単一フレームで
    // 送る（ペイロードは 125 バイト未満のため拡張長ヘッダは不要）。
    stream
        .write_all(&masked_text_frame(&[b'a'; 32]))
        .await
        .unwrap();

    let (opcode, payload) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        read_server_frame(&mut stream),
    )
    .await
    .expect("server should send close before test timeout");
    assert_eq!(opcode, 0x8, "expected Close opcode (1009)");
    assert!(
        payload.len() >= 2,
        "close frame payload must carry a 2-byte code"
    );
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    assert_eq!(code, 1009, "expected close code 1009 (Message Too Big)");
    assert_eq!(&payload[2..], b"message too big");

    // サーバーは Close 送出後、生ソケットを半閉鎖してから有界に読み捨てる
    // （`docs/design/plugin-boundary.md`・`crates/plugin-websocket/src/
    // session.rs` の `fail_connection` を参照）。クライアント側は
    // 追加のフレームを送らずに EOF まで読み切れることを確認する。
    let mut trailing = Vec::new();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stream.read_to_end(&mut trailing),
    )
    .await
    .expect("connection should close within close_grace");
}

#[tokio::test]
async fn missing_sec_websocket_key_is_rejected_with_400() {
    let server = Server::new()
        .websocket(WebSocketConfig::default())
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade\r\n\
        Sec-WebSocket-Version: 13\r\n\
        \r\n";
    stream.write_all(request).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 400 Bad Request\r\n"));
}

#[tokio::test]
async fn unsupported_version_is_rejected_with_426() {
    let server = Server::new()
        .websocket(WebSocketConfig::default())
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = b"GET /ws HTTP/1.1\r\nHost: h\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
        Sec-WebSocket-Version: 8\r\n\
        \r\n";
    stream.write_all(request).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 426 Upgrade Required\r\n"));
    assert!(response_head.contains("Sec-WebSocket-Version: 13\r\n"));
}

#[tokio::test]
async fn non_websocket_path_falls_through_to_default_handler() {
    struct FixedOkHandler;
    impl Handler for FixedOkHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(Response::new(200, b"ok".to_vec())))
        }
    }

    let server = Server::new()
        .websocket(WebSocketConfig::default())
        .handler(FixedOkHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /other HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();

    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    let response = String::from_utf8(out).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with("ok"));
}

/// パターン登録設定（`with_path_pattern`、イシュー #675）でも、非登録パス
/// への Upgrade リクエストは既定 `Handler`（404 等）へフォールスルーする
/// （イシュー #677。既存 `non_websocket_path_falls_through_to_default_handler`
/// は完全一致パス設定のみを対象にしており、パターン登録設定での
/// フォールスルーは未検証だった。`crates/plugin-websocket/tests/
/// path_pattern_routing_e2e.rs::unmatched_path_matches_no_registered_pattern`
/// が検証する「`try_handle_upgrade` が `None` を返す」の応答レベルの実証
/// （通常の HTTP 処理になること）を本テストが担う。上記モジュール doc
/// 参照）。
#[tokio::test]
async fn pattern_registered_config_falls_through_on_unmatched_path() {
    struct NotFoundHandler;
    impl Handler for NotFoundHandler {
        fn handle(
            &self,
            _head: &RequestHead,
            _body: &[u8],
        ) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(
                Response::new(404, b"not found".to_vec()).with_content_type("text/plain"),
            ))
        }
    }

    let server = Server::new()
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/browser/{id}")
                .unwrap(),
        )
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/page/{id}")
                .unwrap(),
        )
        .handler(NotFoundHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    // Upgrade ヘッダを含むが登録済みどのパターンにも一致しないパスへの
    // リクエスト。`Connection` に `close` を含め、応答後に接続が閉じる
    // ようにする（`read_to_end` が keep-alive のまま READ_TIMEOUT まで
    // ブロックしないため。`Connection` ヘッダは複数トークンをカンマ区切りで
    // 許容する、`fandhe_backend_http::connection::should_keep_alive` 参照）。
    let request = b"GET /devtools/other/1 HTTP/1.1\r\nHost: h\r\n\
        Upgrade: websocket\r\n\
        Connection: Upgrade, close\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
        Sec-WebSocket-Version: 13\r\n\
        \r\n";
    stream.write_all(request).await.unwrap();

    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    let response = String::from_utf8(out).unwrap();
    // アサーション網羅性（AGENTS.md「アサーション網羅性」節、PoC-9）: ステータス行・
    // ヘッダ（Content-Type / Content-Length）・ボディの 3 点をすべて検証する。
    // ボディ一致のみで「フォールスルーが成立した」と判断しない。
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
    assert!(response.contains("Content-Type: text/plain\r\n"));
    assert!(response.contains("Content-Length: 9\r\n"));
    assert!(response.ends_with("not found"));
}

/// 複数の `with_path_pattern` 設定を実サーバー（`Server::websocket` の実登録順 +
/// `try_handle_upgrade` の設定選択 + `handle_upgrade_with_peer_addr` へのハンドラ受け渡し）経由で検証する。
///
/// `crates/plugin-websocket/tests/path_pattern_routing_e2e.rs` は core に依存できず、`.find()` ディスパッチを
/// テスト内で再実装している。本テストは core 側の `try_handle_upgrade` を実際に通し、2 パターン登録済みの
/// 実サーバーへ両パスで接続してタグとパラメータ値を確認する。
#[tokio::test]
async fn multiple_path_patterns_dispatch_to_correct_handler_via_real_server() {
    use fandhe_backend_plugin_websocket::handler::{
        WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    };

    /// `on_open` で `ctx.param(param_name)` を読み取り `"{label}:{value}"` を
    /// push するハンドラ（`crates/plugin-websocket/tests/
    /// path_pattern_routing_e2e.rs::PushParamHandler` と同型）。実サーバー経由で
    /// どちらのハンドラが選ばれ、どの値が渡ったかをクライアント側で直接観測する。
    struct PushParamHandler {
        label: &'static str,
        param_name: &'static str,
    }

    impl WsMessageHandler for PushParamHandler {
        fn name(&self) -> &'static str {
            self.label
        }

        fn on_open(&self, ctx: WsOpenContext) {
            let value = ctx.param(self.param_name).unwrap_or("missing").to_string();
            let tag = format!("{}:{value}", self.label);
            let sender = ctx.sender().clone();
            tokio::spawn(async move {
                let _ = sender.send(WsMessage::Text(tag)).await;
            });
        }

        fn on_message(
            &self,
            _msg: WsMessage,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<WsOutcome, WsHandlerError>> + Send + '_>,
        > {
            Box::pin(async move { Ok(WsOutcome::Reply(vec![])) })
        }
    }

    let server = Server::new()
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/browser/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "browser",
                    param_name: "id",
                }),
        )
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/page/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "page",
                    param_name: "id",
                }),
        )
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    for (path, expected_tag) in [
        ("/devtools/browser/ABC", "browser:ABC"),
        ("/devtools/page/XYZ", "page:XYZ"),
    ] {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: example.com\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();

        let response_head = read_response_head(&mut stream).await;
        assert!(
            response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "path {path} が 101 以外を返した: {response_head}"
        );
        // アサーション網羅性（AGENTS.md「アサーション網羅性」節、PoC-9）: ステータス
        // 行だけでなく RFC 6455 4.2.2 が要求する 101 応答の必須ヘッダ（Upgrade /
        // Connection / Sec-WebSocket-Accept）も検証する。既知ベクタは
        // `upgrade_succeeds_and_echoes_text_frame` と同一値。
        assert!(
            response_head.contains("Upgrade: websocket\r\n"),
            "path {path} の応答に Upgrade ヘッダがない: {response_head}"
        );
        assert!(
            response_head.contains("Connection: Upgrade\r\n"),
            "path {path} の応答に Connection ヘッダがない: {response_head}"
        );
        assert!(
            response_head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
            "path {path} の応答に期待する Sec-WebSocket-Accept がない: {response_head}"
        );

        let (opcode, payload) = read_server_frame(&mut stream).await;
        assert_eq!(opcode, 0x1, "expected Text opcode push for path {path}");
        assert_eq!(
            payload,
            expected_tag.as_bytes(),
            "path {path} が期待と異なるタグを push した（実サーバー経由のハンドラ選択・\
             パラメータ受け渡しが期待どおりでない）"
        );

        stream.write_all(&masked_close_frame()).await.unwrap();
        let mut trailing = Vec::new();
        let _ = stream.read_to_end(&mut trailing).await;
    }
}

/// 重複しうるパターン（汎用 `/devtools/{kind}/{id}` と特定 `/devtools/browser/{id}`）を
/// 実サーバーへ両方の登録順で登録し、`try_handle_upgrade` の `.find()`（登録順に最初に
/// 一致した設定を使う契約、`crates/core/src/plugin.rs`）が実際にどちらを選ぶかを固定する。
///
/// `multiple_path_patterns_dispatch_to_correct_handler_via_real_server` は重ならない 2 パターンのみで、
/// 登録順を入れ替えても結果が変わらず契約の破壊を検出できない。本テストは重複パターンを実サーバー経由・
/// 両登録順で駆動し、core 側の選択ロジック（`crates/plugin-websocket/tests/path_pattern_routing_e2e.rs` の
/// 再実装 `dispatch()` ではなく実物）を通す。
#[tokio::test]
async fn overlapping_path_patterns_select_first_registered_config_via_real_server() {
    use fandhe_backend_plugin_websocket::handler::{
        WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
    };

    /// `on_open` で `ctx.param(param_name)` を読み取り `"{label}:{value}"` を
    /// push するハンドラ（`multiple_path_patterns_dispatch_to_correct_handler_via_real_server`
    /// の `PushParamHandler` と同型。関数スコープ内で重複定義してもコンパイルエラーには
    /// ならないが、テストごとの独立性を優先しここでも定義する）。
    struct PushParamHandler {
        label: &'static str,
        param_name: &'static str,
    }

    impl WsMessageHandler for PushParamHandler {
        fn name(&self) -> &'static str {
            self.label
        }

        fn on_open(&self, ctx: WsOpenContext) {
            let value = ctx.param(self.param_name).unwrap_or("missing").to_string();
            let tag = format!("{}:{value}", self.label);
            let sender = ctx.sender().clone();
            tokio::spawn(async move {
                let _ = sender.send(WsMessage::Text(tag)).await;
            });
        }

        fn on_message(
            &self,
            _msg: WsMessage,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<WsOutcome, WsHandlerError>> + Send + '_>,
        > {
            Box::pin(async move { Ok(WsOutcome::Reply(vec![])) })
        }
    }

    // ケース 1: 汎用パターンを先に登録すると、両方に一致しうる
    // `/devtools/browser/ABC` でも汎用側が選ばれる（`.find()` が登録順で最初に
    // 一致した設定を使う契約の直接証跡）。
    let generic_first_server = Server::new()
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/{kind}/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "generic",
                    param_name: "kind",
                }),
        )
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/browser/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "specific",
                    param_name: "id",
                }),
        )
        .handler(NotCalledHandler);

    // ケース 2: 同じ 2 パターンを逆順登録すると、同一パスでも特定側が選ばれる
    // （結果がハンドラ内容ではなく登録順で変わることの証跡）。
    let specific_first_server = Server::new()
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/browser/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "specific",
                    param_name: "id",
                }),
        )
        .websocket(
            WebSocketConfig::default()
                .with_path_pattern("/devtools/{kind}/{id}")
                .unwrap()
                .with_handler(PushParamHandler {
                    label: "generic",
                    param_name: "kind",
                }),
        )
        .handler(NotCalledHandler);

    for (server, expected_tag) in [
        (generic_first_server, "generic:browser"),
        (specific_first_server, "specific:ABC"),
    ] {
        let addr = spawn_server(server).await;
        let path = "/devtools/browser/ABC";

        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: example.com\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();

        let response_head = read_response_head(&mut stream).await;
        assert!(
            response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "expected_tag={expected_tag} が 101 以外を返した: {response_head}"
        );
        // アサーション網羅性（AGENTS.md「アサーション網羅性」節、PoC-9）: ステータス
        // 行だけでなく RFC 6455 4.2.2 が要求する 101 応答の必須ヘッダ（Upgrade /
        // Connection / Sec-WebSocket-Accept）も検証する。既知ベクタは
        // `upgrade_succeeds_and_echoes_text_frame` と同一値。
        assert!(
            response_head.contains("Upgrade: websocket\r\n"),
            "expected_tag={expected_tag} の応答に Upgrade ヘッダがない: {response_head}"
        );
        assert!(
            response_head.contains("Connection: Upgrade\r\n"),
            "expected_tag={expected_tag} の応答に Connection ヘッダがない: {response_head}"
        );
        assert!(
            response_head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
            "expected_tag={expected_tag} の応答に期待する Sec-WebSocket-Accept がない: {response_head}"
        );

        let (opcode, payload) = read_server_frame(&mut stream).await;
        assert_eq!(
            opcode, 0x1,
            "expected Text opcode push for expected_tag={expected_tag}"
        );
        assert_eq!(
            payload,
            expected_tag.as_bytes(),
            "登録順に応じて期待と異なる設定が選ばれた（try_handle_upgrade の \
             .find() 契約が破壊されている可能性）: expected_tag={expected_tag}"
        );

        stream.write_all(&masked_close_frame()).await.unwrap();
        let mut trailing = Vec::new();
        let _ = stream.read_to_end(&mut trailing).await;
    }
}

/// `Server::websocket` を異なる `path` で複数回呼んだとき、両方のパスへの
/// アップグレードが成立することを確認する（2 回目の登録が 1 回目の設定を上書きしないこと）。
#[tokio::test]
async fn multiple_websocket_registrations_all_remain_reachable() {
    let server = Server::new()
        .websocket(WebSocketConfig::default().with_path("/ws-first"))
        .websocket(WebSocketConfig::default().with_path("/ws-second"))
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    for path in ["/ws-first", "/ws-second"] {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: example.com\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();

        let response_head = read_response_head(&mut stream).await;
        assert!(
            response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "path {path} が 101 以外を返した: {response_head}"
        );
    }
}

/// 評価順 `RequestGate` → `UpgradeHandler` を維持することを固定する
/// （将来の TenantGate が WS アップグレードも既定拒否できる構造の維持、
/// `crates/core/src/server.rs` 冒頭 doc・REQ-9）。
#[tokio::test]
async fn request_gate_rejection_takes_precedence_over_websocket_upgrade() {
    let server = Server::new()
        .gate(DenyAllGate)
        .websocket(WebSocketConfig::default())
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(VALID_HANDSHAKE_REQUEST).await.unwrap();

    // Gate 拒否応答はヘッドのみ確認する（`Connection: close` を送っていない
    // リクエストのため keep-alive のまま接続が残り得る。`read_to_end` で
    // EOF を待つと `READ_TIMEOUT`（30 秒）まで無駄にブロックするため避ける）。
    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 403"));
}

/// ユーザー定義 `WsMessageHandler`（Issue #179）を `Server::websocket` 経由で
/// 登録した場合、コア配線（`try_handle_upgrade` → spawn →
/// `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr`）を通ってもカスタム応答になることを
/// 確認する。permit 契約・再 spawn 経路自体は
/// `upgrade_succeeds_and_echoes_text_frame` 等の既存テストで担保済みのため、
/// 本テストはハンドラ差し替えがコア経由で反映される点のみを検証する。
#[tokio::test]
async fn custom_handler_registered_via_server_websocket_is_reachable() {
    use fandhe_backend_plugin_websocket::handler::{
        WsHandlerError, WsMessage, WsMessageHandler, WsOutcome,
    };
    use std::future::Future;
    use std::pin::Pin;

    /// Text を大文字化して返すトイハンドラ（コア配線経由での反映確認用）。
    ///
    /// `WsMessageHandler::on_message` の戻り値型（`futures_util::future::BoxFuture`
    /// の別名）は `Pin<Box<dyn Future<...> + Send + '_>>` そのものであり
    /// （型エイリアス、`futures_core::future::BoxFuture` 定義参照）、本クレート
    /// （`fandhe-backend-core`）の dev-dependencies に `futures-util` を
    /// 追加せずとも構造的に同一の型を直接書けば満たせる。新規依存を増やさない
    /// （pay-for-what-you-use、`.claude/rules/pay-for-what-you-use.md`）。
    struct UppercaseHandler;
    impl WsMessageHandler for UppercaseHandler {
        fn name(&self) -> &'static str {
            "uppercase"
        }
        fn on_message(
            &self,
            msg: WsMessage,
        ) -> Pin<Box<dyn Future<Output = Result<WsOutcome, WsHandlerError>> + Send + '_>> {
            Box::pin(async move {
                let WsMessage::Text(t) = msg else {
                    return Ok(WsOutcome::Reply(vec![]));
                };
                Ok(WsOutcome::Reply(vec![WsMessage::Text(t.to_uppercase())]))
            })
        }
    }

    let server = Server::new()
        .websocket(WebSocketConfig::default().with_handler(UppercaseHandler))
        .handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(VALID_HANDSHAKE_REQUEST).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));

    stream.write_all(&masked_text_frame(b"hi")).await.unwrap();
    let (opcode, payload) = read_server_frame(&mut stream).await;
    assert_eq!(
        opcode, 0x1,
        "expected Text opcode from custom handler reply"
    );
    assert_eq!(
        payload, b"HI",
        "custom handler reply must be reflected through core wiring"
    );

    stream.write_all(&masked_close_frame()).await.unwrap();
    let mut trailing = Vec::new();
    let _ = stream.read_to_end(&mut trailing).await;
}

#[tokio::test]
async fn config_built_via_core_reexport_completes_handshake() {
    // イシュー #435: `fandhe_backend_core::plugin_websocket::WebSocketConfig`
    // （プラグインクレートへの直接依存を追加しない再エクスポート経路）
    // 経由で構築した設定でも、直接依存経路（上のテスト）と同一の配線・
    // 応答になることを確認する（`plugin_static_boundary.rs` の
    // `config_built_via_core_reexport_serves_file` と同型パターン、
    // イシュー #421）。
    let config = fandhe_backend_core::plugin_websocket::WebSocketConfig::default();
    let server = Server::new().websocket(config).handler(NotCalledHandler);
    let addr = spawn_server(server).await;

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(VALID_HANDSHAKE_REQUEST).await.unwrap();

    let response_head = read_response_head(&mut stream).await;
    assert!(response_head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));

    stream.write_all(&masked_close_frame()).await.unwrap();
    let mut trailing = Vec::new();
    let _ = stream.read_to_end(&mut trailing).await;
}

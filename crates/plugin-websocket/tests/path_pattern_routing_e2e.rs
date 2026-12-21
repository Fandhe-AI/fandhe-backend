//! パスパラメータ付き WS ルーティングの統合テスト。
//!
//! パターン単体・設定単体のユニットテストでは確認できない、「2 つのパターンを同時登録し、別々の値で接続した
//! クライアントがそれぞれ正しいハンドラ・正しい値に届く」ことをハンドシェイク〜メッセージ往復まで駆動して確認する。
//!
//! # 責務分割（クレート境界に起因、`docs/design/plugin-boundary.md` 6.1 節）
//!
//! `plugin-websocket` は `fandhe-backend-core` に（dev-dependency としても）依存できない。複数パターンの
//! 「登録順に最初に一致した設定を使う」ディスパッチと、「どの設定にも一致しなければ通常の `Handler`（404 等）へ
//! フォールスルーする」挙動はコア側（`crates/core/src/plugin.rs::try_handle_upgrade`）の実装のため、
//! 本ファイルは [`matches()`] / [`handle_upgrade_with_peer_addr`] の純関数だけを使い、コアの `.find()` を [`dispatch`] として
//! 模倣して検証する:
//!
//! - 正しいハンドラへの振り分け・正しいパラメータ値は本ファイルで完結して検証する
//! - どの登録パターンも [`matches()`] を真にしない（upgrade 対象外）ことも本ファイルで検証する
//! - 実際に通常の HTTP 処理（404 等）になる応答レベルの確認は実 `Server` + 実 TCP が必要なため、
//!   `crates/core/tests/websocket_upgrade.rs` に委ねる

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_plugin_websocket::handler::{
    WsHandlerError, WsMessage, WsMessageHandler, WsOpenContext, WsOutcome,
};
use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr, matches};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use tokio::io::AsyncReadExt;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

/// `\r\n\r\n` までを読み切り、応答ヘッド部分を文字列として返す
/// （`handler_e2e.rs` / `handshake_e2e.rs` と同一実装。共有 `tests/common/`
/// は存在しないため既存 3 ファイルと同じ方式を踏襲する）。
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

/// コア側 `try_handle_upgrade` 内の `.find()`（登録順に最初に一致した設定を
/// 使う）ディスパッチを模倣するテスト専用ヘルパ。本クレートは
/// `fandhe-backend-core` に依存できないため、実装そのものを import
/// できずここで同型のロジックを再現する（上記モジュール doc 参照）。
fn dispatch<'a>(
    head: &fandhe_backend_http::request::RequestHead,
    configs: &'a [WebSocketConfig],
) -> Option<&'a WebSocketConfig> {
    configs.iter().find(|c| matches(head, c))
}

/// `on_open` で `ctx.param(param_name)` を読み取り `"{label}:{value}"` を
/// push するハンドラ（`handler.rs` doc test の `PushPageId` 例と同型）。
/// 2 パターン同時登録時にどちらのハンドラが選ばれ、どの値が渡ったかを
/// クライアント側で直接観測できるようにする。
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

    fn on_message(&self, msg: WsMessage) -> BoxFuture<'_, Result<WsOutcome, WsHandlerError>> {
        Box::pin(async move { Ok(WsOutcome::Reply(vec![msg])) })
    }
}

/// `request_target` でハンドシェイクを成立させ、クライアント側
/// `WebSocketStream` とサーバ側 `handle_upgrade_with_peer_addr` タスクを返す
/// （`handler_e2e.rs::spawn_session_with_request_target` と同型）。
async fn spawn_session_for_config(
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
    assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
    // アサーション網羅性（AGENTS.md「アサーション網羅性」節、PoC-9）: ステータス行
    // だけでなく RFC 6455 4.2.2 が要求する 101 応答の必須ヘッダ（Upgrade /
    // Connection / Sec-WebSocket-Accept）も検証する。既知ベクタは
    // `crates/core/tests/websocket_upgrade.rs` と同一値。
    assert!(
        response.contains("Upgrade: websocket\r\n"),
        "応答に Upgrade ヘッダがない: {response}"
    );
    assert!(
        response.contains("Connection: Upgrade\r\n"),
        "応答に Connection ヘッダがない: {response}"
    );
    assert!(
        response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        "応答に期待する Sec-WebSocket-Accept がない: {response}"
    );

    let client = WebSocketStream::from_raw_socket(client_side, Role::Client, None).await;
    (client, server_task)
}

/// ケース 1（受け入れ基準 1・2）: `/devtools/browser/{id}` と
/// `/devtools/page/{id}` の 2 パターンを同時登録し、それぞれの完全一致
/// パスへ接続したクライアントが、正しいハンドラ（`label`）・正しい
/// パラメータ値で push を受け取ることを確認する。
///
/// 前半 4 ケース（`/devtools/browser/{id}` と `/devtools/page/{id}`）は
/// 登録順を入れ替えても各パスに一致しうる設定が 1 つしかないため
/// （2 パターンは重ならない）、「登録順に最初に一致」の検証にはならない。
/// 末尾 2 ケースは同一パス `/devtools/browser/ABC` の両方に一致しうる
/// 重複パターン（汎用 `/devtools/{kind}/{id}` と特定 `/devtools/browser/{id}`）
/// を登録順だけ入れ替えて渡し、`.find()` 模倣が実際に「登録順に最初に
/// 一致した設定」を選ぶこと（後方の一致候補は無視されること）を固定する。
#[tokio::test]
async fn two_patterns_dispatch_to_correct_handler_with_matching_param() {
    let cases: [(Vec<WebSocketConfig>, &str, &str); 6] = [
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "browser",
                        param_name: "id",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/page/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "page",
                        param_name: "id",
                    }),
            ],
            "/devtools/browser/ABC",
            "browser:ABC",
        ),
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "browser",
                        param_name: "id",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/page/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "page",
                        param_name: "id",
                    }),
            ],
            "/devtools/page/XYZ",
            "page:XYZ",
        ),
        // 登録順を逆にしたケース: page を先に登録しても、正しいパスへの
        // 接続は依然として正しいハンドラへ振り分けられる。
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/page/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "page",
                        param_name: "id",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "browser",
                        param_name: "id",
                    }),
            ],
            "/devtools/browser/ABC",
            "browser:ABC",
        ),
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/page/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "page",
                        param_name: "id",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "browser",
                        param_name: "id",
                    }),
            ],
            "/devtools/page/XYZ",
            "page:XYZ",
        ),
        // 重複パターン・登録順反転ケース:
        // 汎用 `/devtools/{kind}/{id}` を先に登録すると、特定パターンと
        // 両方に一致しうる `/devtools/browser/ABC` でも汎用側が選ばれる。
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/{kind}/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "generic",
                        param_name: "kind",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "specific",
                        param_name: "id",
                    }),
            ],
            "/devtools/browser/ABC",
            "generic:browser",
        ),
        // 上記と同じ 2 パターンを逆順登録すると、同一パスでも特定側が
        // 選ばれる（結果がハンドラ内容ではなく登録順で変わることの証跡）。
        (
            vec![
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/browser/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "specific",
                        param_name: "id",
                    }),
                WebSocketConfig::default()
                    .with_path_pattern("/devtools/{kind}/{id}")
                    .unwrap()
                    .with_handler(PushParamHandler {
                        label: "generic",
                        param_name: "kind",
                    }),
            ],
            "/devtools/browser/ABC",
            "specific:ABC",
        ),
    ];

    for (configs, path, expected_tag) in cases {
        let head_bytes = format!(
            "GET {path} HTTP/1.1\r\nHost: h\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        let head = match parse_request_head(head_bytes.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!(),
        };

        // 受け入れ基準 1: dispatch がどちらのハンドラを選んだかを
        // config の `handler_name()` で先に確認する。
        let matched = dispatch(&head, &configs).expect("path should match exactly one config");
        let expected_label = expected_tag.split(':').next().unwrap();
        assert_eq!(
            matched.handler_name(),
            expected_label,
            "dispatch が期待と異なるハンドラを選んだ: path={path}"
        );

        // 受け入れ基準 2: 実際にハンドシェイク〜push まで駆動し、
        // クライアントが期待どおりのタグ文字列を受け取ることを確認する。
        let matched = matched.clone();
        let (mut client, server_task) = spawn_session_for_config(matched, path).await;

        let pushed = tokio::time::timeout(std::time::Duration::from_secs(2), client.next())
            .await
            .expect("push should arrive within timeout")
            .expect("stream should not end")
            .expect("frame should not error");
        assert_eq!(pushed, Message::Text(expected_tag.into()));

        client.close(None).await.expect("close");
        let result = server_task.await.unwrap();
        assert!(result.is_ok(), "session should end cleanly: {result:?}");
    }
}

/// ケース 2（受け入れ基準 3、本クレートが持つ責務範囲）: 2 パターンを
/// 登録した状態で、どちらにも一致しないパス（別セグメント・id セグメント
/// 欠落・セグメント過多・無関係パス）は `dispatch` が `None` を返す。
/// これは「どの設定にも一致しない接続は upgrade されず、コア側
/// `try_handle_upgrade` が `None` を返して既定 `Handler`（通常の HTTP
/// 処理、404 等）へフォールスルーする」契約の前提部分にあたる。応答
/// レベルの実証は `crates/core/tests/websocket_upgrade.rs` 側で行う。
#[tokio::test]
async fn unmatched_path_matches_no_registered_pattern() {
    let configs = vec![
        WebSocketConfig::default()
            .with_path_pattern("/devtools/browser/{id}")
            .unwrap()
            .with_handler(PushParamHandler {
                label: "browser",
                param_name: "id",
            }),
        WebSocketConfig::default()
            .with_path_pattern("/devtools/page/{id}")
            .unwrap()
            .with_handler(PushParamHandler {
                label: "page",
                param_name: "id",
            }),
    ];

    for path in [
        "/devtools/other/ABC",         // 別セグメント
        "/devtools/browser/",          // id セグメント欠落
        "/devtools/browser/ABC/extra", // セグメント過多
        "/unrelated",                  // 無関係パス
    ] {
        let head_bytes = format!(
            "GET {path} HTTP/1.1\r\nHost: h\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        let head = match parse_request_head(head_bytes.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!(),
        };

        assert!(
            dispatch(&head, &configs).is_none(),
            "path {path} が誤って upgrade 対象と判定された"
        );
    }
}

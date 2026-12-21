//! plugin-websocket の統合テストに共通の補助（101 応答の検証・クライアントフレームの生成・経過時間の判定）。

#![allow(dead_code, missing_docs)]

use std::time::Duration;

use tokio::io::{AsyncReadExt, DuplexStream};
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

/// ハンドシェイク要求（`GET /ws` の Upgrade）。
pub const REQUEST: &[u8] = b"GET /ws HTTP/1.1\r\n\
    Host: example.com\r\n\
    Upgrade: websocket\r\n\
    Connection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    Sec-WebSocket-Version: 13\r\n\
    \r\n";

/// `REQUEST` が送る `Sec-WebSocket-Key`。
pub const REQUEST_KEY: &[u8] = b"dGhlIHNhbXBsZSBub25jZQ==";

/// 101 応答のステータス行と、`Upgrade`・`Connection`・`Sec-WebSocket-Accept` の値を確かめる。
///
/// `Sec-WebSocket-Accept` は送った鍵から計算した値と一致することを確かめる
/// （RFC 6455 4.2.2 の例の値とも一致する）。
pub fn assert_101_response(response: &[u8]) {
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

/// 101 応答を `\r\n\r\n` まで読み、`assert_101_response` で確かめる。
pub async fn read_101_response(peer: &mut DuplexStream) {
    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        response.push(peer.read_u8().await.expect("101 応答を読める"));
    }
    assert_101_response(&response);
}

/// クライアントのフレーム（マスクの鍵は 0。payload は 125 バイト以下）。
pub fn client_frame(first_byte: u8, payload: &[u8]) -> Vec<u8> {
    let len = u8::try_from(payload.len()).expect("payload は 125 バイト以下");
    assert!(len <= 125, "payload は 125 バイト以下: {len}");
    let mut bytes = vec![first_byte, 0x80 | len, 0, 0, 0, 0];
    bytes.extend_from_slice(payload);
    bytes
}

/// FIN 付きの Text フレームの先頭バイト。
pub const FIN_TEXT: u8 = 0x81;
/// FIN 付きの Close フレームの先頭バイト。
pub const FIN_CLOSE: u8 = 0x88;
/// FIN 付きの Ping フレームの先頭バイト。
pub const FIN_PING: u8 = 0x89;

#[track_caller]
pub fn assert_about(elapsed: Duration, expected: Duration) {
    assert!(
        elapsed >= expected && elapsed < expected + Duration::from_secs(1),
        "expected about {expected:?}, got {elapsed:?}"
    );
}

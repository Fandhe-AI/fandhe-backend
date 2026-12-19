//! 204 / 1xx 応答のフレーミングを、コアの接続ループ越しに検証する統合テスト。
//!
//! RFC 9110 8.6 は 1xx・204 での `Content-Length` 送出を禁じる。ボディも書かれないこと、
//! keep-alive で次の応答の境界が壊れないことを全バイトの一致で確かめる。

use fandhe_backend_core::server::{Handler, Server, handle_connection};
use fandhe_backend_core::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `/empty` は空の 204、`/body` と `/1xx` はボディを誤って載せた 204 と 199、それ以外は 200 "ok" を返す。
struct NoContentHandler;

impl Handler for NoContentHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        let res = match head.path() {
            "/empty" => Response::empty(204),
            "/body" => Response::new(204, b"HTTP/1.1 500 injected\r\n\r\n".to_vec()),
            "/1xx" => Response::new(199, b"leak".to_vec()),
            _ => Response::new(200, b"ok".to_vec()),
        };
        Box::pin(std::future::ready(res))
    }
}

/// `/denied` をボディ付きの 204 で拒否するゲート。
struct NoContentGate;

impl RequestGate for NoContentGate {
    fn name(&self) -> &'static str {
        "no-content"
    }

    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        if head.path() == "/denied" {
            GateOutcome::reject(204, b"leak".to_vec())
        } else {
            GateOutcome::Allow
        }
    }
}

/// 要求をパイプラインで送り、`Date` 行を除いた受信バイト列全体を返す。
async fn roundtrip(server: &Server, request: &[u8], responses: usize) -> String {
    let (mut client, server_stream) = tokio::io::duplex(8192);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, server_stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    let (dates, rest): (Vec<_>, Vec<_>) = text
        .split_inclusive("\r\n")
        .partition(|line| line.starts_with("Date: "));
    assert_eq!(dates.len(), responses, "{text:?}");
    rest.concat()
}

/// `path`（204）→ `/ok`（200）→ `path`（204、接続終了）の受信バイト列を全体一致で比べる。
async fn assert_next_response_boundary(path: &str) {
    let server = Server::new().gate(NoContentGate).handler(NoContentHandler);
    let request = format!(
        "GET {path} HTTP/1.1\r\n\r\nGET /ok HTTP/1.1\r\n\r\n\
         GET {path} HTTP/1.1\r\nConnection: close\r\n\r\n"
    );
    assert_eq!(
        roundtrip(&server, request.as_bytes(), 3).await,
        "HTTP/1.1 204 No Content\r\n\r\n\
         HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok\
         HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
    );
}

#[tokio::test]
async fn keep_alive_after_empty_204_keeps_next_response_boundary() {
    assert_next_response_boundary("/empty").await;
}

#[tokio::test]
async fn keep_alive_after_204_with_body_keeps_next_response_boundary() {
    assert_next_response_boundary("/body").await;
}

#[tokio::test]
async fn keep_alive_after_gate_rejection_with_204_keeps_next_response_boundary() {
    assert_next_response_boundary("/denied").await;
}

/// 誤って 1xx を返してもボディが漏れないことだけを確かめる（1xx を最終応答に使うことは想定しない）。
///
/// 1xx には `Date` も付かないため、`Date` は 200 の 1 行だけになる。
#[tokio::test]
async fn keep_alive_after_1xx_with_body_keeps_next_response_boundary() {
    let server = Server::new().handler(NoContentHandler);
    let request = b"GET /1xx HTTP/1.1\r\n\r\nGET /ok HTTP/1.1\r\nConnection: close\r\n\r\n";
    assert_eq!(
        roundtrip(&server, request, 1).await,
        "HTTP/1.1 199 \r\n\r\n\
         HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
    );
}

//! 最終応答に 200〜999 以外のステータスが返されたとき、空の 500 に変えて送り、診断へ 1 件報告することの
//! 統合テスト（RFC 9110 15.2）。
//!
//! 同じ keep-alive 接続へ対象の要求と `GET /ok` を続けて送り、受信バイト列の全体一致で、元のヘッダ・
//! 本文が漏れず、次の要求の応答が取り違えられないことを確かめる。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::extension::{
    GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate,
};
use fandhe_backend_core::server::{Handler, Server, handle_connection};
use fandhe_backend_core::streaming::{StreamClosed, StreamingResponse};
use fandhe_backend_core::{DiagnosticEvent, Interceptor};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

const REPLACED: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n";

/// 漏れれば必ず全体一致が崩れる、ヘッダと本文の付いた応答。
fn leaky(status: u16) -> Response {
    Response::new(status, b"leak".to_vec())
        .with_content_type("text/plain")
        .with_header("X-Leak", "1")
        .unwrap()
}

/// `{prefix}{数値}` のパスなら、その数値を返す。
fn status_in(head: &RequestHead, prefix: &str) -> Option<u16> {
    head.path().strip_prefix(prefix)?.parse().ok()
}

/// `send` と、その後の `finish` の結果。
type ProducerResult = (Result<(), StreamClosed>, Result<(), StreamClosed>);
type Producer = Arc<Mutex<Option<oneshot::Receiver<ProducerResult>>>>;

/// `/handler/{status}` は一括、`/stream/{status}` はストリーミングで返し、それ以外は 200 "ok" を返す。
#[derive(Default)]
struct App {
    producer: Producer,
}

impl Handler for App {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let res =
            status_in(head, "/handler/").map_or_else(|| Response::new(200, b"ok".to_vec()), leaky);
        Box::pin(std::future::ready(res))
    }

    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        let status = status_in(head, "/stream/")?;
        let (response, writer) = StreamingResponse::channel(status, Some("text/plain"), 1);
        let (tx, rx) = oneshot::channel();
        *self.producer.lock().unwrap() = Some(rx);
        tokio::spawn(async move {
            let mut sent = Ok(());
            for _ in 0..3 {
                sent = writer.send(b"leak".to_vec()).await;
            }
            let _ = tx.send((sent, writer.finish().await));
        });
        Some(response)
    }
}

/// `/intercept/{status}` に `intercept` で答え、`X-Map` ヘッダの数値へ `map_response` で変える。
struct Rewrite;

impl Interceptor for Rewrite {
    fn name(&self) -> &'static str {
        "rewrite"
    }
    fn intercept(&self, head: &RequestHead, _body: &[u8]) -> Option<Response> {
        status_in(head, "/intercept/").map(leaky)
    }
    fn map_response(&self, head: &RequestHead, response: Response) -> Response {
        head.header("x-map")
            .and_then(|v| v.parse().ok())
            .map_or(response, leaky)
    }
}

/// `/gate/{status}` をその数値で拒否する。
struct Deny;

impl RequestGate for Deny {
    fn name(&self) -> &'static str {
        "deny"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        status_in(head, "/gate/").map_or(GateOutcome::Allow, |status| GateOutcome::Reject {
            response: leaky(status),
        })
    }
}

/// `on_response_with_status` に渡ったステータスを記録する。
#[derive(Clone, Default)]
struct Observed(Arc<Mutex<Vec<u16>>>);

impl Middleware for Observed {
    fn name(&self) -> &'static str {
        "observed"
    }
    fn on_request(&self, _head: &RequestHead) {}
    fn on_response_with_status(&self, _head: &RequestHead, status: u16, _elapsed: Duration) {
        self.0.lock().unwrap().push(status);
    }
}

/// `statuses` それぞれの報告 1 件の `Debug` 表記。
fn events(statuses: &[u16]) -> Vec<String> {
    statuses
        .iter()
        .map(|status| format!("NonFinalResponseStatus {{ status: {status} }}"))
        .collect()
}

struct Fixture {
    server: Server,
    producer: Producer,
    observed: Observed,
    reported: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn new() -> Self {
        let producer = Producer::default();
        let observed = Observed::default();
        let reported = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&reported);
        let server = Server::new()
            .middleware(observed.clone())
            .gate(Deny)
            .interceptor(Rewrite)
            .handler(App {
                producer: Arc::clone(&producer),
            })
            .diagnostics(move |event: &DiagnosticEvent<'_>| {
                // 想定外の診断も比較で落ちるよう、種別ごと文字列で残す（シンクの panic は握られる）。
                sink.lock().unwrap().push(format!("{event:?}"));
            });
        Self {
            server,
            producer,
            observed,
            reported,
        }
    }

    /// `request`（空行を含まない）と `GET /ok` を続けて送り、最初の応答が `head` だけで、次の応答が
    /// 正しいこと、`reported` が診断の全件であること、観測されたステータスを確かめる。
    async fn check(&self, request: &str, head: &str, reported: &[u16]) {
        self.check_with_next(request, head, reported, "").await;
    }

    /// [`Self::check`] と同じ。`next` は、次の応答にだけ現れるヘッダ行。
    async fn check_with_next(&self, request: &str, head: &str, reported: &[u16], next: &str) {
        let raw =
            format!("{request}\r\n\r\nGET /ok HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
        assert_eq!(
            roundtrip(&self.server, &raw, 2).await,
            format!(
                "{head}\r\nHTTP/1.1 200 OK\r\n{next}Content-Length: 2\r\nConnection: close\r\n\r\nok"
            ),
            "{request}"
        );
        assert_eq!(
            *self.reported.lock().unwrap(),
            events(reported),
            "{request}"
        );
        assert_eq!(*self.observed.0.lock().unwrap(), [500, 200], "{request}");
    }

    /// producer の `send` と `finish` がどちらも `StreamClosed` で終わること。
    async fn assert_producer_closed(&self) {
        let rx = self.producer.lock().unwrap().take().expect("起動済み");
        let result = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .expect("producer が詰まっている")
            .unwrap();
        assert_eq!(result, (Err(StreamClosed), Err(StreamClosed)));
    }
}

/// [`roundtrip_bytes`] の結果を文字列で返す。
async fn roundtrip(server: &Server, request: &str, dates: usize) -> String {
    String::from_utf8(roundtrip_bytes(server, request, dates).await).unwrap()
}

/// 要求をまとめて送り、`Date` 行（`dates` 本）を除いた受信バイト列全体を返す。
async fn roundtrip_bytes(server: &Server, request: &str, dates: usize) -> Vec<u8> {
    let (mut client, stream) = tokio::io::duplex(64 * 1024);
    client.write_all(request.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let (date, rest): (Vec<_>, Vec<_>) = out
        .split_inclusive(|&byte| byte == b'\n')
        .partition(|line| line.starts_with(b"Date: "));
    assert_eq!(date.len(), dates, "{:?}", out.escape_ascii().to_string());
    rest.concat()
}

#[tokio::test]
async fn handler_interceptor_and_gate_responses_outside_200_to_999_become_a_bare_500() {
    for path in ["/handler", "/intercept", "/gate"] {
        for status in [0, 99, 100, 101, 199, 1000, u16::MAX] {
            for method in ["GET", "HEAD"] {
                let request = format!("{method} {path}/{status} HTTP/1.1\r\nHost: h");
                Fixture::new().check(&request, REPLACED, &[status]).await;
            }
        }
    }
}

#[tokio::test]
async fn map_response_result_is_checked_not_its_input() {
    let f = Fixture::new();
    f.check(
        "GET /ok HTTP/1.1\r\nHost: h\r\nX-Map: 101",
        REPLACED,
        &[101],
    )
    .await;

    // 1xx を 200 以上へ直した場合は変えず、報告もしない。
    let f = Fixture::new();
    assert_eq!(
        roundtrip(
            &f.server,
            "GET /handler/101 HTTP/1.1\r\nHost: h\r\nX-Map: 200\r\nConnection: close\r\n\r\n",
            1
        )
        .await,
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Leak: 1\r\n\
         Content-Length: 4\r\nConnection: close\r\n\r\nleak"
    );
    assert!(f.reported.lock().unwrap().is_empty());
    assert_eq!(*f.observed.0.lock().unwrap(), [200]);
}

#[tokio::test]
async fn replaced_response_honors_connection_close() {
    for path in ["/handler/101", "/intercept/101", "/gate/101", "/stream/101"] {
        let f = Fixture::new();
        let request = format!("GET {path} HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
        assert_eq!(
            roundtrip(&f.server, &request, 1).await,
            format!("{REPLACED}Connection: close\r\n\r\n"),
            "{path}"
        );
        assert_eq!(*f.reported.lock().unwrap(), events(&[101]), "{path}");
    }
}

#[tokio::test]
async fn streaming_outside_200_to_999_becomes_a_complete_500_and_closes_the_producer() {
    for status in [0, 100, 101, 199, 1000] {
        for method in ["GET", "HEAD"] {
            let f = Fixture::new();
            let request = format!("{method} /stream/{status} HTTP/1.1\r\nHost: h");
            f.check(&request, REPLACED, &[status]).await;
            f.assert_producer_closed().await;
        }
    }
    // `map_response` が 200 のヘッドを 1xx に変えた場合。
    let f = Fixture::new();
    f.check(
        "GET /stream/200 HTTP/1.1\r\nHost: h\r\nX-Map: 101",
        REPLACED,
        &[101],
    )
    .await;
    f.assert_producer_closed().await;
}

/// 最終応答に使える範囲の両端は変えず、報告もしない。
#[tokio::test]
async fn status_999_is_sent_as_is() {
    let f = Fixture::new();
    assert_eq!(
        roundtrip(
            &f.server,
            "GET /handler/999 HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
            1
        )
        .await,
        "HTTP/1.1 999 \r\nContent-Type: text/plain\r\nX-Leak: 1\r\n\
         Content-Length: 4\r\nConnection: close\r\n\r\nleak"
    );
    assert!(f.reported.lock().unwrap().is_empty());
}

#[tokio::test]
async fn http10_streaming_below_200_becomes_a_500_and_closes() {
    let f = Fixture::new();
    assert_eq!(
        roundtrip(&f.server, "GET /stream/101 HTTP/1.0\r\n\r\n", 1).await,
        format!("{REPLACED}Connection: close\r\n\r\n")
    );
    assert_eq!(*f.reported.lock().unwrap(), events(&[101]));
    assert_eq!(*f.observed.0.lock().unwrap(), [500]);
    f.assert_producer_closed().await;
}

/// コアは `100 Continue` を送らない。`Expect` の有無で応答も診断も変わらない。
#[tokio::test]
async fn expect_100_continue_still_gets_only_the_final_response() {
    let f = Fixture::new();
    let request = "POST /ok HTTP/1.1\r\nHost: h\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\
                   Connection: close\r\n\r\nhi";
    assert_eq!(
        roundtrip(&f.server, request, 1).await,
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
    );
    assert!(f.reported.lock().unwrap().is_empty());
}

/// `finalize_response` を通る経路の 500 には CORS ヘッダが付く。ゲートの拒否応答は従来どおり通らない。
#[cfg(feature = "cors")]
#[tokio::test]
async fn replaced_response_keeps_cors_headers_on_finalized_paths() {
    use fandhe_backend_core::plugin_cors::CorsConfig;
    let with_cors = "HTTP/1.1 500 Internal Server Error\r\n\
                     Access-Control-Allow-Origin: https://app.example\r\nVary: Origin\r\n\
                     Content-Length: 0\r\n";
    for (path, want) in [
        ("/handler/101", with_cors),
        ("/intercept/101", with_cors),
        ("/stream/101", with_cors),
        ("/gate/101", REPLACED),
    ] {
        let mut f = Fixture::new();
        let cors = CorsConfig::builder()
            .allow_origin("https://app.example")
            .build()
            .unwrap();
        f.server = f.server.cors(cors);
        let request = format!("GET {path} HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example");
        // 次の要求は `Origin` を持たないが、許可リスト方式なので `Vary` は付く。
        f.check_with_next(&request, want, &[101], "Vary: Origin\r\n")
            .await;
    }
}

/// ストリーミング圧縮を有効にしても、500 の本文に gzip の終端などが混ざらない。
#[cfg(feature = "compression")]
#[tokio::test]
async fn replaced_response_is_not_compressed() {
    use fandhe_backend_core::plugin_compression::CompressionConfig;
    for path in ["/handler/101", "/stream/101"] {
        let mut f = Fixture::new();
        let compression = CompressionConfig::builder()
            .min_size(1)
            .compress_streaming(true)
            .build();
        f.server = f.server.compression(compression);
        let request = format!("GET {path} HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip");
        f.check(&request, REPLACED, &[101]).await;
    }
}

/// WebSocket の受理判定: 最終応答に使えないステータスでの拒否だけが空の 500 になって 1 件報告され、正規の 101・普通の拒否・
/// 受理後のセッションのエラーでは報告しない。
#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_rejection_below_200_becomes_500_and_accept_keeps_101() {
    use fandhe_backend_plugin_websocket::{WebSocketConfig, WsHandshakeContext};

    let handshake = "GET /ws HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                     Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";
    // マスクのないフレームはプロトコル違反で、セッションが `Err` で終わる。
    let unmasked_frame = format!("{handshake}\u{1}\u{1}x");
    let bare = |line: &str| {
        format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
    };
    let switching = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                     Connection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
        .to_owned();
    // 101 の後に Close（0x88、長さ 16、code 1002 = 0x03EA、固定の理由）が続く。
    let protocol_error = [switching.as_bytes(), b"\x88\x10\x03\xeaprotocol error"].concat();
    let reported: &[u16] = &[101];
    for (request, reject, want, dates, reported) in [
        (
            handshake,
            Some(101),
            bare("500 Internal Server Error"),
            1,
            reported,
        ),
        (handshake, Some(403), bare("403 Forbidden"), 1, &[]),
        (handshake, Some(200), bare("400 Bad Request"), 1, &[]),
        (handshake, None, switching.into_bytes(), 0, &[]),
        (&unmasked_frame, None, protocol_error, 0, &[]),
    ] {
        let mut f = Fixture::new();
        f.server = f
            .server
            .websocket(WebSocketConfig::default().with_handshake_check(
                move |_ctx: &WsHandshakeContext<'_>| {
                    reject.map_or(Ok(()), |status| Err(Response::empty(status)))
                },
            ));
        let received = roundtrip_bytes(&f.server, request, dates).await;
        assert_eq!(
            received.escape_ascii().to_string(),
            want.escape_ascii().to_string()
        );
        // 報告は応答の送信後に専用タスクが行うため、そのタスクの終了を待ってから数える。
        let metrics = tokio::runtime::Handle::current().metrics();
        tokio::time::timeout(Duration::from_secs(5), async {
            while metrics.num_alive_tasks() > 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("専用タスクが終わらない");
        assert_eq!(*f.reported.lock().unwrap(), events(reported), "{reject:?}");
    }
}

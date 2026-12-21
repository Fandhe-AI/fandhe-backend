//! 書き込みを溜めるストリームでも、ハンドシェイクの応答がその場で届くことのテスト（仮想時間）。

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::{
    WebSocketConfig, WsError, WsHandshakeContext, handle_upgrade_with_peer_addr,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, DuplexStream, ReadBuf};
use tokio::time::Instant;

/// 書き込みを溜め、`poll_flush` でだけ送り出す。flush せずに drop すると失われる。
struct FlushOnly {
    inner: DuplexStream,
    held: Vec<u8>,
}

impl AsyncRead for FlushOnly {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for FlushOnly {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.held.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while !this.held.is_empty() {
            let n = ready!(Pin::new(&mut this.inner).poll_write(cx, &this.held))?;
            this.held.drain(..n);
        }
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// (ステータス, `Sec-WebSocket-Version`, フックで拒否するか)
const CASES: [(&str, &str, bool); 4] = [
    ("101", "13", false),
    ("426", "12", false),
    ("400", "", false),
    ("403", "13", true),
];

async fn upgrade(inner: DuplexStream, version: &str, reject: bool) -> Result<(), WsError> {
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        if version.is_empty() {
            "short"
        } else {
            "dGhlIHNhbXBsZSBub25jZQ=="
        }
    );
    let request = match version {
        "12" => request.replace("Version: 13", "Version: 12"),
        _ => request,
    };
    let head = match parse_request_head(request.as_bytes()).unwrap() {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("the request head is complete"),
    };
    let mut config = WebSocketConfig::default();
    if reject {
        config =
            config.with_handshake_check(|_: &WsHandshakeContext<'_>| Err(Response::empty(403)));
    }
    let stream = FlushOnly {
        inner,
        held: Vec::new(),
    };
    let cancel = std::future::pending::<()>();
    handle_upgrade_with_peer_addr(stream, &head, Vec::new(), &config, cancel, None).await
}

/// `Date` の行があればそれだけを取り除く。
fn without_date(text: &str) -> String {
    match text.find("\r\nDate: ") {
        Some(i) => {
            let start = i + 2;
            let end = start + text[start..].find("\r\n").unwrap() + 2;
            format!("{}{}", &text[..start], &text[end..])
        }
        None => text.to_string(),
    }
}

/// [`CASES`] と同じ順の、`Date` を除いた応答。
const WANTED: [&str; 4] = [
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
     Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n",
    "HTTP/1.1 426 Upgrade Required\r\nSec-WebSocket-Version: 13\r\nConnection: close\r\n\
     Content-Length: 0\r\n\r\n",
    "HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
];

#[tokio::test(start_paused = true)]
async fn handshake_response_arrives_without_further_writes() {
    for ((status, version, reject), want) in CASES.into_iter().zip(WANTED) {
        let (near, mut far) = tokio::io::duplex(4096);
        let client = async move {
            let mut got = Vec::new();
            while !got.ends_with(b"\r\n\r\n") {
                let byte = tokio::time::timeout(Duration::from_secs(1), far.read_u8()).await;
                match byte {
                    Ok(Ok(byte)) => got.push(byte),
                    other => panic!("{status}: 応答が届かない: {other:?}"),
                }
            }
            if status != "101" {
                // 拒否は接続が閉じるまで読み、本文が無いことを確かめる。101 の後はフレームなので読まない。
                let mut rest = Vec::new();
                far.read_to_end(&mut rest).await.unwrap();
                assert!(rest.is_empty(), "{status}: {rest:?}");
            }
            String::from_utf8(got).unwrap()
        };
        let (_, got) = tokio::join!(upgrade(near, version, reject), client);
        assert_eq!(without_date(&got), want, "{status}");
        // 101 以外は 3xx〜5xx なので `Date` を付ける。
        assert_eq!(got.contains("\r\nDate: "), status != "101", "{status}");
    }
}

/// flush が進まないときも、書き込みと同じ 30 秒の上限で終わる。
#[tokio::test(start_paused = true)]
async fn stalled_handshake_flush_times_out() {
    for (status, version, reject) in CASES {
        let (near, _far) = tokio::io::duplex(16);
        let started = Instant::now();
        let run = tokio::time::timeout(Duration::from_secs(1_000), upgrade(near, version, reject));
        match run.await.expect("上限の時間で終わらない") {
            Err(WsError::Io(e)) => assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{status}"),
            other => panic!("{status}: {other:?}"),
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_secs(30) && elapsed <= Duration::from_millis(30_005),
            "{status}: {elapsed:?}"
        );
    }
}

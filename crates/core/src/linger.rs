//! 入力を読み切らずに閉じる接続の後始末（RFC 9112 9.6 の段階的な切断）。
//!
//! 未読の入力が残ったまま閉じると TCP は RST を送り、相手は送信済みの応答を失いうる。
//! 書き込み側だけを先に閉じ、上限まで読み捨ててから戻る。接続を閉じるのは呼び出し側。
//! 対象はエラー応答の後と、未読の入力が残る正常応答の後（最後まで書けたストリーミング応答を含む）、
//! Upgrade 要求への 503（shutdown 後）・501（委譲先なし）の後。どれも [`close_after_response`] を通る。
//! 宣言された `Content-Length` が大きくても省かない（応答を見た相手は送信をやめるため、
//! 実際に届く量は宣言より少ない）。
//!
//! 読み捨てない経路（応答を送らずに閉じる接続を除く）:
//! - 応答を書き終えなかった接続（書き込みの失敗・期限切れ、ストリーミング応答の打ち切り）。届ける応答が無いため
//! - `body_read_timeout` を設定しない間の 408（枠を延ばさない。`docs/design/body-read-timeout.md`）
//! - Upgrade で委譲した接続。委譲先が閉じ方を決める

use std::pin::{Pin, pin};
use std::task::Poll;
use std::time::Duration;

use fandhe_backend_http::buffer::RecvBuffer;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::time::{Instant, Sleep};

/// 読み捨てに使うバッファの大きさ。
const DRAIN_BUFFER_BYTES: usize = 16 * 1024;

/// 応答の後に、残りの入力をどう扱うか。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drain {
    /// 読み捨てずに閉じる。
    Skip,
    /// 未読があると分かっているので、探らずに読み捨てる。
    Always,
    /// 探り読みで未読が見つかったときだけ読み捨てる。
    IfUnread,
}

impl Drain {
    /// 受信バッファに取り込み済みの未読があれば、探り読みを省く。
    pub(crate) fn for_buffer(buf: &RecvBuffer) -> Self {
        if buf.unread().is_empty() {
            Self::IfUnread
        } else {
            Self::Always
        }
    }
}

/// 書き込み側を閉じ、`left` バイトまで読み捨てる。`left` が 0 でも書き込み側は閉じる。
///
/// - 戻る条件: EOF・I/O エラー・`left` 到達・期限のうち最初のもの
/// - 期限は呼び出し時に 1 回だけ決め、flush・shutdown・全ての read で共有する
async fn shutdown_and_drain<S>(
    stream: &mut S,
    mut sleep: Pin<&mut Sleep>,
    timeout: Duration,
    mut left: usize,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let deadline = crate::server::deadline_after(timeout);
    sleep.as_mut().reset(deadline);

    let write_closed = {
        let mut close = pin!(async {
            stream.flush().await?;
            stream.shutdown().await
        });
        std::future::poll_fn(|cx| {
            if let Poll::Ready(result) = close.as_mut().poll(cx) {
                return Poll::Ready(result.is_ok());
            }
            sleep.as_mut().poll(cx).map(|()| false)
        })
        .await
    };
    if !write_closed {
        return;
    }

    // ヒープに置き、接続 future の大きさを増やさない。
    let mut scratch = vec![0u8; DRAIN_BUFFER_BYTES.min(left)];
    // 常に Ready を返す相手では `sleep` が poll されないため、期限は read ごとにも比べる。
    // 他のタスクへは、tokio のソケットの read が協調予算を使い切ったときに譲る。
    while left > 0 && Instant::now() < deadline {
        let want = scratch.len().min(left);
        let mut chunk = ReadBuf::new(&mut scratch[..want]);
        let read_ok = std::future::poll_fn(|cx| {
            if let Poll::Ready(result) = Pin::new(&mut *stream).poll_read(cx, &mut chunk) {
                return Poll::Ready(result.is_ok());
            }
            sleep.as_mut().poll(cx).map(|()| false)
        })
        .await;
        let n = chunk.filled().len();
        if !read_ok || n == 0 {
            return;
        }
        left -= n;
    }
}

/// 応答を書き終えて閉じる接続の後始末。残りの入力を `drain` に従って読み捨てる。
///
/// - 前提: 応答は書き込み済み。`sleep` は以後使わない（期限の待ちに使い回す）
/// - 未読の判定: [`Drain::IfUnread`] なら、待たない探り読みを最大 2 回する（ベストエフォート。
///   探り読みの後に届く入力は拾えない）。EOF・エラー・無入力なら読み捨てずに戻る
/// - [`Drain::Skip`] のときと、`timeout` か `max_bytes` が 0 のときは、探り読みもしない（応答の直後に閉じる）
/// - 探り読みで捨てた 1 バイトも `max_bytes` に数える
pub(crate) async fn close_after_response<S>(
    stream: &mut S,
    sleep: Pin<&mut Sleep>,
    timeout: Duration,
    max_bytes: usize,
    drain: Drain,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if drain == Drain::Skip || timeout.is_zero() || max_bytes == 0 {
        return;
    }
    let mut left = max_bytes;
    if drain == Drain::IfUnread {
        if !has_unread_input(stream).await {
            return;
        }
        left -= 1;
    }
    shutdown_and_drain(stream, sleep, timeout, left).await;
}

/// ソケットに未読の入力があるかを、待たずに調べる。1 バイト読んで捨てる。
///
/// 1 回目が `Pending` なら、readiness の反映を促すため 1 度だけ譲ってから探り直す。
/// 入力を送らない相手では毎回 2 回読むが、読みは 1 回・再スケジュールは 1 回の増加に留まる
/// （短命接続での費用の計測は `benches/reports/issue1495-linger-probe-short-lived.md`）。
async fn has_unread_input<S>(stream: &mut S) -> bool
where
    S: AsyncRead + Unpin,
{
    for attempt in 0..2 {
        let mut byte = [0u8; 1];
        let mut chunk = ReadBuf::new(&mut byte);
        let polled = std::future::poll_fn(|cx| {
            Poll::Ready(match Pin::new(&mut *stream).poll_read(cx, &mut chunk) {
                Poll::Ready(Ok(())) => Some(!chunk.filled().is_empty()),
                Poll::Ready(Err(_)) => Some(false),
                Poll::Pending => None,
            })
        })
        .await;
        match polled {
            Some(found) => return found,
            None if attempt == 0 => tokio::task::yield_now().await,
            None => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{Handler, Server};
    use fandhe_backend_http::request::RequestHead;
    use fandhe_backend_http::response::Response;
    use std::io;
    use std::sync::{Arc, Mutex};
    use std::task::Context;

    const TOO_LARGE: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1099511627776\r\n\r\n";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Op {
        Read,
        Write,
        Flush,
        Shutdown,
        Drop,
    }

    /// `head` を渡し切った後の入力。
    #[derive(Clone, Copy)]
    enum Tail {
        Eof,
        Stall,
        Error,
        /// 間隔ごとに 1 バイト。
        Drip(Duration),
        /// 常に Ready。この量を渡したら EOF。
        Flood(u64),
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fault {
        None,
        Write,
        Shutdown,
        ShutdownStalls,
    }

    #[derive(Default)]
    struct Record {
        /// 連続する同じ操作は 1 つにまとめる。
        ops: Vec<Op>,
        written: Vec<u8>,
        /// shutdown の後に読まれたバイト数。
        drained: u64,
        /// shutdown の後の read に渡されたバッファの最大の空き。
        largest_read: usize,
    }

    struct Mock {
        head: Vec<u8>,
        tail: Tail,
        fault: Fault,
        timer: Option<Pin<Box<Sleep>>>,
        rec: Arc<Mutex<Record>>,
    }

    impl Mock {
        fn log(&self, op: Op) {
            let mut r = self.rec.lock().unwrap();
            if r.ops.last() != Some(&op) {
                r.ops.push(op);
            }
        }
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            self.log(Op::Drop);
        }
    }

    impl AsyncRead for Mock {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let this = &mut *self;
            this.log(Op::Read);
            let room = buf.remaining();
            let n = if this.head.is_empty() {
                match &mut this.tail {
                    Tail::Eof => 0,
                    Tail::Stall => return Poll::Pending,
                    Tail::Error => return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into())),
                    Tail::Drip(every) => {
                        let every = *every;
                        let timer = this
                            .timer
                            .get_or_insert_with(|| Box::pin(tokio::time::sleep(every)));
                        std::task::ready!(timer.as_mut().poll(cx));
                        this.timer = None;
                        buf.put_slice(b"x");
                        1
                    }
                    Tail::Flood(left) => {
                        let n = room.min(usize::try_from(*left).unwrap_or(room));
                        *left -= n as u64;
                        buf.initialize_unfilled_to(n);
                        buf.advance(n);
                        n
                    }
                }
            } else {
                let n = room.min(this.head.len());
                buf.put_slice(&this.head[..n]);
                this.head.drain(..n);
                n
            };
            let mut r = this.rec.lock().unwrap();
            if r.ops.contains(&Op::Shutdown) {
                r.drained += n as u64;
                r.largest_read = r.largest_read.max(room);
            }
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for Mock {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.log(Op::Write);
            if self.fault == Fault::Write {
                return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
            }
            self.rec.lock().unwrap().written.extend_from_slice(buf);
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.log(Op::Flush);
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.log(Op::Shutdown);
            match self.fault {
                Fault::Shutdown => Poll::Ready(Err(io::ErrorKind::NotConnected.into())),
                Fault::ShutdownStalls => Poll::Pending,
                _ => Poll::Ready(Ok(())),
            }
        }
    }

    /// `input` の後に `tail` が続く接続を処理し、記録と経過時間を返す。
    async fn run(server: &Server, input: &[u8], tail: Tail, fault: Fault) -> (Record, Duration) {
        run_with_flag(server, input, tail, fault, false).await
    }

    /// [`run`] に shutdown フラグを渡せる版。`stopping` が真なら shutdown の後の接続になる。
    async fn run_with_flag(
        server: &Server,
        input: &[u8],
        tail: Tail,
        fault: Fault,
        stopping: bool,
    ) -> (Record, Duration) {
        let rec = Arc::new(Mutex::new(Record::default()));
        let mock = Mock {
            head: input.to_vec(),
            tail,
            fault,
            timer: None,
            rec: Arc::clone(&rec),
        };
        let started = Instant::now();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(stopping));
        crate::server::handle_connection_with_permit(
            server,
            mock,
            None,
            &flag,
            None,
            crate::plugin::UpgradeCancel::disabled(),
        )
        .await;
        let elapsed = started.elapsed();
        let rec = std::mem::take(&mut *rec.lock().unwrap());
        (rec, elapsed)
    }

    /// `tokio` のタイマーはミリ秒単位に切り上がる。
    fn assert_closed_at(elapsed: Duration, want: Duration) {
        assert!(
            elapsed >= want && elapsed <= want + Duration::from_millis(2),
            "{want:?} で閉じるはずが {elapsed:?}"
        );
    }

    /// `Date` 以外のヘッダが決まった 2 つだけで、本文が空のエラー応答であることを確かめる。
    fn assert_empty_error(written: &[u8], code: &str) {
        let text = std::str::from_utf8(written).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let (status, headers) = head.split_once("\r\n").unwrap();
        assert!(status.starts_with(&format!("HTTP/1.1 {code} ")), "{text:?}");
        let others: Vec<_> = headers
            .split("\r\n")
            .filter(|line| !line.starts_with("Date: "))
            .collect();
        assert_eq!(
            others,
            ["Content-Length: 0", "Connection: close"],
            "{text:?}"
        );
        assert_eq!(body, "", "{text:?}");
    }

    /// 正常応答が 1 つだけで、`Date` 以外のヘッダが決まった 2 つ、本文が空であることを確かめる。
    fn assert_single_close_response(written: &[u8], status_line: &str) {
        let text = std::str::from_utf8(written).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let (status, headers) = head.split_once("\r\n").unwrap();
        assert_eq!(status, status_line, "{text:?}");
        let (date, others): (Vec<_>, Vec<_>) = headers
            .split("\r\n")
            .partition(|line| line.starts_with("Date: "));
        assert_eq!(date.len(), 1, "{text:?}");
        assert_eq!(
            others,
            ["Content-Length: 0", "Connection: close"],
            "{text:?}"
        );
        assert_eq!(body, "", "{text:?}");
    }

    /// `Drain` ごとの探り読みと読み捨ての有無。どれも応答は書き込み済みの前提で呼ぶ。
    #[tokio::test(start_paused = true)]
    async fn drain_mode_decides_probe_and_drain() {
        use Op::{Drop, Flush, Read, Shutdown};
        let cases: [(Drain, &[u8], &[Op], u64); 4] = [
            (Drain::Skip, b"abc", &[Drop], 0),
            (Drain::Always, b"abc", &[Flush, Shutdown, Read, Drop], 3),
            // 探り読みの 1 バイトは shutdown の前に読まれる。
            (
                Drain::IfUnread,
                b"abc",
                &[Read, Flush, Shutdown, Read, Drop],
                2,
            ),
            (Drain::IfUnread, b"", &[Read, Drop], 0),
        ];
        for (index, (drain, input, ops, drained)) in cases.into_iter().enumerate() {
            let rec = Arc::new(Mutex::new(Record::default()));
            let mut mock = Mock {
                head: input.to_vec(),
                tail: Tail::Eof,
                fault: Fault::None,
                timer: None,
                rec: Arc::clone(&rec),
            };
            let sleep = pin!(tokio::time::sleep(Duration::ZERO));
            close_after_response(&mut mock, sleep, Duration::from_secs(1), 100, drain).await;
            drop(mock);
            let rec = rec.lock().unwrap();
            assert_eq!(rec.ops, ops, "case {index}");
            assert_eq!(rec.drained, drained, "case {index}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn every_error_status_closes_write_side_then_drains_to_eof() {
        let many_headers = format!(
            "GET / HTTP/1.1\r\nHost: h\r\n{}\r\n",
            "A: b\r\n".repeat(200)
        );
        let cases: [(&str, &[u8]); 8] = [
            ("400", b"BROKEN\r\n\r\n"),
            (
                "400",
                b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: x\r\n\r\n",
            ),
            (
                "400",
                b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            ),
            ("413", TOO_LARGE),
            (
                "413",
                b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n200000\r\n",
            ),
            ("431", many_headers.as_bytes()),
            (
                "501",
                b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: gzip\r\n\r\n",
            ),
            ("505", b"GET / HTTP/2.0\r\n\r\n"),
        ];
        for (status, request) in cases {
            let rest = 100_000;
            let (rec, elapsed) = run(&Server::new(), request, Tail::Flood(rest), Fault::None).await;
            assert_empty_error(&rec.written, status);
            assert_eq!(
                rec.ops,
                [
                    Op::Read,
                    Op::Write,
                    Op::Flush,
                    Op::Shutdown,
                    Op::Read,
                    Op::Drop
                ],
                "{status}"
            );
            // 最初の read（8 KiB）に入った分を除く全てを読み捨てる。
            assert!(
                rec.drained <= rest && rec.drained >= rest - 8192,
                "{status}: {}",
                rec.drained
            );
            assert_eq!(elapsed, Duration::ZERO, "{status}: EOF ですぐ閉じる");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn drain_stops_exactly_at_the_byte_limit() {
        for limit in [1, 40_000] {
            let server = Server::new().linger_max_bytes(limit);
            let (rec, elapsed) = run(&server, TOO_LARGE, Tail::Flood(1 << 30), Fault::None).await;
            assert_eq!(rec.drained, limit as u64);
            assert!(
                rec.largest_read <= DRAIN_BUFFER_BYTES,
                "{}",
                rec.largest_read
            );
            assert_eq!(elapsed, Duration::ZERO);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_is_absolute_for_silent_and_dripping_peers() {
        let drip = Tail::Drip(Duration::from_millis(100));
        for tail in [Tail::Stall, drip] {
            let (_, elapsed) = run(&Server::new(), TOO_LARGE, tail, Fault::None).await;
            assert_closed_at(elapsed, Duration::from_secs(2));
            let server = Server::new().linger_timeout(Duration::from_millis(750));
            let (rec, elapsed) = run(&server, TOO_LARGE, tail, Fault::None).await;
            assert_closed_at(elapsed, Duration::from_millis(750));
            assert!(rec.drained <= 8, "{}", rec.drained);
        }
    }

    /// 実時間。常に Ready の相手でも、バイト上限に頼らず期限で止まる。
    #[tokio::test]
    async fn deadline_stops_a_peer_that_is_always_ready() {
        const TOTAL: u64 = 1 << 38;
        let server = Server::new()
            .linger_timeout(Duration::from_millis(100))
            .linger_max_bytes(usize::MAX);
        let (rec, _) = run(&server, TOO_LARGE, Tail::Flood(TOTAL), Fault::None).await;
        assert!(rec.drained > 0);
        assert!(rec.drained < TOTAL - 8192, "期限で止まらず EOF まで読んだ");
    }

    #[tokio::test(start_paused = true)]
    async fn zero_in_either_setting_closes_right_after_the_response() {
        for server in [
            Server::new().linger_timeout(Duration::ZERO),
            Server::new().linger_max_bytes(0),
        ] {
            let (rec, elapsed) = run(&server, TOO_LARGE, Tail::Stall, Fault::None).await;
            assert_empty_error(&rec.written, "413");
            assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
            assert_eq!(elapsed, Duration::ZERO);
        }
    }

    const CLOSE_REQ: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    const PIPELINED: &[u8] =
        b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\nGET /n HTTP/1.1\r\nHost: h\r\n\r\n";

    const HTTP10: &[u8] = b"GET / HTTP/1.0\r\n\r\n";
    const HTTP10_PIPELINED: &[u8] = b"GET / HTTP/1.0\r\n\r\nGET /n HTTP/1.0\r\n\r\n";

    fn closing_servers() -> [(&'static str, Server, &'static [u8], &'static [u8]); 4] {
        let plain: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        let two: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n\r\nGET /n HTTP/1.1\r\nHost: h\r\n\r\n";
        [
            ("Connection: close", Server::new(), CLOSE_REQ, PIPELINED),
            ("HTTP/1.0", Server::new(), HTTP10, HTTP10_PIPELINED),
            (
                "keep_alive(false)",
                Server::new().keep_alive(false),
                plain,
                two,
            ),
            (
                "max_requests",
                Server::new().max_requests_per_connection(1),
                plain,
                two,
            ),
        ]
    }

    #[tokio::test(start_paused = true)]
    async fn normal_close_without_unread_input_does_not_wait() {
        for (label, server, alone, _) in closing_servers() {
            for tail in [Tail::Stall, Tail::Eof, Tail::Error] {
                let (rec, elapsed) = run(&server, alone, tail, Fault::None).await;
                assert_eq!(
                    rec.ops,
                    [Op::Read, Op::Write, Op::Flush, Op::Read, Op::Drop],
                    "{label}"
                );
                assert_eq!(elapsed, Duration::ZERO, "{label}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn normal_close_with_unread_input_drains() {
        for (label, server, _, pipelined) in closing_servers() {
            let (rec, elapsed) = run(&server, pipelined, Tail::Flood(5000), Fault::None).await;
            assert_eq!(
                rec.ops,
                [
                    Op::Read,
                    Op::Write,
                    Op::Flush,
                    Op::Shutdown,
                    Op::Read,
                    Op::Drop
                ],
                "{label}"
            );
            assert_eq!(rec.drained, 5000, "{label}");
            assert_eq!(elapsed, Duration::ZERO, "{label}");
        }
    }

    /// 受信バッファが空で、続きがソケット側にだけある場合は探り読みで拾う。
    #[tokio::test(start_paused = true)]
    async fn normal_close_probes_the_socket_when_buffer_is_empty() {
        let (rec, _) = run(&Server::new(), CLOSE_REQ, Tail::Flood(5000), Fault::None).await;
        assert!(rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_eq!(rec.drained, 4999, "探り読みの 1 バイトは捨てる");
    }

    /// 探り読みの 1 バイトも `linger_max_bytes` に数える。上限 1 なら探り読みだけで尽き、書き込み側は閉じる。
    #[tokio::test(start_paused = true)]
    async fn probe_byte_counts_toward_the_byte_limit() {
        for (limit, drained) in [(100, 99), (1, 0)] {
            let server = Server::new().linger_max_bytes(limit);
            let (rec, elapsed) = run(&server, CLOSE_REQ, Tail::Flood(1 << 30), Fault::None).await;
            assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
            assert!(rec.ops.contains(&Op::Shutdown), "{limit}: {:?}", rec.ops);
            assert_eq!(rec.drained, drained, "{limit}");
            assert_eq!(elapsed, Duration::ZERO, "{limit}");
        }
    }

    /// ストリーミング応答。`finish` するなら終端まで書き、しないなら打ち切る。
    struct Streaming {
        finish: bool,
    }

    impl Handler for Streaming {
        fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            Box::pin(std::future::ready(Response::empty(500)))
        }

        fn handle_streaming(
            &self,
            _: &RequestHead,
            _: &[u8],
        ) -> Option<crate::streaming::StreamingResponse> {
            let (response, writer) = crate::streaming::StreamingResponse::new(200);
            if self.finish {
                writer.push_all(&[b"ab"]);
            } else {
                drop(writer);
            }
            Some(response)
        }
    }

    /// 最後まで書けたストリーミング応答で閉じるときも、未読があれば読み捨て、無ければすぐ閉じる。
    #[tokio::test(start_paused = true)]
    async fn completed_streaming_response_drains_unread_input() {
        let server = Server::new().handler(Streaming { finish: true });
        let (rec, elapsed) = run(&server, PIPELINED, Tail::Flood(5000), Fault::None).await;
        let text = std::str::from_utf8(&rec.written).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text:?}");
        assert!(text.contains("\r\nConnection: close\r\n"), "{text:?}");
        assert!(
            text.contains("\r\nTransfer-Encoding: chunked\r\n"),
            "{text:?}"
        );
        assert!(text.ends_with("\r\n\r\n2\r\nab\r\n0\r\n\r\n"), "{text:?}");
        assert!(rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_eq!(rec.drained, 5000);
        assert_eq!(elapsed, Duration::ZERO);

        let (rec, elapsed) = run(&server, CLOSE_REQ, Tail::Stall, Fault::None).await;
        assert!(!rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_eq!(elapsed, Duration::ZERO);
    }

    /// 打ち切られたストリーミング応答では、未読があっても読み捨てずに閉じる。
    #[tokio::test(start_paused = true)]
    async fn truncated_streaming_response_does_not_drain() {
        let server = Server::new().handler(Streaming { finish: false });
        let (rec, elapsed) = run(&server, PIPELINED, Tail::Flood(5000), Fault::None).await;
        let text = std::str::from_utf8(&rec.written).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text:?}");
        assert!(!text.ends_with("0\r\n\r\n"), "{text:?}");
        assert!(!rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_eq!(rec.drained, 0);
        assert_eq!(elapsed, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn normal_close_drain_is_bounded() {
        let (_, elapsed) = run(&Server::new(), PIPELINED, Tail::Stall, Fault::None).await;
        assert_closed_at(elapsed, Duration::from_secs(2));
        let server = Server::new().linger_timeout(Duration::from_millis(750));
        let (_, elapsed) = run(&server, PIPELINED, Tail::Stall, Fault::None).await;
        assert_closed_at(elapsed, Duration::from_millis(750));
        let server = Server::new().linger_max_bytes(100);
        let (rec, _) = run(&server, PIPELINED, Tail::Flood(1 << 30), Fault::None).await;
        assert_eq!(rec.drained, 100);
    }

    #[tokio::test(start_paused = true)]
    async fn normal_close_opt_out_closes_without_probe_or_drain() {
        for server in [
            Server::new().linger_timeout(Duration::ZERO),
            Server::new().linger_max_bytes(0),
        ] {
            let (rec, elapsed) = run(&server, PIPELINED, Tail::Flood(5000), Fault::None).await;
            assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
            assert_eq!(elapsed, Duration::ZERO);
        }
    }

    /// 1 回目の探り読みが `Pending` でも、譲った後の 2 回目で未読を拾う。
    #[tokio::test(start_paused = true)]
    async fn probe_retries_once_after_pending() {
        struct LateData(u8);
        impl AsyncRead for LateData {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut ReadBuf<'_>,
            ) -> Poll<io::Result<()>> {
                self.0 += 1;
                if self.0 == 1 {
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                buf.put_slice(b"x");
                Poll::Ready(Ok(()))
            }
        }
        assert!(has_unread_input(&mut LateData(0)).await);
        struct Never;
        impl AsyncRead for Never {
            fn poll_read(
                self: Pin<&mut Self>,
                _: &mut Context<'_>,
                _: &mut ReadBuf<'_>,
            ) -> Poll<io::Result<()>> {
                Poll::Pending
            }
        }
        assert!(!has_unread_input(&mut Never).await);
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_is_capped_by_read_timeout() {
        let server = Server::new().read_timeout(Duration::from_millis(300));
        let (_, elapsed) = run(&server, TOO_LARGE, Tail::Stall, Fault::None).await;
        assert_closed_at(elapsed, Duration::from_millis(300));

        // 丸めた結果が 0 なら、0 を設定したときと同じく何もしない。
        let server = Server::new().read_timeout(Duration::ZERO);
        let (rec, _) = run(&server, TOO_LARGE, Tail::Stall, Fault::None).await;
        assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
    }

    /// HTTP/1.0 の要求で閉じるときも、未読があれば期限まで読み捨て、無ければすぐ閉じる。
    #[tokio::test(start_paused = true)]
    async fn http10_close_drains_unread_input_up_to_the_deadline() {
        let server = Server::new().linger_timeout(Duration::from_millis(750));
        let (rec, elapsed) = run(&server, HTTP10_PIPELINED, Tail::Stall, Fault::None).await;
        assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
        assert!(rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_closed_at(elapsed, Duration::from_millis(750));

        let (rec, elapsed) = run(&server, HTTP10_PIPELINED, Tail::Flood(5000), Fault::None).await;
        assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
        assert_eq!(rec.drained, 5000);
        assert_eq!(elapsed, Duration::ZERO);

        let (rec, elapsed) = run(&server, HTTP10, Tail::Stall, Fault::None).await;
        assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
        assert_eq!(
            rec.ops,
            [Op::Read, Op::Write, Op::Flush, Op::Read, Op::Drop]
        );
        assert_eq!(elapsed, Duration::ZERO);
    }

    /// 正常応答の後の読み捨ても `read_timeout` で丸め、0 なら探り読みもしない。
    #[tokio::test(start_paused = true)]
    async fn normal_close_deadline_is_capped_by_read_timeout() {
        let server = Server::new().read_timeout(Duration::from_millis(300));
        let (rec, elapsed) = run(&server, PIPELINED, Tail::Stall, Fault::None).await;
        assert!(rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
        assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
        assert_closed_at(elapsed, Duration::from_millis(300));

        let server = Server::new().read_timeout(Duration::ZERO);
        let (rec, elapsed) = run(&server, PIPELINED, Tail::Flood(5000), Fault::None).await;
        assert_single_close_response(&rec.written, "HTTP/1.1 404 Not Found");
        assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
        assert_eq!(elapsed, Duration::ZERO);
    }

    /// 生存期間を過ぎて閉じる正常応答では残りが 0 のため、未読があっても読み捨てない。
    /// 生存期間は実時間で測られるため、ハンドラで実際に待つ。
    #[tokio::test(start_paused = true)]
    async fn normal_close_after_the_lifetime_does_not_drain() {
        struct Block(Duration);
        impl Handler for Block {
            fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
                std::thread::sleep(self.0);
                Box::pin(std::future::ready(Response::empty(200)))
            }
        }
        let server = Server::new()
            .handler(Block(Duration::from_millis(150)))
            .max_connection_lifetime(Duration::from_millis(50));
        let two: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n\r\nGET /n HTTP/1.1\r\nHost: h\r\n\r\n";
        let (rec, elapsed) = run(&server, two, Tail::Flood(5000), Fault::None).await;
        assert_single_close_response(&rec.written, "HTTP/1.1 200 OK");
        assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
        assert_eq!(rec.drained, 0);
        assert_eq!(elapsed, Duration::ZERO);
    }

    /// 生存期間は実時間で測られるため、ハンドラで実際に待つ。
    #[tokio::test(start_paused = true)]
    async fn deadline_is_capped_by_the_remaining_connection_lifetime() {
        struct Block(Duration);
        impl Handler for Block {
            fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
                std::thread::sleep(self.0);
                Box::pin(std::future::ready(Response::empty(200)))
            }
        }
        let used = Duration::from_millis(300);
        let lifetime = Duration::from_secs(3);
        let server = Server::new()
            .handler(Block(used))
            .linger_timeout(Duration::from_secs(20))
            .max_connection_lifetime(lifetime);
        let input = [b"GET / HTTP/1.1\r\nHost: h\r\n\r\n", TOO_LARGE].concat();
        let (rec, elapsed) = run(&server, &input, Tail::Stall, Fault::None).await;
        assert!(rec.ops.contains(&Op::Shutdown));
        assert!(elapsed > Duration::ZERO);
        assert!(
            elapsed <= lifetime - used + Duration::from_millis(2),
            "残り生存期間を超えた: {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn io_failures_end_without_waiting() {
        let server = Server::new();
        let (rec, elapsed) = run(&server, TOO_LARGE, Tail::Stall, Fault::Write).await;
        assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Drop]);
        assert_eq!(elapsed, Duration::ZERO);

        let (rec, elapsed) = run(&server, TOO_LARGE, Tail::Stall, Fault::Shutdown).await;
        assert_eq!(rec.ops.last_chunk(), Some(&[Op::Shutdown, Op::Drop]));
        assert_eq!(elapsed, Duration::ZERO);

        let (rec, elapsed) = run(&server, TOO_LARGE, Tail::Error, Fault::None).await;
        assert_eq!(
            rec.ops.last_chunk(),
            Some(&[Op::Shutdown, Op::Read, Op::Drop])
        );
        assert_eq!(elapsed, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_shutdown_is_bounded_by_the_same_deadline() {
        let (rec, elapsed) = run(&Server::new(), TOO_LARGE, Tail::Eof, Fault::ShutdownStalls).await;
        assert_eq!(rec.ops.last_chunk(), Some(&[Op::Shutdown, Op::Drop]));
        assert_closed_at(elapsed, Duration::from_secs(2));
    }

    /// `Upgrade` ヘッダを持つ要求だけを Upgrade として扱う `UpgradeHandler`。委譲先は無いため 501 になる。
    struct XTestUpgrade;

    impl crate::extension::UpgradeHandler for XTestUpgrade {
        fn name(&self) -> &'static str {
            "x-test"
        }

        fn matches(&self, head: &RequestHead) -> bool {
            head.headers()
                .any(|(name, _)| name.eq_ignore_ascii_case("upgrade"))
        }
    }

    const UPGRADE_REQ: &[u8] =
        b"GET /u HTTP/1.1\r\nHost: h\r\nUpgrade: x-test\r\nConnection: Upgrade\r\n\r\n";
    const UPGRADE_PIPELINED: &[u8] = b"GET /u HTTP/1.1\r\nHost: h\r\nUpgrade: x-test\r\nConnection: Upgrade\r\n\r\nGET /n HTTP/1.1\r\nHost: h\r\n\r\n";

    /// Upgrade 要求への 501（委譲先なし）と 503（shutdown 後）の後も、未読があれば読み捨ててから閉じる。
    #[tokio::test(start_paused = true)]
    async fn upgrade_rejection_drains_unread_input() {
        let server = Server::new().upgrade_handler(XTestUpgrade);
        for (stopping, line) in [
            (false, "HTTP/1.1 501 Not Implemented"),
            (true, "HTTP/1.1 503 Service Unavailable"),
        ] {
            // 要求の後ろに続く入力が受信バッファに残るとき。
            let (rec, elapsed) = run_with_flag(
                &server,
                UPGRADE_PIPELINED,
                Tail::Flood(5000),
                Fault::None,
                stopping,
            )
            .await;
            assert_single_close_response(&rec.written, line);
            assert_eq!(
                rec.ops,
                [
                    Op::Read,
                    Op::Write,
                    Op::Flush,
                    Op::Shutdown,
                    Op::Read,
                    Op::Drop
                ],
                "{line}"
            );
            assert_eq!(rec.drained, 5000, "{line}");
            assert_eq!(elapsed, Duration::ZERO, "{line}");

            // 受信バッファは空で、ソケットに入力が見えるとき。
            let (rec, _) = run_with_flag(
                &server,
                UPGRADE_REQ,
                Tail::Flood(5000),
                Fault::None,
                stopping,
            )
            .await;
            assert_single_close_response(&rec.written, line);
            assert!(rec.ops.contains(&Op::Shutdown), "{line}: {:?}", rec.ops);
            assert_eq!(rec.drained, 4999, "{line}: 探り読みの 1 バイトは捨てる");

            // 未読が無ければ待たずに閉じる。
            for tail in [Tail::Stall, Tail::Eof, Tail::Error] {
                let (rec, elapsed) =
                    run_with_flag(&server, UPGRADE_REQ, tail, Fault::None, stopping).await;
                assert_single_close_response(&rec.written, line);
                assert!(!rec.ops.contains(&Op::Shutdown), "{line}: {:?}", rec.ops);
                assert_eq!(elapsed, Duration::ZERO, "{line}");
            }
        }
    }

    /// 書き込みに失敗したときは、Upgrade 要求への 501・503 の後に読み捨てない。
    #[tokio::test(start_paused = true)]
    async fn upgrade_rejection_write_failure_does_not_drain() {
        let server = Server::new().upgrade_handler(XTestUpgrade);
        for stopping in [false, true] {
            let (rec, _) = run_with_flag(
                &server,
                UPGRADE_PIPELINED,
                Tail::Flood(5000),
                Fault::Write,
                stopping,
            )
            .await;
            assert!(!rec.ops.contains(&Op::Shutdown), "{:?}", rec.ops);
            assert_eq!(rec.drained, 0);
        }
    }

    /// `linger_timeout(0)`・`linger_max_bytes(0)` なら、501・503 の後も探り読みも読み捨てもしない。
    #[tokio::test(start_paused = true)]
    async fn upgrade_rejection_opt_out_closes_without_probe_or_drain() {
        for server in [
            Server::new()
                .upgrade_handler(XTestUpgrade)
                .linger_timeout(Duration::ZERO),
            Server::new()
                .upgrade_handler(XTestUpgrade)
                .linger_max_bytes(0),
        ] {
            for stopping in [false, true] {
                let (rec, elapsed) = run_with_flag(
                    &server,
                    UPGRADE_PIPELINED,
                    Tail::Flood(5000),
                    Fault::None,
                    stopping,
                )
                .await;
                assert_eq!(rec.ops, [Op::Read, Op::Write, Op::Flush, Op::Drop]);
                assert_eq!(elapsed, Duration::ZERO);
            }
        }
    }
}

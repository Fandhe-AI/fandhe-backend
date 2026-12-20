//! まとめて送る応答の書き込みに付ける時間の上限。
//!
//! - 進まない時間: [`DEFAULT_WRITE_TIMEOUT`]。一部でも書けたら数え直す
//! - 全体: 書き込みの開始時に決める期限 1 つ（[`total_budget`]）
//!
//! どちらかに達したら [`io::ErrorKind::TimedOut`] を返す。接続を閉じるのは呼び出し側。
//! ストリーミング応答は対象外（`crate::server` の `write_streaming_response` が上限を持つ）。

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use tokio::io::AsyncWrite;
use tokio::time::{Instant, Sleep};

use crate::server::{DEFAULT_WRITE_TIMEOUT, deadline_after};

/// 最初の `poll_write` で書き終わらなかったときに初めて作る期限。
struct Limits {
    deadline: Instant,
    progressed_at: Instant,
    /// `sleep` をこの書き込みの期限に合わせたか。
    armed: bool,
}

impl Limits {
    fn start(total: Duration) -> Self {
        Self {
            deadline: deadline_after(total),
            progressed_at: Instant::now(),
            armed: false,
        }
    }

    /// 2 つの上限のうち先に来る方。
    fn due(&self) -> Instant {
        self.deadline
            .min(self.progressed_at + DEFAULT_WRITE_TIMEOUT)
    }
}

/// 書き込み全体に許す時間。
///
/// 残り生存期間を使う。ハンドラが生存期間を使い切った後も応答を送れるよう、
/// `min(DEFAULT_WRITE_TIMEOUT, max_lifetime)` は残す。
fn total_budget(remaining: Duration, max_lifetime: Duration) -> Duration {
    remaining.max(DEFAULT_WRITE_TIMEOUT.min(max_lifetime))
}

/// 応答 `bytes` を時間の上限つきで全て書く。
///
/// - `sleep`: 接続で使い回すタイマー。期限を書き換えるため、呼び出し側は次に使う前に reset する
/// - エラー: 上限に達したら `TimedOut`、0 バイトの書き込みは `WriteZero`。途中まで送られている
/// - すぐ書き終われば、時刻の取得も `sleep` の操作もしない
pub(crate) fn write_response<S>(
    stream: &mut S,
    sleep: Pin<&mut Sleep>,
    connection_started_at: std::time::Instant,
    max_lifetime: Duration,
    bytes: &[u8],
) -> impl Future<Output = io::Result<()>>
where
    S: AsyncWrite + Unpin,
{
    write_all_within(stream, sleep, bytes, move || {
        let remaining = max_lifetime.saturating_sub(connection_started_at.elapsed());
        total_budget(remaining, max_lifetime)
    })
}

/// [`write_response`] の本体。`total` は書き終わらなかったときに 1 回だけ呼ぶ。
///
/// `async fn` にすると引数を二重に持って接続 future が大きくなるため、`poll_fn` を直接返す。
fn write_all_within<S>(
    stream: &mut S,
    mut sleep: Pin<&mut Sleep>,
    mut rest: &[u8],
    total: impl Fn() -> Duration,
) -> impl Future<Output = io::Result<()>>
where
    S: AsyncWrite + Unpin,
{
    let mut limits: Option<Limits> = None;
    std::future::poll_fn(move |cx| {
        while !rest.is_empty() {
            match Pin::new(&mut *stream).poll_write(cx, rest) {
                Poll::Ready(Ok(0)) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Poll::Ready(Ok(n)) => {
                    rest = &rest[n..];
                    if rest.is_empty() {
                        break;
                    }
                    let limits = limits.get_or_insert_with(|| Limits::start(total()));
                    // タイマーは進みのたびに動かさず、発火したときに合わせ直す。
                    limits.progressed_at = Instant::now();
                    // 常に Ready の相手では `sleep` が poll されないため、ここでも比べる。
                    if limits.progressed_at >= limits.deadline {
                        return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
                    }
                }
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Pending => {
                    let limits = limits.get_or_insert_with(|| Limits::start(total()));
                    if !limits.armed {
                        sleep.as_mut().reset(limits.due());
                        limits.armed = true;
                    }
                    while sleep.as_mut().poll(cx).is_ready() {
                        let due = limits.due();
                        if Instant::now() >= due {
                            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
                        }
                        sleep.as_mut().reset(due);
                    }
                    return Poll::Pending;
                }
            }
        }
        Poll::Ready(Ok(()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{
        GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate, UpgradeHandler,
    };
    use crate::plugin::UpgradeCancel;
    use crate::server::{Handler, Server, handle_connection_with_permit};
    use fandhe_backend_http::request::RequestHead;
    use fandhe_backend_http::response::Response;
    use std::cell::Cell;
    use std::pin::pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::Context;
    use tokio::io::{AsyncRead, ReadBuf};

    const SEC: Duration = Duration::from_secs(1);
    /// 上限が効かないときに、止まらずに失敗させるための仮想時間の上限。
    const GUARD: Duration = Duration::from_secs(100_000);

    /// 書き込みに対する相手の振る舞い。
    #[derive(Clone, Copy)]
    enum Accept {
        /// この量を受け取ったら、以後は Pending のまま。
        UpTo(usize),
        /// 間隔ごとに最大でこの量。
        Every(Duration, usize),
        /// この時間の後に 1 バイトだけ受け取り、以後は Pending のまま。
        Once(Duration),
        /// 常に Ready で最大でこの量。
        Always(usize),
        /// 実時間でこれだけ止まってから全て受け取る。
        Block(Duration),
        Error,
    }

    #[derive(Default)]
    struct Record {
        written: Vec<u8>,
        shutdown: bool,
    }

    struct Peer {
        input: Vec<u8>,
        accept: Accept,
        timer: Option<Pin<Box<Sleep>>>,
        rec: Arc<Mutex<Record>>,
    }

    impl Peer {
        fn new(input: &[u8], accept: Accept) -> (Self, Arc<Mutex<Record>>) {
            let rec = Arc::new(Mutex::new(Record::default()));
            let peer = Self {
                input: input.to_vec(),
                accept,
                timer: None,
                rec: Arc::clone(&rec),
            };
            (peer, rec)
        }
    }

    /// 入力を渡し切った後は Pending のまま。
    impl AsyncRead for Peer {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.input.is_empty() {
                return Poll::Pending;
            }
            let n = buf.remaining().min(self.input.len());
            buf.put_slice(&self.input[..n]);
            self.input.drain(..n);
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for Peer {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            let this = &mut *self;
            let room = match this.accept {
                Accept::UpTo(max) => {
                    let left = max - this.rec.lock().unwrap().written.len();
                    if left == 0 {
                        return Poll::Pending;
                    }
                    left
                }
                Accept::Every(every, n) => {
                    let timer = this
                        .timer
                        .get_or_insert_with(|| Box::pin(tokio::time::sleep(every)));
                    std::task::ready!(timer.as_mut().poll(cx));
                    this.timer = None;
                    n
                }
                Accept::Once(after) => {
                    let timer = this
                        .timer
                        .get_or_insert_with(|| Box::pin(tokio::time::sleep(after)));
                    std::task::ready!(timer.as_mut().poll(cx));
                    this.timer = None;
                    this.accept = Accept::UpTo(1);
                    1
                }
                Accept::Always(n) => n,
                Accept::Block(time) => {
                    std::thread::sleep(time);
                    buf.len()
                }
                Accept::Error => return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
            };
            let n = room.min(buf.len());
            this.rec.lock().unwrap().written.extend(&buf[..n]);
            Poll::Ready(Ok(n))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.rec.lock().unwrap().shutdown = true;
            Poll::Ready(Ok(()))
        }
    }

    struct Outcome {
        result: Result<(), io::ErrorKind>,
        written: usize,
        elapsed: Duration,
        /// 全体の期限を決めた回数。
        budgets: usize,
        /// 書き込みの前に `sleep` へ入れた期限からのずれ。触っていなければ `None`。
        sleep_moved_to: Option<Duration>,
    }

    /// `len` バイトを書く。`sleep` には書き込みと無関係な期限 `stale` を入れておく。
    async fn write(len: usize, accept: Accept, total: Duration, stale: Duration) -> Outcome {
        let (mut peer, rec) = Peer::new(b"", accept);
        let started = Instant::now();
        let mut sleep = pin!(tokio::time::sleep_until(started + stale));
        let budgets = Cell::new(0);
        let bytes = vec![b'x'; len];
        let fut = write_all_within(&mut peer, sleep.as_mut(), &bytes, || {
            budgets.set(budgets.get() + 1);
            total
        });
        let result = tokio::time::timeout(GUARD, fut)
            .await
            .expect("上限の時間で終わらない");
        let written = rec.lock().unwrap().written.len();
        let armed = sleep.deadline() - started;
        Outcome {
            result: result.map_err(|e| e.kind()),
            written,
            elapsed: started.elapsed(),
            budgets: budgets.get(),
            sleep_moved_to: (armed != stale).then_some(armed),
        }
    }

    /// `tokio` のタイマーはミリ秒単位に切り上がる。
    fn assert_ended_at(elapsed: Duration, want: Duration) {
        assert!(
            elapsed >= want && elapsed <= want + Duration::from_millis(2),
            "{want:?} で終わるはずが {elapsed:?}"
        );
    }

    #[test]
    fn budget_keeps_a_grace_for_one_response() {
        let cases = [
            (200, 300, 200),
            (30, 300, 30),
            (5, 300, 30),
            (0, 300, 30),
            (0, 10, 10),
            (4, 10, 10),
            (0, 0, 0),
        ];
        for (remaining, max, want) in cases {
            assert_eq!(
                total_budget(SEC * remaining, SEC * max),
                SEC * want,
                "残り {remaining} 秒・生存期間 {max} 秒"
            );
        }
        assert_eq!(total_budget(Duration::MAX, Duration::MAX), Duration::MAX);
    }

    #[tokio::test(start_paused = true)]
    async fn immediate_write_touches_neither_clock_nor_timer() {
        for total in [Duration::ZERO, 300 * SEC] {
            // 期限の過ぎたタイマーが残っていても結果は変わらない。
            for stale in [Duration::ZERO, 7 * SEC] {
                let o = write(100, Accept::UpTo(100), total, stale).await;
                assert_eq!((o.result, o.written), (Ok(()), 100));
                assert_eq!((o.budgets, o.sleep_moved_to), (0, None));
            }
        }
    }

    /// `sleep` に残った読み取りの期限が、早すぎても遅すぎても影響しない。
    #[tokio::test(start_paused = true)]
    async fn stalled_write_ends_at_the_stall_limit() {
        for stale in [Duration::ZERO, 7 * SEC, 5_000 * SEC] {
            for accepted in [0, 40] {
                let o = write(100, Accept::UpTo(accepted), 300 * SEC, stale).await;
                assert_eq!(o.result, Err(io::ErrorKind::TimedOut));
                assert_eq!(o.written, accepted);
                assert_ended_at(o.elapsed, DEFAULT_WRITE_TIMEOUT);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn every_progress_restarts_the_stall_limit() {
        let o = write(10, Accept::Every(29 * SEC, 1), 300 * SEC, 7 * SEC).await;
        assert_eq!((o.result, o.written, o.budgets), (Ok(()), 10, 1));
        assert_ended_at(o.elapsed, 290 * SEC);

        let o = write(10, Accept::Every(31 * SEC, 1), 300 * SEC, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Err(io::ErrorKind::TimedOut), 0));
        assert_ended_at(o.elapsed, DEFAULT_WRITE_TIMEOUT);
    }

    /// 進みの後に相手が何も起こさなくなっても、合わせ直したタイマーだけで終わる。
    #[tokio::test(start_paused = true)]
    async fn stall_after_progress_ends_at_the_restarted_limit() {
        let o = write(10, Accept::Once(12 * SEC), 300 * SEC, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Err(io::ErrorKind::TimedOut), 1));
        assert_ended_at(o.elapsed, 12 * SEC + DEFAULT_WRITE_TIMEOUT);
    }

    #[tokio::test(start_paused = true)]
    async fn progress_does_not_move_the_timer() {
        let o = write(20, Accept::Every(SEC, 1), 300 * SEC, 7 * SEC).await;
        assert_eq!(o.result, Ok(()));
        assert_eq!(o.sleep_moved_to, Some(DEFAULT_WRITE_TIMEOUT));
    }

    #[tokio::test(start_paused = true)]
    async fn total_limit_ends_a_write_that_keeps_progressing() {
        // 10 秒は最初の待ちの中、100 秒はタイマーを合わせ直した後に届く期限。
        for total in [10 * SEC, 100 * SEC] {
            let every = Duration::from_millis(1_500);
            let o = write(1_000, Accept::Every(every, 1), total, 7 * SEC).await;
            assert_eq!(o.result, Err(io::ErrorKind::TimedOut));
            assert!(o.written > 0);
            assert_ended_at(o.elapsed, total);
            assert_eq!(o.budgets, 1);
        }
    }

    /// 実時間。常に Ready の相手でも、期限で止まる。
    #[tokio::test]
    async fn total_limit_ends_a_write_that_is_always_ready() {
        let len = 64 * 1024 * 1024;
        let o = write(len, Accept::Always(1), Duration::from_millis(50), SEC).await;
        assert_eq!(o.result, Err(io::ErrorKind::TimedOut));
        assert!(o.written > 0 && o.written < len);
        assert_eq!(o.budgets, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn io_failures_are_returned_at_once() {
        for (accept, want) in [
            (Accept::Always(0), io::ErrorKind::WriteZero),
            (Accept::Error, io::ErrorKind::BrokenPipe),
        ] {
            let o = write(100, accept, 300 * SEC, 7 * SEC).await;
            assert_eq!((o.result, o.written), (Err(want), 0));
            assert_eq!(o.elapsed, Duration::ZERO);
        }
    }

    // --- 接続の処理の中での上限 ---

    /// ハンドラ・ゲート・Upgrade・Middleware を 1 つで兼ねる。`Arc` で数えた値を共有する。
    #[derive(Clone, Default)]
    struct App {
        body: usize,
        /// 実時間でハンドラを止める長さ。
        block: Duration,
        handled: Arc<AtomicUsize>,
        responded: Arc<AtomicUsize>,
    }

    impl Handler for App {
        fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            self.handled.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.block);
            Box::pin(std::future::ready(Response::new(
                200,
                vec![b'x'; self.body],
            )))
        }
    }

    impl RequestGate for App {
        fn name(&self) -> &'static str {
            "app"
        }
        fn check(
            &self,
            head: &RequestHead,
            _: &GateContext,
            _: &mut RequestExtensions,
        ) -> GateOutcome {
            if head.target() != "/deny" {
                return GateOutcome::Allow;
            }
            self.handled.fetch_add(1, Ordering::SeqCst);
            GateOutcome::Reject {
                response: Response::new(403, vec![b'x'; self.body]),
            }
        }
    }

    impl UpgradeHandler for App {
        fn name(&self) -> &'static str {
            "app"
        }
        fn matches(&self, head: &RequestHead) -> bool {
            head.target() == "/upgrade"
        }
    }

    impl Middleware for App {
        fn name(&self) -> &'static str {
            "app"
        }
        fn on_request(&self, _: &RequestHead) {}
        fn on_response(&self, _: &RequestHead, _: Duration) {
            self.responded.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Served {
        text: String,
        shutdown: bool,
        elapsed: Duration,
    }

    async fn serve(
        app: &App,
        lifetime: Duration,
        stopping: bool,
        input: &[u8],
        accept: Accept,
    ) -> Served {
        let server = Server::new()
            .handler(app.clone())
            .gate(app.clone())
            .upgrade_handler(app.clone())
            .middleware(app.clone())
            .max_connection_lifetime(lifetime);
        let (peer, rec) = Peer::new(input, accept);
        let started = Instant::now();
        let flag = Arc::new(AtomicBool::new(stopping));
        let connection = handle_connection_with_permit(
            &server,
            peer,
            None,
            &flag,
            None,
            UpgradeCancel::disabled(),
        );
        tokio::time::timeout(GUARD, connection)
            .await
            .expect("接続が閉じない");
        let rec = rec.lock().unwrap();
        Served {
            text: String::from_utf8(rec.written.clone()).unwrap(),
            shutdown: rec.shutdown,
            elapsed: started.elapsed(),
        }
    }

    /// 対象の書き込み 5 箇所。(期待するステータス, 要求, 停止中か)
    const SITES: [(&str, &[u8], bool); 5] = [
        ("200", b"GET / HTTP/1.1\r\n\r\n", false),
        ("400", b"BROKEN\r\n\r\n", false),
        ("403", b"GET /deny HTTP/1.1\r\n\r\n", false),
        ("501", b"GET /upgrade HTTP/1.1\r\n\r\n", false),
        ("503", b"GET /upgrade HTTP/1.1\r\n\r\n", true),
    ];

    #[tokio::test(start_paused = true)]
    async fn every_response_is_closed_at_the_stall_limit() {
        for (status, input, stopping) in SITES {
            let app = App::default();
            let got = serve(&app, 300 * SEC, stopping, input, Accept::UpTo(12)).await;
            assert_eq!(got.text, format!("HTTP/1.1 {status}"));
            assert_ended_at(got.elapsed, DEFAULT_WRITE_TIMEOUT);
            assert!(!got.shutdown, "{status}: 読み捨てに進んだ");
            assert_eq!(app.responded.load(Ordering::SeqCst), 0, "{status}");
        }
    }

    /// 生存期間は実時間で測られるため、仮想時間の期限はその分だけ早まりうる。
    #[tokio::test(start_paused = true)]
    async fn every_response_is_closed_at_the_end_of_the_lifetime() {
        let lifetime = 60 * SEC;
        for (status, input, stopping) in SITES {
            let app = App::default();
            let drip = Accept::Every(7 * SEC, 1);
            let got = serve(&app, lifetime, stopping, input, drip).await;
            assert!(
                got.elapsed > 45 * SEC && got.elapsed <= lifetime + Duration::from_millis(2),
                "{status}: {:?}",
                got.elapsed
            );
            assert!("HTTP/1.1".starts_with(&got.text), "{status}: {}", got.text);
            assert!(!got.shutdown, "{status}: 読み捨てに進んだ");
            assert_eq!(app.responded.load(Ordering::SeqCst), 0, "{status}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn response_after_the_lifetime_is_still_delivered() {
        let lifetime = Duration::from_millis(500);
        let app = App {
            body: 10_000,
            block: lifetime + Duration::from_millis(50),
            ..App::default()
        };
        // 応答の送信に仮想時間で 0.4 秒かかる。
        let slow = Accept::Every(Duration::from_millis(100), 3_000);
        let got = serve(&app, lifetime, false, SITES[0].1, slow).await;
        let (head, body) = got.text.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("\r\nConnection: close"), "{head}");
        assert_eq!(body.len(), app.body);
        assert_eq!(app.responded.load(Ordering::SeqCst), 1);
    }

    /// 猶予が 1 応答分で終わること。送信中に生存期間を過ぎたら、受信済みの次の要求も処理しない。
    #[tokio::test(start_paused = true)]
    async fn next_request_is_not_served_after_the_lifetime_passed_during_a_write() {
        let lifetime = SEC;
        for target in ["/", "/deny"] {
            let app = App::default();
            let input = format!("GET {target} HTTP/1.1\r\n\r\n").repeat(2);
            let block = Accept::Block(lifetime + Duration::from_millis(50));
            let got = serve(&app, lifetime, false, input.as_bytes(), block).await;
            assert_eq!(got.text.matches("HTTP/1.1 ").count(), 1, "{target}");
            assert!(!got.text.contains("Connection: close"), "{target}");
            assert_eq!(app.handled.load(Ordering::SeqCst), 1, "{target}");
            assert_eq!(got.elapsed, Duration::ZERO, "{target}");
        }
    }
}

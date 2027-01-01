//! 応答の送信に付ける時間の上限。
//!
//! 期限は応答ごとに 1 つで、途中で延ばさない。達したら [`io::ErrorKind::TimedOut`] を返す。
//! 接続を閉じるのは呼び出し側。
//!
//! - まとめて送る応答: [`write_response`]。期限は [`total_budget`]（残り生存期間に、1 応答分の猶予を残す）。
//!   書き終わらなかったときに初めて決める
//! - ストリーミング応答: [`DeadlineWriter`]。期限は接続の残り生存期間そのもの（猶予なし）。開始時に決め、
//!   全ての書き込みと次のチャンクの待ちで共有する。
//!   加えて、1 回の待ちにも [`DEFAULT_WRITE_TIMEOUT`] の上限を付ける（[`DeadlineWriter`] の doc）。
//!   次のチャンクを待つ間は相手の切断も見る（[`PeerWatch`]）

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use fandhe_backend_http::buffer::RecvBuffer;
use fandhe_backend_http::connection::wait_for_request_start;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::{Instant, Sleep};

use crate::server::{DEFAULT_WRITE_TIMEOUT, deadline_after};

/// 相手が読み取り側を閉じた（EOF）後、次のチャンクを待つ 1 回あたりの上限。
///
/// EOF は全て閉じた場合も送信側だけ閉じた場合も同じに見えるため、すぐには打ち切らない。
/// この間にチャンクが来れば応答を続け、来なければ切断とみなして閉じる
/// （`docs/design/streaming-peer-close.md`）。
pub(crate) const PEER_CLOSED_GRACE: Duration = Duration::from_secs(1);

/// まとめて送る応答の書き込み全体に許す時間。
///
/// 残り生存期間を使う。ハンドラが生存期間を使い切った後も応答を送れるよう、
/// `min(DEFAULT_WRITE_TIMEOUT, max_lifetime)` は残す。ストリーミング応答には使わない（[`DeadlineWriter`]）。
fn total_budget(remaining: Duration, max_lifetime: Duration) -> Duration {
    remaining.max(DEFAULT_WRITE_TIMEOUT.min(max_lifetime))
}

/// 今から送り始める、まとめて送る応答の期限。`AsyncRequestCheck` の待ちの上限にも使う。
pub(crate) fn response_deadline(
    connection_started_at: std::time::Instant,
    max_lifetime: Duration,
) -> Instant {
    deadline_after(total_budget(
        remaining_lifetime(connection_started_at, max_lifetime),
        max_lifetime,
    ))
}

/// 接続の残り生存期間。過ぎていれば 0。
pub(crate) fn remaining_lifetime(
    connection_started_at: std::time::Instant,
    max_lifetime: Duration,
) -> Duration {
    max_lifetime.saturating_sub(connection_started_at.elapsed())
}

/// 応答 `bytes` を時間の上限つきで全て書き、flush する。
///
/// - flush: 書き込みを溜めるストリーム（TLS やバッファつきのラッパー）でも、次の要求を待つ前に届くようにする。
///   `TcpStream` の flush は何もしない
/// - `sleep`: 接続で使い回すタイマー。期限を書き換えるため、呼び出し側は次に使う前に reset する
/// - エラー: 期限に達したら `TimedOut`、0 バイトの書き込みは `WriteZero`。途中まで送られている
/// - `cap`: `Some` なら期限を `min(上記の期限, 書けなくなった時点から cap)` にする（固定の短い上限）
/// - すぐ終われば、時刻の取得も `sleep` の操作もしない
pub(crate) fn write_response<S>(
    stream: &mut S,
    sleep: Pin<&mut Sleep>,
    connection_started_at: std::time::Instant,
    max_lifetime: Duration,
    cap: Option<Duration>,
    bytes: &[u8],
) -> impl Future<Output = io::Result<()>>
where
    S: AsyncWrite + Unpin,
{
    write_all_within(
        stream,
        sleep,
        bytes,
        || false,
        move || {
            let deadline = response_deadline(connection_started_at, max_lifetime);
            cap.map_or(deadline, |cap| deadline.min(deadline_after(cap)))
        },
        None,
    )
}

/// 応答 1 つを、作ったときに決めた期限の中で少しずつ送る。
///
/// - 期限は接続の残り生存期間そのもので、変えられない。書き込みのたびに、書き始める前に確かめる
/// - 書かずに終える応答（HTTP/1.0 の終端など）は、呼び出し側が [`Self::expired`] で確かめる
/// - `sleep` は [`write_response`] と同じく接続で使い回すタイマーで、期限を書き換える
/// - 1 回の待ちの上限（[`DEFAULT_WRITE_TIMEOUT`]。期限の前でも終える）:
///   - 書き込みと flush（`resets_on_progress` が `false`）: 開始からの時間
///   - 書き込みと flush（`true`）: 1 バイトも書けない時間。書けたら数え直す
///   - 次のチャンクの待ち（[`Self::wait_watching_peer`]）: 待ち始めてからの時間。相手の EOF を見た後は
///     [`PEER_CLOSED_GRACE`]
pub(crate) struct DeadlineWriter<'a, S> {
    stream: &'a mut S,
    sleep: Pin<&'a mut Sleep>,
    deadline: Instant,
    resets_on_progress: bool,
}

impl<'a, S: AsyncWrite + Unpin> DeadlineWriter<'a, S> {
    pub(crate) fn new(
        stream: &'a mut S,
        sleep: Pin<&'a mut Sleep>,
        connection_started_at: std::time::Instant,
        max_lifetime: Duration,
        resets_on_progress: bool,
    ) -> Self {
        let remaining = remaining_lifetime(connection_started_at, max_lifetime);
        Self {
            stream,
            sleep,
            deadline: deadline_after(remaining),
            resets_on_progress,
        }
    }

    /// 期限を過ぎたか。時刻を 1 回読む。
    pub(crate) fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// `bytes` を全て書き、flush する（次のチャンクを待つ前に届く）。エラーは [`write_response`] と同じ。
    ///
    /// 書き始める前に期限を確かめ、過ぎていれば 1 バイトも書かずに `TimedOut` を返す。
    /// 書き終えた後には確かめない（送った分は取り消せず、続けるかは呼び出し側が生存期間で決める）。
    pub(crate) fn write(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> {
        let deadline = self.deadline;
        let resets = self.resets_on_progress;
        // 時刻は書き込み 1 回につきここで 1 回だけ読み、固定の上限もこの時刻から数える。
        let now = Instant::now();
        let expired = now >= deadline;
        let limit = match resets {
            true => deadline,
            false => stall_limit(now, Some(DEFAULT_WRITE_TIMEOUT), deadline),
        };
        let stall = resets.then_some(DEFAULT_WRITE_TIMEOUT);
        write_all_within(
            self.stream,
            self.sleep.as_mut(),
            bytes,
            move || expired,
            move || limit,
            stall,
        )
    }

    /// `fut` を待つ。期限か、待ち始めてから [`DEFAULT_WRITE_TIMEOUT`] に達したら `None`。
    ///
    /// `fut` が常に Ready だと `sleep` は poll されないため、待つ前に時刻も比べる。
    #[cfg(test)]
    pub(crate) async fn wait<F: Future>(&mut self, fut: F) -> Option<F::Output> {
        let now = Instant::now();
        if now >= self.deadline {
            return None;
        }
        let until = stall_limit(now, Some(DEFAULT_WRITE_TIMEOUT), self.deadline);
        let mut fut = std::pin::pin!(fut);
        std::future::poll_fn(|cx| {
            if let Poll::Ready(output) = fut.as_mut().poll(cx) {
                return Poll::Ready(Some(output));
            }
            poll_until(self.sleep.as_mut(), until, cx).map(|()| None)
        })
        .await
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> DeadlineWriter<'_, S> {
    /// `fut` を待つ。期限か、待ち始めてから [`DEFAULT_WRITE_TIMEOUT`] に達したら `None`。
    /// `fut` が Pending の間は相手の切断も見る。
    ///
    /// - `fut` が Ready なら読み取りは 1 回も poll しない
    /// - 読み取りエラー: すぐ `None`
    /// - EOF: 上限を [`PEER_CLOSED_GRACE`] に縮める（以後の待ちも同じ。[`PeerWatch`]）
    /// - バイトが届いた: `watch.buf` に残し、この応答の間は以後読まない
    pub(crate) async fn wait_watching_peer<F: Future>(
        &mut self,
        fut: F,
        watch: &mut PeerWatch<'_>,
    ) -> Option<F::Output> {
        let now = Instant::now();
        if now >= self.deadline {
            return None;
        }
        let mut until = stall_limit(now, Some(DEFAULT_WRITE_TIMEOUT), self.deadline);
        if watch.state == PeerState::Closed {
            until = until.min(now + PEER_CLOSED_GRACE);
        }
        let mut fut = std::pin::pin!(fut);
        let stream = &mut *self.stream;
        let mut sleep = self.sleep.as_mut();
        std::future::poll_fn(|cx| {
            if let Poll::Ready(output) = fut.as_mut().poll(cx) {
                return Poll::Ready(Some(output));
            }
            if watch.state == PeerState::Watching {
                if watch.buf.unread().is_empty() {
                    let mut read =
                        std::pin::pin!(wait_for_request_start(&mut *stream, &mut *watch.buf));
                    match read.as_mut().poll(cx) {
                        Poll::Ready(Ok(true)) => watch.state = PeerState::Sending,
                        Poll::Ready(Ok(false)) => {
                            watch.state = PeerState::Closed;
                            until = until.min(Instant::now() + PEER_CLOSED_GRACE);
                        }
                        Poll::Ready(Err(_)) => return Poll::Ready(None),
                        Poll::Pending => {}
                    }
                } else {
                    watch.state = PeerState::Sending;
                }
            }
            poll_until(sleep.as_mut(), until, cx).map(|()| None)
        })
        .await
    }
}

/// 1 つの応答の間、相手の読み取り側を見る状態。
///
/// 見るのは `buf` の未読が空の間だけ。読むのは 1 回に 1 チャンクで、届いたバイトは解釈せず `buf` に残し、
/// 応答の後で次の要求として読む。
pub(crate) struct PeerWatch<'a> {
    buf: &'a mut RecvBuffer,
    state: PeerState,
}

impl<'a> PeerWatch<'a> {
    pub(crate) fn new(buf: &'a mut RecvBuffer) -> Self {
        Self {
            buf,
            state: PeerState::Watching,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PeerState {
    /// 読み取りを見る。
    Watching,
    /// 次の要求のバイトが届いた。この応答の間は読まない（切断は見えない）。
    Sending,
    /// EOF を見た。再び読まない（EOF の後の読み取りは即座に返り続けるため）。
    Closed,
}

/// `since` から `stall` 進まなければ終える時刻。`deadline` より後にはしない。
fn stall_limit(since: Instant, stall: Option<Duration>, deadline: Instant) -> Instant {
    match stall.and_then(|stall| since.checked_add(stall)) {
        Some(limit) => limit.min(deadline),
        None => deadline,
    }
}

/// `until` に達したら Ready。呼び出し側は、待つ対象を先に poll し、Pending のときだけ呼ぶ。
///
/// 1 回の poll の中の順序は [`before_timer`][crate::server::before_timer] と同じだが、待つ前の扱いが違う。
/// [`DeadlineWriter`] は待つ前に期限を確かめ、過ぎていれば poll せずに終える。[`write_response`] とあちらは確かめない。
///
/// `sleep` に早い時刻が入っていればそのまま待ち、鳴ってから入れ直す。進むたびに `until` が延びても、
/// タイマーの入れ直しは鳴ったときだけで済む。
fn poll_until(mut sleep: Pin<&mut Sleep>, until: Instant, cx: &mut Context<'_>) -> Poll<()> {
    loop {
        if sleep.deadline() > until {
            sleep.as_mut().reset(until);
        }
        std::task::ready!(sleep.as_mut().poll(cx));
        if sleep.deadline() >= until {
            return Poll::Ready(());
        }
        sleep.as_mut().reset(until);
    }
}

/// [`write_response`] と [`DeadlineWriter::write`] の本体。`deadline_at` は書き終わらなかったときに 1 回だけ呼ぶ。
///
/// `expired` が真なら、書かずに `TimedOut` を返す。
///
/// `stall` が `Some` なら、最後に進んでから（初めは待ち始めてから）その時間 1 バイトも書けなければ終える。
///
/// `async fn` にすると引数を二重に持って接続 future が大きくなるため、`poll_fn` を直接返す。
fn write_all_within<S>(
    stream: &mut S,
    mut sleep: Pin<&mut Sleep>,
    mut rest: &[u8],
    expired: impl Fn() -> bool,
    deadline_at: impl Fn() -> Instant,
    stall: Option<Duration>,
) -> impl Future<Output = io::Result<()>>
where
    S: AsyncWrite + Unpin,
{
    let mut deadline: Option<Instant> = None;
    // 最後に進んだ時刻。待ちに入るまでは取らない（すぐ書き終われば時刻を読まない）。
    let mut progressed: Option<Instant> = None;
    std::future::poll_fn(move |cx| {
        if expired() {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        while !rest.is_empty() {
            match Pin::new(&mut *stream).poll_write(cx, rest) {
                Poll::Ready(Ok(0)) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Poll::Ready(Ok(n)) => {
                    rest = &rest[n..];
                    if rest.is_empty() {
                        // 待った後に書き終えたなら、flush の待ちはここから数える。
                        if progressed.is_some() && stall.is_some() {
                            progressed = Some(Instant::now());
                        }
                        break;
                    }
                    // 常に Ready の相手では `sleep` が poll されないため、ここでも比べる。
                    let deadline = *deadline.get_or_insert_with(&deadline_at);
                    let now = Instant::now();
                    if now >= deadline {
                        return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
                    }
                    progressed = Some(now);
                }
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Pending => break,
            }
        }
        if rest.is_empty()
            && let Poll::Ready(result) = Pin::new(&mut *stream).poll_flush(cx)
        {
            return Poll::Ready(result);
        }
        // 書き込みか flush が Pending。
        let deadline = *deadline.get_or_insert_with(&deadline_at);
        let since = *progressed.get_or_insert_with(Instant::now);
        let until = stall_limit(since, stall, deadline);
        poll_until(sleep.as_mut(), until, cx).map(|()| Err(io::ErrorKind::TimedOut.into()))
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
    use crate::streaming::StreamingResponse;
    use fandhe_backend_http::request::RequestHead;
    use fandhe_backend_http::response::Response;
    use std::cell::Cell;
    use std::pin::pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::io::ReadBuf;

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
        /// すぐ受け取って溜め、flush で渡す。
        Hold(Flush),
        /// 1 つ目の時間の後に受け取って溜め、flush は 2 つ目の時間の後に終わる。
        HoldLate(Duration, Duration),
    }

    /// 溜めた分の flush に対する振る舞い。
    #[derive(Clone, Copy)]
    enum Flush {
        Done,
        /// この時間の後に終わる。
        After(Duration),
        Never,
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
        held: Vec<u8>,
        timer: Option<Pin<Box<Sleep>>>,
        rec: Arc<Mutex<Record>>,
    }

    impl Peer {
        fn new(input: &[u8], accept: Accept) -> (Self, Arc<Mutex<Record>>) {
            let rec = Arc::new(Mutex::new(Record::default()));
            let peer = Self {
                input: input.to_vec(),
                accept,
                held: Vec::new(),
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
                Accept::Hold(_) => {
                    this.held.extend(buf);
                    return Poll::Ready(Ok(buf.len()));
                }
                Accept::HoldLate(after, flush) => {
                    let timer = this
                        .timer
                        .get_or_insert_with(|| Box::pin(tokio::time::sleep(after)));
                    std::task::ready!(timer.as_mut().poll(cx));
                    this.timer = None;
                    this.accept = Accept::Hold(Flush::After(flush));
                    this.held.extend(buf);
                    return Poll::Ready(Ok(buf.len()));
                }
            };
            let n = room.min(buf.len());
            this.rec.lock().unwrap().written.extend(&buf[..n]);
            Poll::Ready(Ok(n))
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            let this = &mut *self;
            if let Accept::Hold(flush) = this.accept {
                match flush {
                    Flush::Done => {}
                    Flush::After(after) => {
                        let timer = this
                            .timer
                            .get_or_insert_with(|| Box::pin(tokio::time::sleep(after)));
                        std::task::ready!(timer.as_mut().poll(cx));
                        this.timer = None;
                    }
                    Flush::Never => return Poll::Pending,
                    Flush::Error => return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
                }
                this.rec.lock().unwrap().written.append(&mut this.held);
            }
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
        write_stalling(len, accept, total, stale, None).await
    }

    /// [`write`] に、進まない時間の上限 `stall` を付けたもの。
    async fn write_stalling(
        len: usize,
        accept: Accept,
        total: Duration,
        stale: Duration,
        stall: Option<Duration>,
    ) -> Outcome {
        let (mut peer, rec) = Peer::new(b"", accept);
        let started = Instant::now();
        let mut sleep = pin!(tokio::time::sleep_until(started + stale));
        let budgets = Cell::new(0);
        let bytes = vec![b'x'; len];
        let deadline_at = || {
            budgets.set(budgets.get() + 1);
            deadline_after(total)
        };
        let fut = write_all_within(
            &mut peer,
            sleep.as_mut(),
            &bytes,
            || false,
            deadline_at,
            stall,
        );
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
    async fn stalled_write_ends_at_the_deadline() {
        for stale in [Duration::ZERO, 7 * SEC, 5_000 * SEC] {
            for accepted in [0, 40] {
                let o = write(100, Accept::UpTo(accepted), 300 * SEC, stale).await;
                assert_eq!(o.result, Err(io::ErrorKind::TimedOut));
                assert_eq!(o.written, accepted);
                assert_ended_at(o.elapsed, 300 * SEC);
            }
        }
    }

    /// 1 バイトも書けない時間が長くても、期限の前に再開すれば最後まで書く。
    #[tokio::test(start_paused = true)]
    async fn write_resumed_before_the_deadline_completes() {
        for (pause, pieces) in [(31, 1), (299, 1), (31, 9), (149, 2)] {
            let accept = Accept::Every(SEC * pause, 100);
            let o = write(100 * pieces as usize, accept, 300 * SEC, 7 * SEC).await;
            assert_eq!((o.result, o.budgets), (Ok(()), 1), "{pause} 秒ごと");
            assert_ended_at(o.elapsed, SEC * pause * pieces);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn progress_moves_neither_the_deadline_nor_the_timer() {
        let o = write(10, Accept::Once(12 * SEC), 300 * SEC, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Err(io::ErrorKind::TimedOut), 1));
        assert_ended_at(o.elapsed, 300 * SEC);
        assert_eq!((o.budgets, o.sleep_moved_to), (1, Some(300 * SEC)));
    }

    #[tokio::test(start_paused = true)]
    async fn total_limit_ends_a_write_that_keeps_progressing() {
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

    /// flush も書き込みと同じ期限の中で行い、すぐ終われば時刻もタイマーも使わない。
    #[tokio::test(start_paused = true)]
    async fn flush_shares_the_deadline_of_the_write() {
        let total = 300 * SEC;
        let o = write(100, Accept::Hold(Flush::Done), total, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Ok(()), 100));
        assert_eq!((o.budgets, o.sleep_moved_to), (0, None));

        let o = write(100, Accept::Hold(Flush::After(299 * SEC)), total, 7 * SEC).await;
        assert_eq!((o.result, o.written, o.budgets), (Ok(()), 100, 1));

        let o = write(100, Accept::Hold(Flush::Never), total, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Err(io::ErrorKind::TimedOut), 0));
        assert_ended_at(o.elapsed, total);
        assert_eq!(o.budgets, 1);

        let o = write(100, Accept::Hold(Flush::Error), total, 7 * SEC).await;
        assert_eq!((o.result, o.written), (Err(io::ErrorKind::BrokenPipe), 0));
        assert_eq!(o.elapsed, Duration::ZERO);
    }

    /// 設定を有効にしたときの動作。進まない時間が 30 秒に達したら、全体の期限の前でも終える。少しでも書けたら数え直す。
    #[tokio::test(start_paused = true)]
    async fn stalled_write_ends_after_the_stall_limit() {
        let stall = Some(30 * SEC);
        let total = 300 * SEC;
        const CUT: Result<(), io::ErrorKind> = Err(io::ErrorKind::TimedOut);
        let cases = [
            // (相手, 書く量, 結果, 書けた量, 終わる時刻)
            (Accept::UpTo(0), 100, CUT, 0, 30),
            (Accept::UpTo(40), 100, CUT, 40, 30),
            (Accept::Once(12 * SEC), 10, CUT, 1, 42),
            (Accept::Every(29 * SEC, 1), 5, Ok(()), 5, 145),
            (Accept::Every(31 * SEC, 1), 5, CUT, 0, 30),
            (Accept::Hold(Flush::After(29 * SEC)), 5, Ok(()), 5, 29),
            (Accept::Hold(Flush::Never), 5, CUT, 0, 30),
            // flush の待ちは、書き終えた時から数える。
            (Accept::HoldLate(20 * SEC, 20 * SEC), 5, Ok(()), 5, 40),
            (Accept::HoldLate(20 * SEC, 31 * SEC), 5, CUT, 0, 50),
        ];
        for (i, (accept, len, result, written, end)) in cases.into_iter().enumerate() {
            for stale in [Duration::ZERO, 7 * SEC, 5_000 * SEC] {
                let o = write_stalling(len, accept, total, stale, stall).await;
                assert_eq!((o.result, o.written), (result, written), "{i}");
                assert_ended_at(o.elapsed, SEC * end);
                assert_eq!(o.budgets, 1, "{i}");
            }
        }
        // 全体の期限が先に来れば、そこで終える。
        let o = write_stalling(100, Accept::UpTo(0), 20 * SEC, 7 * SEC, stall).await;
        assert_eq!(o.result, Err(io::ErrorKind::TimedOut));
        assert_ended_at(o.elapsed, 20 * SEC);
        // すぐ書き終われば、時刻もタイマーも使わない。
        let o = write_stalling(100, Accept::UpTo(100), total, 7 * SEC, stall).await;
        assert_eq!((o.result, o.budgets, o.sleep_moved_to), (Ok(()), 0, None));
    }

    /// 既定では書き込み 1 回を開始から 30 秒で打ち切る。有効にすると、進む限り全体の期限まで続ける。
    #[tokio::test(start_paused = true)]
    async fn write_limit_depends_on_the_setting() {
        for (resets, result, end) in [
            (false, Err(io::ErrorKind::TimedOut), 30 * SEC),
            (true, Ok(()), 100 * SEC),
        ] {
            let (mut peer, rec) = Peer::new(b"", Accept::Every(SEC, 1));
            let mut sleep = pin!(tokio::time::sleep(5_000 * SEC));
            let started = Instant::now();
            let now = std::time::Instant::now();
            let mut out = DeadlineWriter::new(&mut peer, sleep.as_mut(), now, 300 * SEC, resets);
            let written = out.write(&[b'x'; 100]).await.map_err(|e| e.kind());
            assert_eq!(written, result, "resets={resets}");
            assert_ended_at(started.elapsed(), end);
            let sent = rec.lock().unwrap().written.len();
            assert!(if resets { sent == 100 } else { sent < 31 }, "{sent}");
        }
    }

    /// 書き込みのたびに、書き始める前に全体の期限を確かめる。相手がすぐ受け取る場合でも、
    /// 受け取ったチャンクや終端を、期限を過ぎてから書こうとすれば 1 バイトも書かずに `TimedOut` を返す。
    /// どちらの設定でも同じ。
    #[tokio::test(start_paused = true)]
    async fn write_checks_the_deadline_before_writing() {
        let lifetime = 10 * SEC;
        // (書くまでに過ぎる時間, 書けるか)。期限は実時間の分だけ早まるため、手前は 100 ミリ秒空ける。
        let cases = [
            (lifetime - Duration::from_millis(100), true),
            (lifetime, false),
            (lifetime + 5 * SEC, false),
        ];
        for resets in [false, true] {
            // チャンクと終端（どちらも書き込み 1 回）。
            for bytes in [&b"1\r\nx\r\n"[..], &b"0\r\n\r\n"[..]] {
                for (after, sent) in cases {
                    let (mut peer, rec) = Peer::new(b"", Accept::Always(usize::MAX));
                    let mut sleep = pin!(tokio::time::sleep(5_000 * SEC));
                    let now = std::time::Instant::now();
                    let mut out =
                        DeadlineWriter::new(&mut peer, sleep.as_mut(), now, lifetime, resets);
                    assert!(out.write(b"HEAD").await.is_ok());
                    let chunk = out.wait(std::future::ready(bytes)).await.unwrap();
                    // チャンクを受け取ってから書くまでの処理にかかった時間。
                    tokio::time::advance(after).await;
                    let started = Instant::now();
                    let got = out.write(chunk).await.map_err(|e| e.kind());
                    let want = if sent {
                        Ok(())
                    } else {
                        Err(io::ErrorKind::TimedOut)
                    };
                    assert_eq!(got, want, "resets={resets} {after:?}");
                    assert_eq!(started.elapsed(), Duration::ZERO);
                    let written = rec.lock().unwrap().written.clone();
                    let want = [&b"HEAD"[..], if sent { bytes } else { b"" }].concat();
                    assert_eq!(written, want, "resets={resets} {after:?}");
                }
            }
        }
    }

    /// 1 回の待ちは、30 秒と全体の期限までの残りの短い方で終える。どちらの設定でも同じ。
    #[tokio::test(start_paused = true)]
    async fn wait_ends_after_the_stall_limit_or_the_deadline() {
        for (lifetime, end) in [(300 * SEC, 30 * SEC), (20 * SEC, 20 * SEC)] {
            let (mut peer, _) = Peer::new(b"", Accept::UpTo(usize::MAX));
            let mut sleep = pin!(tokio::time::sleep(5_000 * SEC));
            let started = Instant::now();
            let mut out = DeadlineWriter::new(
                &mut peer,
                sleep.as_mut(),
                std::time::Instant::now(),
                lifetime,
                false,
            );
            assert!(out.wait(std::future::pending::<()>()).await.is_none());
            assert_ended_at(started.elapsed(), end);
        }
    }

    // --- 接続の処理の中での上限 ---

    /// ハンドラ・ゲート・Upgrade・Middleware を 1 つで兼ねる。`Arc` で数えた値を共有する。
    #[derive(Clone, Default)]
    struct App {
        body: usize,
        /// 実時間でハンドラを止める長さ。
        block: Duration,
        /// `Some` ならストリーミングで応答する。(ステータス, 本文の作り方)
        streaming: Option<(u16, Produce)>,
        /// [`Server::streaming_write_resets_on_progress`] に渡す値。
        resets: bool,
        handled: Arc<AtomicUsize>,
        responded: Arc<AtomicUsize>,
    }

    /// ストリーミング応答の本文の作り方。
    #[derive(Clone, Copy, Debug)]
    enum Produce {
        /// この時間の後に、`body` バイトを 1 チャンクで送って終える。
        Once(Duration),
        /// 何も送らず、終えもしない。
        Never,
        /// 間隔ごとに 1 バイトを送り続ける。
        Every(Duration),
        /// 待たずに送り続ける。
        Always,
        /// 時計をこれだけ進め、同じ poll の中で（真なら `body` バイトのチャンクを送ってから）終える。
        /// 接続側は、期限を過ぎた時点でチャンクや終端を受け取る。
        Late(Duration, bool),
    }

    impl Handler for App {
        fn handle(&self, _: &RequestHead, _: &[u8]) -> fandhe_backend_routes::HandlerFuture {
            self.handled.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.block);
            Box::pin(std::future::ready(
                Response::new(200, vec![b'x'; self.body]).with_content_type("text/plain"),
            ))
        }

        fn handle_streaming(&self, _: &RequestHead, _: &[u8]) -> Option<StreamingResponse> {
            let (status, produce) = self.streaming?;
            self.handled.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.block);
            let (response, writer) = StreamingResponse::channel(status, Some("text/plain"), 4);
            let body = self.body;
            tokio::spawn(async move {
                match produce {
                    Produce::Once(after) => {
                        tokio::time::sleep(after).await;
                        let _ = writer.send(vec![b'x'; body]).await;
                        let _ = writer.finish().await;
                    }
                    Produce::Never => {
                        std::future::pending::<()>().await;
                        drop(writer);
                    }
                    Produce::Every(every) => {
                        while writer.send(b"x".to_vec()).await.is_ok() {
                            tokio::time::sleep(every).await;
                        }
                    }
                    Produce::Always => while writer.send(b"x".to_vec()).await.is_ok() {},
                    Produce::Late(after, chunk) => {
                        // 接続側がヘッドを書いて次のチャンクを待つまで待つ。
                        tokio::time::sleep(Duration::from_millis(1)).await;
                        // `advance` は時計を進めてから譲るため、初めの poll だけで止める。
                        let mut advance = pin!(tokio::time::advance(after));
                        std::future::poll_fn(|cx| {
                            let _ = advance.as_mut().poll(cx);
                            Poll::Ready(())
                        })
                        .await;
                        if chunk {
                            let _ = writer.send(vec![b'x'; body]).await;
                        }
                        let _ = writer.finish().await;
                    }
                }
            });
            Some(response)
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
                response: Response::new(403, vec![b'x'; self.body]).with_content_type("text/plain"),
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
            .max_connection_lifetime(lifetime)
            .streaming_write_resets_on_progress(app.resets);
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
        ("200", b"GET / HTTP/1.1\r\nHost: h\r\n\r\n", false),
        ("400", b"BROKEN\r\n\r\n", false),
        ("403", b"GET /deny HTTP/1.1\r\nHost: h\r\n\r\n", false),
        ("501", b"GET /upgrade HTTP/1.1\r\nHost: h\r\n\r\n", false),
        ("503", b"GET /upgrade HTTP/1.1\r\nHost: h\r\n\r\n", true),
    ];

    /// 生存期間は実時間で測られるため、仮想時間の期限はその分だけ早まりうる。
    #[tokio::test(start_paused = true)]
    async fn every_response_is_closed_at_the_end_of_the_lifetime() {
        let lifetime = 60 * SEC;
        for (status, input, stopping) in SITES {
            for accept in [Accept::UpTo(12), Accept::Every(7 * SEC, 1)] {
                let app = App::default();
                let got = serve(&app, lifetime, stopping, input, accept).await;
                assert!(
                    got.elapsed > 45 * SEC && got.elapsed <= lifetime + Duration::from_millis(2),
                    "{status}: {:?}",
                    got.elapsed
                );
                let start = format!("HTTP/1.1 {status}");
                assert!(start.starts_with(&got.text), "{status}: {}", got.text);
                assert!(!got.shutdown, "{status}: 読み捨てに進んだ");
                assert_eq!(app.responded.load(Ordering::SeqCst), 0, "{status}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn every_response_is_flushed_within_the_lifetime() {
        let lifetime = 60 * SEC;
        for (status, input, stopping) in SITES {
            let app = App::default();
            let accept = Accept::Hold(Flush::Done);
            let got = serve(&app, lifetime, stopping, input, accept).await;
            let start = format!("HTTP/1.1 {status} ");
            assert!(got.text.starts_with(&start), "{status}: {}", got.text);
            assert!(got.text.ends_with("\r\n\r\n"), "{status}: {}", got.text);

            let app = App::default();
            let accept = Accept::Hold(Flush::Never);
            let got = serve(&app, lifetime, stopping, input, accept).await;
            assert!(
                got.elapsed > 45 * SEC && got.elapsed <= lifetime + Duration::from_millis(2),
                "{status}: {:?}",
                got.elapsed
            );
            assert!(!got.shutdown, "{status}: 読み捨てに進んだ");
            assert_eq!(app.responded.load(Ordering::SeqCst), 0, "{status}");
        }
    }

    /// 期限は応答ごとではなく、接続の開始から数える。
    #[tokio::test(start_paused = true)]
    async fn time_spent_before_the_write_shortens_the_deadline() {
        let app = App {
            block: SEC,
            ..App::default()
        };
        let got = serve(&app, 60 * SEC, false, SITES[0].1, Accept::UpTo(12)).await;
        // ハンドラの 1 秒は実時間なので、仮想時間の経過には入らない。
        assert!(
            got.elapsed > 45 * SEC && got.elapsed <= 59 * SEC + Duration::from_millis(2),
            "{:?}",
            got.elapsed
        );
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
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains("\r\nContent-Type: text/plain\r\n"), "{head}");
        assert!(head.contains("\r\nContent-Length: 10000\r\n"), "{head}");
        assert!(head.contains("\r\nConnection: close"), "{head}");
        assert_eq!(body, "x".repeat(app.body));
        assert_eq!(app.responded.load(Ordering::SeqCst), 1);
    }

    /// 猶予が 1 応答分で終わること。送信中に生存期間を過ぎたら、受信済みの次の要求も処理しない。
    #[tokio::test(start_paused = true)]
    async fn next_request_is_not_served_after_the_lifetime_passed_during_a_write() {
        let lifetime = SEC;
        for (target, status) in [("/", "200 OK"), ("/deny", "403 Forbidden")] {
            let app = App {
                body: 5,
                ..App::default()
            };
            let input = format!("GET {target} HTTP/1.1\r\nHost: h\r\n\r\n").repeat(2);
            let block = Accept::Block(lifetime + Duration::from_millis(50));
            let got = serve(&app, lifetime, false, input.as_bytes(), block).await;
            let (head, body) = got.text.split_once("\r\n\r\n").unwrap();
            assert!(
                head.starts_with(&format!("HTTP/1.1 {status}\r\n")),
                "{head}"
            );
            assert!(head.contains("\r\nContent-Type: text/plain\r\n"), "{head}");
            assert!(head.contains("\r\nContent-Length: 5"), "{head}");
            assert!(!head.contains("Connection: close"), "{head}");
            // 2 つ目の応答が続けば、本文がここで食い違う。
            assert_eq!(body, "xxxxx", "{target}");
            assert_eq!(app.handled.load(Ordering::SeqCst), 1, "{target}");
            assert_eq!(got.elapsed, Duration::ZERO, "{target}");
        }
    }

    // --- ストリーミング応答の期限 ---

    #[tokio::test(start_paused = true)]
    async fn wait_checks_the_deadline_even_if_always_ready() {
        let (mut peer, _) = Peer::new(b"", Accept::UpTo(usize::MAX));
        let mut sleep = pin!(tokio::time::sleep(SEC));
        let mut out = DeadlineWriter::new(
            &mut peer,
            sleep.as_mut(),
            std::time::Instant::now(),
            SEC,
            false,
        );
        assert!(out.wait(std::future::ready(())).await.is_some());
        tokio::time::advance(2 * SEC).await;
        assert!(out.wait(std::future::ready(())).await.is_none());
    }

    const VERSIONS: [&str; 2] = ["1.0", "1.1"];

    fn close_request(version: &str) -> Vec<u8> {
        format!("GET / HTTP/{version}\r\nHost: h\r\nConnection: close\r\n\r\n").into_bytes()
    }

    /// `x` が `len` 個の 1 チャンクを、最後まで送ったときの本文。
    fn streamed_body(version: &str, len: usize) -> String {
        let data = "x".repeat(len);
        match version {
            "1.0" => data,
            _ => format!("{len:X}\r\n{data}\r\n0\r\n\r\n"),
        }
    }

    fn assert_streamed(got: &Served, version: &str, len: usize) {
        let (head, body) = got.text.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains("\r\nContent-Type: text/plain"), "{head}");
        assert!(head.contains("\r\nConnection: close"), "{head}");
        let chunked = head.contains("\r\nTransfer-Encoding: chunked");
        assert_eq!(chunked, version == "1.1", "{head}");
        assert!(
            body.eq_ignore_ascii_case(&streamed_body(version, len)),
            "HTTP/{version}: 本文が違う（{} バイト）",
            body.len()
        );
    }

    /// 生存期間を過ぎてから始まったストリーミング応答は、ヘッドも送らずに閉じる（猶予を付けない）。次の要求も処理しない。
    #[tokio::test(start_paused = true)]
    async fn streaming_response_after_the_lifetime_is_not_sent() {
        let lifetime = Duration::from_millis(500);
        for version in VERSIONS {
            // 200（本文あり）・100（空の 500 に置き換える）・205（本文なし）
            for (status, produce) in [
                (200, Produce::Once(Duration::ZERO)),
                (100, Produce::Never),
                (205, Produce::Never),
            ] {
                let app = App {
                    body: 10,
                    block: lifetime + Duration::from_millis(50),
                    streaming: Some((status, produce)),
                    ..App::default()
                };
                let input = format!("GET / HTTP/{version}\r\nHost: h\r\n\r\n").repeat(2);
                let all = Accept::UpTo(usize::MAX);
                let got = serve(&app, lifetime, false, input.as_bytes(), all).await;
                assert_eq!(got.text, "", "HTTP/{version} {status}");
                assert_eq!(got.elapsed, Duration::ZERO, "HTTP/{version} {status}");
                assert_eq!(app.handled.load(Ordering::SeqCst), 1);
                assert_eq!(app.responded.load(Ordering::SeqCst), 0);
            }
        }
    }

    /// 期限を過ぎてから受け取ったチャンクと終端は、相手がすぐ受け取る場合でも送らずに閉じる。
    #[tokio::test(start_paused = true)]
    async fn chunk_or_end_received_after_the_deadline_is_not_sent() {
        let lifetime = 10 * SEC;
        for version in VERSIONS {
            for chunk in [true, false] {
                for resets in [false, true] {
                    let app = App {
                        body: 10,
                        streaming: Some((200, Produce::Late(lifetime, chunk))),
                        resets,
                        ..App::default()
                    };
                    let all = Accept::UpTo(usize::MAX);
                    let got = serve(&app, lifetime, false, &close_request(version), all).await;
                    let case = format!("HTTP/{version} chunk={chunk} resets={resets}");
                    let (head, body) = got.text.split_once("\r\n\r\n").expect(&case);
                    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{case}: {head}");
                    assert_eq!(body, "", "{case}");
                    assert_eq!(app.responded.load(Ordering::SeqCst), 0, "{case}");
                }
            }
        }
    }

    /// 生存期間の終わり近くに始まったストリーミング応答は、残り生存期間の時点で閉じる。
    /// 猶予（`min(30 秒, max_connection_lifetime)`）は付けない。
    #[tokio::test(start_paused = true)]
    async fn streaming_response_near_the_end_of_the_lifetime_ends_with_it() {
        let lifetime = SEC;
        // ハンドラは実時間で 600 ミリ秒止まるため、残りは 400 ミリ秒以下。猶予があれば 1 秒まで続く。
        let block = Duration::from_millis(600);
        for version in VERSIONS {
            for (produce, accept) in [
                (Produce::Never, Accept::UpTo(usize::MAX)),
                (Produce::Always, Accept::UpTo(12)),
            ] {
                let app = App {
                    block,
                    streaming: Some((200, produce)),
                    ..App::default()
                };
                let got = serve(&app, lifetime, false, &close_request(version), accept).await;
                assert!(
                    got.elapsed > Duration::ZERO
                        && got.elapsed <= lifetime - block + Duration::from_millis(2),
                    "HTTP/{version} {produce:?}: {:?}",
                    got.elapsed
                );
                assert_cut(&app, &got, version);
            }
        }
    }

    /// 30 秒以内にチャンクを送る生産側と、すぐ受け取る相手は、30 秒を超えても続ける。どちらの設定でも同じ。
    #[tokio::test(start_paused = true)]
    async fn streaming_response_with_timely_chunks_continues_past_30_seconds() {
        for version in VERSIONS {
            for resets in [false, true] {
                let app = App {
                    body: 45_000,
                    streaming: Some((200, Produce::Every(29 * SEC))),
                    resets,
                    ..App::default()
                };
                let got = serve(
                    &app,
                    300 * SEC,
                    false,
                    &close_request(version),
                    Accept::Always(1 << 20),
                )
                .await;
                // Every は終えないため、全体の期限で切れる。そこまで 29 秒ごとのチャンクを送り続けたことを見る。
                assert!(got.elapsed > 250 * SEC, "HTTP/{version}: {:?}", got.elapsed);
                let (_, body) = got.text.split_once("\r\n\r\n").unwrap();
                assert!(body.matches('x').count() >= 9, "HTTP/{version}: {body:?}");
            }
        }
    }

    /// 少しずつ受け取る相手への大きな 1 チャンク。既定では書き込みの開始から 30 秒で閉じ、
    /// 設定を有効にすると 30 秒を超えても送り切る。
    #[tokio::test(start_paused = true)]
    async fn large_chunk_to_a_slow_peer_depends_on_the_setting() {
        for version in VERSIONS {
            for accept in [Accept::Every(SEC, 1_000), Accept::Every(29 * SEC, 20_000)] {
                let app = App {
                    body: 45_000,
                    streaming: Some((200, Produce::Once(Duration::ZERO))),
                    ..App::default()
                };
                let got = serve(&app, 300 * SEC, false, &close_request(version), accept).await;
                // ヘッドの書き込みで最初の間隔だけ待つため、チャンクの書き込みはその後に始まる。
                let head = match accept {
                    Accept::Every(every, _) => every,
                    _ => unreachable!(),
                };
                assert_ended_at(got.elapsed, head + 30 * SEC);
                assert_cut(&app, &got, version);

                let app = App {
                    resets: true,
                    ..app
                };
                app.responded.store(0, Ordering::SeqCst);
                let got = serve(&app, 300 * SEC, false, &close_request(version), accept).await;
                assert_streamed(&got, version, app.body);
                assert!(got.elapsed > 40 * SEC, "{:?}", got.elapsed);
                assert_eq!(app.responded.load(Ordering::SeqCst), 1);
            }
        }
    }

    /// 29 秒後にチャンクを送る生産側は、どちらの設定でも最後まで送る。
    #[tokio::test(start_paused = true)]
    async fn chunk_sent_within_30_seconds_completes() {
        for version in VERSIONS {
            for resets in [false, true] {
                let app = App {
                    body: 45_000,
                    streaming: Some((200, Produce::Once(29 * SEC))),
                    resets,
                    ..App::default()
                };
                let accept = Accept::UpTo(usize::MAX);
                let got = serve(&app, 300 * SEC, false, &close_request(version), accept).await;
                assert_streamed(&got, version, app.body);
                assert_ended_at(got.elapsed, 29 * SEC);
                assert_eq!(app.responded.load(Ordering::SeqCst), 1);
            }
        }
    }

    /// 応答を最後まで送れないまま期限が来たら、終端を送らずに閉じる。
    fn assert_cut(app: &App, got: &Served, version: &str) {
        assert!("HTTP/1.1 200 OK".starts_with(&got.text[..got.text.len().min(15)]));
        assert!(!got.text.ends_with("0\r\n\r\n"), "HTTP/{version}");
        assert_eq!(app.responded.load(Ordering::SeqCst), 0, "HTTP/{version}");
    }

    /// 30 秒進まなければ 30 秒で、進み続けても全体の期限で閉じる。チャンクが届いても全体の期限は延びない。
    /// どの場面も書き込み 1 回は 30 秒以内に終わるため、どちらの設定でも同じ。
    #[tokio::test(start_paused = true)]
    async fn unfinished_streaming_response_ends_at_the_first_limit() {
        let all = Accept::UpTo(usize::MAX);
        let cases = [
            // (生存期間, 生産側, 相手, 閉じる時刻)
            (60, Produce::Never, all, 30),
            (60, Produce::Once(31 * SEC), all, 30),
            (60, Produce::Always, Accept::UpTo(12), 30),
            (60, Produce::Always, Accept::Every(31 * SEC, 1_000), 30),
            (60, Produce::Always, Accept::Hold(Flush::Never), 30),
            (60, Produce::Every(7 * SEC), all, 60),
            (
                60,
                Produce::Every(7 * SEC),
                Accept::Every(5 * SEC, 1_000),
                60,
            ),
            (60, Produce::Always, Accept::Every(SEC, 100), 60),
            (60, Produce::Always, Accept::Hold(Flush::After(7 * SEC)), 60),
            // 全体の期限が 30 秒より先に来る。
            (20, Produce::Never, all, 20),
            (20, Produce::Always, Accept::UpTo(12), 20),
        ];
        for (version, resets) in VERSIONS.into_iter().flat_map(|v| [(v, false), (v, true)]) {
            for (lifetime, produce, accept, end) in cases {
                let app = App {
                    streaming: Some((200, produce)),
                    resets,
                    ..App::default()
                };
                let input = close_request(version);
                let got = serve(&app, SEC * lifetime, false, &input, accept).await;
                // 生存期間は実時間で測られるため、全体の期限はその分だけ早まりうる。
                let end = SEC * end;
                let early = if end == SEC * lifetime {
                    15 * SEC
                } else {
                    Duration::ZERO
                };
                assert!(
                    got.elapsed >= end - early && got.elapsed <= end + Duration::from_millis(2),
                    "HTTP/{version} {produce:?}: {:?}",
                    got.elapsed
                );
                assert_cut(&app, &got, version);
            }
        }
    }

    /// 実時間。送る側も受け取る側も待たないときも、期限で止まる。
    #[tokio::test]
    async fn streaming_response_that_never_waits_ends_at_the_deadline() {
        for version in VERSIONS {
            let app = App {
                streaming: Some((200, Produce::Always)),
                ..App::default()
            };
            let lifetime = Duration::from_millis(100);
            let all = Accept::UpTo(usize::MAX);
            let input = close_request(version);
            let serving = serve(&app, lifetime, false, &input, all);
            let got = tokio::time::timeout(20 * SEC, serving).await.unwrap();
            assert!(got.elapsed >= lifetime / 2, "{:?}", got.elapsed);
            assert_cut(&app, &got, version);
        }
    }

    /// 読み取りの台本。
    enum Read {
        Pending,
        Eof,
        Error,
        Data(&'static [u8]),
    }

    /// 読みは台本どおり、書きは全て受け取る。
    struct Scripted {
        read: Read,
        reads: Arc<AtomicUsize>,
    }

    impl AsyncRead for Scripted {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            match std::mem::replace(&mut self.read, Read::Pending) {
                Read::Pending => Poll::Pending,
                Read::Eof => {
                    self.read = Read::Eof;
                    Poll::Ready(Ok(()))
                }
                Read::Error => Poll::Ready(Err(io::ErrorKind::ConnectionReset.into())),
                Read::Data(bytes) => {
                    buf.put_slice(bytes);
                    Poll::Ready(Ok(()))
                }
            }
        }
    }

    impl AsyncWrite for Scripted {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// `fut` を相手の台本つきで待つ。(結果, 経過時間, 読み取りの回数, 残った未読)
    async fn watch_once<F: Future>(
        read: Read,
        fut: F,
    ) -> (Option<F::Output>, Duration, usize, Vec<u8>) {
        let reads = Arc::new(AtomicUsize::new(0));
        let mut peer = Scripted {
            read,
            reads: Arc::clone(&reads),
        };
        let mut sleep = pin!(tokio::time::sleep(5_000 * SEC));
        let now = std::time::Instant::now();
        let mut out = DeadlineWriter::new(&mut peer, sleep.as_mut(), now, 300 * SEC, false);
        let mut buf = RecvBuffer::new();
        let mut watch = PeerWatch::new(&mut buf);
        let started = Instant::now();
        let got = out.wait_watching_peer(fut, &mut watch).await;
        let elapsed = started.elapsed();
        (
            got,
            elapsed,
            reads.load(Ordering::SeqCst),
            buf.unread().to_vec(),
        )
    }

    /// 待つものがすぐ Ready なら、読み取りには触れない。
    #[tokio::test(start_paused = true)]
    async fn watching_never_reads_while_the_wait_is_ready() {
        let (got, elapsed, reads, _) = watch_once(Read::Eof, std::future::ready(7)).await;
        assert_eq!(got, Some(7));
        assert_eq!(elapsed, Duration::ZERO);
        assert_eq!(reads, 0);
    }

    /// EOF の後は待ちの上限が猶予に縮む。読み取りは 1 回だけ。猶予の中に来れば続ける。
    #[tokio::test(start_paused = true)]
    async fn eof_shortens_the_wait_to_the_grace() {
        let (got, elapsed, reads, _) = watch_once(Read::Eof, std::future::pending::<()>()).await;
        assert_eq!(got, None);
        assert_eq!(elapsed, PEER_CLOSED_GRACE);
        assert_eq!(reads, 1);

        let late = async {
            tokio::time::sleep(PEER_CLOSED_GRACE / 2).await;
            9
        };
        let (got, elapsed, reads, _) = watch_once(Read::Eof, late).await;
        assert_eq!(got, Some(9));
        assert_eq!(elapsed, PEER_CLOSED_GRACE / 2);
        assert_eq!(reads, 1);
    }

    /// 読み取りエラーは待たずに打ち切る。
    #[tokio::test(start_paused = true)]
    async fn read_error_ends_the_wait_at_once() {
        let (got, elapsed, _, _) = watch_once(Read::Error, std::future::pending::<()>()).await;
        assert_eq!(got, None);
        assert_eq!(elapsed, Duration::ZERO);
    }

    /// 次の要求のバイトは `buf` に残し、以後は読まず、待ちの上限は変えない。
    #[tokio::test(start_paused = true)]
    async fn arriving_bytes_stay_in_the_buffer_and_stop_the_watch() {
        let slow = async {
            tokio::time::sleep(5 * SEC).await;
            1
        };
        let (got, elapsed, reads, unread) = watch_once(Read::Data(b"GET"), slow).await;
        assert_eq!(got, Some(1));
        assert_eq!(elapsed, 5 * SEC);
        assert_eq!(reads, 1);
        assert_eq!(unread, b"GET");

        let (got, elapsed, _, _) = watch_once(Read::Pending, std::future::pending::<()>()).await;
        assert_eq!(got, None);
        assert_eq!(elapsed, DEFAULT_WRITE_TIMEOUT);
    }
}

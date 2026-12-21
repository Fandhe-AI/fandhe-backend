//! 本文の読み取りで「1 バイト以上届いたか」を接続ループへ伝える `AsyncRead` の薄い包み。
//!
//! 無進捗の期限（`Server::read_timeout`）を取り直す判断にだけ使う。読んだ内容は触らない。

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

/// 1 バイト以上読めたら `progressed` を立てる。
pub(crate) struct ProgressReader<'a, S> {
    inner: &'a mut S,
    progressed: &'a AtomicBool,
}

impl<'a, S> ProgressReader<'a, S> {
    pub(crate) fn new(inner: &'a mut S, progressed: &'a AtomicBool) -> Self {
        Self { inner, progressed }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for ProgressReader<'_, S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut *self.inner).poll_read(cx, buf);
        if matches!(poll, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.progressed.store(true, Ordering::Relaxed);
        }
        poll
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn sets_flag_only_when_bytes_arrive() {
        let flag = AtomicBool::new(false);
        let mut src: &[u8] = b"ab";
        let mut r = ProgressReader::new(&mut src, &flag);
        let mut out = [0u8; 4];
        assert_eq!(r.read(&mut out).await.unwrap(), 2);
        assert!(flag.swap(false, Ordering::Relaxed));
        assert_eq!(r.read(&mut out).await.unwrap(), 0);
        assert!(!flag.load(Ordering::Relaxed));
    }
}

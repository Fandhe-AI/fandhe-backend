//! tokio multi-thread 版の固定応答サーバ（fandhe と同じ土台。fandhe との差 = フレームワーク税の上限）。
//!
//! 1 か所で accept し、接続ごとに `tokio::spawn`（fandhe と同じ構造）。read 1 回 + `write_all`
//! 1 回、`TCP_NODELAY` 有効。ワーカ数は `--workers N` / `PROBE_WORKERS`。
#![forbid(unsafe_code)]

use std::process::ExitCode;

use bytes::BufMut;
use probe_null::{READ_BUF, RESPONSE, bind_addr, read_room, request_len_checked, workers};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn serve(mut stream: TcpStream) {
    let mut buf: Vec<u8> = Vec::with_capacity(READ_BUF);
    loop {
        // 読める量は空き容量ではなく「MAX_HEAD - 未処理バイト」で絞る（0 なら上限超過で閉じる）。
        let len = buf.len();
        let Some(room) = read_room(len) else {
            return;
        };
        if buf.capacity() - len < room.min(1024) {
            buf.reserve(READ_BUF);
        }
        match stream.read_buf(&mut (&mut buf).limit(room)).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        loop {
            let n = match request_len_checked(&buf) {
                Ok(Some(n)) => n,
                Ok(None) => break,
                Err(_) => return,
            };
            buf.drain(..n);
            if stream.write_all(RESPONSE).await.is_err() {
                return;
            }
        }
    }
}

fn main() -> ExitCode {
    let n = match workers() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("エラー: {e}");
            return ExitCode::FAILURE;
        }
    };
    let addr = bind_addr();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(n)
        .enable_io()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("エラー: ランタイムを構築できません: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result: std::io::Result<()> = rt.block_on(async move {
        let listener = TcpListener::bind(&addr).await?;
        loop {
            let (stream, _) = listener.accept().await?;
            let _ = stream.set_nodelay(true);
            tokio::spawn(serve(stream));
        }
    });
    if let Err(e) = result {
        eprintln!("エラー: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdStream;
    use std::time::Duration;

    use probe_null::MAX_HEAD;

    use super::*;

    /// tokio ランタイム上で `serve` を 1 接続ぶん動かし、`client` の結果を返す。
    fn with_server<T: Send + 'static>(client: impl FnOnce(StdStream) -> T + Send + 'static) -> T {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let h = std::thread::spawn(move || {
                let s = StdStream::connect(addr).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                client(s)
            });
            let (stream, _) = listener.accept().await.unwrap();
            serve(stream).await;
            h.join().unwrap()
        })
    }

    fn head_of(total: usize) -> Vec<u8> {
        let mut v = b"GET /".to_vec();
        v.resize(total - 4, b'a');
        v.extend_from_slice(b"\r\n\r\n");
        v
    }

    /// 応答を受け取れたか（EOF・リセットなら空）。
    fn drain_reply(s: &mut StdStream) -> Vec<u8> {
        let mut out = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            match s.read(&mut chunk) {
                Ok(0) | Err(_) => return out,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
            }
        }
    }

    #[test]
    fn head_of_exactly_max_is_served() {
        let got = with_server(|mut s| {
            s.write_all(&head_of(MAX_HEAD)).unwrap();
            let mut out = vec![0u8; RESPONSE.len()];
            s.read_exact(&mut out).unwrap();
            drop(s);
            out
        });
        assert_eq!(got, RESPONSE);
    }

    #[test]
    fn unterminated_over_max_is_closed() {
        let got = with_server(|mut s| {
            let _ = s.write_all(&vec![b'a'; MAX_HEAD + 100]);
            drain_reply(&mut s)
        });
        assert!(got.is_empty());
    }

    #[test]
    fn head_over_max_completed_after_big_first_chunk_is_closed() {
        let got = with_server(|mut s| {
            let full = head_of(MAX_HEAD + 1000);
            s.write_all(&full[..65000]).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            let _ = s.write_all(&full[65000..]);
            drain_reply(&mut s)
        });
        assert!(got.is_empty());
    }
}

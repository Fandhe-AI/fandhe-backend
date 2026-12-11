//! monoio を使うスレッド単位（per-core）の固定応答サーバ本体。
//!
//! epoll 版（`LegacyDriver`）と io_uring 版（`IoUringDriver`）が同じ関数をドライバだけ
//! 変えて呼ぶ。接続処理・バッファ運用・スレッド構成を 1 か所に置くことで、2 本の差を
//! I/O 方式に絞る。各スレッドが自前のランタイムを持ち、`SO_REUSEPORT` で同じアドレスへ
//! bind して接続をカーネルに振り分けさせる（スレッド間で共有する状態・work-stealing なし）。
//!
//! 注意: 「epoll 版」は素の epoll ではなく monoio の legacy ドライバ（mio 経由の epoll）。
//! tokio 版との差にはランタイム実装の差も含まれる。

use std::io;
use std::net::ToSocketAddrs;

use monoio::buf::IoBufMut;
use monoio::io::{AsyncReadRent, AsyncWriteRentExt};
use monoio::net::{ListenerOpts, TcpListener, TcpStream};
use monoio::{Buildable, Driver, RuntimeBuilder};

use crate::{MAX_HEAD, READ_BUF, RESPONSE, request_len};

/// 1 接続の keep-alive ループ。`\r\n\r\n` を読むたびに固定応答を 1 回返す。
async fn serve(mut stream: TcpStream) {
    let mut buf: Vec<u8> = Vec::with_capacity(READ_BUF);
    loop {
        if buf.capacity() - buf.len() < 1024 {
            if buf.len() >= MAX_HEAD {
                return;
            }
            buf.reserve(READ_BUF);
        }
        // monoio の `Vec<u8>` への read は先頭（オフセット 0）から書くため、`len..` の
        // 空き領域だけを指す `SliceMut` で読み、未処理バイトの後ろへ追記する（tokio 版の
        // `read_buf` と同じ蓄積動作）。
        let len = buf.len();
        let (res, slice) = stream.read(buf.slice_mut(len..)).await;
        buf = slice.into_inner();
        match res {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        while let Some(n) = request_len(&buf) {
            buf.drain(..n);
            let (res, _) = stream.write_all(RESPONSE).await;
            if res.is_err() {
                return;
            }
        }
    }
}

/// 1 スレッド分のランタイムを組み立て、accept ループを回す（通常は戻らない）。
fn run_thread<D>(addr: std::net::SocketAddr) -> io::Result<()>
where
    D: Buildable + Driver,
{
    let mut rt = D::build(RuntimeBuilder::<D>::new())?;
    rt.block_on(async move {
        let listener = TcpListener::bind_with_config(addr, &ListenerOpts::new().reuse_port(true))?;
        loop {
            let (stream, _) = listener.accept().await?;
            // fandhe（`configure_accepted_stream`）と同じく TCP_NODELAY を有効にする。
            let _ = stream.set_nodelay(true);
            monoio::spawn(serve(stream));
        }
    })
}

/// ドライバが実際に使えるかだけを確かめる（ランタイムを 1 つ組み立てて即終了）。
///
/// io_uring が seccomp・sysctl・カーネルで禁止されていると `build()` が失敗する。
/// `FusionDriver` のように黙って別ドライバへ落とさず、エラーをそのまま返す。
///
/// # Errors
/// ランタイム（ドライバ）を構築できない場合。
pub fn check<D>() -> io::Result<()>
where
    D: Buildable + Driver,
{
    let mut rt = D::build(RuntimeBuilder::<D>::new())?;
    rt.block_on(async {});
    Ok(())
}

/// `workers` 本のスレッドで `addr` を serve する。いずれかのスレッドが失敗したら
/// そのエラーを返す（一部のワーカだけ欠けた状態で計測を続けない）。
///
/// # Errors
/// アドレス解決・スレッド起動・各スレッドのランタイム構築/bind/accept が失敗した場合。
pub fn run<D>(addr: &str, workers: usize) -> io::Result<()>
where
    D: Buildable + Driver,
{
    let addr = addr.to_socket_addrs()?.next().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "bind アドレスを解決できません")
    })?;
    // 各ワーカは終了（失敗・panic・想定外の正常終了）をチャネルで通知する。生成順の join だと
    // 後続ワーカの bind 失敗・panic を検知できないため、最初に届いた通知で判定する。
    let (tx, rx) = std::sync::mpsc::channel::<(usize, io::Result<()>)>();
    for i in 0..workers {
        let tx = tx.clone();
        std::thread::Builder::new()
            .name(format!("probe-w{i}"))
            .spawn(move || {
                let r = std::panic::catch_unwind(|| run_thread::<D>(addr))
                    .unwrap_or_else(|_| Err(io::Error::other("ワーカスレッドが panic しました")));
                let _ = tx.send((i, r));
            })?;
    }
    drop(tx);
    match rx.recv() {
        Ok((i, Err(e))) => Err(io::Error::new(e.kind(), format!("ワーカ {i} が失敗: {e}"))),
        Ok((i, Ok(()))) => Err(io::Error::other(format!(
            "ワーカ {i} が想定外に終了しました"
        ))),
        Err(_) => Err(io::Error::other("ワーカの終了通知を受け取れません")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdStream;
    use std::time::Duration;

    use monoio::LegacyDriver;

    use super::*;

    /// legacy ドライバ上で `serve` を 1 接続ぶん動かし、`client` が送受信した結果を返す。
    fn with_server<T: Send + 'static>(client: impl FnOnce(StdStream) -> T + Send + 'static) -> T {
        let mut rt = LegacyDriver::build(RuntimeBuilder::<LegacyDriver>::new()).unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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

    fn read_n(s: &mut StdStream, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        s.read_exact(&mut out).unwrap();
        out
    }

    /// ヘッド終端が複数回の read に分割されても、先に届いたバイトを失わない。
    #[test]
    fn head_split_across_reads_is_accumulated() {
        let got = with_server(|mut s| {
            for part in [
                &b"GET /heal"[..],
                b"th HTTP/1.1\r\nHost: x\r",
                b"\n\r",
                b"\n",
            ] {
                s.write_all(part).unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
            let r = read_n(&mut s, RESPONSE.len());
            drop(s);
            r
        });
        assert_eq!(got, RESPONSE);
    }

    /// 1 回の read に複数リクエストと次の途中バイトが混在しても、全応答が返り残余が保たれる。
    #[test]
    fn leftover_bytes_survive_next_read() {
        let got = with_server(|mut s| {
            s.write_all(b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\n")
                .unwrap();
            std::thread::sleep(Duration::from_millis(50));
            s.write_all(b"\r\n").unwrap();
            let r = read_n(&mut s, RESPONSE.len() * 2);
            drop(s);
            r
        });
        assert_eq!(got, [RESPONSE, RESPONSE].concat());
    }
}

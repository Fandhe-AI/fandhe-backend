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
        let (res, b) = stream.read(buf).await;
        buf = b;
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
    let mut handles = Vec::with_capacity(workers);
    for i in 0..workers {
        let h = std::thread::Builder::new()
            .name(format!("probe-w{i}"))
            .spawn(move || run_thread::<D>(addr))?;
        handles.push(h);
    }
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(io::Error::other("ワーカスレッドが panic しました")),
        }
    }
    Ok(())
}

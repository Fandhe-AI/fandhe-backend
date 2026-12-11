//! 受け渡しの可否を確かめるテスト。待ちには必ず時間上限を付ける。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream as StdStream};
use std::os::fd::AsRawFd;
use std::time::Duration;

use handoff_check::*;
use tokio::net::TcpListener;
use tokio::runtime::Builder;
use tokio_util::task::LocalPoolHandle;

const T: Duration = Duration::from_secs(10);

fn acceptor_rt() -> tokio::runtime::Runtime {
    Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn client(addr: SocketAddr) -> std::io::Result<[u8; MSG_LEN]> {
    let mut c = StdStream::connect(addr)?;
    c.set_read_timeout(Some(T))?;
    c.write_all(b"hello")?;
    let mut buf = [0u8; MSG_LEN];
    c.read_exact(&mut buf)?;
    Ok(buf)
}

async fn bind() -> (TcpListener, SocketAddr) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    (l, a)
}

#[test]
fn t1_handoff_to_local_runtime_worker() {
    let rt = acceptor_rt();
    let (l, addr) = rt.block_on(bind());
    let (tx, worker) = spawn_local_runtime_worker(4);
    let c = std::thread::spawn(move || client(addr));
    rt.block_on(async {
        let s = tokio::time::timeout(T, accept_and_detach(&l))
            .await
            .unwrap()
            .unwrap();
        tx.send(s).await.unwrap();
    });
    assert_eq!(&c.join().unwrap().unwrap(), b"hello");
    drop(tx);
    worker.join().unwrap().unwrap();
}

#[test]
fn t2_into_std_keeps_same_fd() {
    let rt = acceptor_rt();
    let (l, addr) = rt.block_on(bind());
    let c = std::thread::spawn(move || StdStream::connect(addr));
    let (before, after) = rt.block_on(async {
        let (s, _) = l.accept().await.unwrap();
        let before = s.as_raw_fd();
        let std = s.into_std().unwrap();
        (before, std.as_raw_fd())
    });
    assert_eq!(before, after, "into_std は fd を複製しない");
    drop(c.join().unwrap().unwrap());
}

#[test]
fn t3_worker_survives_acceptor_shutdown() {
    let rt = acceptor_rt();
    let (l, addr) = rt.block_on(bind());
    let (tx, worker) = spawn_local_runtime_worker(4);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let c = std::thread::spawn(move || {
        let mut c = StdStream::connect(addr)?;
        c.set_read_timeout(Some(T))?;
        // acceptor 停止の完了を待ってから要求を送る（時間ではなくチャネルで順序を固定する）。
        wait.recv_timeout(T).map_err(std::io::Error::other)?;
        c.write_all(b"hello")?;
        let mut buf = [0u8; MSG_LEN];
        c.read_exact(&mut buf)?;
        std::io::Result::Ok(buf)
    });
    let s = rt.block_on(async {
        tokio::time::timeout(T, accept_and_detach(&l))
            .await
            .unwrap()
            .unwrap()
    });
    drop(l);
    rt.shutdown_timeout(Duration::from_secs(5));
    go.send(()).unwrap();
    // acceptor ランタイム破棄後に受け渡しても、ワーカ側で I/O を続けられる。
    let rt2 = Builder::new_current_thread().build().unwrap();
    rt2.block_on(tx.send(s)).unwrap();
    assert_eq!(&c.join().unwrap().unwrap(), b"hello");
    drop(tx);
    worker.join().unwrap().unwrap();
}

/// 陰性対照。結果は assert せず観測値を出力する（メモの「発見事項」に記録する）。
#[test]
fn t4_negative_control_move_tokio_stream_without_detach() {
    let rt = acceptor_rt();
    let (l, addr) = rt.block_on(bind());
    // acceptor の停止完了後にだけ要求を送り、停止済み reactor に依存するかを観測する。
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let c = std::thread::spawn(move || {
        let mut c = StdStream::connect(addr)?;
        c.set_read_timeout(Some(T))?;
        wait.recv_timeout(T).map_err(std::io::Error::other)?;
        c.write_all(b"hello")?;
        let mut buf = [0u8; MSG_LEN];
        c.read_exact(&mut buf)?;
        std::io::Result::Ok(buf)
    });
    let stream = rt.block_on(async { l.accept().await.unwrap().0 });
    let w = serve_without_detach(stream);
    // acceptor ランタイムを破棄（reactor 停止）。
    drop(l);
    rt.shutdown_timeout(Duration::from_secs(5));
    go.send(()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send((
            w.join().map(|r| r.map_err(|e| e.to_string())),
            c.join().map(|r| r.map_err(|e| e.to_string())),
        ));
    });
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok((w, c)) => println!("T4 observed: worker={w:?} client={c:?}"),
        Err(_) => {
            println!("T4 observed: 5 秒以内に完了せず（acceptor の reactor 停止で I/O が進まない）")
        }
    }
}

#[test]
fn t5_handoff_via_local_pool_handle() {
    let rt = acceptor_rt();
    let (l, addr) = rt.block_on(bind());
    let pool = LocalPoolHandle::new(2);
    let c = std::thread::spawn(move || client(addr));
    rt.block_on(async {
        let s = tokio::time::timeout(T, accept_and_detach(&l))
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(T, handoff_via_pool(&pool, s))
            .await
            .unwrap()
            .unwrap();
    });
    assert_eq!(&c.join().unwrap().unwrap(), b"hello");
}

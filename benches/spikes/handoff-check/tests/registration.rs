//! T6: reactor への二重登録がないことを Linux の epoll で確かめる。
//!
//! fd 番号は同一プロセス内の並行テストと衝突しうるため、本ファイルには 1 テストだけを置く。
#![cfg(target_os = "linux")]

use std::net::{SocketAddr, TcpStream as StdStream};
use std::os::fd::AsRawFd;

use handoff_check::epoll_instances_watching;
use tokio::net::TcpListener;
use tokio::runtime::Builder;

#[test]
fn t6_no_double_registration() {
    let rt = Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (l, addr): (TcpListener, SocketAddr) = rt.block_on(async {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        (l, a)
    });
    let c = std::thread::spawn(move || StdStream::connect(addr));
    let (fd, registered, detached, std) = rt.block_on(async {
        let (s, _) = l.accept().await.unwrap();
        let fd = s.as_raw_fd();
        let registered = epoll_instances_watching(fd);
        let std = s.into_std().unwrap();
        (fd, registered, epoll_instances_watching(fd), std)
    });
    println!("T6 accept 後: {registered} / into_std 後: {detached}");
    assert_eq!(registered, 1);
    assert_eq!(detached, 0);
    let rt2 = Builder::new_current_thread()
        .enable_io()
        .build_local(tokio::runtime::LocalOptions::default())
        .unwrap();
    let after = rt2.block_on(async move {
        let s = tokio::net::TcpStream::from_std(std).unwrap();
        let n = epoll_instances_watching(fd);
        drop(s);
        n
    });
    println!("T6 from_std 後: {after}");
    assert_eq!(after, 1);
    drop(c.join().unwrap().unwrap());
}

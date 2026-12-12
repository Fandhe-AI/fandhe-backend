//! T6 の対照ケース: 独立した 2 つの epoll に同じソケットを登録すると 2 と数えられること。
//!
//! `epoll_instances_watching` が二重登録を検出できることの確認（検出器の妥当性検査）。
//! fd 番号の衝突を避けるため単独ファイルに置く。
#![cfg(target_os = "linux")]

use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;

use handoff_check::epoll_instances_watching;
use mio::unix::SourceFd;
use mio::{Interest, Poll, Token};

#[test]
fn t6_control_detects_double_registration() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let s = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let fd = s.as_raw_fd();
    assert_eq!(epoll_instances_watching(fd), 0);
    let p1 = Poll::new().unwrap();
    p1.registry()
        .register(&mut SourceFd(&fd), Token(1), Interest::READABLE)
        .unwrap();
    assert_eq!(epoll_instances_watching(fd), 1);
    let p2 = Poll::new().unwrap();
    p2.registry()
        .register(&mut SourceFd(&fd), Token(2), Interest::READABLE)
        .unwrap();
    // 匿名 inode は共通だが、独立した 2 インスタンスとして数えられる。
    assert_eq!(epoll_instances_watching(fd), 2);
}

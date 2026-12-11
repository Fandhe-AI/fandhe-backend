//! S1 前調査用スパイク: accept したソケットを別ランタイムへ渡して登録できるかを確かめる。
//!
//! 受け渡しは `into_std`（acceptor の reactor から外す）→ `Send` な
//! `std::net::TcpStream` をチャネルで転送 → ワーカのランタイム文脈で `from_std`
//! （ワーカの reactor へ登録）の順に行う。
#![forbid(unsafe_code)]

use std::io;
use std::net::TcpStream as StdStream;
use std::thread::JoinHandle;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Builder, LocalOptions};
use tokio::sync::mpsc;
use tokio_util::task::LocalPoolHandle;

/// 固定の要求長。クライアントはこの長さを送り、同じ内容が echo で返る。
pub const MSG_LEN: usize = 5;

/// accept した接続を reactor から外し、`Send` な std ストリームとして返す。
pub async fn accept_and_detach(listener: &TcpListener) -> io::Result<StdStream> {
    let (stream, _) = listener.accept().await?;
    stream.set_nodelay(true)?;
    stream.into_std()
}

/// 接続を echo する。`from_std` はワーカのランタイム文脈の内側で呼ぶこと。
pub async fn serve_echo(std_stream: StdStream) -> io::Result<()> {
    let mut stream = TcpStream::from_std(std_stream)?;
    let mut buf = [0u8; MSG_LEN];
    stream.read_exact(&mut buf).await?;
    stream.write_all(&buf).await?;
    stream.shutdown().await
}

/// 専用 OS スレッドで `LocalRuntime` を回し、受け取った std ストリームを `spawn_local` で serve する。
pub fn spawn_local_runtime_worker(
    capacity: usize,
) -> (mpsc::Sender<StdStream>, JoinHandle<io::Result<()>>) {
    let (tx, mut rx) = mpsc::channel::<StdStream>(capacity);
    let handle = std::thread::spawn(move || {
        let rt = Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build_local(LocalOptions::default())?;
        rt.block_on(async move {
            let mut tasks = Vec::new();
            while let Some(s) = rx.recv().await {
                tasks.push(tokio::task::spawn_local(async move {
                    // from_std 失敗時はストリームを drop して閉じる（fd を漏らさない）。
                    let _ = serve_echo(s).await;
                }));
            }
            for t in tasks {
                let _ = t.await;
            }
        });
        Ok(())
    });
    (tx, handle)
}

/// `LocalPoolHandle::spawn_pinned` 経由で同じ受け渡しを行う（from_std は pinned の future 内）。
pub async fn handoff_via_pool(pool: &LocalPoolHandle, s: StdStream) -> io::Result<()> {
    pool.spawn_pinned(move || async move { serve_echo(s).await })
        .await
        .map_err(io::Error::other)?
}

/// 陰性対照: `into_std` を経ず、`tokio::net::TcpStream` をそのまま別スレッドの
/// ランタイムへ move して echo する。
pub fn serve_without_detach(stream: TcpStream) -> JoinHandle<io::Result<()>> {
    std::thread::spawn(move || {
        let rt = Builder::new_current_thread().enable_io().build()?;
        rt.block_on(async move {
            let mut stream = stream;
            let mut buf = [0u8; MSG_LEN];
            stream.read_exact(&mut buf).await?;
            stream.write_all(&buf).await?;
            Ok(())
        })
    })
}

/// このプロセスの epoll インスタンスのうち、`target_fd` を監視しているものの数（Linux のみ）。
///
/// tokio は epoll fd を `dup` して保持するため、`fdinfo` の `ino:` で同一 epoll を 1 個に数える。
#[cfg(target_os = "linux")]
pub fn epoll_instances_watching(target_fd: i32) -> usize {
    let mut inodes = std::collections::BTreeSet::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/fd") else {
        return 0;
    };
    for e in dir.flatten() {
        let fd = e.file_name().to_string_lossy().into_owned();
        let Ok(info) = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")) else {
            continue;
        };
        // epoll の fdinfo は `tfd:       10 events: ...` 形式で監視対象 fd を列挙する。
        let watching = info.lines().any(|l| {
            let mut it = l.split_whitespace();
            it.next() == Some("tfd:")
                && it.next().and_then(|v| v.parse::<i32>().ok()) == Some(target_fd)
        });
        if watching {
            let ino = info
                .lines()
                .find_map(|l| l.strip_prefix("ino:"))
                .map_or_else(|| fd.clone(), |v| v.trim().to_owned());
            inodes.insert(ino);
        }
    }
    inodes.len()
}

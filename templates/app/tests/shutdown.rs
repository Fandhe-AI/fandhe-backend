//! 起動から SIGTERM での正常終了までの統合テスト（unix 限定）。
//!
//! `STATIC_DIR` で別ディレクトリから配信できること、SIGTERM 後も処理中の要求が完了し
//! 終了コード 0 で止まることを確かめる。
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MARKER: &str = "static-dir-marker-1442";

struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn unique_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("shutdown-static-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn connect(addr: &str) -> TcpStream {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

fn read_all(mut s: TcpStream) -> String {
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    buf
}

#[test]
fn serves_static_dir_from_env_and_stops_on_sigterm() {
    let dir = unique_dir();
    std::fs::write(dir.join("index.html"), MARKER).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_fandhe-backend-template-app"))
        .env("PORT", "0")
        .env("STATIC_DIR", &dir)
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let pid = child.id();
    let mut guard = Guard(child);

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("起動行が来ない");
    let addr = line
        .trim()
        .rsplit(" listening on ")
        .next()
        .unwrap()
        .to_string();

    // STATIC_DIR 配下から配信される
    let mut s = connect(&addr);
    s.write_all(b"GET /index.html HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n")
        .unwrap();
    let res = read_all(s);
    assert!(res.starts_with("HTTP/1.1 200"), "{res}");
    assert!(res.contains(MARKER), "{res}");

    // 本文の途中で SIGTERM を送っても、処理中の要求は完了する
    let body = r#"{"title":"x"}"#;
    let mut s = connect(&addr);
    let head = format!(
        "POST /todos HTTP/1.1\r\nHost: h\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(&body.as_bytes()[..5]).unwrap();
    s.flush().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let st = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap();
    assert!(st.success());
    s.write_all(&body.as_bytes()[5..]).unwrap();
    let res = read_all(s);
    assert!(res.starts_with("HTTP/1.1 201"), "{res}");

    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(st) = guard.0.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < deadline, "SIGTERM 後に終了しない");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

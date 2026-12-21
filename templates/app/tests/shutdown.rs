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
const SECRET: &str = "secret-marker-1442";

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

/// 応答を（ヘッダ全体, ボディ）へ分け、`Content-Length` が本文の長さと一致することも確かめる。
fn split_response(res: &str) -> (&str, &str) {
    let (head, body) = res.split_once("\r\n\r\n").expect("ヘッダ終端がない");
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().to_string())
        })
        .expect("Content-Length がない");
    assert_eq!(len, body.len().to_string(), "{res}");
    (head, body)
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
    std::fs::write(dir.join("secret.json"), SECRET).unwrap();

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
    let (head, body) = split_response(&res);
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: text/html; charset=utf-8"),
        "{res}"
    );
    assert_eq!(body, MARKER, "{res}");

    // index.html 以外（同ディレクトリの別ファイル・`/index.html/<パス>`）は配信しない
    for path in ["/index.html/secret.json", "/secret.json", "/index.html/"] {
        let mut s = connect(&addr);
        s.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .unwrap();
        let res = read_all(s);
        assert!(res.starts_with("HTTP/1.1 404"), "{path}: {res}");
        assert!(!res.contains(SECRET), "{path}: {res}");
        let (head, body) = split_response(&res);
        assert!(
            head.to_ascii_lowercase()
                .contains("content-type: application/json"),
            "{path}: {res}"
        );
        let err: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(err["error"], "not found", "{path}: {res}");
    }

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
    let (head, body) = split_response(&res);
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: application/json"),
        "{res}"
    );
    let created: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(created["title"], "x", "{res}");
    assert_eq!(created["done"], false, "{res}");
    assert!(created["id"].is_u64(), "{res}");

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

/// `index.html` が無い `STATIC_DIR` では、`STATIC_DIR` と対象パスを含むエラーで起動を拒否する。
#[test]
fn refuses_to_start_without_index_html() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("shutdown-empty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fandhe-backend-template-app"))
        .env("PORT", "0")
        .env("STATIC_DIR", &dir)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{:?}", out.status);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("STATIC_DIR"), "{err}");
    assert!(err.contains("index.html"), "{err}");
    assert!(err.contains(&dir.display().to_string()), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

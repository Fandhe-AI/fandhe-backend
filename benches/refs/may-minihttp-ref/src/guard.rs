//! リクエストヘッド上限の防御層（受信量を `may_minihttp` へ渡す前に制限する TCP 中継）。
//!
//! 上流 0.1.11 の `HttpServer::start` はヘッド読み取りバッファに上限が無く、`Service::call`
//! 到達前に単一の巨大ヘッダでメモリを枯渇させられる。上流は設定・フックを公開しないため、
//! 前段でヘッド（空行 `\r\n\r\n` まで）を `MAX_HEAD_BYTES` に制限し、超過・曖昧な入力は
//! 上流へ渡さず接続を閉じる（フェイルクローズ）。body は `Content-Length` 分を数えて素通しし、
//! 次のリクエストのヘッドから再び制限する（keep-alive・パイプラインに対応）。
//!
//! 中継は 1 ホップ分の遅延を足すため、数値は「防御層付き」の条件になる（`benches/README.md`）。

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// ヘッド（リクエスト行 + ヘッダ + 空行）の上限。fandhe の `MAX_HEADER_BYTES` と同値。
pub const MAX_HEAD_BYTES: usize = 16 * 1024;
/// 同時中継接続数の上限（超過した新規接続は即クローズ）。
pub const MAX_CONNECTIONS: usize = 4096;
/// クライアント側の無通信タイムアウト（遅い送信による接続占有を防ぐ）。
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// 拒否理由。接続を閉じるだけなので詳細は返さない。
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// ヘッドが上限を超えた（空行が上限内に現れない）。
    HeadTooLarge,
    /// 構文が曖昧・不正（裸の LF/CR、コロンなし、不正・重複 `Content-Length`、
    /// `Transfer-Encoding` 等。リクエスト密輸を避けるため上流へ渡さない）。
    Malformed,
}

enum State {
    /// ヘッドを蓄積中（空行を見つけるまで。長さは上限以下に保つ）。
    Head(Vec<u8>),
    /// body の残りバイト数を素通し中。
    Body(u64),
}

/// 接続ごとのヘッド上限検査器。バイト列を順に `feed` し、`Err` なら以後を転送しない。
pub struct HeadGuard {
    state: State,
}

impl HeadGuard {
    pub fn new() -> Self {
        Self {
            state: State::Head(Vec::new()),
        }
    }

    /// 受信バイト列を検査する。パイプライン（1 チャンクに複数リクエスト）にも対応する。
    pub fn feed(&mut self, mut data: &[u8]) -> Result<(), Reject> {
        while !data.is_empty() {
            match std::mem::replace(&mut self.state, State::Head(Vec::new())) {
                State::Body(remaining) => {
                    let take = remaining.min(data.len() as u64);
                    data = &data[take as usize..];
                    self.state = if remaining > take {
                        State::Body(remaining - take)
                    } else {
                        State::Head(Vec::new())
                    };
                }
                State::Head(mut buf) => {
                    let before = buf.len();
                    // 上限を超えて蓄積しない（呼び出し側の 1 回の読み取り量が上限の余裕）。
                    buf.extend_from_slice(data);
                    let from = before.saturating_sub(3);
                    match find_head_end(&buf, from) {
                        Some(end) => {
                            if end > MAX_HEAD_BYTES {
                                return Err(Reject::HeadTooLarge);
                            }
                            let body_len = parse_head(&buf[..end])?;
                            data = &data[end - before..];
                            self.state = if body_len > 0 {
                                State::Body(body_len)
                            } else {
                                State::Head(Vec::new())
                            };
                        }
                        None => {
                            if buf.len() > MAX_HEAD_BYTES {
                                return Err(Reject::HeadTooLarge);
                            }
                            self.state = State::Head(buf);
                            return Ok(());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// `buf[from..]` から最初の `\r\n\r\n` を探し、終端の次の位置（ヘッド長）を返す。
fn find_head_end(buf: &[u8], from: usize) -> Option<usize> {
    buf[from..]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| from + p + 4)
}

/// ヘッドを検証し、続く body の長さ（`Content-Length`、無ければ 0）を返す。
fn parse_head(head: &[u8]) -> Result<u64, Reject> {
    // 裸の LF・裸の CR はヘッダ解釈が実装間で割れる（密輸の原因）ため拒否する。
    for (i, &b) in head.iter().enumerate() {
        let prev_cr = i > 0 && head[i - 1] == b'\r';
        let next_lf = head.get(i + 1) == Some(&b'\n');
        if (b == b'\n' && !prev_cr) || (b == b'\r' && !next_lf) {
            return Err(Reject::Malformed);
        }
    }
    let text = std::str::from_utf8(head).map_err(|_| Reject::Malformed)?;
    let mut content_length: Option<u64> = None;
    // 1 行目はリクエスト行。末尾の空行（2 要素）は除く。
    for line in text.split("\r\n").skip(1).filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':').ok_or(Reject::Malformed)?;
        if name.is_empty() || name.bytes().any(|c| c.is_ascii_whitespace()) {
            return Err(Reject::Malformed);
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(Reject::Malformed);
        }
        if name.eq_ignore_ascii_case("content-length") {
            let v = value.trim();
            if content_length.is_some() || v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit()) {
                return Err(Reject::Malformed);
            }
            content_length = Some(v.parse().map_err(|_| Reject::Malformed)?);
        }
    }
    Ok(content_length.unwrap_or(0))
}

/// `listener` で受けた接続を、ヘッド上限を検査して `upstream` へ中継し続ける（戻らない）。
pub fn serve(listener: &TcpListener, upstream: SocketAddr) {
    let active = Arc::new(AtomicUsize::new(0));
    for conn in listener.incoming() {
        let Ok(client) = conn else { continue };
        if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::AcqRel);
            continue; // drop で即クローズ
        }
        let active = Arc::clone(&active);
        std::thread::spawn(move || {
            let _ = relay(client, upstream);
            active.fetch_sub(1, Ordering::AcqRel);
        });
    }
}

/// 1 接続の中継。クライアント→上流は検査後に転送、上流→クライアントは素通し。
fn relay(client: TcpStream, upstream: SocketAddr) -> io::Result<()> {
    client.set_read_timeout(Some(IDLE_TIMEOUT))?;
    client.set_nodelay(true)?;
    let server = TcpStream::connect(upstream)?;
    server.set_nodelay(true)?;
    let mut from_server = server.try_clone()?;
    let mut to_client = client.try_clone()?;
    let back = std::thread::spawn(move || {
        let _ = io::copy(&mut from_server, &mut to_client);
        let _ = to_client.shutdown(Shutdown::Both);
    });
    let mut guard = HeadGuard::new();
    let mut reader = &client;
    let mut writer = &server;
    let mut buf = [0u8; 8192];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if guard.feed(&buf[..n]).is_err() || writer.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = server.shutdown(Shutdown::Both);
    let _ = client.shutdown(Shutdown::Both);
    let _ = back.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GET: &[u8] = b"GET /health HTTP/1.1\r\nHost: x\r\n\r\n";

    #[test]
    fn accepts_simple_and_split_requests() {
        let mut g = HeadGuard::new();
        assert_eq!(g.feed(GET), Ok(()));
        let mut g = HeadGuard::new();
        for b in GET {
            assert_eq!(g.feed(&[*b]), Ok(()));
        }
    }

    #[test]
    fn rejects_oversized_head_without_terminator() {
        let mut g = HeadGuard::new();
        assert_eq!(g.feed(b"GET / HTTP/1.1\r\nX: "), Ok(()));
        let big = vec![b'a'; MAX_HEAD_BYTES];
        assert_eq!(g.feed(&big), Err(Reject::HeadTooLarge));
    }

    #[test]
    fn rejects_oversized_head_in_many_small_chunks() {
        let mut g = HeadGuard::new();
        assert_eq!(g.feed(b"GET / HTTP/1.1\r\nX: "), Ok(()));
        let mut res = Ok(());
        for _ in 0..(MAX_HEAD_BYTES / 64 + 2) {
            res = g.feed(&[b'a'; 64]);
            if res.is_err() {
                break;
            }
        }
        assert_eq!(res, Err(Reject::HeadTooLarge));
    }

    #[test]
    fn rejects_oversized_head_even_with_terminator() {
        let mut req = b"GET / HTTP/1.1\r\nX: ".to_vec();
        req.extend(vec![b'a'; MAX_HEAD_BYTES]);
        req.extend_from_slice(b"\r\n\r\n");
        assert_eq!(HeadGuard::new().feed(&req), Err(Reject::HeadTooLarge));
    }

    #[test]
    fn passes_body_and_rechecks_next_head() {
        let mut g = HeadGuard::new();
        let mut req = b"POST /echo HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello".to_vec();
        // body は `\r\n\r\n` を含んでも素通し、直後のヘッドは再び検査される。
        req.extend_from_slice(b"POST /echo HTTP/1.1\r\ncontent-length: 4\r\n\r\n\r\n\r\n");
        req.extend_from_slice(b"GET / HTTP/1.1\r\nX: ");
        assert_eq!(g.feed(&req), Ok(()));
        assert_eq!(
            g.feed(&vec![b'a'; MAX_HEAD_BYTES]),
            Err(Reject::HeadTooLarge)
        );
    }

    #[test]
    fn rejects_ambiguous_framing() {
        for bad in [
            &b"GET / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n"[..],
            b"GET / HTTP/1.1\r\nContent-Length: +1\r\n\r\n",
            b"GET / HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
            b"GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"GET / HTTP/1.1\r\nContent-Length : 1\r\n\r\n",
            b"GET / HTTP/1.1\r\nX: a\nContent-Length: 1\r\n\r\n",
            b"GET / HTTP/1.1\r\nX: a\rb\r\n\r\n",
            b"GET / HTTP/1.1\r\nnocolon\r\n\r\n",
        ] {
            assert_eq!(
                HeadGuard::new().feed(bad),
                Err(Reject::Malformed),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}

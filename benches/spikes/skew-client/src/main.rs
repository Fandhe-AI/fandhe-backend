#![forbid(unsafe_code)]
//! 偏りの計測用クライアント（イシュー #1238）。
//!
//! 使い方: `skew-client --addr IP:PORT --conns K --secs S [--warmup W] [--mode spread|skew] [--target w0] [--path /health] [--rate R] [--gzip] [--ws N] [--ready-file PATH] [--max-tries-factor F]`
//!
//! - `spread`: 張った K 本をそのまま使う（`/wid` で行き先の内訳だけ記録する）。
//! - `skew`: 接続を最大 `MAX_TRIES_FACTOR` × K 本張り、`/wid` の応答が `--target`（スレッド名の末尾一致、例 `w0`）の
//!   接続だけで負荷をかける。他の接続は計測中も閉じずに保持する（閉じると腕 (b) の least-conn が空いた側へ戻してしまうため）。
//!   保持した接続は無通信で、サーバの CPU を使わない。
//! - `--rate R`（任意）: 全接続の合計到着率。各接続が等間隔で送り、遅延は予定時刻から測る（coordinated omission 補正）。
//!
//! - `rps` は「計測窓内に予定された要求数 / `secs`」で、開ループでは到着率に近い値になる（処理能力ではない）。
//!   窓内に実際に完了した数は `done_rps`（#1252 で追加。#1238 の計測値には無い）。飽和の RPS は `--rate` なしの閉ループで測る。
//!
//! `--ws N`（任意）: `/ws` へ WebSocket の Upgrade 接続を N 本張り、計測の終わりまで維持する（AC-L3-2 の
//!   「長寿命接続と WS を混ぜた負荷」用）。確立数 `ws_established` と終了時点で生きている数 `ws_alive` を出し、
//!   N に満たなければ失敗（終了コード 1）にする。
//!
//! `--ready-file PATH`（任意）: WebSocket と HTTP の接続をすべて張り終えた時点でそのファイルを作る。
//!   呼び出し側はこれを待ってから別の負荷の計測窓を始め、長寿命接続が張られた状態での計測にできる。
//!
//! 出力は標準出力に JSON 1 行。生の遅延は保持せず、最後に百分位を出す。

use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// `--max-tries-factor` の既定値。ワーカ数がこれを超える環境では呼び出し側が引き上げる。
const MAX_TRIES_FACTOR: usize = 12;

struct Args {
    addr: String,
    conns: usize,
    secs: u64,
    warmup: u64,
    skew: bool,
    target: String,
    path: String,
    rate: Option<f64>,
    gzip: bool,
    ws: usize,
    ready_file: Option<String>,
    tries_factor: usize,
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        addr: String::new(),
        conns: 16,
        secs: 10,
        warmup: 2,
        skew: false,
        target: "w0".into(),
        path: "/health".into(),
        rate: None,
        gzip: false,
        ws: 0,
        ready_file: None,
        tries_factor: MAX_TRIES_FACTOR,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = |n: &str| it.next().ok_or_else(|| format!("{n} requires a value"));
        match k.as_str() {
            "--addr" => a.addr = v("--addr")?,
            "--conns" => a.conns = v("--conns")?.parse().map_err(|_| "bad --conns")?,
            "--secs" => a.secs = v("--secs")?.parse().map_err(|_| "bad --secs")?,
            "--warmup" => a.warmup = v("--warmup")?.parse().map_err(|_| "bad --warmup")?,
            "--mode" => {
                a.skew = match v("--mode")?.as_str() {
                    "spread" => false,
                    "skew" => true,
                    m => return Err(format!("bad --mode: {m}")),
                }
            }
            "--target" => a.target = v("--target")?,
            "--path" => a.path = v("--path")?,
            "--gzip" => a.gzip = true,
            "--ready-file" => a.ready_file = Some(v("--ready-file")?),
            "--max-tries-factor" => {
                a.tries_factor = v("--max-tries-factor")?
                    .parse()
                    .map_err(|_| "bad --max-tries-factor")?
            }
            "--ws" => a.ws = v("--ws")?.parse().map_err(|_| "bad --ws")?,
            "--rate" => a.rate = Some(v("--rate")?.parse().map_err(|_| "bad --rate")?),
            o => return Err(format!("unknown argument: {o}")),
        }
    }
    if let Some(r) = a.rate {
        // 有限で 1〜1e7 の範囲（NaN・無限大・0 以下は周期の計算を壊す）
        if !r.is_finite() || !(1.0..=1e7).contains(&r) {
            return Err("--rate must be a finite number in 1..=10000000".into());
        }
    }
    if a.addr.is_empty() || a.conns == 0 || a.secs == 0 {
        return Err("--addr, --conns (>0), --secs (>0) are required".into());
    }
    if a.tries_factor == 0 || a.tries_factor > 100_000 {
        return Err("--max-tries-factor must be in 1..=100000".into());
    }
    Ok(a)
}

/// 1 本の接続上の HTTP/1.1 往復（Content-Length のみ対応。サーバの応答は常に Content-Length 付き）。
struct Conn {
    s: TcpStream,
    buf: Vec<u8>,
}

/// 接続・要求 1 往復の待ち時間の上限。対向が止まっても計測を終えて失敗として返すため。
const IO_TIMEOUT: Duration = Duration::from_secs(10);

fn timed_out() -> std::io::Error {
    std::io::ErrorKind::TimedOut.into()
}

impl Conn {
    async fn open(addr: &str) -> std::io::Result<Self> {
        let s = tokio::time::timeout(IO_TIMEOUT, TcpStream::connect(addr))
            .await
            .map_err(|_| timed_out())??;
        s.set_nodelay(true)?;
        Ok(Self {
            s,
            buf: Vec::with_capacity(1024),
        })
    }

    async fn get(&mut self, req: &[u8]) -> std::io::Result<(u16, Vec<u8>)> {
        tokio::time::timeout(IO_TIMEOUT, self.get_inner(req))
            .await
            .map_err(|_| timed_out())?
    }

    async fn get_inner(&mut self, req: &[u8]) -> std::io::Result<(u16, Vec<u8>)> {
        self.s.write_all(req).await?;
        self.buf.clear();
        let mut tmp = [0u8; 4096];
        let head_end = loop {
            if let Some(p) = find(&self.buf, b"\r\n\r\n") {
                break p + 4;
            }
            let n = self.s.read(&mut tmp).await?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            self.buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&self.buf[..head_end]).to_ascii_lowercase();
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let len: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        while self.buf.len() < head_end + len {
            let n = self.s.read(&mut tmp).await?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            self.buf.extend_from_slice(&tmp[..n]);
        }
        Ok((status, self.buf[head_end..head_end + len].to_vec()))
    }
}

/// 狙ったワーカへ着いた接続を 1 本得る。外れた接続は閉じずに `held` へ保持する（理由は冒頭コメント）。
/// サーバは 1 接続あたりの要求数に上限があり（既定 1000）、上限で閉じられるたびにこれで張り直す。
async fn acquire(
    addr: &str,
    skew: bool,
    target: &str,
    held: &std::sync::Mutex<Vec<Conn>>,
) -> std::io::Result<Conn> {
    for _ in 0..(MAX_TRIES_FACTOR * 16) {
        let mut c = Conn::open(addr).await?;
        if !skew {
            return Ok(c);
        }
        let (_, b) = c.get(&req("/wid", false)).await?;
        if String::from_utf8_lossy(&b).ends_with(target) {
            return Ok(c);
        }
        held.lock()
            .map_err(|_| std::io::Error::other("poisoned"))?
            .push(c);
    }
    Err(std::io::Error::other("could not reach target worker"))
}

/// `/ws` へ Upgrade 要求を送り、`101` を受けた接続を返す（フレームは送らず接続だけ保持する）。
async fn open_ws(addr: &str) -> std::io::Result<TcpStream> {
    let mut s = tokio::time::timeout(IO_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| timed_out())??;
    s.set_nodelay(true)?;
    let q = format!(
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    s.write_all(q.as_bytes()).await?;
    let mut buf = Vec::with_capacity(512);
    let mut b = [0u8; 512];
    while find(&buf, b"\r\n\r\n").is_none() {
        let n = tokio::time::timeout(IO_TIMEOUT, s.read(&mut b))
            .await
            .map_err(|_| timed_out())??;
        if n == 0 || buf.len() > 8192 {
            return Err(std::io::Error::other("upgrade response closed"));
        }
        buf.extend_from_slice(&b[..n]);
    }
    if !buf.starts_with(b"HTTP/1.1 101") {
        return Err(std::io::Error::other("upgrade not accepted (not 101)"));
    }
    Ok(s)
}

/// 受信済みバイト列のサーバ発フレーム（マスクなし）を順に読み、Close フレームがあれば true。
/// 途中で切れたフレームは未完として無視する。
fn has_close_frame(buf: &[u8]) -> bool {
    let mut i = 0usize;
    while i + 2 <= buf.len() {
        let opcode = buf[i] & 0x0f;
        let (len, hdr) = match buf[i + 1] & 0x7f {
            126 if i + 4 <= buf.len() => (u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize, 4),
            127 if i + 10 <= buf.len() => {
                let mut b = [0u8; 8];
                b.copy_from_slice(&buf[i + 2..i + 10]);
                (
                    usize::try_from(u64::from_be_bytes(b)).unwrap_or(usize::MAX),
                    10,
                )
            }
            126 | 127 => return false,
            n => (n as usize, 2),
        };
        if opcode == 0x8 {
            return true;
        }
        match i.checked_add(hdr).and_then(|x| x.checked_add(len)) {
            Some(next) if next <= buf.len() => i = next,
            _ => return false,
        }
    }
    false
}

/// 計測終了時点で WebSocket 接続が維持されているか。残っている受信データを読み切り、
/// EOF・通信エラー・Close フレームを検出したものは生存に数えない。
fn ws_still_open(s: &TcpStream) -> bool {
    let mut data: Vec<u8> = Vec::new();
    let mut b = [0u8; 4096];
    loop {
        match s.try_read(&mut b) {
            Ok(0) => return false,
            Ok(n) => {
                data.extend_from_slice(&b[..n]);
                if data.len() > 1 << 20 {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    !has_close_frame(&data)
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn req(path: &str, gzip: bool) -> Vec<u8> {
    let enc = if gzip {
        "Accept-Encoding: gzip\r\n"
    } else {
        ""
    };
    format!("GET {path} HTTP/1.1\r\nHost: bench\r\n{enc}\r\n").into_bytes()
}

/// JSON 文字列の中身として安全にする（引用符・バックスラッシュ・制御文字）。
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn pct(sorted: &[u32], p: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[i]
}

#[tokio::main(flavor = "multi_thread", worker_threads = 8)]
async fn main() {
    let a = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let wid = req("/wid", false);
    // WebSocket 接続は HTTP 負荷の前に確立して計測終了まで保持する。確立できなければ負荷を始めない。
    let mut ws_conns: Vec<TcpStream> = Vec::new();
    for _ in 0..a.ws {
        match open_ws(&a.addr).await {
            Ok(s) => ws_conns.push(s),
            Err(e) => {
                eprintln!("websocket upgrade failed: {e}");
                std::process::exit(1);
            }
        }
    }
    let ws_established = ws_conns.len();
    // 接続の確立と行き先の記録。
    let mut kept: Vec<Conn> = Vec::new();
    let mut held: Vec<Conn> = Vec::new();
    let mut placement: std::collections::BTreeMap<String, u64> = Default::default();
    let tries = if a.skew {
        a.conns.saturating_mul(a.tries_factor)
    } else {
        a.conns
    };
    let mut opened = 0usize;
    while opened < tries && kept.len() < a.conns {
        let mut c = match Conn::open(&a.addr).await {
            Ok(c) => c,
            Err(e) => {
                eprintln!("connect failed: {e}");
                std::process::exit(1);
            }
        };
        opened += 1;
        let name = match c.get(&wid).await {
            Ok((200, b)) => String::from_utf8_lossy(&b).to_string(),
            other => {
                eprintln!("/wid failed: {:?}", other.map(|(s, _)| s));
                std::process::exit(1);
            }
        };
        *placement.entry(name.clone()).or_default() += 1;
        if !a.skew || name.ends_with(&a.target) {
            kept.push(c);
        } else {
            held.push(c);
        }
    }
    let kept_n = kept.len();
    if kept_n < a.conns {
        // 要求した本数を確保できていない負荷は、偏りの計測として成立しない
        eprintln!(
            "connections shortfall: kept {kept_n} of {} (opened {opened})",
            a.conns
        );
        std::process::exit(1);
    }
    if let Some(p) = &a.ready_file
        && let Err(e) = std::fs::write(p, b"ready")
    {
        eprintln!("ready file write failed: {e}");
        std::process::exit(1);
    }
    let start = Instant::now() + Duration::from_millis(200);
    let warm_end = start + Duration::from_secs(a.warmup);
    let end = warm_end + Duration::from_secs(a.secs);
    let r = req(&a.path, a.gzip);
    let period = a
        .rate
        .map(|rate| Duration::from_secs_f64(kept_n as f64 / rate.max(1.0)));
    let mut tasks = Vec::new();
    let held_shared = std::sync::Arc::new(std::sync::Mutex::new(held));
    // 1 接続あたりの要求数上限（サーバ既定 1000）より少し手前で自分から張り直す。
    const PER_CONN: u32 = 900;
    for (i, mut c) in kept.into_iter().enumerate() {
        let r = r.clone();
        let (addr, skew, target) = (a.addr.clone(), a.skew, a.target.clone());
        let held = std::sync::Arc::clone(&held_shared);
        tasks.push(tokio::spawn(async move {
            let mut lat: Vec<u32> = Vec::new();
            let mut errs = 0u64;
            let mut on_conn = 0u32;
            let mut reconnects = 0u64;
            let mut done = 0u64;
            let mut next =
                start + period.map_or(Duration::ZERO, |p| p.mul_f64(i as f64 / kept_n as f64));
            tokio::time::sleep_until(start.into()).await;
            loop {
                if on_conn >= PER_CONN {
                    match acquire(&addr, skew, &target, &held).await {
                        Ok(n) => c = n,
                        Err(e) => {
                            errs += 1;
                            eprintln!("reconnect failed: {e}");
                            break;
                        }
                    }
                    on_conn = 0;
                    reconnects += 1;
                }
                let sched = if let Some(p) = period {
                    let s = next;
                    next += p;
                    // 計測窓の外の予定時刻は待たずに終える
                    if s >= end {
                        break;
                    }
                    if s > Instant::now() {
                        tokio::time::sleep_until(s.into()).await;
                    }
                    s
                } else {
                    Instant::now()
                };
                if sched >= end {
                    break;
                }
                on_conn += 1;
                match c.get(&r).await {
                    Ok((200, _)) => {
                        if sched >= warm_end {
                            lat.push(sched.elapsed().as_micros().min(u32::MAX as u128) as u32);
                            // 計測窓の内側で実際に完了した数（開ループの処理能力の確認用）
                            if Instant::now() < end {
                                done += 1;
                            }
                        }
                    }
                    other => {
                        errs += 1;
                        if errs == 1 {
                            eprintln!("request failed: {:?}", other.map(|(s, _)| s));
                        }
                        break;
                    }
                }
            }
            (lat, errs, reconnects, done)
        }));
    }
    let mut all: Vec<u32> = Vec::new();
    let mut errors = 0u64;
    let mut reconnects = 0u64;
    let mut done_total = 0u64;
    for t in tasks {
        match t.await {
            Ok((l, e, r, d)) => {
                all.extend(l);
                errors += e;
                reconnects += r;
                done_total += d;
            }
            Err(e) => {
                // タスクの異常終了（panic 等）を成功結果にしない
                eprintln!("task failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if all.is_empty() {
        // 1 件も計測できていない（全タスクが失敗した）結果を成功にしない
        eprintln!("no samples: all tasks failed (errors {errors})");
        std::process::exit(1);
    }
    // 計測終了時点で WS 接続が維持されているか（EOF・エラーは切断）。
    let mut ws_alive = 0usize;
    for s in &ws_conns {
        if ws_still_open(s) {
            ws_alive += 1;
        }
    }
    let held_n = held_shared.lock().map_or(0, |h| h.len());
    drop(held_shared);
    all.sort_unstable();
    let n = all.len();
    let placement_json = placement
        .iter()
        .map(|(k, v)| format!("\"{}\":{v}", esc(k)))
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{{\"mode\":\"{}\",\"target\":\"{}\",\"path\":\"{}\",\"conns_requested\":{},\"conns_used\":{},\"conns_opened\":{},\"held_idle\":{},\"reconnects\":{},\"rate\":{},\"secs\":{},\"requests\":{},\"errors\":{},\"rps\":{:.1},\"done_rps\":{:.1},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{},\"p999_us\":{},\"max_us\":{},\"ws_requested\":{},\"ws_established\":{},\"ws_alive\":{},\"placement\":{{{}}}}}",
        if a.skew { "skew" } else { "spread" },
        esc(&a.target),
        esc(&a.path),
        a.conns,
        kept_n,
        opened,
        held_n,
        reconnects,
        a.rate.map_or("null".to_string(), |r| format!("{r}")),
        a.secs,
        n,
        errors,
        n as f64 / a.secs as f64,
        done_total as f64 / a.secs as f64,
        pct(&all, 0.50),
        pct(&all, 0.90),
        pct(&all, 0.99),
        pct(&all, 0.999),
        all.last().copied().unwrap_or(0),
        a.ws,
        ws_established,
        ws_alive,
        placement_json
    );
    if ws_alive < a.ws {
        eprintln!("websocket connections lost: alive {ws_alive} of {}", a.ws);
        std::process::exit(1);
    }
    if errors > 0 {
        // 結果は出力済み。要求・再接続の失敗があった計測は呼び出し側へ失敗として伝える
        eprintln!("completed with {errors} errors");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::has_close_frame;

    #[test]
    fn close_frame_is_detected() {
        assert!(has_close_frame(&[0x88, 0x02, 0x03, 0xe8]));
    }

    #[test]
    fn close_after_other_frames_is_detected() {
        // text "hi" の後に Close
        assert!(has_close_frame(&[0x81, 0x02, b'h', b'i', 0x88, 0x00]));
    }

    #[test]
    fn data_and_ping_only_is_alive() {
        assert!(!has_close_frame(&[0x81, 0x02, b'h', b'i', 0x89, 0x00]));
        assert!(!has_close_frame(&[]));
    }

    #[test]
    fn truncated_frame_is_ignored() {
        assert!(!has_close_frame(&[0x81, 0x7e, 0x01]));
        assert!(!has_close_frame(&[0x81, 0x05, b'a']));
    }
}

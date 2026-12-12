//! M5 用の生ソケット閉ループ負荷クライアント。
//!
//! 接続ごとのタスクが「送信 → 応答 1 件の受信」を繰り返す。標準出力へ結果を JSON 1 行で出す。
//! 接続先は loopback のみ。締め切り時点で処理中だった要求は数えずエラーにもしない。
//!
//! 使い方: `reject-load --addr 127.0.0.1:3010 --path gate_401 --lifetime keep_alive
//!   --connections 64 --duration 10 [--timeout-ms 2000] [--threads 2]`

use reject_bench::{HeadParse, Lifetime, RejectPath, is_loopback_addr, parse_response_head};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout_at;

const MAX_CONNECTIONS: usize = 4096;

struct Args {
    addr: String,
    path: RejectPath,
    lifetime: Lifetime,
    connections: usize,
    duration: f64,
    timeout: Duration,
    threads: usize,
}

fn usage_exit(msg: &str) -> ! {
    eprintln!("エラー: {msg}");
    std::process::exit(2);
}

fn parse_args() -> Args {
    let mut addr = String::new();
    let (mut path, mut lifetime) = (None, None);
    let (mut connections, mut duration, mut timeout_ms, mut threads) =
        (64usize, 10.0f64, 2000u64, 2usize);
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let v = it
            .next()
            .unwrap_or_else(|| usage_exit(&format!("{flag} に値がありません")));
        match flag.as_str() {
            "--addr" => addr = v,
            "--path" => {
                path = Some(RejectPath::parse(&v).unwrap_or_else(|| usage_exit("未知の --path")))
            }
            "--lifetime" => {
                lifetime =
                    Some(Lifetime::parse(&v).unwrap_or_else(|| usage_exit("未知の --lifetime")))
            }
            "--connections" => {
                connections = v
                    .parse()
                    .unwrap_or_else(|_| usage_exit("--connections が整数でない"))
            }
            "--duration" => {
                duration = v
                    .parse()
                    .unwrap_or_else(|_| usage_exit("--duration が数値でない"))
            }
            "--timeout-ms" => {
                timeout_ms = v
                    .parse()
                    .unwrap_or_else(|_| usage_exit("--timeout-ms が整数でない"))
            }
            "--threads" => {
                threads = v
                    .parse()
                    .unwrap_or_else(|_| usage_exit("--threads が整数でない"))
            }
            _ => usage_exit(&format!("未知のオプション {flag}")),
        }
    }
    if !is_loopback_addr(&addr) {
        usage_exit("--addr は loopback のリテラル IP:port のみ");
    }
    let path = path.unwrap_or_else(|| usage_exit("--path が必要"));
    let lifetime = lifetime.unwrap_or_else(|| path.natural_lifetime());
    if !(1..=MAX_CONNECTIONS).contains(&connections) {
        usage_exit("--connections は 1..=4096");
    }
    if !(duration.is_finite() && duration > 0.0 && duration <= 3600.0) {
        usage_exit("--duration は 0 超 3600 以下");
    }
    if !(1..=64).contains(&threads) || timeout_ms == 0 {
        usage_exit("--threads は 1..=64、--timeout-ms は 1 以上");
    }
    Args {
        addr,
        path,
        lifetime,
        connections,
        duration,
        timeout: Duration::from_millis(timeout_ms),
        threads,
    }
}

#[derive(Default)]
struct Stats {
    completed: u64,
    unexpected_status: u64,
    conn_errors: u64,
    reconnects: u64,
    status_counts: BTreeMap<u16, u64>,
}

impl Stats {
    fn merge(&mut self, o: Stats) {
        self.completed += o.completed;
        self.unexpected_status += o.unexpected_status;
        self.conn_errors += o.conn_errors;
        self.reconnects += o.reconnects;
        for (k, v) in o.status_counts {
            *self.status_counts.entry(k).or_default() += v;
        }
    }
}

enum Outcome {
    /// 応答を 1 件受信した（ステータス、サーバが閉じる意思を示したか）。
    Done(u16, bool),
    /// 接続エラー（EOF・不正応答・I/O エラー）。
    Failed,
}

/// 要求 1 件を送り、応答 1 件を読み切る。
async fn exchange(stream: &mut TcpStream, req: &[u8], buf: &mut Vec<u8>) -> Outcome {
    if stream.write_all(req).await.is_err() {
        return Outcome::Failed;
    }
    buf.clear();
    let mut chunk = [0u8; 2048];
    loop {
        match parse_response_head(buf) {
            HeadParse::Invalid => return Outcome::Failed,
            HeadParse::Complete(h) => {
                if buf.len() >= h.head_len + h.content_length {
                    return Outcome::Done(h.status, h.close);
                }
            }
            HeadParse::Incomplete => {}
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return Outcome::Failed,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

async fn worker(a: &Args, deadline: tokio::time::Instant) -> Stats {
    let close_hdr = a.lifetime == Lifetime::ReconnectEach;
    let req = a.path.request_bytes(close_hdr);
    let expected = a.path.expected_status();
    let mut s = Stats::default();
    let mut conn: Option<TcpStream> = None;
    let mut buf = Vec::with_capacity(1024);
    while tokio::time::Instant::now() < deadline {
        if conn.is_none() {
            match timeout_at(deadline, TcpStream::connect(&a.addr)).await {
                Err(_) => break,
                Ok(Ok(c)) => {
                    let _ = c.set_nodelay(true);
                    conn = Some(c);
                }
                Ok(Err(_)) => {
                    s.conn_errors += 1;
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    continue;
                }
            }
        }
        let Some(stream) = conn.as_mut() else {
            continue;
        };
        let per_req = (tokio::time::Instant::now() + a.timeout).min(deadline);
        match timeout_at(per_req, exchange(stream, &req, &mut buf)).await {
            Err(_) => {
                // 締め切りによる打ち切りは数えない。要求のタイムアウトだけ接続エラーにする。
                if tokio::time::Instant::now() >= deadline {
                    break;
                }
                s.conn_errors += 1;
                conn = None;
                s.reconnects += 1;
            }
            Ok(Outcome::Failed) => {
                s.conn_errors += 1;
                conn = None;
                s.reconnects += 1;
            }
            Ok(Outcome::Done(status, server_close)) => {
                if tokio::time::Instant::now() > deadline {
                    break;
                }
                s.completed += 1;
                *s.status_counts.entry(status).or_default() += 1;
                if status != expected {
                    s.unexpected_status += 1;
                }
                if a.lifetime == Lifetime::ReconnectEach {
                    conn = None;
                    s.reconnects += 1;
                } else if server_close {
                    // サーバは 1 接続あたりの要求数上限（既定 1000）で `Connection: close` を返す。
                    // 正常な張り直しなのでエラーにしない（EOF など予告のない切断は Failed で数える）。
                    conn = None;
                    s.reconnects += 1;
                }
            }
        }
    }
    s
}

/// 自プロセスの utime+stime（clock tick）。Linux 以外・取得失敗は `None`。
fn self_cpu_jiffies() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
}

fn main() {
    let args = std::sync::Arc::new(parse_args());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(args.threads)
        .enable_all()
        .build()
        .unwrap_or_else(|e| usage_exit(&format!("ランタイム起動に失敗: {e}")));
    let started = Instant::now();
    let total = rt.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(args.duration);
        let mut tasks = Vec::with_capacity(args.connections);
        for _ in 0..args.connections {
            let a = args.clone();
            tasks.push(tokio::spawn(async move { worker(&a, deadline).await }));
        }
        let mut total = Stats::default();
        for t in tasks {
            if let Ok(s) = t.await {
                total.merge(s);
            }
        }
        total
    });
    let elapsed = started.elapsed().as_secs_f64().max(f64::MIN_POSITIVE);
    let counts: Vec<String> = total
        .status_counts
        .iter()
        .map(|(k, v)| format!("\"{k}\":{v}"))
        .collect();
    println!(
        "{{\"path\":\"{}\",\"lifetime\":\"{}\",\"connections\":{},\"duration_s\":{},\"elapsed_s\":{:.6},\"completed\":{},\"rps\":{:.3},\"status_counts\":{{{}}},\"unexpected_status\":{},\"conn_errors\":{},\"reconnects\":{},\"cpu_jiffies\":{}}}",
        args.path.name(),
        args.lifetime.name(),
        args.connections,
        args.duration,
        elapsed,
        total.completed,
        total.completed as f64 / args.duration,
        counts.join(","),
        total.unexpected_status,
        total.conn_errors,
        total.reconnects,
        self_cpu_jiffies().map_or("null".to_string(), |j| j.to_string())
    );
}

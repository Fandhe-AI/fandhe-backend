//! 固定応答サーバ 3 本（tokio 版・monoio epoll 版・monoio io_uring 版）の共通部品。
//!
//! 応答バイト列・ワーカ数の解決・リクエスト終端の検出だけを持つ。3 本の差が
//! 「ランタイム・I/O 方式」だけになるよう、ここで処理内容を 1 か所にそろえる。
#![forbid(unsafe_code)]

pub mod per_core;

/// fandhe の bench 用サーバ（`crates/core/examples/core-bench.rs`）の `GET /health` 応答と
/// 同一のバイト列。`Response::new(200, b"OK")` の直列化結果（Content-Type なし・
/// Date なし・Server なし、keep-alive のため `Connection: close` なし）。
///
/// 一致は `run-probe.sh` の `--check-bytes` が実サーバの生ソケット応答との `cmp` で検査する
/// （この定数を読解だけで信用しない）。
pub const RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK";

/// 既定の bind アドレス（`benches/lib/common.sh` の `BIND_ADDR` 契約と同じ）。
pub const DEFAULT_BIND: &str = "127.0.0.1:3100";

/// 受信バッファの初期容量。fandhe の既定（8 KiB 級）に近い値で、3 本で共通。
pub const READ_BUF: usize = 8192;

/// 受信バッファの上限。リクエストヘッドがこれを超えたら接続を閉じる
/// （固定応答サーバでも無制限に伸ばさない最小の DoS 対策）。
pub const MAX_HEAD: usize = 64 * 1024;

/// `BIND_ADDR` env（未設定なら [`DEFAULT_BIND`]）。
#[must_use]
pub fn bind_addr() -> String {
    std::env::var("BIND_ADDR").unwrap_or_else(|_| DEFAULT_BIND.to_string())
}

/// ワーカ数を `--workers N` 引数 → `PROBE_WORKERS` env → 論理 CPU 数の順で解決する。
/// 0・非数値は既定へ黙って丸めずエラーにする（計測条件の取り違え防止）。
///
/// # Errors
/// 指定値が正の整数でない場合。
pub fn workers() -> Result<usize, String> {
    let mut args = std::env::args().skip(1);
    let mut raw: Option<String> = None;
    while let Some(arg) = args.next() {
        if arg == "--workers" {
            raw = args.next();
        } else if let Some(v) = arg.strip_prefix("--workers=") {
            raw = Some(v.to_string());
        }
    }
    if raw.is_none() {
        raw = std::env::var("PROBE_WORKERS").ok();
    }
    match raw {
        Some(s) => match s.parse::<usize>() {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(format!("ワーカ数は正の整数で指定してください（現在: {s}）")),
        },
        None => std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .map_err(|e| format!("論理 CPU 数を取得できません: {e}")),
    }
}

/// `--check` 引数が指定されたか（ドライバが使えるかだけ確認して終了するモード）。
#[must_use]
pub fn is_check_mode() -> bool {
    std::env::args().skip(1).any(|a| a == "--check")
}

/// `\r\n\r\n` までの 1 リクエスト分の長さ（終端含む）を返す。未到達なら `None`。
#[must_use]
pub fn request_len(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_len_finds_terminator() {
        assert_eq!(request_len(b"GET / HTTP/1.1\r\n\r\n"), Some(18));
        assert_eq!(request_len(b"GET / HTTP/1.1\r\n"), None);
        assert_eq!(request_len(b""), None);
    }

    #[test]
    fn response_has_consistent_content_length() {
        let s = std::str::from_utf8(RESPONSE).unwrap();
        let (head, body) = s.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
    }
}

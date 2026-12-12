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

/// ヘッド長が [`MAX_HEAD`] を超えた（終端を含めて上限に収まらない）ことを示す。
#[derive(Debug, PartialEq, Eq)]
pub struct HeadTooLarge;

/// [`request_len`] に上限検査を足したもの。終端を含むヘッド長が [`MAX_HEAD`] を超える場合は
/// `Err`（呼び出し側は応答せず接続を閉じる）。読み取り量を [`read_room`] で絞っていれば
/// 通常は到達しないが、読み取り側の規則が崩れても超過ヘッドを受理しないための二重防御。
///
/// # Errors
/// 終端を含むヘッド長が [`MAX_HEAD`] を超える場合。
pub fn request_len_checked(buf: &[u8]) -> Result<Option<usize>, HeadTooLarge> {
    match request_len(buf) {
        Some(n) if n > MAX_HEAD => Err(HeadTooLarge),
        other => Ok(other),
    }
}

/// 未処理バイトが `len` のときに 1 回の read で読んでよい最大バイト数（`MAX_HEAD - len`）。
/// 0 なら、終端が見つかっていない以上ヘッドが上限超過なので接続を閉じる（`None`）。
/// 空き容量ではなくこの値で読み取りを絞ることで、`reserve` による容量拡大があっても
/// 未処理バイトが [`MAX_HEAD`] を超えない。
#[must_use]
pub fn read_room(len: usize) -> Option<usize> {
    match MAX_HEAD.saturating_sub(len) {
        0 => None,
        n => Some(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_room_is_remaining_head_budget() {
        assert_eq!(read_room(0), Some(MAX_HEAD));
        assert_eq!(read_room(65000), Some(MAX_HEAD - 65000));
        assert_eq!(read_room(MAX_HEAD), None);
        assert_eq!(read_room(MAX_HEAD + 1), None);
    }

    #[test]
    fn request_len_checked_rejects_oversized_head() {
        let mut ok = vec![b'a'; MAX_HEAD - 4];
        ok.extend_from_slice(b"\r\n\r\n");
        assert_eq!(request_len_checked(&ok), Ok(Some(MAX_HEAD)));
        let mut big = vec![b'a'; MAX_HEAD - 3];
        big.extend_from_slice(b"\r\n\r\n");
        assert_eq!(request_len_checked(&big), Err(HeadTooLarge));
        assert_eq!(request_len_checked(b"abc"), Ok(None));
    }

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

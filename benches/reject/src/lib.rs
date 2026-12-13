//! M5 拒否経路ハーネスの共通部品（経路表・テスト用ゲート・ハンドラ・応答パーサ）。
//!
//! 計測対象サーバ（`reject-server`）と負荷クライアント（`reject-load`）が同じ経路表を参照し、
//! 期待ステータスと接続寿命を一箇所に固定する。送るバイト列はすべてこのファイルの定数で、
//! 外部入力を混ぜない。

#![forbid(unsafe_code)]

use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestGate};
use fandhe_backend_core::server::Handler;
use fandhe_backend_http::extensions::RequestExtensions;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::HandlerFuture;
use std::net::IpAddr;

/// 接続寿命（結果 JSON の `axes.connection_lifetime`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
    /// 1 接続で要求を繰り返す。
    KeepAlive,
    /// 要求ごとに接続を閉じて張り直す。
    ReconnectEach,
}

impl Lifetime {
    /// スキーマ上の名前。
    pub fn name(self) -> &'static str {
        match self {
            Self::KeepAlive => "keep_alive",
            Self::ReconnectEach => "reconnect_each",
        }
    }

    /// 名前から解決する。
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "keep_alive" => Some(Self::KeepAlive),
            "reconnect_each" => Some(Self::ReconnectEach),
            _ => None,
        }
    }
}

/// 測る経路。`Healthy` は比の分母。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectPath {
    /// 正常応答（`GET /health` → 200）。
    Healthy,
    /// ゲート拒否 401。
    Gate401,
    /// ゲート拒否 403。
    Gate403,
    /// ゲート拒否 429（`Retry-After` 付き）。
    Gate429,
    /// ルート未一致 404。
    NotFound404,
    /// 過大 `Content-Length` による 413（ボディなし）。
    PayloadTooLarge413,
    /// 不正なヘッダ行による 400。
    Malformed400,
}

/// 全経路（`Healthy` を先頭に）。
pub const ALL_PATHS: [RejectPath; 7] = [
    RejectPath::Healthy,
    RejectPath::Gate401,
    RejectPath::Gate403,
    RejectPath::Gate429,
    RejectPath::NotFound404,
    RejectPath::PayloadTooLarge413,
    RejectPath::Malformed400,
];

/// 413 用に宣言する `Content-Length`（`MAX_BODY_BYTES` = 1 MiB を超える 1 GiB）。
pub const OVERSIZED_CONTENT_LENGTH: u64 = 1 << 30;

impl RejectPath {
    /// スキーマ（`resultM5.path`）上の名前。`Healthy` は `healthy`。
    pub fn name(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Gate401 => "gate_401",
            Self::Gate403 => "gate_403",
            Self::Gate429 => "gate_429",
            Self::NotFound404 => "not_found_404",
            Self::PayloadTooLarge413 => "payload_too_large_413",
            Self::Malformed400 => "malformed_400",
        }
    }

    /// 名前から解決する。
    pub fn parse(s: &str) -> Option<Self> {
        ALL_PATHS.iter().copied().find(|p| p.name() == s)
    }

    /// 期待ステータス。
    pub fn expected_status(self) -> u16 {
        match self {
            Self::Healthy => 200,
            Self::Gate401 => 401,
            Self::Gate403 => 403,
            Self::Gate429 => 429,
            Self::NotFound404 => 404,
            Self::PayloadTooLarge413 => 413,
            Self::Malformed400 => 400,
        }
    }

    /// サーバ側が本来とる接続寿命。413・400 は `Connection: close` の一発応答。
    pub fn natural_lifetime(self) -> Lifetime {
        match self {
            Self::PayloadTooLarge413 | Self::Malformed400 => Lifetime::ReconnectEach,
            _ => Lifetime::KeepAlive,
        }
    }

    /// 送るバイト列。`close` が真なら `Connection: close` を付ける（Healthy の reconnect_each 用）。
    pub fn request_bytes(self, close: bool) -> Vec<u8> {
        let conn = if close { "Connection: close\r\n" } else { "" };
        let simple = |target: &str| format!("GET {target} HTTP/1.1\r\nHost: bench\r\n{conn}\r\n");
        match self {
            Self::Healthy => simple("/health"),
            Self::Gate401 => simple("/reject/401"),
            Self::Gate403 => simple("/reject/403"),
            Self::Gate429 => simple("/reject/429"),
            Self::NotFound404 => simple("/not-found"),
            Self::PayloadTooLarge413 => format!(
                "POST /health HTTP/1.1\r\nHost: bench\r\n{conn}Content-Length: {OVERSIZED_CONTENT_LENGTH}\r\n\r\n"
            ),
            Self::Malformed400 => format!("GET /health HTTP/1.1\r\nHost: bench\r\nNoColonHeader\r\n{conn}\r\n"),
        }
        .into_bytes()
    }
}

/// 計測用ゲート。`/reject/{401,403,429}` を完全一致で拒否し、それ以外は許可する。
/// 実ゲートに近づけるため、拒否応答はリクエストごとに組み立てる。
pub struct TestRejectGate;

impl RequestGate for TestRejectGate {
    fn name(&self) -> &'static str {
        "reject-bench-gate"
    }

    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _ext: &mut RequestExtensions,
    ) -> GateOutcome {
        match head.target() {
            "/reject/401" => match Response::empty(401).with_header("WWW-Authenticate", "Bearer") {
                Ok(response) => GateOutcome::Reject { response },
                Err(_) => GateOutcome::reject(401, Vec::new()),
            },
            "/reject/403" => GateOutcome::reject(403, Vec::new()),
            "/reject/429" => match Response::empty(429).with_header("Retry-After", "1") {
                Ok(response) => GateOutcome::Reject { response },
                Err(_) => GateOutcome::reject(429, Vec::new()),
            },
            _ => GateOutcome::Allow,
        }
    }
}

/// `GET /health` → 200 `OK`（core-bench と同じバイト列）、それ以外は 404。
pub struct HealthHandler;

impl Handler for HealthHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> HandlerFuture {
        let response = if head.method() == "GET" && head.target() == "/health" {
            Response::new(200, b"OK".to_vec())
        } else {
            Response::empty(404)
        };
        Box::pin(std::future::ready(response))
    }
}

/// 応答ヘッドの上限。超えたら不正として扱う。
pub const MAX_RESPONSE_HEAD: usize = 8 * 1024;

/// 解析済み応答ヘッド。
#[derive(Debug, PartialEq, Eq)]
pub struct ResponseHead {
    /// ステータスコード。
    pub status: u16,
    /// `Content-Length`（無ければ 0）。
    pub content_length: usize,
    /// `Connection: close` が付いているか。
    pub close: bool,
    /// ヘッド全体のバイト数（空行まで）。
    pub head_len: usize,
}

/// 応答ヘッドの解析結果。
#[derive(Debug, PartialEq, Eq)]
pub enum HeadParse {
    /// まだヘッドが揃っていない。
    Incomplete,
    /// 解析できた。
    Complete(ResponseHead),
    /// 不正（上限超過・ステータス行不正等）。
    Invalid,
}

/// 応答ヘッドを解析する（sans-IO）。ステータス行・`Content-Length`・`Connection` だけを読む。
pub fn parse_response_head(buf: &[u8]) -> HeadParse {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if buf.len() > MAX_RESPONSE_HEAD {
            HeadParse::Invalid
        } else {
            HeadParse::Incomplete
        };
    };
    let head_len = end + 4;
    if head_len > MAX_RESPONSE_HEAD {
        return HeadParse::Invalid;
    }
    let Ok(text) = std::str::from_utf8(&buf[..end]) else {
        return HeadParse::Invalid;
    };
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.strip_prefix("HTTP/1.1 "))
        .and_then(|l| l.get(..3))
        .and_then(|s| s.parse::<u16>().ok());
    let Some(status) = status else {
        return HeadParse::Invalid;
    };
    let mut content_length = 0usize;
    let mut close = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return HeadParse::Invalid;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            match value.parse::<usize>() {
                Ok(n) => content_length = n,
                Err(_) => return HeadParse::Invalid,
            }
        } else if name.eq_ignore_ascii_case("connection") && value.eq_ignore_ascii_case("close") {
            close = true;
        }
    }
    HeadParse::Complete(ResponseHead {
        status,
        content_length,
        close,
        head_len,
    })
}

/// loopback のリテラル IP（127.0.0.0/8 か `::1`）だけを受け付ける。ホスト名は拒否する。
pub fn is_loopback_literal(host: &str) -> bool {
    host.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// `host:port` / `[::1]:port` の `SocketAddr` が loopback か。
pub fn is_loopback_addr(addr: &str) -> bool {
    addr.parse::<std::net::SocketAddr>()
        .map(|a| a.ip().is_loopback())
        .unwrap_or(false)
}

/// accept ループ（`fut`）を tokio の worker に載せて待つ。
///
/// `#[tokio::main]` の本体で直接 `.await` すると main スレッドで回り、接続を毎回張り直す経路では
/// main と worker の受け渡しで vCPU が空く（#1202）。`on_thread` には worker 上で最初に
/// 実行された時点のスレッド名を渡す（起動時の確認・テスト用）。
/// `fut` の panic は呼び出し側へそのまま伝播し、エラーは `io::Result` として返す。
pub async fn run_on_worker<F>(
    fut: F,
    on_thread: impl FnOnce(Option<&str>) + Send + 'static,
) -> std::io::Result<()>
where
    F: std::future::Future<Output = std::io::Result<()>> + Send + 'static,
{
    let task = tokio::spawn(async move {
        on_thread(std::thread::current().name());
        fut.await
    });
    match task.await {
        Ok(r) => r,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(e) => Err(std::io::Error::other(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::body::MAX_BODY_BYTES;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    fn parse(raw: &[u8]) -> Result<ParseOutcome, fandhe_backend_http::request::ParseError> {
        parse_request_head(raw)
    }

    #[test]
    fn oversized_length_exceeds_body_limit() {
        const { assert!(OVERSIZED_CONTENT_LENGTH > MAX_BODY_BYTES) };
    }

    #[test]
    fn well_formed_requests_parse() {
        for p in ALL_PATHS {
            if p == RejectPath::Malformed400 {
                continue;
            }
            for close in [false, true] {
                assert!(
                    matches!(
                        parse(&p.request_bytes(close)),
                        Ok(ParseOutcome::Complete { .. })
                    ),
                    "{}",
                    p.name()
                );
            }
        }
    }

    #[test]
    fn malformed_request_is_a_parse_error() {
        assert!(parse(&RejectPath::Malformed400.request_bytes(false)).is_err());
    }

    #[test]
    fn names_roundtrip() {
        for p in ALL_PATHS {
            assert_eq!(RejectPath::parse(p.name()), Some(p));
        }
        assert_eq!(RejectPath::parse("nope"), None);
        assert_eq!(Lifetime::parse("keep_alive"), Some(Lifetime::KeepAlive));
        assert_eq!(Lifetime::parse("x"), None);
    }

    #[test]
    fn gate_rejects_exact_targets_only() {
        let g = TestRejectGate;
        let ctx = GateContext::new(None);
        for (p, status) in [
            (RejectPath::Gate401, 401),
            (RejectPath::Gate403, 403),
            (RejectPath::Gate429, 429),
        ] {
            let Ok(ParseOutcome::Complete { head, .. }) = parse(&p.request_bytes(false)) else {
                panic!()
            };
            let mut ext = RequestExtensions::default();
            match g.check(&head, &ctx, &mut ext) {
                GateOutcome::Reject { response } => assert_eq!(response.status, status),
                GateOutcome::Allow => panic!("allowed {}", p.name()),
            }
        }
        for p in [RejectPath::Healthy, RejectPath::NotFound404] {
            let Ok(ParseOutcome::Complete { head, .. }) = parse(&p.request_bytes(false)) else {
                panic!()
            };
            let mut ext = RequestExtensions::default();
            assert!(matches!(g.check(&head, &ctx, &mut ext), GateOutcome::Allow));
        }
    }

    #[test]
    fn response_parser_boundaries() {
        assert_eq!(
            parse_response_head(b"HTTP/1.1 200 OK\r\nContent-Le"),
            HeadParse::Incomplete
        );
        let r = b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        assert_eq!(
            parse_response_head(r),
            HeadParse::Complete(ResponseHead {
                status: 429,
                content_length: 0,
                close: true,
                head_len: r.len()
            })
        );
        assert_eq!(parse_response_head(b"garbage\r\n\r\n"), HeadParse::Invalid);
        assert_eq!(
            parse_response_head(b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n"),
            HeadParse::Invalid
        );
        assert_eq!(
            parse_response_head(&vec![b'a'; MAX_RESPONSE_HEAD + 1]),
            HeadParse::Invalid
        );
    }

    #[test]
    fn loopback_guard() {
        assert!(is_loopback_literal("127.0.0.1"));
        assert!(is_loopback_literal("::1"));
        assert!(!is_loopback_literal("10.0.0.1"));
        assert!(!is_loopback_literal("localhost"));
        assert!(is_loopback_addr("127.0.0.1:3010"));
        assert!(is_loopback_addr("[::1]:3010"));
        assert!(!is_loopback_addr("0.0.0.0:3010"));
        assert!(!is_loopback_addr("example.com:80"));
    }
}

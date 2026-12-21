//! 拡張点 4 種と `finalize_response` 系（CORS・圧縮）の登録有無の全組合せで、
//! 同一リクエスト列に対する応答バイト列を現行実装の固定出力（golden）と比べる
//! ハーネス（イシュー #1102、性能改善計画 v4 の AC18・AC11）。
//!
//! 今後の L1 最適化（フラグ分岐・同期ハンドラ直呼び・時刻取得削減）が gate・
//! `map_response`・CORS・圧縮を黙って飛ばさないことの検出が目的。
//! - golden: `tests/golden/extension_matrix.golden`（LF・ASCII のみ、同一出力の組合せは 1 ブロック）。
//! - 正規化は `Date` の値（`<DATE>`）と gzip 本文（復号結果）のみ。
//! - golden とは別に、gate・`map_response`・CORS・圧縮・Middleware の通過を直接表明する。
//! - 再生成: `FANDHE_REGENERATE_GOLDEN=1 cargo test -p fandhe-backend-core
//!   --features cors,compression --test extension_matrix -- --ignored regenerate`。
//!   golden の書き換えは応答の変更を意図し PR 本文で理由を説明する場合に限る。
//! - `/sync`（`Router::route`）は同期ハンドラ直呼び経路（#1104）の受け皿。

use fandhe_backend_core::extension::RequestExtensions;
use fandhe_backend_core::interceptor::Interceptor;
use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_core::{
    GateContext, GateOutcome, Handler, Middleware, RequestGate, Server, UpgradeHandler,
    handle_connection,
};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::{HandlerFuture, Router};
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GOLDEN: &str = include_str!("golden/extension_matrix.golden");
const ORIGIN: &str = "https://app.example.com";

fn sync_body() -> Vec<u8> {
    format!("sync:{}", "s".repeat(123)).into_bytes()
}

fn async_body() -> Vec<u8> {
    format!("async:{}", "a".repeat(122)).into_bytes()
}

// --- 登録するテスト用実装 ---

#[derive(Default)]
struct Observed {
    gate_calls: AtomicUsize,
    mw_requests: AtomicUsize,
    mw_statuses: Mutex<Vec<u16>>,
}

struct CountingMiddleware(Arc<Observed>);
impl Middleware for CountingMiddleware {
    fn name(&self) -> &'static str {
        "matrix-mw"
    }
    fn on_request(&self, _head: &RequestHead) {
        self.0.mw_requests.fetch_add(1, Ordering::SeqCst);
    }
    fn on_response_with_status(&self, _head: &RequestHead, status: u16, _elapsed: Duration) {
        self.0.mw_statuses.lock().unwrap().push(status);
    }
}

struct MatrixUpgrade;
impl UpgradeHandler for MatrixUpgrade {
    fn name(&self) -> &'static str {
        "matrix-upgrade"
    }
    fn matches(&self, head: &RequestHead) -> bool {
        head.path() == "/upgrade"
    }
}

struct CountingGate(Arc<Observed>);
impl RequestGate for CountingGate {
    fn name(&self) -> &'static str {
        "matrix-gate"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        self.0.gate_calls.fetch_add(1, Ordering::SeqCst);
        if head.path() == "/deny" {
            GateOutcome::reject(403, b"denied".to_vec())
        } else {
            GateOutcome::Allow
        }
    }
}

struct MatrixInterceptor;
impl Interceptor for MatrixInterceptor {
    fn name(&self) -> &'static str {
        "matrix-interceptor"
    }
    fn intercept(&self, head: &RequestHead, _body: &[u8]) -> Option<Response> {
        if head.path() == "/redirect" {
            Response::redirect(302, "/target").ok()
        } else {
            None
        }
    }
    fn map_response(&self, _head: &RequestHead, response: Response) -> Response {
        response
            .with_header("X-Matrix-Mapped".to_string(), "1".to_string())
            .expect("固定ヘッダ値は検証済み")
    }
}

/// `/sync` は同期登録、`/async` は非同期登録、`/stream` は `handle_streaming`。
struct MatrixHandler(Router);
impl Handler for MatrixHandler {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        self.0.handle(head, body)
    }
    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        if head.path() != "/stream" {
            return None;
        }
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
        tokio::spawn(async move {
            let _ = writer.send(b"chunk-1".to_vec()).await;
            let _ = writer.send(b"chunk-2".to_vec()).await;
            let _ = writer.finish().await;
        });
        Some(response)
    }
}

fn matrix_router() -> Router {
    Router::new()
        .route("GET", "/sync", |_h, _b| {
            Response::new(200, sync_body()).with_content_type("text/plain")
        })
        .route_async("GET", "/async", |_h, _b| async {
            Response::new(200, async_body()).with_content_type("text/plain")
        })
}

// --- 組合せ ---

#[derive(Clone, Copy)]
struct Combo {
    mw: bool,
    up: bool,
    gate: bool,
    ic: bool,
    cors: bool,
    gz: bool,
}

impl Combo {
    fn key(&self) -> String {
        format!(
            "mw{}.up{}.gate{}.ic{}.cors{}.gz{}",
            self.mw as u8,
            self.up as u8,
            self.gate as u8,
            self.ic as u8,
            self.cors as u8,
            self.gz as u8
        )
    }
}

/// feature で有効にできない軸は未登録のみ。
fn combos() -> Vec<Combo> {
    let cors_axis: &[bool] = if cfg!(feature = "cors") {
        &[false, true]
    } else {
        &[false]
    };
    let gz_axis: &[bool] = if cfg!(feature = "compression") {
        &[false, true]
    } else {
        &[false]
    };
    let mut out = Vec::new();
    for bits in 0..16u8 {
        for &cors in cors_axis {
            for &gz in gz_axis {
                out.push(Combo {
                    mw: bits & 1 != 0,
                    up: bits & 2 != 0,
                    gate: bits & 4 != 0,
                    ic: bits & 8 != 0,
                    cors,
                    gz,
                });
            }
        }
    }
    out
}

fn build_server(c: Combo, obs: &Arc<Observed>) -> Server {
    let server = Server::new().handler(MatrixHandler(matrix_router()));
    let server = if c.mw {
        server.middleware(CountingMiddleware(obs.clone()))
    } else {
        server
    };
    let server = if c.up {
        server.upgrade_handler(MatrixUpgrade)
    } else {
        server
    };
    let server = if c.gate {
        server.gate(CountingGate(obs.clone()))
    } else {
        server
    };
    let server = if c.ic {
        server.interceptor(MatrixInterceptor)
    } else {
        server
    };
    #[cfg(feature = "cors")]
    let server = if c.cors {
        server.cors(
            fandhe_backend_core::plugin_cors::CorsConfig::builder()
                .allow_origin(ORIGIN)
                .build()
                .unwrap(),
        )
    } else {
        server
    };
    #[cfg(feature = "compression")]
    let server = if c.gz {
        server.compression(
            fandhe_backend_core::plugin_compression::CompressionConfig::builder()
                .min_size(64)
                .build(),
        )
    } else {
        server
    };
    server
}

// --- シナリオ ---

struct Scenario {
    name: &'static str,
    request: Vec<u8>,
    paths: Vec<&'static str>,
}

const UPGRADE_HEADERS: &str = "Upgrade: websocket\r\nConnection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n";

fn request(path: &str, version: &str, extra: &str) -> String {
    format!(
        "GET {path} {version}\r\nHost: h\r\nOrigin: {ORIGIN}\r\nAccept-Encoding: gzip\r\n{extra}\r\n"
    )
}

fn single(name: &'static str, path: &'static str, version: &str) -> Scenario {
    Scenario {
        name,
        request: request(path, version, "Connection: close\r\n").into_bytes(),
        paths: vec![path],
    }
}

fn scenarios() -> Vec<Scenario> {
    let pipeline_paths = [
        "/sync",
        "/deny",
        "/async",
        "/redirect",
        "/stream",
        "/missing",
        "/upgrade",
    ];
    let pipeline: String = pipeline_paths
        .iter()
        .map(|p| {
            request(
                p,
                "HTTP/1.1",
                if *p == "/upgrade" {
                    UPGRADE_HEADERS
                } else {
                    ""
                },
            )
        })
        .collect();
    vec![
        single("sync", "/sync", "HTTP/1.1"),
        single("async", "/async", "HTTP/1.1"),
        single("not_found", "/missing", "HTTP/1.1"),
        single("redirect", "/redirect", "HTTP/1.1"),
        single("gate_reject", "/deny", "HTTP/1.1"),
        single("stream_http11", "/stream", "HTTP/1.1"),
        single("stream_http10", "/stream", "HTTP/1.0"),
        Scenario {
            name: "upgrade",
            request: request("/upgrade", "HTTP/1.1", UPGRADE_HEADERS).into_bytes(),
            paths: vec!["/upgrade"],
        },
        Scenario {
            name: "pipeline",
            request: pipeline.into_bytes(),
            paths: pipeline_paths.to_vec(),
        },
    ]
}

async fn run(server: &Server, request: &[u8]) -> Vec<u8> {
    let (mut client, server_stream) = tokio::io::duplex(1 << 20);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, server_stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    out
}

// --- 応答の解析と正規化 ---

struct Resp {
    status: u16,
    head_lines: Vec<String>,
    body: Vec<u8>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.head_lines.iter().skip(1).find_map(|l| {
            let (n, v) = l.split_once(": ")?;
            n.eq_ignore_ascii_case(name).then_some(v)
        })
    }

    /// `Content-Length` 枠の本文を、gzip なら復号して返す。
    fn decoded_body(&self) -> Result<Vec<u8>, String> {
        if self.header("content-encoding") != Some("gzip") {
            return Ok(self.body.clone());
        }
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&self.body[..])
            .read_to_end(&mut out)
            .map_err(|e| format!("gzip 復号失敗: {e}"))?;
        Ok(out)
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 受信バイト列を応答単位に分割する。解析できなければ `Err`（fail-closed）。
fn parse_responses(raw: &[u8]) -> Result<Vec<Resp>, String> {
    let mut rest = raw;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let end = find(rest, b"\r\n\r\n").ok_or("ヘッド終端なし")?;
        let head = std::str::from_utf8(&rest[..end]).map_err(|e| e.to_string())?;
        let head_lines: Vec<String> = head.split("\r\n").map(str::to_string).collect();
        let status: u16 = head_lines[0]
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or("ステータス行が不正")?;
        let mut resp = Resp {
            status,
            head_lines,
            body: Vec::new(),
        };
        rest = &rest[end + 4..];
        let take = if status < 200 || status == 204 || status == 304 {
            0
        } else if let Some(len) = resp.header("content-length") {
            let len: usize = len.parse().map_err(|_| "Content-Length が不正")?;
            if rest.len() < len {
                return Err("本文が Content-Length に満たない".into());
            }
            len
        } else if resp
            .header("transfer-encoding")
            .is_some_and(|v| v.eq_ignore_ascii_case("chunked"))
        {
            chunked_len(rest)?
        } else {
            rest.len()
        };
        resp.body = rest[..take].to_vec();
        rest = &rest[take..];
        out.push(resp);
    }
    Ok(out)
}

/// chunked 本文（終端チャンクとトレーラ終端を含む）のバイト長。
fn chunked_len(buf: &[u8]) -> Result<usize, String> {
    let mut pos = 0;
    loop {
        let line_end = find(&buf[pos..], b"\r\n").ok_or("chunk サイズ行の終端なし")?;
        let size_str = std::str::from_utf8(&buf[pos..pos + line_end]).map_err(|e| e.to_string())?;
        let size = usize::from_str_radix(size_str.split(';').next().unwrap().trim(), 16)
            .map_err(|_| "chunk サイズが不正")?;
        pos += line_end + 2;
        if size == 0 {
            let trailer_end = find(&buf[pos - 2..], b"\r\n\r\n").ok_or("chunked の終端なし")?;
            return Ok(pos - 2 + trailer_end + 4);
        }
        if buf.len() < pos + size + 2 {
            return Err("chunk 本文が足りない".into());
        }
        pos += size + 2;
    }
}

/// `Date` の値と gzip 本文のみを正規化した応答バイト列。
fn normalize(resp: &Resp) -> Result<Vec<u8>, String> {
    let gz = resp.header("content-encoding") == Some("gzip");
    let mut out = Vec::new();
    for (i, line) in resp.head_lines.iter().enumerate() {
        let name = line.split_once(": ").map(|(n, _)| n.to_ascii_lowercase());
        let rewritten = match (i, name.as_deref()) {
            (0, _) => line.clone(),
            (_, Some("date")) => "Date: <DATE>".to_string(),
            (_, Some("content-length")) if gz => "Content-Length: <GZIP-LEN>".to_string(),
            _ => line.clone(),
        };
        out.extend_from_slice(rewritten.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    if gz {
        out.extend_from_slice(b"<GZIP:");
        out.extend_from_slice(&resp.decoded_body()?);
        out.push(b'>');
    } else {
        out.extend_from_slice(&resp.body);
    }
    Ok(out)
}

/// 1 行 1 要素（`|` 前置）の LF・ASCII のみの描画。
fn render(bytes: &[u8]) -> String {
    let escaped = bytes.escape_ascii().to_string();
    escaped
        .split_inclusive("\\n")
        .map(|seg| format!("|{seg}\n"))
        .collect()
}

// --- 直接アサーション（golden とは独立） ---

fn check_invariants(c: Combo, sc: &Scenario, resps: &[Resp], obs: &Observed) {
    let ctx = format!("{} / {}", sc.name, c.key());
    assert_eq!(resps.len(), sc.paths.len(), "応答数 ({ctx})");
    let n = sc.paths.len();
    if c.gate {
        assert_eq!(
            obs.gate_calls.load(Ordering::SeqCst),
            n,
            "全リクエストが gate を通る ({ctx})"
        );
    }
    if c.mw {
        assert_eq!(
            obs.mw_requests.load(Ordering::SeqCst),
            n,
            "on_request 回数 ({ctx})"
        );
    }
    let mut expected_statuses: Vec<u16> = resps.iter().map(|r| r.status).collect();
    if c.up && sc.paths.last() == Some(&"/upgrade") {
        expected_statuses.pop(); // Upgrade の 501 は on_response_with_status を呼ばない現行契約
    }
    if c.mw {
        assert_eq!(
            *obs.mw_statuses.lock().unwrap(),
            expected_statuses,
            "観測ステータス ({ctx})"
        );
    }
    for (path, r) in sc.paths.iter().zip(resps) {
        let rejected = c.gate && *path == "/deny";
        let upgraded = c.up && *path == "/upgrade";
        let exempt = rejected || upgraded; // map_response・finalize を経ない直接送出
        let pctx = format!("{path} ({ctx})");
        assert_eq!(
            r.header("x-matrix-mapped").is_some(),
            c.ic && !exempt,
            "map_response {pctx}"
        );
        assert_eq!(
            r.header("access-control-allow-origin"),
            (c.cors && !exempt).then_some(ORIGIN),
            "CORS {pctx}"
        );
        let want = match *path {
            "/deny" if c.gate => 403,
            "/upgrade" if c.up => 501,
            "/redirect" if c.ic => 302,
            "/sync" | "/async" | "/stream" => 200,
            _ => 404,
        };
        assert_eq!(r.status, want, "status {pctx}");
        if c.ic && *path == "/redirect" {
            assert_eq!(r.header("location"), Some("/target"), "Location {pctx}");
        }
        let gzipped = r.header("content-encoding") == Some("gzip");
        let compressible = matches!(*path, "/sync" | "/async");
        assert_eq!(gzipped, c.gz && compressible, "圧縮 {pctx}");
        let want_body = match *path {
            "/sync" => Some(sync_body()),
            "/async" => Some(async_body()),
            _ => None,
        };
        if let Some(b) = want_body {
            assert_eq!(r.decoded_body().unwrap(), b, "本文 {pctx}");
        }
    }
}

/// 現在の feature 構成で作れる全組合せ x シナリオの `(scenario, key, 描画)`。
async fn collect() -> Vec<(&'static str, String, String)> {
    let mut out = Vec::new();
    for sc in scenarios() {
        for c in combos() {
            let obs = Arc::new(Observed::default());
            let server = build_server(c, &obs);
            let raw = run(&server, &sc.request).await;
            let resps = parse_responses(&raw).unwrap_or_else(|e| {
                panic!(
                    "応答を解析できない: {e} ({} / {}): {}",
                    sc.name,
                    c.key(),
                    raw.escape_ascii()
                )
            });
            check_invariants(c, &sc, &resps, &obs);
            let mut bytes = Vec::new();
            for r in &resps {
                bytes.extend(normalize(r).unwrap_or_else(|e| panic!("正規化失敗: {e}")));
            }
            out.push((sc.name, c.key(), render(&bytes)));
        }
    }
    out
}

// --- golden の読み書き ---

fn parse_golden(text: &str) -> BTreeMap<(String, String), String> {
    let mut map = BTreeMap::new();
    let mut scenario = String::new();
    let mut keys: Vec<String> = Vec::new();
    let mut body = String::new();
    let mut flush = |scenario: &str, keys: &mut Vec<String>, body: &mut String| {
        for k in keys.drain(..) {
            let dup = map.insert((scenario.to_string(), k.clone()), body.clone());
            assert!(dup.is_none(), "golden に重複エントリ: {scenario} / {k}");
        }
        body.clear();
    };
    for line in text.replace('\r', "").lines() {
        if let Some(name) = line.strip_prefix("=== scenario: ") {
            flush(&scenario, &mut keys, &mut body);
            scenario = name.to_string();
        } else if let Some(list) = line.strip_prefix("--- combos: ") {
            flush(&scenario, &mut keys, &mut body);
            keys = list.split_whitespace().map(str::to_string).collect();
        } else if let Some(rest) = line.strip_prefix('|') {
            body.push_str(&format!("|{rest}\n"));
        }
    }
    flush(&scenario, &mut keys, &mut body);
    map
}

fn write_golden(entries: &[(&'static str, String, String)]) -> String {
    let mut out = String::from(
        "# 拡張点 x finalize_response 組合せの応答 golden（tests/extension_matrix.rs が生成・照合）。\n\
         # 正規化は Date の値と gzip 本文のみ。手で編集せず、再生成手順はテストの冒頭 doc を参照。\n",
    );
    let mut order: Vec<&str> = Vec::new();
    for (s, _, _) in entries {
        if !order.contains(s) {
            order.push(s);
        }
    }
    for s in order {
        out.push_str(&format!("\n=== scenario: {s}\n"));
        let mut groups: Vec<(&String, Vec<&String>)> = Vec::new();
        for (_, k, r) in entries.iter().filter(|(sc, _, _)| *sc == s) {
            match groups.iter_mut().find(|(gr, _)| *gr == r) {
                Some((_, ks)) => ks.push(k),
                None => groups.push((r, vec![k])),
            }
        }
        for (r, ks) in groups {
            let keys: Vec<&str> = ks.iter().map(|k| k.as_str()).collect();
            out.push_str(&format!("--- combos: {}\n{r}", keys.join(" ")));
        }
    }
    out
}

#[tokio::test]
async fn responses_match_golden_for_all_combinations() {
    let golden = parse_golden(GOLDEN);
    let actual = collect().await;
    let mut failures = Vec::new();
    for (s, k, r) in &actual {
        match golden.get(&(s.to_string(), k.clone())) {
            Some(g) if g == r => {}
            Some(g) => failures.push(format!("不一致: {s} / {k}\n--- 期待\n{g}--- 実際\n{r}")),
            None => failures.push(format!("golden に無い組合せ: {s} / {k}")),
        }
    }
    if cfg!(all(feature = "cors", feature = "compression")) {
        assert_eq!(
            golden.len(),
            actual.len(),
            "golden に未使用または不足のエントリがある"
        );
    }
    assert!(
        failures.is_empty(),
        "{} 件の応答が golden と異なる（先頭 3 件）:\n{}",
        failures.len(),
        failures
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[tokio::test]
#[ignore = "golden 再生成用。FANDHE_REGENERATE_GOLDEN=1 と cors,compression の両 feature が必要"]
async fn regenerate_extension_matrix_golden() {
    assert!(
        std::env::var("FANDHE_REGENERATE_GOLDEN").as_deref() == Ok("1"),
        "FANDHE_REGENERATE_GOLDEN=1 が必要"
    );
    if !cfg!(all(feature = "cors", feature = "compression")) {
        panic!(
            "全組合せを出すには --features cors,compression が必要（一部だけの golden は書かない）"
        );
    }
    let text = write_golden(&collect().await);
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/extension_matrix.golden"
    );
    std::fs::write(path, text).unwrap();
}

// --- パーサ・正規化の単体テスト ---

#[test]
fn parser_splits_content_length_chunked_and_close_delimited() {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 200 OK\r\n\
Transfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\nHTTP/1.0 200 OK\r\n\r\nrest";
    let r = parse_responses(raw).unwrap();
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].body, b"ok");
    assert_eq!(r[1].body, b"3\r\nabc\r\n0\r\n\r\n");
    assert_eq!(r[2].body, b"rest");
}

#[test]
fn parser_rejects_truncated_input() {
    assert!(parse_responses(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab").is_err());
    assert!(
        parse_responses(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n")
            .is_err()
    );
    assert!(parse_responses(b"HTTP/1.1 200 OK\r\nContent-Length: 1").is_err());
}

#[test]
fn normalize_replaces_date_case_insensitively() {
    let raw =
        b"HTTP/1.1 200 OK\r\ndate: Sun, 06 Nov 1994 08:49:37 GMT\r\nContent-Length: 1\r\n\r\nx";
    let r = &parse_responses(raw).unwrap()[0];
    let n = String::from_utf8(normalize(r).unwrap()).unwrap();
    assert!(n.contains("Date: <DATE>\r\n") && !n.contains("1994"), "{n}");
}

#[test]
fn normalize_decodes_gzip_body() {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(b"hello").unwrap();
    let gz = enc.finish().unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        gz.len()
    )
    .into_bytes();
    raw.extend(&gz);
    let r = &parse_responses(&raw).unwrap()[0];
    let n = String::from_utf8(normalize(r).unwrap()).unwrap();
    assert!(
        n.contains("Content-Length: <GZIP-LEN>") && n.ends_with("<GZIP:hello>"),
        "{n}"
    );
}

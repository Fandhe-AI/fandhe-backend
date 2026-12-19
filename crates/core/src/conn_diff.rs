//! 接続レベルの差分ハーネス。新経路（`handle_connection`）と凍結した旧経路
//! （`legacy_connection`）に同じ入力を与え、観測が一致することを確かめる。
//!
//! - 入力: [`ConnCase`]（フラグ・分割・書き込み上限・送信バイト列）
//! - 観測: [`Observation`]（要求列・応答バイト・閉じた時点）
//! - 時間は仮想時間。stall の read timeout も決定的に終わる
//!
//! `cfg(any(test, fuzzing))` のみ。詳細は `docs/design/fuzzing.md` を参照。

// fuzz クレート向けの公開面は `cfg(fuzzing)` でのみ使われる。
#![cfg_attr(not(fuzzing), allow(dead_code))]

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::extension::{GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate};
use crate::server::{Handler, Server, handle_connection};
use crate::streaming::StreamingResponse;

/// 送信が尽きた後の挙動。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tail {
    /// EOF を返す。
    Eof,
    /// Pending のまま（read timeout で閉じる経路）。
    Stall,
}

/// 差分実行 1 件分の入力。
#[derive(Debug, Clone)]
pub struct ConnCase {
    /// ハンドラ種別・tail・サーバ設定のフラグ（`from_bytes` の表を参照）。
    pub flags: u8,
    /// read ごとに渡すチャンク（空チャンクなし）。
    pub chunks: Vec<Vec<u8>>,
    /// 1 回の write で受け付ける最大バイト数（0 は無制限）。
    pub write_cap: usize,
    /// read / write のたびに 1 回 Pending を挟むか（`from_bytes` では常に false）。
    pub yield_io: bool,
}

impl ConnCase {
    /// バイト列から決定的にデコードする（どの入力でも panic しない）。
    ///
    /// 並び: `flags`, 分割数 n（最大 32）, n 個の長さ（値 + 1）, 書き込み上限, 残りが送信バイト列。
    /// flags: bit0-1 ハンドラ（0 記録 / 1 ボディ非参照 / 2 streaming / 3 `/deny` を gate 拒否）,
    /// bit2 stall, bit3 keep_alive 無効, bit4-5 要求数上限（既定/1/2/3）, bit6 ボディ上限 16。
    #[must_use]
    pub fn from_bytes(data: &[u8]) -> Self {
        let flags = data.first().copied().unwrap_or(0);
        let n = usize::from(data.get(1).copied().unwrap_or(0)).min(32);
        let lens_end = (2 + n).min(data.len());
        let lens = data.get(2..lens_end).unwrap_or(&[]);
        let write_cap = usize::from(data.get(2 + n).copied().unwrap_or(0));
        let mut rest = data.get(3 + n..).unwrap_or(&[]);
        let mut chunks = Vec::new();
        for &l in lens {
            let take = (usize::from(l) + 1).min(rest.len());
            if take == 0 {
                break;
            }
            chunks.push(rest[..take].to_vec());
            rest = &rest[take..];
        }
        if !rest.is_empty() {
            chunks.push(rest.to_vec());
        }
        Self {
            flags,
            chunks,
            write_cap,
            yield_io: false,
        }
    }

    fn tail(&self) -> Tail {
        if self.flags & 0b100 != 0 {
            Tail::Stall
        } else {
            Tail::Eof
        }
    }

    fn server(&self, events: &Arc<Mutex<Vec<String>>>) -> Server {
        let mut server = Server::new()
            .keep_alive(self.flags & 0b1000 == 0)
            .handler(RecordingHandler {
                kind: self.flags & 0b11,
                events: Arc::clone(events),
            })
            .middleware(RecordingMiddleware {
                events: Arc::clone(events),
            });
        match (self.flags >> 4) & 0b11 {
            1 => server = server.max_requests_per_connection(1),
            2 => server = server.max_requests_per_connection(2),
            3 => server = server.max_requests_per_connection(3),
            _ => {}
        }
        if self.flags & 0b100_0000 != 0 {
            server = server.max_body_bytes(16);
        }
        if self.flags & 0b11 == 3 {
            server = server.gate(DenyGate);
        }
        server
    }
}

/// 比較対象の観測。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    /// ハンドラ・middleware が見た事象の列。
    pub events: Vec<String>,
    /// 書き込まれた全バイト（`Date` 値は固定化済み）。
    pub written: Vec<u8>,
    /// 閉じるまでに読み取った入力バイト数。
    pub consumed: usize,
    /// `poll_shutdown` が呼ばれたか。
    pub shutdown: bool,
    /// 仮想時間の上限内に終了したか。
    pub finished: bool,
    /// 終了までの仮想時間（即時に閉じたか read timeout で閉じたかの区別）。
    pub elapsed: Duration,
    /// read を呼んだ時点の（読み取り済み入力, 書き込み済み応答）のバイト数。連続する重複は除く。
    pub reads: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Record {
    written: Vec<u8>,
    consumed: usize,
    shutdown: bool,
    reads: Vec<(usize, usize)>,
}

/// 台本どおりに read を返し、write を記録するストリーム。
pub struct ScriptedStream {
    chunks: Vec<Vec<u8>>,
    idx: usize,
    off: usize,
    tail: Tail,
    write_cap: usize,
    yield_io: bool,
    yielded: bool,
    rec: Arc<Mutex<Record>>,
}

/// `ScriptedStream` の記録を、ストリーム移譲後も読むためのハンドル。
pub struct StreamProbe(Arc<Mutex<Record>>);

impl StreamProbe {
    /// これまでに書き込まれたバイト列。
    #[must_use]
    pub fn written(&self) -> Vec<u8> {
        self.0.lock().map(|r| r.written.clone()).unwrap_or_default()
    }

    /// これまでに読み取られた入力バイト数。
    #[must_use]
    pub fn consumed(&self) -> usize {
        self.0.lock().map(|r| r.consumed).unwrap_or(0)
    }
}

impl ScriptedStream {
    /// `case` の台本からストリームと記録ハンドルを作る。
    #[must_use]
    pub fn from_case(case: &ConnCase) -> (Self, StreamProbe) {
        let rec = Arc::new(Mutex::new(Record::default()));
        let stream = Self {
            chunks: case.chunks.clone(),
            idx: 0,
            off: 0,
            tail: case.tail(),
            write_cap: case.write_cap,
            yield_io: case.yield_io,
            yielded: false,
            rec: Arc::clone(&rec),
        };
        (stream, StreamProbe(rec))
    }

    /// `yield_io` のとき、2 回に 1 回 Pending にする（起床は予約済み）。
    fn yield_once(&mut self, cx: &Context<'_>) -> bool {
        self.yielded = self.yield_io && !self.yielded;
        if self.yielded {
            cx.waker().wake_by_ref();
        }
        self.yielded
    }
}

impl AsyncRead for ScriptedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = &mut *self;
        if let Ok(mut r) = this.rec.lock() {
            let at = (r.consumed, r.written.len());
            if r.reads.last() != Some(&at) {
                r.reads.push(at);
            }
        }
        if this.yield_once(cx) {
            return Poll::Pending;
        }
        if this.idx >= this.chunks.len() {
            return match this.tail {
                Tail::Eof => Poll::Ready(Ok(())),
                Tail::Stall => Poll::Pending,
            };
        }
        let chunk = &this.chunks[this.idx];
        let n = (chunk.len() - this.off).min(buf.remaining());
        buf.put_slice(&chunk[this.off..this.off + n]);
        this.off += n;
        if this.off == chunk.len() {
            this.idx += 1;
            this.off = 0;
        }
        if let Ok(mut r) = this.rec.lock() {
            r.consumed += n;
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for ScriptedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.yield_once(cx) {
            return Poll::Pending;
        }
        let n = if self.write_cap == 0 {
            buf.len()
        } else {
            buf.len().min(self.write_cap)
        };
        if let Ok(mut r) = self.rec.lock() {
            r.written.extend_from_slice(&buf[..n]);
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        if let Ok(mut r) = self.rec.lock() {
            r.shutdown = true;
        }
        Poll::Ready(Ok(()))
    }
}

struct RecordingHandler {
    kind: u8,
    events: Arc<Mutex<Vec<String>>>,
}

impl RecordingHandler {
    fn record(&self, head: &RequestHead, body: &[u8]) {
        let line = format!(
            "handle {} {} {:?} body={}",
            head.method(),
            head.target(),
            head.version,
            body.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        if let Ok(mut e) = self.events.lock() {
            e.push(line);
        }
    }
}

impl Handler for RecordingHandler {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        self.record(head, body);
        let resp = if self.kind == 1 {
            Response::new(200, b"fixed".to_vec())
        } else {
            Response::new(200, format!("len={}", body.len()).into_bytes())
        };
        Box::pin(async move { resp })
    }

    fn handle_streaming(&self, head: &RequestHead, body: &[u8]) -> Option<StreamingResponse> {
        if self.kind != 2 {
            return None;
        }
        self.record(head, body);
        let (resp, writer) = StreamingResponse::new(200);
        tokio::spawn(async move {
            let _ = writer.send(b"ab".to_vec()).await;
            let _ = writer.send(b"cd".to_vec()).await;
            let _ = writer.finish().await;
        });
        Some(resp)
    }
}

struct RecordingMiddleware {
    events: Arc<Mutex<Vec<String>>>,
}

impl Middleware for RecordingMiddleware {
    fn name(&self) -> &'static str {
        "conn-diff-recorder"
    }

    fn on_request(&self, head: &RequestHead) {
        if let Ok(mut e) = self.events.lock() {
            e.push(format!("on_request {} {}", head.method(), head.target()));
        }
    }

    fn on_response_with_status(&self, head: &RequestHead, status: u16, _elapsed: Duration) {
        if let Ok(mut e) = self.events.lock() {
            e.push(format!(
                "on_response {} {} {status}",
                head.method(),
                head.target()
            ));
        }
    }
}

struct DenyGate;

impl RequestGate for DenyGate {
    fn name(&self) -> &'static str {
        "conn-diff-deny"
    }

    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        _extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        if head.target().starts_with("/deny") {
            GateOutcome::Reject {
                response: Response::empty(403),
            }
        } else {
            GateOutcome::Allow
        }
    }
}

/// `Date: <値>` の値を固定文字列へ置き換える（秒境界での不一致を避ける）。
fn normalize_date(bytes: &[u8]) -> Vec<u8> {
    const NEEDLE: &[u8] = b"\r\nDate: ";
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(NEEDLE) {
            out.extend_from_slice(NEEDLE);
            out.extend_from_slice(b"<date>");
            i += NEEDLE.len();
            while i < bytes.len() && bytes[i] != b'\r' {
                i += 1;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Path {
    New,
    Legacy,
}

fn observe(case: &ConnCase, path: Path) -> Observation {
    let events = Arc::new(Mutex::new(Vec::new()));
    let server = case.server(&events);
    let (stream, probe) = ScriptedStream::from_case(case);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("差分ハーネスのランタイム構築に失敗");
    let (finished, elapsed) = rt.block_on(async {
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let run = async {
            match path {
                Path::New => handle_connection(&server, stream).await,
                Path::Legacy => {
                    crate::server::legacy_connection::handle_connection_legacy(&server, stream)
                        .await;
                }
            }
        };
        let finished = tokio::time::timeout(Duration::from_secs(3600), run)
            .await
            .is_ok();
        (finished, started.elapsed())
    });
    // 後続の spawn 済みタスクを捨てる（streaming の producer）。
    drop(rt);
    let events = events.lock().expect("events の lock").clone();
    let (written, consumed, shutdown, reads) = {
        let r = probe.0.lock().expect("probe の lock");
        (
            normalize_date(&r.written),
            r.consumed,
            r.shutdown,
            r.reads.clone(),
        )
    };
    Observation {
        events,
        written,
        consumed,
        shutdown,
        finished,
        elapsed,
        reads,
    }
}

/// 新経路で観測する。
#[must_use]
pub fn observe_new(case: &ConnCase) -> Observation {
    observe(case, Path::New)
}

/// 凍結した旧経路で観測する。
#[must_use]
pub fn observe_legacy(case: &ConnCase) -> Observation {
    observe(case, Path::Legacy)
}

/// 新旧の観測が一致しなければ、ずれた項目を示して panic する。
///
/// # Panics
/// 観測が一致しないとき。
pub fn assert_equivalent(case: &ConnCase) {
    let new = observe_new(case);
    let old = observe_legacy(case);
    assert_eq!(new.finished, old.finished, "finished differs: {case:?}");
    assert_eq!(
        new.events, old.events,
        "request/event sequence differs: {case:?}"
    );
    assert!(
        new.written == old.written,
        "response bytes differ: new={:?} old={:?} case={case:?}",
        String::from_utf8_lossy(&new.written),
        String::from_utf8_lossy(&old.written),
    );
    assert_eq!(
        new.consumed, old.consumed,
        "close point (consumed) differs: {case:?}"
    );
    assert_eq!(new.shutdown, old.shutdown, "shutdown differs: {case:?}");
}

/// 同じ入力の分割・書き込み上限・Pending の有無だけを変え、観測が変わらなければ成功する。
///
/// - 基準: 1 バイトずつ渡し、書き込みに上限を付けない実行
/// - 比較対象: 一括・`case` の分割・`case` の分割に Pending を挟んだもの
/// - 一致を求めるもの: 要求列・応答バイト・shutdown・終了の有無・仮想時間の経過
/// - 読み取り位置: 1 回の read が判定に要る位置より先まで読みうるため、総量ではなく
///   [`assert_read_points`] の規則で比べる
///
/// # Panics
/// 観測が一致しないとき。
pub fn assert_split_invariant(case: &ConnCase) {
    let input = case.chunks.concat();
    let with = |chunks, write_cap, yield_io| ConnCase {
        flags: case.flags,
        chunks,
        write_cap,
        yield_io,
    };
    let reference = observe_new(&with(
        input.chunks(1).map(<[u8]>::to_vec).collect(),
        0,
        false,
    ));
    let one_shot = if input.is_empty() {
        Vec::new()
    } else {
        vec![input]
    };
    for (label, variant) in [
        ("one-shot", with(one_shot, 0, false)),
        ("split", with(case.chunks.clone(), case.write_cap, false)),
        (
            "split+pending",
            with(case.chunks.clone(), case.write_cap, true),
        ),
    ] {
        let got = observe_new(&variant);
        assert_eq!(
            got.finished, reference.finished,
            "{label}: finished differs: {case:?}"
        );
        assert_eq!(
            got.events, reference.events,
            "{label}: request/event sequence differs: {case:?}"
        );
        assert!(
            got.written == reference.written,
            "{label}: response bytes differ: got={:?} reference={:?} case={case:?}",
            String::from_utf8_lossy(&got.written),
            String::from_utf8_lossy(&reference.written),
        );
        assert_eq!(
            got.shutdown, reference.shutdown,
            "{label}: shutdown differs: {case:?}"
        );
        assert_eq!(
            got.elapsed, reference.elapsed,
            "{label}: close time differs: {case:?}"
        );
        assert_read_points(label, &got, &reference, case);
    }
}

/// 読み取り位置と閉じた位置を、1 バイトずつの実行（`reference`）と突き合わせる。
///
/// - read を呼んだ位置では `reference` も read を呼び、そこまでの応答の長さが等しい
///   （閉じるべき位置より先を読みに行かず、返せる応答を残して待たない）
/// - 閉じるまでに読んだ量は `reference` 以上（判定に要るバイトより手前では閉じない）
///
/// 合わせると、閉じた位置は「`reference` が閉じた位置以上で最小の read の境界」に一意に決まる。
fn assert_read_points(label: &str, got: &Observation, reference: &Observation, case: &ConnCase) {
    for at in &got.reads {
        assert!(
            reference.reads.binary_search(at).is_ok(),
            "{label}: read at (consumed, written)={at:?} does not occur byte-by-byte: {case:?}"
        );
    }
    assert!(
        got.consumed >= reference.consumed,
        "{label}: closed at {} before the deciding byte {}: {case:?}",
        got.consumed,
        reference.consumed
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(flags: u8, cap: u8, sizes: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut v = vec![flags, u8::try_from(sizes.len()).unwrap()];
        v.extend_from_slice(sizes);
        v.push(cap);
        v.extend_from_slice(payload);
        v
    }

    fn seed_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../http/fuzz/corpus/connection_diff_split")
    }

    fn seeds() -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(seed_dir()).expect("seed dir") {
            let p = entry.expect("entry").path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            out.push((name, std::fs::read(&p).expect("seed")));
        }
        out.sort();
        out
    }

    fn payload_of(seed: &[u8]) -> (u8, Vec<u8>) {
        let c = ConnCase::from_bytes(seed);
        (c.flags, c.chunks.concat())
    }

    #[test]
    fn from_bytes_never_panics_on_short_input() {
        for len in 0..8 {
            let data = vec![0xffu8; len];
            let _ = ConnCase::from_bytes(&data);
        }
    }

    #[test]
    fn required_seeds_exist() {
        let names: Vec<String> = seeds().into_iter().map(|(n, _)| n).collect();
        for want in [
            "cl_te_conflict",
            "obs_fold",
            "bare_lf",
            "expect_100_continue",
            "handler_ignores_body",
            "http10_keep_alive",
        ] {
            assert!(names.iter().any(|n| n == want), "missing seed {want}");
        }
    }

    #[test]
    fn seeds_are_split_invariant() {
        for (_, seed) in seeds() {
            let (flags, payload) = payload_of(&seed);
            assert_split_invariant(&ConnCase::from_bytes(&seed));
            // 擬似乱数の分割 3 通り・書き込み上限・stall
            for salt in 1u8..=3 {
                let sizes: Vec<u8> = (0..32u8)
                    .map(|i| i.wrapping_mul(37).wrapping_add(salt.wrapping_mul(91)) % 17)
                    .collect();
                for (f, cap) in [(flags, 0), (flags, salt), (flags | 0b100, salt)] {
                    assert_split_invariant(&ConnCase::from_bytes(&encode(
                        f, cap, &sizes, &payload,
                    )));
                }
            }
        }
    }

    /// 全フラグの組み合わせ × 2 分割の全位置。要求の境目とその前後で切れる場合を必ず含む。
    #[test]
    fn every_flag_combination_is_split_invariant_at_every_cut() {
        let payload = b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc\
            POST /deny HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nxyz\r\n0\r\n\r\n\
            GET /c HTTP/1.1\r\n\r\n";
        for flags in 0u8..=0x7f {
            for cut in 1..payload.len() {
                assert_split_invariant(&ConnCase {
                    flags,
                    chunks: vec![payload[..cut].to_vec(), payload[cut..].to_vec()],
                    write_cap: cut % 5,
                    yield_io: false,
                });
            }
        }
    }

    /// 1 回の read（8 KiB）と保持容量（64 KiB）を超える入力。fuzz の既定の最大長では届かない。
    #[test]
    fn inputs_larger_than_the_read_chunk_are_split_invariant() {
        let mut payload = b"POST /big HTTP/1.1\r\nContent-Length: 70000\r\n\r\n".to_vec();
        payload.extend((0..70_000u32).map(|i| u8::try_from(i % 251).unwrap()));
        payload.extend_from_slice(b"GET /next HTTP/1.1\r\n\r\n");
        let long_head = [
            b"GET / HTTP/1.1\r\nX: ".to_vec(),
            vec![b'a'; 17 * 1024],
            b"\r\n\r\n".to_vec(),
        ]
        .concat();
        for input in [payload, long_head] {
            for size in [4096, 8191, 8193, 69_999] {
                assert_split_invariant(&ConnCase {
                    flags: 0,
                    chunks: input.chunks(size).map(<[u8]>::to_vec).collect(),
                    write_cap: 7,
                    yield_io: false,
                });
            }
        }
    }

    /// 仕様から組み立てた期待値。フラグの意味（`ConnCase::from_bytes`）だけから決め、
    /// 分割比較では見えない誤り（どの分割でも同じに出る誤り）を検出する。
    fn expected(flags: u8, requests: &[(&str, &str, &[u8])]) -> (Vec<String>, String, Duration) {
        let max = match (flags >> 4) & 0b11 {
            0 => usize::MAX,
            n => usize::from(n),
        };
        let (mut events, mut written) = (Vec::new(), String::new());
        let mut closed = false;
        for (i, (method, target, body)) in requests.iter().enumerate() {
            if flags & 0b100_0000 != 0 && body.len() > 16 {
                written += &BAD.replace("400 Bad Request", "413 Payload Too Large");
                closed = true;
                break;
            }
            let keep = flags & 0b1000 == 0 && i + 1 < max;
            let close = if keep { "" } else { "Connection: close\r\n" };
            events.push(format!("on_request {method} {target}"));
            let status = if flags & 0b11 == 3 && target.starts_with("/deny") {
                written += &format!(
                    "HTTP/1.1 403 Forbidden\r\nDate: <date>\r\nContent-Length: 0\r\n{close}\r\n"
                );
                403
            } else {
                let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
                events.push(format!("handle {method} {target} Http11 body={hex}"));
                written += &match flags & 0b11 {
                    2 => format!(
                        "HTTP/1.1 200 OK\r\nDate: <date>\r\nTransfer-Encoding: chunked\r\n{close}\r\n\
                         2\r\nab\r\n2\r\ncd\r\n0\r\n\r\n"
                    ),
                    kind => {
                        let text = if kind == 1 {
                            "fixed".to_owned()
                        } else {
                            format!("len={}", body.len())
                        };
                        ok(&text).replace("\r\n\r\n", &format!("\r\n{close}\r\n"))
                    }
                };
                200
            };
            events.push(format!("on_response {method} {target} {status}"));
            if !keep {
                closed = true;
                break;
            }
        }
        let stalled = flags & 0b100 != 0 && !closed;
        (
            events,
            written,
            Duration::from_secs(if stalled { 30 } else { 0 }),
        )
    }

    #[test]
    fn every_flag_combination_matches_the_expected_bytes() {
        let a: (&str, &str, &[u8]) = ("POST", "/a", b"abc");
        let deny: (&str, &str, &[u8]) = ("POST", "/deny", b"xyz");
        let at_limit: (&str, &str, &[u8]) = ("POST", "/b", b"0123456789abcdef");
        let over: (&str, &str, &[u8]) = ("POST", "/c", b"0123456789abcdefg");
        let end: (&str, &str, &[u8]) = ("POST", "/d", b"z");
        for requests in [
            &[a, deny, at_limit, over, end][..],
            &[over, a],
            &[deny, over],
            &[deny, deny, deny, a],
        ] {
            let payload: String = requests
                .iter()
                .map(|(method, target, body)| {
                    let (len, body) = (body.len(), String::from_utf8_lossy(body));
                    format!("{method} {target} HTTP/1.1\r\nContent-Length: {len}\r\n\r\n{body}")
                })
                .collect();
            for flags in 0u8..=0x7f {
                let o = observe_new(&ConnCase::from_bytes(&encode(
                    flags,
                    0,
                    &[],
                    payload.as_bytes(),
                )));
                let (events, written, elapsed) = expected(flags, requests);
                assert_eq!(o.events, events, "flags={flags:#x}");
                assert_eq!(
                    String::from_utf8_lossy(&o.written),
                    written,
                    "flags={flags:#x}"
                );
                assert!(o.finished, "flags={flags:#x}");
                assert_eq!(o.elapsed.as_secs(), elapsed.as_secs(), "flags={flags:#x}");
            }
        }
    }

    #[test]
    fn seeds_are_equivalent_under_many_splits() {
        for (name, seed) in seeds() {
            let (flags, payload) = payload_of(&seed);
            let one_shot = encode(flags, 0, &[], &payload);
            assert_equivalent(&ConnCase::from_bytes(&one_shot));
            // 1 バイトずつ
            let ones = vec![0u8; payload.len().min(32)];
            assert_equivalent(&ConnCase::from_bytes(&encode(flags, 0, &ones, &payload)));
            // 擬似乱数の分割 3 通り・書き込み上限・stall
            for salt in 1u8..=3 {
                let sizes: Vec<u8> = (0..32u8)
                    .map(|i| i.wrapping_mul(37).wrapping_add(salt.wrapping_mul(91)) % 17)
                    .collect();
                for (f, cap) in [(flags, 0), (flags, salt), (flags | 0b100, salt)] {
                    assert_equivalent(&ConnCase::from_bytes(&encode(f, cap, &sizes, &payload)));
                }
            }
            // 種そのものも一致する
            assert_equivalent(&ConnCase::from_bytes(&seed));
            let _ = name;
        }
    }

    #[test]
    fn every_flag_combination_is_equivalent_on_pipelined_requests() {
        let payload =
            b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcGET /deny HTTP/1.1\r\n\r\nGET /c HTTP/1.1\r\n\r\n";
        for flags in 0u8..=0x7f {
            assert_equivalent(&ConnCase::from_bytes(&encode(flags, 0, &[], payload)));
            assert_equivalent(&ConnCase::from_bytes(&encode(
                flags,
                3,
                &[4, 4, 4, 4],
                payload,
            )));
        }
    }

    fn written_str(seed_name: &str) -> String {
        let seed = seeds()
            .into_iter()
            .find(|(n, _)| n == seed_name)
            .expect("seed")
            .1;
        String::from_utf8_lossy(&observe_new(&ConnCase::from_bytes(&seed)).written).into_owned()
    }

    const BAD: &str = "HTTP/1.1 400 Bad Request\r\nDate: <date>\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nDate: <date>\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn seed_expectations_cl_te_and_bare_lf_close_with_400() {
        for name in ["cl_te_conflict", "bare_lf", "obs_fold"] {
            assert_eq!(written_str(name), BAD, "{name}");
        }
    }

    #[test]
    fn seed_expectations_keepalive_and_body_framing() {
        // ステータス行・ヘッダ・ボディまで完全一致で確かめる。
        assert_eq!(
            written_str("http10_keep_alive"),
            format!(
                "{}{}{}",
                ok("len=0"),
                ok("len=0"),
                ok("len=0").replace("\r\n\r\n", "\r\nConnection: close\r\n\r\n")
            )
        );
        assert_eq!(
            written_str("handler_ignores_body"),
            format!("{}{}", ok("fixed"), ok("fixed"))
        );
        assert_eq!(
            written_str("expect_100_continue"),
            format!("{}{}", ok("len=4"), ok("len=0"))
        );
    }

    #[test]
    fn stall_is_closed_by_read_timeout() {
        let o = observe_new(&ConnCase::from_bytes(&encode(
            0b100,
            0,
            &[],
            b"GET / HTTP/1.1\r\n",
        )));
        assert!(o.finished);
        assert!(o.written.is_empty());
    }
}

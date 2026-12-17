//! 独立した実装との差分 fuzz（イシュー #1124）。
//!
//! - hyper（接続レベル）: 受理した要求列と「最後にエラー応答で閉じたか」を比べる
//! - httparse（ヘッド部）: 先頭要求の Complete / Partial / 拒否と method・target を比べる
//!
//! 意図した差は `allowed_difference` の許可リスト（D1〜D13。D11・D14〜D16 は入力でなく結果で判定する）に当たる特徴が入力にあるときだけ許す。
//! どの行にも当たらない差は panic（fail-closed）。一覧と根拠は `docs/design/fuzzing.md`。

#![no_main]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::__fuzz::{ConnCase, ScriptedStream, observe_new};
use fandhe_backend_http::request::{
    MAX_HEADER_BYTES, MAX_HEADER_COUNT, ParseOutcome, parse_request_head,
};
use http_body_util::BodyExt;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use libfuzzer_sys::fuzz_target;

/// `heads` の結果。
#[derive(Default)]
struct Heads {
    /// 小文字化したヘッド行（要求行とヘッダ行）。
    lines: Vec<Vec<u8>>,
    /// 各要求の要求行の `lines` 上の添字。
    req_idx: Vec<usize>,
    /// ヘッド部のバイト列（本文は含まない）。
    head_bytes: Vec<u8>,
    /// 最初の要求行を読むべき位置で空行に当たったか（D13）。2 件目以降の要求の前の空行は含めない。
    leading_blank: bool,
    /// 要求ごとの (ヘッダ行数, ヘッド部のバイト数)（D6）。要求行は行数に数えず、バイト数には含める。
    sizes: Vec<(usize, usize)>,
}

/// 各要求のヘッド（要求行とヘッダ行）だけを取り出す。本文は Content-Length 分だけ読み飛ばす。
///
/// Transfer-Encoding があれば本文の境界が分からないので、そのヘッドで打ち切る。
fn heads(input: &[u8]) -> Heads {
    let mut h = Heads::default();
    let mut pos = 0;
    while pos < input.len() {
        let mut cl: Option<usize> = None;
        let mut te = false;
        let start = h.lines.len();
        let bytes_start = h.head_bytes.len();
        let mut closed = false;
        while pos < input.len() {
            let end = input[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(input.len(), |i| pos + i);
            let raw = &input[pos..end];
            let line = raw.strip_suffix(b"\r").unwrap_or(raw);
            h.head_bytes
                .extend_from_slice(&input[pos..(end + 1).min(input.len())]);
            pos = (end + 1).min(input.len());
            if line.is_empty() {
                if h.lines.len() == start && h.req_idx.is_empty() {
                    h.leading_blank = true;
                }
                closed = true;
                break;
            }
            h.lines.push(line.to_ascii_lowercase());
        }
        if h.lines.len() > start {
            h.req_idx.push(start);
            h.sizes
                .push((h.lines.len() - start - 1, h.head_bytes.len() - bytes_start));
            for l in &h.lines[start + 1..] {
                if let Some(v) = l.strip_prefix(b"content-length:") {
                    cl = std::str::from_utf8(v)
                        .ok()
                        .and_then(|v| v.trim().parse().ok());
                } else if l.strip_prefix(b"transfer-encoding").is_some_and(|rest| {
                    // ヘッダ名が完全一致のときだけ（`Transfer-Encodingx:` は別名のヘッダ）。
                    rest.first()
                        .is_some_and(|&b| b == b':' || b == b' ' || b == b'\t')
                }) {
                    te = true;
                }
            }
        }
        if !closed || te {
            break;
        }
        pos = pos.saturating_add(cl.unwrap_or(0));
    }
    h
}

/// 入力に含まれる許可リストの行 ID を返す（空なら許可しない）。
///
/// 特徴は各要求のヘッド（要求行・ヘッダ行）だけから取り、本文の内容では許可しない。
fn allowed_difference(input: &[u8]) -> Vec<&'static str> {
    let Heads {
        lines,
        req_idx,
        head_bytes,
        leading_blank,
        sizes,
    } = heads(input);
    let is_req = |i: usize| req_idx.contains(&i);
    // 行頭がヘッダ名（直後は空白か `:`）の行（要求行は除く）。
    let header_named = |name: &[u8]| -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| {
                let l = &lines[i];
                !is_req(i)
                    && l.starts_with(name)
                    && l[name.len()..]
                        .first()
                        .is_some_and(|&b| b == b':' || b == b' ' || b == b'\t')
            })
            .collect()
    };
    let mut ids = Vec::new();
    // D1: bare LF（RFC 9112 2.2。fandhe は拒否、httparse / hyper は受理しうる）
    if head_bytes
        .iter()
        .enumerate()
        .any(|(i, &b)| b == b'\n' && (i == 0 || head_bytes[i - 1] != b'\r'))
    {
        ids.push("D1");
    }
    // D2: obs-fold（要求行以外の、空白で始まる継続行）
    if lines
        .iter()
        .enumerate()
        .any(|(i, l)| !is_req(i) && matches!(l.first(), Some(b' ' | b'\t')))
    {
        ids.push("D2");
    }
    let cl = header_named(b"content-length").len();
    let te = header_named(b"transfer-encoding");
    let te_chunked = te
        .iter()
        .any(|&i| lines[i].windows(7).any(|w| w == b"chunked"));
    // D3: Content-Length と Transfer-Encoding ヘッダの併存（RFC 9112 6.1）
    if cl >= 1 && !te.is_empty() {
        ids.push("D3");
    }
    // D4: Expect ヘッダ
    if !header_named(b"expect").is_empty() {
        ids.push("D4");
    }
    // D5: 要求行の版が HTTP/1.0
    if lines.iter().any(|l| l.ends_with(b" http/1.0")) {
        ids.push("D5");
    }
    // D6: 上限（ヘッダ数・ヘッダ部の大きさ）
    let cl_over_limit = header_named(b"content-length").iter().any(|&i| {
        std::str::from_utf8(&lines[i][15..])
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .is_some_and(|n| n > 1024 * 1024)
    });
    // 閾値は実装の上限に合わせる。ヘッダ行数は MAX_HEADER_COUNT 超（101 本目で TooManyHeaders）、
    // ヘッド部は MAX_HEADER_BYTES 以上（終端前に 16 KiB 到達、または終端込みで超過）。
    let over_head_limit = sizes
        .iter()
        .any(|&(n, bytes)| n > MAX_HEADER_COUNT || bytes >= MAX_HEADER_BYTES);
    if over_head_limit || cl_over_limit {
        ids.push("D6");
    }
    // D7: 文字集合（非 ASCII・制御文字・RFC 3986 外の記号。fandhe の target は緩い）と origin-form 以外の target
    let odd_byte = head_bytes.iter().any(|&b| {
        b >= 0x80
            || (b < 0x20 && b != b'\r' && b != b'\n' && b != b'\t')
            || b == 0x7f
            || b"<>\"{}|\\^`#".contains(&b)
    });
    let odd_target = req_idx.iter().map(|&i| &lines[i]).any(|line| {
        line.windows(5).any(|w| w == b"http/")
            && line
                .split(|&b| b == b' ')
                .nth(1)
                .is_some_and(|t| !t.starts_with(b"/"))
    });
    if odd_byte || odd_target {
        ids.push("D7");
    }
    // D8: Transfer-Encoding ヘッダの chunked（拡張・trailer・サイズの解釈）
    if te_chunked {
        ids.push("D8");
    }
    // D9: ヘッダ名と `:` の間の空白（`Name :`）
    if lines.iter().enumerate().any(|(i, l)| {
        !is_req(i)
            && l.iter().position(|&b| b == b':').is_some_and(|p| {
                p > 0 && matches!(l[p - 1], b' ' | b'\t') && !matches!(l[0], b' ' | b'\t')
            })
    }) {
        ids.push("D9");
    }
    // D10: Content-Length ヘッダの重複
    if cl >= 2 {
        ids.push("D10");
    }
    // D13: 最初の要求行の前の空行（RFC 9112 2.2: 受信側は無視してよい。fandhe は 400）。
    // 要求の間の空行は D16 が結果で判定する。
    if leading_blank {
        ids.push("D13");
    }
    ids
}

/// 入力全体（本文を含む）に Content-Length の文字列があるか。D14 の補助条件で、ヘッド位置からは取らない。
fn lower_has_cl(input: &[u8]) -> bool {
    let needle = b"content-length";
    input
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn error_closed(written: &[u8]) -> bool {
    let needle = b"HTTP/1.1 ";
    written
        .windows(needle.len() + 1)
        .rposition(|w| w.starts_with(needle))
        .is_some_and(|i| matches!(written[i + needle.len()], b'4' | b'5'))
}

fn hyper_observe(case: &ConnCase) -> (Vec<String>, bool) {
    let (stream, probe) = ScriptedStream::from_case(case);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    else {
        return (Vec::new(), false);
    };
    rt.block_on(async {
        tokio::time::pause();
        let service = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
            let seen = Arc::clone(&seen2);
            async move {
                let (parts, body) = req.into_parts();
                let bytes = body
                    .collect()
                    .await
                    .map(|c| c.to_bytes())
                    .unwrap_or_default();
                let target = parts
                    .uri
                    .path_and_query()
                    .map_or_else(|| parts.uri.to_string(), |pq| pq.to_string());
                if let Ok(mut s) = seen.lock() {
                    s.push(format!(
                        "{} {} body={}",
                        parts.method,
                        target,
                        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
                    ));
                }
                Ok::<_, std::convert::Infallible>(hyper::Response::new(http_body_util::Full::new(
                    hyper::body::Bytes::from_static(b"ok"),
                )))
            }
        });
        let conn = hyper::server::conn::http1::Builder::new()
            .half_close(true)
            .serve_connection(TokioIo::new(stream), service);
        let _ = tokio::time::timeout(Duration::from_secs(3600), conn).await;
    });
    drop(rt);
    let list = seen.lock().map(|s| s.clone()).unwrap_or_default();
    (list, error_closed(&probe.written()))
}

fn fandhe_requests(events: &[String]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| e.strip_prefix("handle "))
        .map(|rest| {
            // "METHOD TARGET VERSION body=.." -> "METHOD TARGET body=.."
            let mut it = rest.splitn(3, ' ');
            let (m, t, tail) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next());
            let body = tail.and_then(|x| x.split_once(' ')).map_or("", |(_, b)| b);
            format!("{m} {t} {body}")
        })
        .collect()
}

fuzz_target!(|data: &[u8]| {
    // 比較できる範囲に絞る: ハンドラは記録型、送信後は EOF、keep-alive 有効、上限は既定。
    let mut case = ConnCase::from_bytes(data);
    case.flags = 0;
    let input: Vec<u8> = case.chunks.concat();
    let allowed = allowed_difference(&input);

    // hyper との接続レベル比較。
    let ours = observe_new(&case);
    let ours_reqs = fandhe_requests(&ours.events);
    let ours_err = error_closed(&ours.written);
    let (theirs_reqs, theirs_err) = hyper_observe(&case);
    // D11: 途中 EOF（切れた要求）。fandhe は応答せず閉じ、hyper は 400 を返す。
    let truncated_eof = ours_reqs == theirs_reqs && !ours_err && theirs_err;
    // D14: Content-Length に満たない body での EOF。fandhe は body を読み切るまでハンドラを
    // 呼ばず応答せずに閉じ、hyper は要求を先に渡す。入力に Content-Length があるだけでは
    // 許可せず、結果が「fandhe が応答せず閉じ、hyper の要求列が fandhe の要求列を接頭辞に
    // 持ち、ちょうど 1 件長い（満たないボディの最後の要求だけ hyper が先に渡す）」ときだけ許す（CL 起因のフレーミング差は他の場合に検出する）。
    let short_body_eof = !ours_err
        && theirs_reqs.len() == ours_reqs.len() + 1
        && theirs_reqs[..ours_reqs.len()] == ours_reqs[..]
        && lower_has_cl(&input);
    // D15: 要求の後ろの空行のみの末尾。fandhe は 400 で閉じ、hyper は無視する。末尾の CR/LF を
    // 除いた入力で fandhe が同じ要求列・エラーなしになるときだけ許す。
    let trailing_blank_lines = ours_reqs == theirs_reqs && ours_err && !theirs_err && {
        let end = input
            .iter()
            .rposition(|&b| b != b'\r' && b != b'\n')
            .map_or(0, |i| i + 1);
        let mut trimmed = case.clone();
        trimmed.chunks = vec![input[..end].to_vec()];
        let again = observe_new(&trimmed);
        end < input.len()
            && fandhe_requests(&again.events) == ours_reqs
            && !error_closed(&again.written)
    };
    // D16: 要求の間（本文の直後など）の余分な空行。fandhe は 400 で閉じ、hyper は空行を読み飛ばして
    // 続きの要求を受理する。結果で判定: fandhe の要求列が hyper の要求列の接頭辞で、fandhe がエラーで閉じ、
    // かつ空行を除いた入力で fandhe が hyper と同じ要求列・同じエラー有無になるときだけ許す（空行を除くと比較結果が一致することまで確認する）。
    let blank_between_requests = ours_err
        && theirs_reqs.len() >= ours_reqs.len()
        && theirs_reqs[..ours_reqs.len()] == ours_reqs[..]
        && {
            // 候補: 連続する空行の畳み込み、または先頭 16 か所の CRLF 群の除去。
            let mut cands = Vec::new();
            let mut collapsed = input.clone();
            while let Some(i) = collapsed.windows(6).position(|w| w == b"\r\n\r\n\r\n") {
                collapsed.drain(i..i + 2);
            }
            cands.push(collapsed);
            for i in (0..input.len().saturating_sub(1))
                .filter(|&i| input[i..i + 2] == *b"\r\n")
                .take(16)
            {
                let mut run = i;
                while input[run..].starts_with(b"\r\n") {
                    run += 2;
                }
                let mut c = input[..i].to_vec();
                c.extend_from_slice(&input[run..]);
                cands.push(c);
            }
            cands.into_iter().any(|c| {
                let mut again_case = case.clone();
                again_case.chunks = vec![c.clone()];
                let again = observe_new(&again_case);
                c.len() < input.len()
                    && fandhe_requests(&again.events) == theirs_reqs
                    && error_closed(&again.written) == theirs_err
            })
        };
    if (ours_reqs != theirs_reqs || ours_err != theirs_err)
        && allowed.is_empty()
        && !blank_between_requests
        && !truncated_eof
        && !short_body_eof
        && !trailing_blank_lines
    {
        panic!(
            "unexpected difference vs hyper: input={input:?}\n fandhe={ours_reqs:?} err={ours_err}\n hyper={theirs_reqs:?} err={theirs_err}"
        );
    }

    // httparse とのヘッド部比較（先頭要求のみ）。
    let mut headers = [httparse::EMPTY_HEADER; 100];
    let mut req = httparse::Request::new(&mut headers);
    let theirs = req.parse(&input);
    let ours = parse_request_head(&input);
    let agree = match (&ours, &theirs) {
        (Ok(ParseOutcome::Complete { head, .. }), Ok(httparse::Status::Complete(_))) => {
            req.method == Some(head.method()) && req.path == Some(head.target())
        }
        (Ok(ParseOutcome::Incomplete), Ok(httparse::Status::Partial)) => true,
        (Err(_), Err(_)) => true,
        // D12: fandhe は終端 CRLFCRLF が揃うまで検証せず Incomplete を返す。httparse は
        // 先頭の不正を即座に Err とする。要求は受理されないため最終結果は同じ。
        (Ok(ParseOutcome::Incomplete), Err(_)) => true,
        _ => false,
    };
    if !agree && allowed.is_empty() {
        panic!(
            "unexpected head difference vs httparse: input={input:?}\n fandhe={:?}\n httparse={theirs:?}",
            ours.as_ref()
                .map(|o| matches!(o, ParseOutcome::Complete { .. }))
        );
    }
});

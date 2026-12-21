//! 独立した実装との差分 fuzz（イシュー #1124）。
//!
//! - hyper（接続レベル）: 受理した要求列と「最後にエラー応答で閉じたか」を比べる
//! - httparse（ヘッド部）: 先頭要求の Complete / Partial / 拒否と method・target を比べる
//!
//! 意図した差は許可リスト（D1〜D10・D13・D17・D19）の特徴を要求ごとに取り、差の位置・種類が合うときだけ許す
//! （判定は `fandhe_backend_core::__fuzz::hyper_verdict`。D18 も hyper との比較だけで見る）。D11・D14〜D16 は結果で判定する。
//! httparse との比較は先頭要求の特徴だけを使う。どの行にも当たらない差は panic（fail-closed）。
//! 一覧と根拠は `docs/design/fuzzing.md`。

#![no_main]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fandhe_backend_core::__fuzz::{
    ConnCase, Heads, ScriptedStream, Verdict, first_request_ids, heads, hyper_verdict,
    observe as observe_fandhe,
};
use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use http_body_util::BodyExt;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use libfuzzer_sys::fuzz_target;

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
    let parsed = heads(&input);

    // hyper との接続レベル比較。
    let ours = observe_fandhe(&case);
    let ours_reqs = fandhe_requests(&ours.events);
    let ours_err = error_closed(&ours.written);
    let (theirs_reqs, theirs_err) = hyper_observe(&case);
    let d11 = |h: &Heads, reqs: &[String], err: bool| {
        !err && theirs_err && hyper_verdict(h, reqs, false, &theirs_reqs, false) == Verdict::Exempt
    };
    // D11: 途中 EOF（切れた要求）。fandhe は応答せず閉じ、hyper は 400 を返す。
    // 要求列の差は許可リストで要求ごとに判定し、エラー有無の差だけをここで説明する。
    let truncated_eof = d11(&parsed, &ours_reqs, ours_err);
    // D14: Content-Length に満たない body での EOF。fandhe は body を読み切るまでハンドラを
    // 呼ばず応答せずに閉じ、hyper は要求を先に渡す。入力に Content-Length があるだけでは
    // 許可せず、結果が「fandhe が応答せず閉じ、hyper の要求列が fandhe の要求列を接頭辞に
    // 持ち、ちょうど 1 件長い（満たないボディの最後の要求だけ hyper が先に渡す）」ときだけ許す（CL 起因のフレーミング差は他の場合に検出する）。
    let d14 = |h: &Heads, reqs: &[String], err: bool| {
        !err && theirs_reqs.len() == reqs.len() + 1
            && hyper_verdict(h, reqs, false, &theirs_reqs[..reqs.len()], false) == Verdict::Exempt
            && lower_has_cl(&input)
    };
    let short_body_eof = d14(&parsed, &ours_reqs, ours_err);
    // D15: 要求の後ろの空行のみの末尾。fandhe は 400 で閉じ、hyper は無視する。末尾の CR/LF を
    // 除いた入力で fandhe が同じ要求列・エラーなしになり、残る差が許可リストで説明できるときだけ許す。
    let trailing_blank_lines = ours_err && !theirs_err && {
        let end = input
            .iter()
            .rposition(|&b| b != b'\r' && b != b'\n')
            .map_or(0, |i| i + 1);
        let mut trimmed = case.clone();
        trimmed.chunks = vec![input[..end].to_vec()];
        let again = observe_fandhe(&trimmed);
        end < input.len()
            && fandhe_requests(&again.events) == ours_reqs
            && !error_closed(&again.written)
            && hyper_verdict(
                &heads(&trimmed.chunks[0]),
                &ours_reqs,
                false,
                &theirs_reqs,
                theirs_err,
            ) == Verdict::Exempt
    };
    // D16: 要求の間（本文の直後など）の余分な空行。fandhe は 400 で閉じ、hyper は空行を読み飛ばして
    // 続きの要求を受理する。結果で判定: fandhe がエラーで閉じ、fandhe の要求列が hyper の要求列の接頭辞
    // （内容の差は許可リストで説明できるもの）で、かつ空行を除いた入力で fandhe の結果が hyper と一致するときだけ許す。
    let prefix_len = ours_reqs.len().min(theirs_reqs.len());
    let prefix_exact =
        theirs_reqs.len() >= ours_reqs.len() && theirs_reqs[..prefix_len] == ours_reqs[..];
    // 接頭辞の内容の差（D7 の target の差など）を許可リストで判定する。完全一致なら常に真。
    let prefix_allowed = theirs_reqs.len() >= ours_reqs.len()
        && hyper_verdict(
            &parsed,
            &ours_reqs,
            false,
            &theirs_reqs[..prefix_len],
            false,
        ) == Verdict::Exempt;
    let blank_between_requests = ours_err && prefix_allowed && {
        // 候補。畳み込みと CRLF 群の除去は要求の境界を消しうる（ヘッドの統合）ので、
        // 他の要求の特徴で免除されないよう接頭辞・要求列・エラー有無の完全一致で判定する。
        // 許可リストでの判定は要求の境界を保つ「空行区画の全除去」の候補だけに使う。
        let mut exact = Vec::new();
        let mut collapsed = input.clone();
        while let Some(i) = collapsed.windows(6).position(|w| w == b"\r\n\r\n\r\n") {
            collapsed.drain(i..i + 2);
        }
        exact.push(collapsed);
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
            exact.push(c);
        }
        let observe = |c: &[u8]| {
            let mut again_case = case.clone();
            again_case.chunks = vec![c.to_vec()];
            let again = observe_fandhe(&again_case);
            (fandhe_requests(&again.events), error_closed(&again.written))
        };
        (prefix_exact
            && exact.iter().any(|c| {
                let (reqs, err) = observe(c);
                c.len() < input.len() && reqs == theirs_reqs && err == theirs_err
            }))
            || {
                let c = parsed.without_blank_sections(&input);
                let (reqs, err) = observe(&c);
                c.len() < input.len()
                    && (hyper_verdict(&heads(&c), &reqs, err, &theirs_reqs, theirs_err)
                        == Verdict::Exempt
                        || d11(&heads(&c), &reqs, err)
                        || d14(&heads(&c), &reqs, err))
            }
    };
    let verdict = hyper_verdict(&parsed, &ours_reqs, ours_err, &theirs_reqs, theirs_err);
    if let Verdict::NotExempt { at, kind } = verdict
        && !blank_between_requests
        && !truncated_eof
        && !short_body_eof
        && !trailing_blank_lines
    {
        panic!(
            "unexpected difference vs hyper at request {at} ({kind:?}): input={input:?}\n fandhe={ours_reqs:?} err={ours_err}\n hyper={theirs_reqs:?} err={theirs_err}"
        );
    }

    // httparse とのヘッド部比較（先頭要求のみ。許可は先頭要求の特徴だけ）。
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
    if !agree && first_request_ids(&parsed).is_empty() {
        panic!(
            "unexpected head difference vs httparse: input={input:?}\n fandhe={:?}\n httparse={theirs:?}",
            ours.as_ref()
                .map(|o| matches!(o, ParseOutcome::Complete { .. }))
        );
    }
});

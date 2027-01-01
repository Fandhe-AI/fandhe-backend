//! 差分 fuzz（`connection_diff_independent`）の許可リストの判定。
//!
//! - 特徴は要求ごとに取り、差の位置・種類（[`Kind`]）が許可行の帰属先と種類に合うときだけ免除する
//! - 判定は入力のバイト列と両実装の観測だけに依る純関数。hyper・httparse の実行は呼び出し側
//!
//! `cfg(any(test, fuzzing))` のみ。一覧と根拠は `docs/design/fuzzing.md` を参照。

use fandhe_backend_http::body::MAX_BODY_BYTES;
use fandhe_backend_http::request::{MAX_HEADER_BYTES, MAX_HEADER_COUNT};

/// 1 つの要求のヘッド（要求行とヘッダ行）。
#[derive(Debug, Default, Clone)]
pub struct ReqHead {
    /// 小文字化したヘッド行。先頭が要求行。
    lines: Vec<Vec<u8>>,
    /// この要求の前の空行の区画と、ヘッド部のバイト列（D1 の判定用）。
    head_bytes: Vec<u8>,
    /// ヘッド部だけのバイト数（空行の区画は含めない。D6）。
    head_len: usize,
    /// 最初の要求行より前に空行があったか（D13。要求 0 のみ）。
    leading_blank: bool,
    /// この要求の位置またはヘッドの直後から先頭の CR・LF を除くと、HTTP/2 の接続前置きで
    /// 始まるか（D18）。
    h2_preface: bool,
}

/// HTTP/2 の接続前置き（RFC 9113 3.4）。
const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// 先頭の CR・LF を除くと、HTTP/2 の接続前置きで始まるか。
fn h2_preface_at(rest: &[u8]) -> bool {
    let blank = rest.iter().take_while(|b| matches!(b, b'\r' | b'\n'));
    rest[blank.count()..].starts_with(H2_PREFACE)
}

/// 入力から取り出した要求ごとのヘッド。
#[derive(Debug, Default, Clone)]
pub struct Heads {
    reqs: Vec<ReqHead>,
    /// Transfer-Encoding・終端なしで本文の境界が読めず、走査を打ち切ったヘッドの添字。
    framing_unknown_after: Option<usize>,
    /// 要求の後ろにある、空行だけの区画の範囲（入力上のバイト位置）。
    blank_spans: Vec<(usize, usize)>,
}

/// 差分の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 同じ位置で両方が要求を渡したが、内容（method・target・body）が違う。
    Content,
    /// 片方の要求列が他方の真の接頭辞（短い側が拒否または切断）。
    Reject,
    /// 要求列は一致し、エラーで閉じたかどうかだけが違う。
    ErrOnly,
}

/// [`hyper_verdict`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 許可行に当たる要求・種類の差だけ（または差なし）。
    Exempt,
    /// 免除されない差。`at` は差の起きた要求の位置。
    NotExempt {
        /// 差の起きた要求の位置。
        at: usize,
        /// 差の種類。
        kind: Kind,
    },
}

/// 各要求のヘッドだけを取り出す。本文は Content-Length 分だけ読み飛ばす。
///
/// Transfer-Encoding があるヘッド、または終端のないヘッドで打ち切り `framing_unknown_after` を立てる。
#[must_use]
pub fn heads(input: &[u8]) -> Heads {
    let mut h = Heads::default();
    let mut pending: Vec<u8> = Vec::new();
    let mut leading_blank = false;
    let mut pos = 0;
    while pos < input.len() {
        let mut req = ReqHead::default();
        let mut section: Vec<u8> = Vec::new();
        let mut closed = false;
        let section_start = pos;
        while pos < input.len() {
            let end = input[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(input.len(), |i| pos + i);
            let raw = &input[pos..end];
            let line = raw.strip_suffix(b"\r").unwrap_or(raw);
            let next = (end + 1).min(input.len());
            section.extend_from_slice(&input[pos..next]);
            pos = next;
            if line.is_empty() {
                if req.lines.is_empty() && h.reqs.is_empty() {
                    leading_blank = true;
                }
                closed = true;
                break;
            }
            req.lines.push(line.to_ascii_lowercase());
        }
        if req.lines.is_empty() {
            if !h.reqs.is_empty() {
                h.blank_spans.push((section_start, pos));
            }
            pending.extend_from_slice(&section);
            continue;
        }
        req.head_len = section.len();
        req.h2_preface = h2_preface_at(&input[section_start..]) || h2_preface_at(&input[pos..]);
        req.head_bytes = std::mem::take(&mut pending);
        req.head_bytes.extend_from_slice(&section);
        req.leading_blank = h.reqs.is_empty() && leading_blank;
        let mut cl: Option<usize> = None;
        let mut te = false;
        for l in &req.lines[1..] {
            if let Some(v) = l.strip_prefix(b"content-length:") {
                cl = std::str::from_utf8(v)
                    .ok()
                    .and_then(|v| v.trim().parse().ok());
            } else if l
                .strip_prefix(b"transfer-encoding")
                .is_some_and(|rest| matches!(rest.first(), Some(b':' | b' ' | b'\t')))
            {
                te = true;
            }
        }
        h.reqs.push(req);
        if !closed || te {
            h.framing_unknown_after = Some(h.reqs.len() - 1);
            break;
        }
        pos = pos.saturating_add(cl.unwrap_or(0));
    }
    if !pending.is_empty() {
        h.reqs.push(ReqHead {
            leading_blank: h.reqs.is_empty() && leading_blank,
            head_bytes: pending,
            ..ReqHead::default()
        });
    }
    h
}

impl Heads {
    /// 要求の後ろにある空行だけの区画を全て取り除いた入力（D16 の再実行用）。
    #[must_use]
    pub fn without_blank_sections(&self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        let mut at = 0;
        for &(a, b) in &self.blank_spans {
            out.extend_from_slice(&input[at..a]);
            at = b;
        }
        out.extend_from_slice(&input[at..]);
        out
    }
}

/// 1 つの要求が当たる許可行 ID（D1〜D10・D13・D17・D19）。本文の行は見ない。
#[must_use]
pub fn request_ids(r: &ReqHead) -> Vec<&'static str> {
    let lines = &r.lines;
    let is_req = |i: usize| i == 0;
    let header_named = |name: &[u8]| -> Vec<usize> {
        (1..lines.len())
            .filter(|&i| {
                lines[i].starts_with(name)
                    && matches!(lines[i].get(name.len()), Some(b':' | b' ' | b'\t'))
            })
            .collect()
    };
    let mut ids = Vec::new();
    // D1: bare LF
    if r.head_bytes
        .iter()
        .enumerate()
        .any(|(i, &b)| b == b'\n' && (i == 0 || r.head_bytes[i - 1] != b'\r'))
    {
        ids.push("D1");
    }
    // D2: obs-fold
    if lines
        .iter()
        .enumerate()
        .any(|(i, l)| !is_req(i) && matches!(l.first(), Some(b' ' | b'\t')))
    {
        ids.push("D2");
    }
    let cl = header_named(b"content-length");
    let te = header_named(b"transfer-encoding");
    // D3: Content-Length と Transfer-Encoding の併存
    if !cl.is_empty() && !te.is_empty() {
        ids.push("D3");
    }
    // D4: Expect
    if !header_named(b"expect").is_empty() {
        ids.push("D4");
    }
    // D5: 版が HTTP/1.0
    if lines.first().is_some_and(|l| l.ends_with(b" http/1.0")) {
        ids.push("D5");
    }
    // D6: 上限。閾値は実装の上限（MAX_HEADER_COUNT 超、MAX_HEADER_BYTES 以上）に合わせる。
    let cl_over_limit = cl.iter().any(|&i| {
        lines[i]
            .get(15..)
            .and_then(|v| std::str::from_utf8(v).ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .is_some_and(|n| n > MAX_BODY_BYTES)
    });
    if lines.len().saturating_sub(1) > MAX_HEADER_COUNT
        || r.head_len >= MAX_HEADER_BYTES
        || cl_over_limit
    {
        ids.push("D6");
    }
    // D7: 文字集合と origin-form 以外の target
    let odd_byte = r.head_bytes.iter().any(|&b| {
        b >= 0x80
            || (b < 0x20 && b != b'\r' && b != b'\n' && b != b'\t')
            || b == 0x7f
            || b"<>\"{}|\\^`".contains(&b)
    });
    let odd_target = lines.first().is_some_and(|line| {
        let target = line.split(|&b| b == b' ').nth(1);
        // target の `#` は fandhe が 400 にし、hyper は `#` 以降を落として受理する（#1306）。
        (line.windows(5).any(|w| w == b"http/") && target.is_some_and(|t| !t.starts_with(b"/")))
            || target.is_some_and(|t| t.contains(&b'#'))
    });
    if odd_byte || odd_target {
        ids.push("D7");
    }
    // D8: Transfer-Encoding の chunked
    if te
        .iter()
        .any(|&i| lines[i].windows(7).any(|w| w == b"chunked"))
    {
        ids.push("D8");
    }
    // D9: ヘッダ名と `:` の間の空白
    if lines.iter().enumerate().any(|(i, l)| {
        !is_req(i)
            && l.iter().position(|&b| b == b':').is_some_and(|p| {
                p > 0 && matches!(l[p - 1], b' ' | b'\t') && !matches!(l[0], b' ' | b'\t')
            })
    }) {
        ids.push("D9");
    }
    // D10: Content-Length の重複
    if cl.len() >= 2 {
        ids.push("D10");
    }
    // D13: 最初の要求行の前の空行
    if r.leading_blank {
        ids.push("D13");
    }
    // D17: Host の重複・不正な値
    let host = header_named(b"host");
    if host.len() >= 2 || host.iter().any(|&i| !plain_host(&lines[i][4..])) {
        ids.push("D17");
    }
    // D19: HTTP/1.1 で Host がない要求（hyper・httparse は受理、fandhe は 400）
    if lines.first().is_some_and(|l| l.ends_with(b" http/1.1")) && host.is_empty() {
        ids.push("D19");
    }
    ids
}

/// `Host` 行の名前より後ろ（`:` から）が `uri-host [":" port]` の形か。
///
/// 実装の誤りを免除しないよう、`crates/http` の検査とは別に書く。
fn plain_host(after_name: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(after_name) else {
        return false;
    };
    let ows = [' ', '\t'];
    let text = text.trim_start_matches(ows);
    let value = text.strip_prefix(':').unwrap_or(text).trim_matches(ows);
    let (host, port) = match value.rfind(':') {
        Some(i) if !value.ends_with(']') => (&value[..i], &value[i + 1..]),
        _ => (value, ""),
    };
    let host_ok = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(literal) => match literal.strip_prefix(['v', 'V']) {
            Some(future) => future.split_once('.').is_some_and(|(version, address)| {
                !version.is_empty()
                    && version.chars().all(|c| c.is_ascii_hexdigit())
                    && !address.is_empty()
                    && address
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:".contains(c))
            }),
            None => literal.parse::<std::net::Ipv6Addr>().is_ok(),
        },
        None => {
            let escapes_ok = host.split('%').skip(1).all(|e| {
                e.get(..2)
                    .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            });
            escapes_ok
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=%".contains(c))
        }
    };
    host_ok && port.chars().all(|c| c.is_ascii_digit())
}

/// 先頭の要求（先頭の空行の区画を含む）が当たる ID。httparse との比較に使う。
#[must_use]
pub fn first_request_ids(h: &Heads) -> Vec<&'static str> {
    h.reqs.first().map(request_ids).unwrap_or_default()
}

/// ID の免除規則: (許す種類, 直前の要求への帰属を許すか, Content 免除後に比較を続けるか)。
fn rule(id: &str) -> (&'static [Kind], bool, bool) {
    use Kind::{Content, ErrOnly, Reject};
    match id {
        "D3" | "D8" | "D10" => (&[Reject, ErrOnly, Content], false, false),
        "D7" => (&[Reject, ErrOnly, Content], false, true),
        "D5" => (&[Reject, ErrOnly], true, false),
        _ => (&[Reject, ErrOnly], false, false),
    }
}

/// hyper との比較で、差が許可行の要求・種類で説明できるかを判定する。
///
/// - 差の位置 k（最初に食い違う要求）の帰属先は要求 k。境界が読めず走査を打ち切った場合は
///   その要求。D5 のみ直前の要求にも帰属する
/// - D18 は要求 k で fandhe だけがエラー応答を返したときに限る（httparse との比較には使わない）
/// - 説明できる ID が無ければ [`Verdict::NotExempt`]（fail-closed）
/// - D7 の Content だけは免除後に次の要求から比較を続ける。ほかの免除は以降を比較しない
#[must_use]
pub fn hyper_verdict(
    h: &Heads,
    ours: &[String],
    ours_err: bool,
    theirs: &[String],
    theirs_err: bool,
) -> Verdict {
    let mut i = 0;
    loop {
        let common = ours.len().min(theirs.len());
        let (k, kind) = match (i..common).find(|&k| ours[k] != theirs[k]) {
            Some(k) => (k, Kind::Content),
            None if ours.len() != theirs.len() => (common, Kind::Reject),
            None if ours_err != theirs_err => (common, Kind::ErrOnly),
            None => return Verdict::Exempt,
        };
        // D18: hyper は解析に失敗すると、先頭の CR・LF を捨てた残りが HTTP/2 の前置きなら応答せずに
        // 閉じる。ヘッドを取り除いた後の検査（Content-Length 等）で失敗したときの残りは、ヘッドの直後。
        if kind == Kind::ErrOnly && ours_err && h.reqs.get(k).is_some_and(|r| r.h2_preface) {
            return Verdict::Exempt;
        }
        let target = match h.framing_unknown_after {
            Some(j) if k >= h.reqs.len() => j,
            _ => k,
        };
        let mut hit: Vec<&'static str> = h
            .reqs
            .get(target)
            .map(request_ids)
            .unwrap_or_default()
            .into_iter()
            .filter(|id| rule(id).0.contains(&kind))
            .collect();
        if kind != Kind::Content
            && let Some(prev) = target.checked_sub(1).and_then(|t| h.reqs.get(t))
        {
            hit.extend(request_ids(prev).into_iter().filter(|id| rule(id).1));
        }
        if hit.is_empty() {
            return Verdict::NotExempt { at: k, kind };
        }
        if kind == Kind::Content && hit.iter().all(|id| rule(id).2) {
            i = k + 1;
            continue;
        }
        return Verdict::Exempt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conn_diff::{ConnCase, observe};

    const A: &[u8] = b"GET /a HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\n\r\n";
    const B: &[u8] = b"POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nbody";

    fn ids_of(input: &[u8]) -> Vec<Vec<&'static str>> {
        heads(input).reqs.iter().map(request_ids).collect()
    }

    #[test]
    fn d7_fragment_only_in_target() {
        let t = ids_of(b"GET /#a HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(t[0].contains(&"D7"), "{t:?}");
        let h = ids_of(b"GET / HTTP/1.1\r\nHost: h\r\nX-A: a#b\r\n\r\n");
        assert!(!h[0].contains(&"D7"), "{h:?}");
    }

    fn seed() -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../http/fuzz/corpus/connection_diff_independent/allowed_row_plus_plain_request");
        std::fs::read(p).expect("seed")
    }

    /// 種から得た fandhe の要求列（`handle ...` を比較形式へ）。
    fn ours_of(input: &[u8]) -> (Vec<String>, bool) {
        let mut case = ConnCase::from_bytes(&seed());
        case.chunks = vec![input.to_vec()];
        let o = observe(&case);
        let reqs = o
            .events
            .iter()
            .filter_map(|e| e.strip_prefix("handle "))
            .map(|rest| {
                let mut it = rest.splitn(3, ' ');
                let (m, t, tail) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next());
                let body = tail.and_then(|x| x.split_once(' ')).map_or("", |(_, b)| b);
                format!("{m} {t} {body}")
            })
            .collect();
        let w = &o.written;
        let needle = b"HTTP/1.1 ";
        let err = w
            .windows(needle.len() + 1)
            .rposition(|x| x.starts_with(needle))
            .is_some_and(|i| matches!(w[i + needle.len()], b'4' | b'5'));
        (reqs, err)
    }

    #[test]
    fn hyper_verdict_target_beyond_reqs_is_not_exempt() {
        let a = vec!["a".to_string(), "b".to_string()];
        let v = hyper_verdict(&heads(b""), &a, false, &a, true);
        assert!(matches!(v, Verdict::NotExempt { .. }));
    }

    #[test]
    fn d5_ignores_header_value_ending_with_http10() {
        let r = heads(b"GET / HTTP/1.1\r\nHost: x\r\nX: a HTTP/1.0\r\n\r\n");
        assert!(!request_ids(&r.reqs[0]).contains(&"D5"));
    }

    #[test]
    fn features_are_taken_per_request_and_not_from_body() {
        let input = [A, B].concat();
        assert_eq!(ids_of(&input), vec![vec!["D4"], vec![]]);
        let body_mentions =
            b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 30\r\n\r\nExpect: x\r\nHTTP/1.0 \r\n";
        assert_eq!(ids_of(body_mentions), vec![Vec::<&str>::new()]);
    }

    #[test]
    fn leading_blank_is_d13_on_first_only_and_gap_goes_to_next() {
        let input = [b"\r\n".as_slice(), A, b"\n", B].concat();
        let ids = ids_of(&input);
        assert_eq!(ids[0], vec!["D4", "D13"]);
        assert_eq!(ids[1], vec!["D1"]);
    }

    #[test]
    fn blank_sections_after_requests_are_stripped() {
        let input = [A, b"\r\n\r\n", B, b"\r\n"].concat();
        let h = heads(&input);
        assert_eq!(h.without_blank_sections(&input), [A, B].concat());
        let lead = [b"\r\n".as_slice(), A].concat();
        assert_eq!(heads(&lead).without_blank_sections(&lead), lead);
    }

    #[test]
    fn transfer_encoding_marks_unknown_framing() {
        let h = heads(b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n");
        assert_eq!(h.framing_unknown_after, Some(0));
        assert!(heads(A).framing_unknown_after.is_none());
    }

    #[test]
    fn regression_seed_is_fail_closed_for_unrelated_difference() {
        let input = [A, B].concat();
        assert_eq!(&seed()[3..], input.as_slice());
        let h = heads(&input);
        let (ours, err) = ours_of(&input);
        assert_eq!(ours.len(), 2, "fandhe は 2 件受理する: {ours:?}");
        assert!(!err);
        assert_eq!(hyper_verdict(&h, &ours, err, &ours, err), Verdict::Exempt);
        // (a) 無関係な要求 B の本文だけが違う
        let mut t = ours.clone();
        t[1].push('0');
        assert_eq!(
            hyper_verdict(&h, &ours, err, &t, err),
            Verdict::NotExempt {
                at: 1,
                kind: Kind::Content
            }
        );
        // (b) B を落とす
        assert_eq!(
            hyper_verdict(&h, &ours, err, &ours[..1], err),
            Verdict::NotExempt {
                at: 1,
                kind: Kind::Reject
            }
        );
        // (c) エラー有無だけが違う
        assert_eq!(
            hyper_verdict(&h, &ours, err, &ours, !err),
            Verdict::NotExempt {
                at: 2,
                kind: Kind::ErrOnly
            }
        );
        // (d) 陽性対照: 許可行の要求 A を hyper が拒否する
        assert_eq!(hyper_verdict(&h, &ours, err, &[], false), Verdict::Exempt);
    }

    #[test]
    fn expect_in_later_request_does_not_exempt_earlier_reject() {
        // 要求 0 の欠落（実バグ相当）は、要求 1 の Expect では免除されない。
        let input =
            b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\nExpect: x\r\n\r\n";
        let h = heads(input);
        let theirs = vec!["GET /a body=".to_string(), "GET /b body=".to_string()];
        assert_eq!(
            hyper_verdict(&h, &[], true, &theirs, false),
            Verdict::NotExempt {
                at: 0,
                kind: Kind::Reject
            }
        );
        // 要求の境界を消した入力では要求 0 に Expect が混ざり免除される。fuzz ハーネスの
        // D16 候補で境界を消す除去を許可リスト判定に使わない理由。
        let merged = b"GET /a HTTP/1.1\r\nHost: h\r\nGET /b HTTP/1.1\r\nExpect: x\r\n\r\n";
        assert_eq!(
            hyper_verdict(&heads(merged), &[], true, &theirs, false),
            Verdict::Exempt
        );
    }

    #[test]
    fn order_swap_is_still_not_exempt() {
        let input = [B, A].concat();
        let h = heads(&input);
        let ours = vec!["POST /b body=x".to_string(), "GET /a body=".to_string()];
        let mut t = ours.clone();
        t[0].push('y');
        assert_eq!(
            hyper_verdict(&h, &ours, false, &t, false),
            Verdict::NotExempt {
                at: 0,
                kind: Kind::Content
            }
        );
    }

    #[test]
    fn d5_attributes_to_previous_request_only_for_stop_kinds() {
        let input = b"GET /a HTTP/1.0\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let h = heads(input);
        let ours = vec!["GET /a body=".to_string()];
        let theirs = vec!["GET /a body=".to_string(), "GET /b body=".to_string()];
        assert_eq!(
            hyper_verdict(&h, &ours, false, &theirs, false),
            Verdict::Exempt
        );
        let mut t2 = theirs.clone();
        t2[0].push('x');
        assert_eq!(
            hyper_verdict(&h, &ours, false, &t2, false),
            Verdict::NotExempt {
                at: 0,
                kind: Kind::Content
            }
        );
    }

    #[test]
    fn d7_content_resyncs_and_later_difference_is_detected() {
        let input = b"GET /a\xff HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let h = heads(input);
        let ours = vec!["GET /a body=".to_string(), "GET /b body=".to_string()];
        let mut theirs = vec!["GET /a2 body=".to_string(), "GET /b body=".to_string()];
        assert_eq!(
            hyper_verdict(&h, &ours, false, &theirs, false),
            Verdict::Exempt
        );
        theirs[1] = "GET /c body=".to_string();
        assert_eq!(
            hyper_verdict(&h, &ours, false, &theirs, false),
            Verdict::NotExempt {
                at: 1,
                kind: Kind::Content
            }
        );
    }

    #[test]
    fn d7_target_with_blank_between_requests_is_judged_per_request() {
        // D16 の入口（接頭辞の D7 判定）の確認。target に `|`（D7）を含む要求の後に、要求の間の
        // 空行で fandhe が 400 を返す。hyper は空行を読み飛ばして続きの要求を受理する。
        let input = b"POST /a|b HTTP/1.1\r\nHost: x\r\n\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\n\r\n";
        let h = heads(input);
        let (ours, err) = ours_of(input);
        assert!(err, "{ours:?}");
        assert_eq!(ours.len(), 1, "{ours:?}");
        // 要求 0 の内容は ours と変え、接頭辞の Content 差が D7 で免除される経路を通す。
        assert_eq!(ours[0], "POST /a|b body=");
        let mut theirs = vec!["POST /a%7Cb body=".to_string(), "GET /b body=".to_string()];
        // 全体では要求 1 の Reject で免除されない（D16 が結果で説明する）。
        assert_eq!(
            hyper_verdict(&h, &ours, err, &theirs, false),
            Verdict::NotExempt {
                at: 1,
                kind: Kind::Reject
            }
        );
        // ハーネスの D16 の入口: 接頭辞の差は D7 で説明できる。
        assert_eq!(
            hyper_verdict(&h, &ours, false, &theirs[..1], false),
            Verdict::Exempt
        );
        // 陰性対照: 後続の要求の差は D7 では免除されない。
        let c = h.without_blank_sections(input);
        let (again, again_err) = ours_of(&c);
        theirs[1] = "GET /c body=".to_string();
        assert_eq!(
            hyper_verdict(&heads(&c), &again, again_err, &theirs, false),
            Verdict::NotExempt {
                at: 1,
                kind: Kind::Content
            }
        );
        // 陰性対照: D7 の当たらない要求の内容の差は入口で弾かれる。
        let plain = b"POST /a HTTP/1.1\r\nHost: h\r\n\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let ours_plain = vec!["POST /a body=".to_string()];
        assert_eq!(
            hyper_verdict(
                &heads(plain),
                &ours_plain,
                false,
                &["POST /x body=".to_string()],
                false
            ),
            Verdict::NotExempt {
                at: 0,
                kind: Kind::Content
            }
        );
    }

    #[test]
    fn d7_fragment_target_rejected_by_us_is_exempt() {
        // fandhe は `#` を含む target を 400 で閉じ、hyper は `#` 以降を落として受理する。
        let input = b"POST /#a HTTP/1.1\r\nHost: x\r\n\r\n";
        let h = heads(input);
        let (ours, err) = ours_of(input);
        assert_eq!((ours.as_slice(), err), (&[][..], true));
        let theirs = vec!["POST / body=".to_string()];
        assert_eq!(
            hyper_verdict(&h, &ours, err, &theirs, false),
            Verdict::Exempt
        );
    }

    #[test]
    fn httparse_uses_first_request_only() {
        let h = heads(&[B, A].concat());
        assert!(first_request_ids(&h).is_empty());
        assert_eq!(first_request_ids(&heads(&[A, B].concat())), vec!["D4"]);
    }

    #[test]
    fn d17_matches_only_repeated_or_malformed_host() {
        for lines in [
            "Host: h\r\n",
            "Host:\r\n",
            "Host: a_b:80\r\n",
            "Host: [::1]:80\r\n",
            "Host: [v1.a]\r\n",
            "Host: [V1.a]\r\n",
            "X: a b\r\nHost: x\r\nHosts: a/b\r\n",
        ] {
            let ids = ids_of(format!("GET / HTTP/1.1\r\n{lines}\r\n").as_bytes());
            assert_eq!(ids, vec![Vec::<&str>::new()], "{lines:?}");
        }
        for lines in [
            "Host: a\r\nHost: a\r\n",
            "Host: a/b\r\n",
            "Host: a b\r\n",
            "Host: a:b\r\n",
            "Host: ::1\r\n",
            "Host: [::1\r\n",
            "Host: a%2\r\n",
        ] {
            let input = format!("GET / HTTP/1.1\r\n{lines}\r\n");
            assert_eq!(ids_of(input.as_bytes()), vec![vec!["D17"]], "{lines:?}");
            // fandhe は 400 で閉じ、hyper は受理する。
            let (ours, err) = ours_of(input.as_bytes());
            assert_eq!((ours.as_slice(), err), (&[][..], true), "{lines:?}");
            let theirs = vec!["GET / body=".to_string()];
            let h = heads(input.as_bytes());
            assert_eq!(
                hyper_verdict(&h, &ours, err, &theirs, false),
                Verdict::Exempt
            );
        }
    }

    #[test]
    fn d19_matches_only_http11_without_host() {
        for (input, want) in [
            ("GET / HTTP/1.1\r\n\r\n", true),
            ("GET / HTTP/1.1\r\nHosts: a\r\nX-Host: a\r\n\r\n", true),
            ("GET / HTTP/1.1\r\nHost: x\r\n\r\n", false),
            ("GET / HTTP/1.1\r\nHost:\r\n\r\n", false),
            ("GET / HTTP/1.0\r\n\r\n", false),
        ] {
            assert_eq!(
                ids_of(input.as_bytes()) == vec![vec!["D19"]],
                want,
                "{input:?}"
            );
        }
    }

    /// D19 は、パーサが `Host` の欠落で拒否するときにだけ当たる。
    #[test]
    fn d19_agrees_with_the_parser() {
        use fandhe_backend_http::request::parse_request_head;
        for version in ["1.0", "1.1"] {
            for lines in ["", "Host: a\r\n", "Hosts: a\r\n", "X-Host: a\r\n"] {
                let raw = format!("GET / HTTP/{version}\r\n{lines}\r\n");
                assert_eq!(
                    request_ids(&heads(raw.as_bytes()).reqs[0]).contains(&"D19"),
                    parse_request_head(raw.as_bytes()).is_err(),
                    "{raw:?}"
                );
            }
        }
    }

    #[test]
    fn d19_exempts_only_a_reject_or_err_only_difference() {
        let input = b"GET / HTTP/1.1\r\n\r\n";
        let (ours, err) = ours_of(input);
        assert_eq!((ours.as_slice(), err), (&[][..], true));
        let theirs = vec!["GET / body=".to_string()];
        let h = heads(input);
        assert_eq!(
            hyper_verdict(&h, &ours, err, &theirs, false),
            Verdict::Exempt
        );
        let both = vec!["GET / body=".to_string()];
        let mut changed = both.clone();
        changed[0].push('x');
        assert_eq!(
            hyper_verdict(&h, &both, false, &changed, false),
            Verdict::NotExempt {
                at: 0,
                kind: Kind::Content
            }
        );
    }

    #[test]
    fn d17_does_not_exempt_content_or_other_requests() {
        let input = b"GET /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\nHost: a/b\r\n\r\n";
        let h = heads(input);
        let theirs = vec!["GET /a body=".to_string(), "GET /b body=".to_string()];
        let not_exempt = |at, kind| Verdict::NotExempt { at, kind };
        assert_eq!(
            hyper_verdict(&h, &[], true, &theirs, false),
            not_exempt(0, Kind::Reject)
        );
        let mut changed = theirs.clone();
        changed[1].push('x');
        assert_eq!(
            hyper_verdict(&h, &theirs, false, &changed, false),
            not_exempt(1, Kind::Content)
        );
    }

    /// D17 は、パーサが `Host` の値を拒否するときにだけ当たる（短い値の全組み合わせ）。
    #[test]
    fn d17_agrees_with_the_parser_on_all_short_values() {
        use fandhe_backend_http::request::parse_request_head;
        let alphabet = b"[]:.%vV1/";
        for len in 0..=5u32 {
            for mut n in 0..alphabet.len().pow(len) {
                let mut raw = b"GET / HTTP/1.1\r\nHost: ".to_vec();
                for _ in 0..len {
                    raw.push(alphabet[n % alphabet.len()]);
                    n /= alphabet.len();
                }
                raw.extend_from_slice(b"\r\n\r\n");
                assert_eq!(
                    request_ids(&heads(&raw).reqs[0]).contains(&"D17"),
                    parse_request_head(&raw).is_err(),
                    "{}",
                    String::from_utf8_lossy(&raw)
                );
            }
        }
    }

    const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

    /// fandhe だけがエラー応答を返したときの判定。`reqs` は両者が受理した要求列。
    fn only_fandhe_errs(input: &[u8], reqs: &[&str]) -> Verdict {
        let reqs: Vec<String> = reqs.iter().map(|r| (*r).to_string()).collect();
        hyper_verdict(&heads(input), &reqs, true, &reqs, false)
    }

    #[test]
    fn d18_exempts_http2_preface_after_blank_lines() {
        let first = [b"\r\r\n\r\n\n", PREFACE].concat();
        let (ours, err) = ours_of(&first);
        assert_eq!((ours.as_slice(), err), (&[][..], true));
        assert_eq!(only_fandhe_errs(&first, &[]), Verdict::Exempt);

        let second = [
            b"GET /a HTTP/1.1\r\nHost: h\r\n\r\n\r\r\n\r\n",
            PREFACE,
            b"rest",
        ]
        .concat();
        let (ours, err) = ours_of(&second);
        assert_eq!((ours.len(), err), (1, true));
        assert_eq!(
            only_fandhe_errs(&second, &["GET /a body="]),
            Verdict::Exempt
        );
    }

    #[test]
    fn d18_needs_the_whole_preface_at_the_differing_request() {
        let not_exempt = |at, kind| Verdict::NotExempt { at, kind };
        let blank = b"\r\r\n\r\n";
        let mut inputs = vec![
            blank.to_vec(),
            [blank, &b"x"[..], PREFACE].concat(),
            [blank, &b" "[..], PREFACE].concat(),
            [blank, &b"GET /a HTTP/1.1\r\nHost: h\r\n\r\n"[..], PREFACE].concat(),
            [blank, &b"pri * http/2.0\r\n\r\nsm\r\n\r\n"[..]].concat(),
        ];
        // 前置きが途中で終わるか、1 バイトでも違えば当たらない。
        for i in 0..PREFACE.len() {
            inputs.push([blank, &PREFACE[..i]].concat());
            let mut changed = PREFACE.to_vec();
            changed[i] ^= 0x40;
            inputs.push([blank, &changed[..]].concat());
        }
        for input in &inputs {
            assert_eq!(
                only_fandhe_errs(input, &[]),
                not_exempt(0, Kind::ErrOnly),
                "{:?}",
                String::from_utf8_lossy(input)
            );
        }

        // 本文の中の前置きは見ない。
        let body = [
            b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 24\r\n\r\n",
            PREFACE,
            b"\r\r\n\r\n",
        ]
        .concat();
        assert_eq!(
            only_fandhe_errs(&body, &["POST /a body="]),
            not_exempt(1, Kind::ErrOnly)
        );
    }

    #[test]
    fn d18_exempts_http2_preface_right_after_a_rejected_head() {
        let valid = b"GET /a HTTP/1.1\r\nHost: x\r\n\r\n";
        let accepted = ["GET /a body="];
        for (prev, reqs) in [(&b""[..], &[][..]), (&valid[..], &accepted[..])] {
            for header in [
                "Content-Length:&28",
                "Content-Length: +24",
                "Transfer-Encoding: gzip",
            ] {
                for gap in [&b""[..], b"\r\n\r\n"] {
                    let head = format!("POST /a HTTP/1.1\r\nHost: x\r\n{header}\r\n\r\n");
                    let with = |tail: &[u8]| [prev, head.as_bytes(), gap, tail].concat();

                    let input = with(PREFACE);
                    let shown = String::from_utf8_lossy(&input).into_owned();
                    let (ours, err) = ours_of(&input);
                    assert_eq!((ours.len(), err), (reqs.len(), true), "{shown:?}");
                    assert_eq!(only_fandhe_errs(&input, reqs), Verdict::Exempt, "{shown:?}");

                    // 途中で終わる形・1 バイト違う形・似た版は当たらない。
                    let mut tails = vec![b"PRI * HTTP/2.1\r\n\r\nSM\r\n\r\n".to_vec()];
                    for i in 0..PREFACE.len() {
                        tails.push(PREFACE[..i].to_vec());
                        let mut changed = PREFACE.to_vec();
                        changed[i] ^= 0x40;
                        tails.push(changed);
                    }
                    for tail in &tails {
                        let input = with(tail);
                        assert_eq!(
                            only_fandhe_errs(&input, reqs),
                            Verdict::NotExempt {
                                at: reqs.len(),
                                kind: Kind::ErrOnly
                            },
                            "{:?}",
                            String::from_utf8_lossy(&input)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn d18_exempts_only_an_error_response_from_fandhe() {
        let reqs = ["PRI * body=".to_string()];
        let bad_head = b"POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: x\r\n\r\n";
        for before in [&b"\r\r\n\r\n"[..], bad_head] {
            let input = [before, PREFACE].concat();
            assert_eq!(only_fandhe_errs(&input, &[]), Verdict::Exempt);
            let h = heads(&input);
            for (ours, ours_err, theirs, theirs_err, kind) in [
                (&[][..], false, &[][..], true, Kind::ErrOnly),
                (&[][..], true, &reqs[..], false, Kind::Reject),
                (&reqs[..], false, &[][..], false, Kind::Reject),
            ] {
                assert_eq!(
                    hyper_verdict(&h, ours, ours_err, theirs, theirs_err),
                    Verdict::NotExempt { at: 0, kind }
                );
            }
            // httparse との比較には効かせない。
            assert!(first_request_ids(&h).is_empty());
        }
    }
}

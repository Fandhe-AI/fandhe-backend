//! CORS プリフライトの判定（Fetch 仕様）の単一の定義。
//!
//! - [`is_preflight`]: プリフライトの 3 条件を満たすか。応答側（CORS ヘッダの付与）が使う
//! - [`CorsPreflight`]: [`is_preflight`] に、認証を免除してよいだけの厳密な条件を足した判定の結果。
//!   認証ゲートが作って `RequestExtensions` に入れ、後段（ルーティング・接続ループ）は
//!   「認証されていない要求」としてプリフライト応答以外の処理へ渡さない
//!
//! CORS 側と認証側の双方が依存できる末端として本クレートに置き、判定を複製しない。

use crate::request::RequestHead;

const ORIGIN: &str = "origin";
const REQUEST_METHOD: &str = "access-control-request-method";

/// 要求が CORS プリフライトの 3 条件を満たすか判定する。
///
/// `OPTIONS` メソッド・`Origin` ヘッダ・`Access-Control-Request-Method` ヘッダがすべて揃った
/// ときだけ `true`。メソッドは大文字小文字を区別する（RFC 9110 9.1。`options` は対象外）。
/// ヘッダの重複や空値は見ないため、**認証の免除には使わず** [`CorsPreflight::detect`]
/// を使うこと。
///
/// ```
/// use fandhe_backend_http::preflight::is_preflight;
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
///
/// let raw = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(raw).unwrap() else { unreachable!() };
/// assert!(is_preflight(&head));
///
/// let ParseOutcome::Complete { head, .. } =
///     parse_request_head(b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() else { unreachable!() };
/// assert!(!is_preflight(&head));
/// ```
#[must_use]
pub fn is_preflight(head: &RequestHead) -> bool {
    head.method() == "OPTIONS"
        && head.header(ORIGIN).is_some()
        && head.header(REQUEST_METHOD).is_some()
}

/// 厳密な CORS プリフライトと判定された要求の印。
///
/// [`CorsPreflight::detect`] でしか作れない。認証ゲートがこれを `RequestExtensions` に入れた要求は
/// **認証されていない**。`Router` は印のある要求を `options_fallback`（プリフライト応答）だけへ渡し、
/// 明示登録した `OPTIONS` ルートや未マッチのフォールバックへは渡さない。接続ループも
/// プリフライト専用の受け口だけを呼ぶ。印のある要求に、プリフライト応答以外の処理をしないこと。
///
/// ```
/// use fandhe_backend_http::preflight::CorsPreflight;
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
///
/// let raw = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(raw).unwrap() else { unreachable!() };
/// assert!(CorsPreflight::detect(&head).is_some());
///
/// // 資格情報を伴う要求はプリフライトではない（ブラウザは付けない）。
/// let raw = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\nAuthorization: Bearer x\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(raw).unwrap() else { unreachable!() };
/// assert!(CorsPreflight::detect(&head).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorsPreflight(());

impl CorsPreflight {
    /// 次をすべて満たす要求だけを厳密なプリフライトと判定する。判断できないものは `None`。
    ///
    /// - [`is_preflight`] が真
    /// - 対象が `/` で始まる（`OPTIONS *` などを除く）
    /// - `Origin` がちょうど 1 つで、空でなく、空白と `,` を含まない（`null` は可）
    /// - `Access-Control-Request-Method` がちょうど 1 つで、RFC 9110 の token
    /// - `Upgrade`・`Authorization`・`DPoP`・`Cookie`・`Transfer-Encoding` がなく、`Content-Length` は
    ///   ないか `0`（ブラウザのプリフライトは資格情報も本文も持たない）
    #[must_use]
    pub fn detect(head: &RequestHead) -> Option<Self> {
        if !is_preflight(head) || !head.target().starts_with('/') {
            return None;
        }
        let origin = single(head, ORIGIN)?;
        if origin.is_empty() || origin.contains(|c: char| c == ',' || c.is_whitespace()) {
            return None;
        }
        let method = single(head, REQUEST_METHOD)?;
        if method.is_empty() || !method.bytes().all(is_tchar) {
            return None;
        }
        let carries_more = head.headers().any(|(name, value)| {
            [
                "upgrade",
                "authorization",
                "dpop",
                "cookie",
                "transfer-encoding",
            ]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
                || (name.eq_ignore_ascii_case("content-length") && value != "0")
        });
        (!carries_more).then_some(Self(()))
    }
}

/// 同名ヘッダがちょうど 1 つのときだけ値を返す。
fn single<'a>(head: &'a RequestHead, name: &str) -> Option<&'a str> {
    let mut values = head
        .headers()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v);
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

/// RFC 9110 5.6.2 の tchar。
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{ParseOutcome, parse_request_head};

    fn parse(line: &str, headers: &[&str]) -> RequestHead {
        let raw = format!(
            "{line} HTTP/1.1\r\nHost: h\r\n{}\r\n\r\n",
            headers.join("\r\n")
        );
        match parse_request_head(raw.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("incomplete"),
        }
    }

    fn detect(line: &str, headers: &[&str]) -> bool {
        CorsPreflight::detect(&parse(line, headers)).is_some()
    }

    const O: &str = "Origin: https://app.example";
    const M: &str = "Access-Control-Request-Method: POST";

    #[test]
    fn accepts_browser_preflight() {
        assert!(detect("OPTIONS /a?b=1", &[O, M]));
        assert!(detect(
            "OPTIONS /a",
            &[
                "oRiGiN: null",
                "access-control-request-method: X-CUSTOM",
                "Access-Control-Request-Headers: authorization, dpop",
                "Content-Length: 0",
            ]
        ));
    }

    /// メソッドは大文字小文字を区別する（RFC 9110 9.1）。`Router` の照合とも一致させる。
    #[test]
    fn method_is_case_sensitive() {
        assert!(is_preflight(&parse("OPTIONS /a", &[O, M])));
        for method in ["options", "Options", "oPTIONS", "OPTIONs"] {
            let head = parse(&format!("{method} /a"), &[O, M]);
            assert!(!is_preflight(&head), "{method}");
            assert!(CorsPreflight::detect(&head).is_none(), "{method}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        let cases: &[(&str, &[&str])] = &[
            ("OPTIONS /a", &["X-Other: x"]),
            ("OPTIONS /a", &[O]),
            ("OPTIONS /a", &[M]),
            ("options /a", &[O, M]),
            ("GET /a", &[O, M]),
            ("POST /a", &[O, M]),
            ("HEAD /a", &[O, M]),
            ("OPTIONS *", &[O, M]),
            ("OPTIONS /a", &["Origin:", M]),
            ("OPTIONS /a", &[O, "Access-Control-Request-Method:"]),
            ("OPTIONS /a", &[O, O, M]),
            ("OPTIONS /a", &[O, M, M]),
            ("OPTIONS /a", &[O, "Origin:", M]),
            ("OPTIONS /a", &["Origin: https://a, https://b", M]),
            ("OPTIONS /a", &["Origin: https://a https://b", M]),
            (
                "OPTIONS /a",
                &[O, "Access-Control-Request-Method: GET, PUT"],
            ),
            ("OPTIONS /a", &[O, M, "Upgrade: websocket"]),
            ("OPTIONS /a", &[O, M, "Authorization: Bearer x"]),
            ("OPTIONS /a", &[O, M, "Authorization:"]),
            ("OPTIONS /a", &[O, M, "DPoP: x"]),
            ("OPTIONS /a", &[O, M, "Cookie: session=x"]),
            ("OPTIONS /a", &[O, M, "Content-Length: 1"]),
            ("OPTIONS /a", &[O, M, "Transfer-Encoding: chunked"]),
        ];
        for (line, headers) in cases {
            assert!(!detect(line, headers), "{line} {headers:?}");
        }
    }
}

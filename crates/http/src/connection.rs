//! keep-alive 判定・ソケット読み取りループ。
//!
//! [`should_keep_alive`] は `Connection` ヘッダと HTTP バージョンから判定する sans-IO 純関数。
//! [`read_request`] は [`crate::request::parse_request_head`]（構文解析）と
//! [`crate::body::body_length`]（body フレーミング解釈）を組み合わせ、1 リクエスト分
//! （ヘッド + body）をソケットから読む非同期関数で、本クレートで唯一 tokio（`io-util`）に
//! 依存する。`Chunked` と判定した場合は `read_body_chunked` が読み取ったバイト列を
//! [`crate::chunked::ChunkedDecoder`]（sans-IO）へ渡してデコードする。
//!
//! 呼び出し元はコアの接続受理ループで、1 コネクションにつき [`crate::buffer::RecvBuffer`] を
//! 1 つ保持して繰り返し [`read_request`] を呼ぶ契約。パイプライン済みの次リクエスト先頭
//! バイトは `RecvBuffer` に残して返すため、同じ `RecvBuffer` をそのまま次の呼び出しへ渡せる。
//! バッファの消費・コンパクション・容量有界化は `RecvBuffer` の責務で、本モジュールは
//! カーソル操作（`consume`）と読み取り（`read_chunk`）の呼び出しのみを行う。
//!
//! 読み取り・アイドルタイムアウト（スロークライアント対策）は接続ループ全体の設計と
//! 一体であるため本モジュールの責務外（コア側で扱う。.claude/rules/security.md）。

use tokio::io::AsyncRead;

use crate::body::{BodyError, BodyLength, MAX_BODY_BYTES, body_length_with_limit};
use crate::buffer::RecvBuffer;
use crate::chunked::{ChunkedDecoder, ChunkedError, DecodeOutcome, MAX_CHUNK_COUNT};
use crate::request::{
    HttpVersion, ParseError, ParseOutcome, RequestHead, parse_request_head, trim_ows_str,
};

/// 読み取り済みの 1 リクエスト（ヘッド + body）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// パース済みリクエストヘッド。
    pub head: RequestHead,
    /// body（`Content-Length` 分のバイト列。body なしリクエストでは空）。
    pub body: Vec<u8>,
}

/// [`read_request`] が返しうるエラー。
#[derive(Debug)]
pub enum RequestError {
    /// リクエストヘッドの構文エラー（[`crate::request::parse_request_head`] 由来）。
    Parse(ParseError),
    /// body フレーミングの意味エラー（[`crate::body::body_length`] 由来）。
    Body(BodyError),
    /// chunked body デコードエラー（[`crate::chunked::ChunkedDecoder`] 由来、
    /// イシュー #181）。
    Chunked(ChunkedError),
    /// ヘッドまたは body の途中でソケットが EOF に達した。
    ///
    /// リクエストの先頭（1 バイト目）に到達する前の EOF は正常なコネクション
    /// 終了として扱い [`read_request`] は `Ok(None)` を返す。この派生は
    /// あくまで「読み取り途中」の異常系。
    UnexpectedEof,
    /// ソケット読み取り自体の I/O エラー。
    Io(std::io::Error),
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequestError::Parse(e) => write!(f, "request parse error: {e}"),
            RequestError::Body(e) => write!(f, "request body error: {e}"),
            RequestError::Chunked(e) => write!(f, "chunked body error: {e}"),
            RequestError::UnexpectedEof => f.write_str("unexpected EOF while reading request"),
            RequestError::Io(e) => write!(f, "I/O error while reading request: {e}"),
        }
    }
}

impl std::error::Error for RequestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RequestError::Parse(e) => Some(e),
            RequestError::Body(e) => Some(e),
            RequestError::Chunked(e) => Some(e),
            RequestError::UnexpectedEof => None,
            RequestError::Io(e) => Some(e),
        }
    }
}

impl From<ParseError> for RequestError {
    fn from(e: ParseError) -> Self {
        RequestError::Parse(e)
    }
}

impl From<BodyError> for RequestError {
    fn from(e: BodyError) -> Self {
        RequestError::Body(e)
    }
}

impl From<ChunkedError> for RequestError {
    fn from(e: ChunkedError) -> Self {
        RequestError::Chunked(e)
    }
}

/// `Connection` ヘッダと HTTP バージョンから keep-alive の可否を判定する。
///
/// `Connection` ヘッダは複数出現しうるため [`RequestHead::headers`] で全件を
/// カンマ区切り token に分解し、各 token を前後の OWS を trim した上で ASCII
/// 大小文字を無視して比較する。
///
/// - HTTP/1.1: `close` token が含まれない限り keep-alive（既定 true）
/// - HTTP/1.0: `keep-alive` token が含まれる場合のみ keep-alive（既定 false）
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::connection::should_keep_alive;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert!(!should_keep_alive(&head));
/// ```
pub fn should_keep_alive(head: &RequestHead) -> bool {
    let tokens = || {
        head.headers()
            .filter(|(name, _)| name.eq_ignore_ascii_case("connection"))
            .flat_map(|(_, value)| value.split(','))
            .map(trim_ows_str)
    };

    let has_close = || tokens().any(|token| token.eq_ignore_ascii_case("close"));

    match head.version {
        HttpVersion::Http11 => !has_close(),
        // HTTP/1.0 はデフォルトが close なので `keep-alive` トークンが必要だが、
        // `Connection: keep-alive, close` のように両方が指定された場合は
        // `close` を優先して接続を閉じる（明示的な close 指定は他のトークン
        // より優先されるべきという RFC 7230 の精神に合わせる）。
        HttpVersion::Http10 => {
            !has_close() && tokens().any(|token| token.eq_ignore_ascii_case("keep-alive"))
        }
    }
}

/// `Expect: 100-continue` への中間応答。`Date` は付けない（1xx では任意）。
///
/// 本文なしの最終応答ではなく、最終応答の前に 1 回だけ送る中間応答である（RFC 9110 10.1.1）。
pub const CONTINUE_RESPONSE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";

/// 要求が `100-continue` の期待を示しているかを返す（RFC 9110 10.1.1）。
///
/// - HTTP/1.0 は常に `false`（期待は無視する MUST）
/// - `Expect` は全行を見て、カンマ区切りの各メンバーを前後の OWS を除き ASCII 大小無視で
///   `100-continue` と比べる
/// - 本文が未着か・上限内かは判定しない（呼び出し側の責務）
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::connection::expects_continue;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// let buf = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\nExpect: 100-Continue\r\n\r\n";
/// let head = match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// assert!(expects_continue(&head));
/// ```
pub fn expects_continue(head: &RequestHead) -> bool {
    head.version == HttpVersion::Http11
        && head
            .headers()
            .filter(|(name, _)| name.eq_ignore_ascii_case("expect"))
            .flat_map(|(_, value)| value.split(','))
            .map(trim_ows_str)
            .any(|member| member.eq_ignore_ascii_case("100-continue"))
}

/// `reader` から 1 リクエスト分（ヘッド + body）を読み取る。
///
/// `buf` は呼び出し元（コネクション単位）が保持する [`RecvBuffer`]。本関数は
/// `buf` の未読領域先頭からヘッドをパースし、消費済みバイト数だけカーソルを
/// 前進させる（`RecvBuffer::consume`）。パイプライン済みの残余（次リクエスト
/// 先頭）は `buf` に残るため、呼び出し元は次のリクエストを読むために同じ
/// `buf` をそのまま次の呼び出しへ渡す契約（消費・コンパクション・容量有界化は
/// `RecvBuffer` の責務、TASK-1.3-3 / #68）。
///
/// - `buf` の未読領域が空の状態でヘッド読み取り前に EOF に達した場合は、
///   正常なコネクション終了として `Ok(None)` を返す
/// - ヘッド途中・body 途中で EOF に達した場合は [`RequestError::UnexpectedEof`]
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::connection::read_request;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let mut socket: &[u8] = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
/// let mut buf = RecvBuffer::new();
/// let req = read_request(&mut socket, &mut buf).await.unwrap().unwrap();
/// assert_eq!(req.head.method(), "GET");
/// assert!(req.body.is_empty());
/// # }
/// ```
pub async fn read_request<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
) -> Result<Option<Request>, RequestError> {
    read_request_with_limit(reader, buf, MAX_BODY_BYTES).await
}

/// [`read_request`] の一般化版。body 上限を `max_body_bytes` で指定する。
///
/// [`read_request`] は本関数へ [`crate::body::MAX_BODY_BYTES`] を渡す薄い
/// wrapper。`Server::max_body_bytes`（イシュー #311）で利用者が上限を上書き
/// した場合、コアの `handle_connection_with_permit`（`crates/core/src/server.rs`）
/// が本関数を直接呼ぶ。固定長・chunked 双方の経路へ同一の `max_body_bytes` を
/// 伝搬する（[`crate::body::body_length_with_limit`] / [`ChunkedDecoder::with_max_body_bytes`]）。
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::connection::{read_request_with_limit, RequestError};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nabcde";
/// let mut buf = RecvBuffer::new();
/// let err = read_request_with_limit(&mut socket, &mut buf, 4)
///     .await
///     .unwrap_err();
/// assert!(matches!(err, RequestError::Body(_)));
/// # }
/// ```
pub async fn read_request_with_limit<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
    max_body_bytes: u64,
) -> Result<Option<Request>, RequestError> {
    read_request_with_limits(reader, buf, max_body_bytes, MAX_CHUNK_COUNT).await
}

/// [`read_request_with_limit`] に、chunked の本文のチャンク数の上限 `max_chunk_count` を加えたもの。
///
/// `Server::max_chunk_count` を設定したとき、コアの接続ループが本関数を呼ぶ。
/// `max_chunk_count` は [`ChunkedDecoder::max_chunk_count`] へそのまま渡す。
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::chunked::ChunkedError;
/// use fandhe_backend_http::connection::{read_request_with_limits, RequestError};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let raw = b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nA\r\n1\r\nB\r\n0\r\n\r\n";
/// let mut buf = RecvBuffer::new();
/// let err = read_request_with_limits(&mut &raw[..], &mut buf, 1024, 1).await.unwrap_err();
/// assert!(matches!(err, RequestError::Chunked(ChunkedError::TooManyChunks)));
/// # }
/// ```
pub async fn read_request_with_limits<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
    max_body_bytes: u64,
    max_chunk_count: u64,
) -> Result<Option<Request>, RequestError> {
    let Some(head) = read_request_head(reader, buf).await? else {
        return Ok(None);
    };
    let body = read_request_body(reader, buf, &head, max_body_bytes, max_chunk_count).await?;
    Ok(Some(Request { head, body }))
}

/// 要求のヘッドだけを読み、`buf` から消費する。本文は読まない。
///
/// コアが「ヘッド」と「本文」で別々の期限を掛けるための分割で、続きは [`read_request_body`]。
/// 要求の前の EOF は `Ok(None)`。
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::connection::read_request_head;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let mut buf = RecvBuffer::new();
/// let head = read_request_head(&mut &b"GET / HTTP/1.1\r\nHost: h\r\n\r\n"[..], &mut buf)
///     .await
///     .unwrap();
/// assert!(head.is_some());
/// # }
/// ```
pub async fn read_request_head<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
) -> Result<Option<RequestHead>, RequestError> {
    match read_head(reader, buf).await? {
        Some((head, consumed)) => {
            buf.consume(consumed);
            Ok(Some(head))
        }
        None => Ok(None),
    }
}

/// [`read_request_head`] が返した `head` に続く本文を読む。
///
/// 本文なしなら何も読まず空の `Vec` を返す。上限超過・不正なフレーミングは [`RequestError`]。
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::connection::{read_request_body, read_request_head};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let mut r: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\nhi";
/// let mut buf = RecvBuffer::new();
/// let head = read_request_head(&mut r, &mut buf).await.unwrap().unwrap();
/// let body = read_request_body(&mut r, &mut buf, &head, 1024, 100).await.unwrap();
/// assert_eq!(body, b"hi");
/// # }
/// ```
pub async fn read_request_body<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
    head: &RequestHead,
    max_body_bytes: u64,
    max_chunk_count: u64,
) -> Result<Vec<u8>, RequestError> {
    let body = match body_length_with_limit(head, max_body_bytes)? {
        BodyLength::None => Vec::new(),
        BodyLength::Fixed(n) => read_body(reader, buf, n).await?,
        BodyLength::Chunked => {
            read_body_chunked(reader, buf, max_body_bytes, max_chunk_count).await?
        }
    };

    // keep-alive 接続は同じ RecvBuffer を繰り返し使うため、大 body 処理後の
    // 容量を接続単位で有界化する（.claude/rules/security.md リソース枯渇対策）。
    buf.shrink_if_oversized();
    Ok(body)
}

/// 次の要求の最初のバイトが `buf` に入るまで待つ。
///
/// 未読があれば読まずに `true` を返す。要求の前の EOF（正常な接続終了）は `false`。
/// 1 回の read だけを行い、読んだバイトの解釈は [`read_request_with_limits`] に任せる。
/// future を drop しても読めた分は `buf` に残る（取り消しても安全）。
///
/// ```
/// use fandhe_backend_http::buffer::RecvBuffer;
/// use fandhe_backend_http::connection::{read_request, wait_for_request_start};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let mut reader = &b"GET / HTTP/1.1\r\nHost: a\r\n\r\n"[..];
/// let mut buf = RecvBuffer::new();
/// assert!(wait_for_request_start(&mut reader, &mut buf).await.unwrap());
/// assert!(read_request(&mut reader, &mut buf).await.unwrap().is_some());
/// # }
/// ```
pub async fn wait_for_request_start<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
) -> std::io::Result<bool> {
    if !buf.unread().is_empty() {
        return Ok(true);
    }
    Ok(buf.read_chunk(reader).await? != 0)
}

/// ヘッド部分を読み取り、`(head, consumed)` を返す。
///
/// リクエスト先頭（`buf` の未読領域が空かつこれから 1 バイト目を読む状態）で
/// EOF に達した場合のみ `Ok(None)` を返し、それ以外の途中 EOF は
/// [`RequestError::UnexpectedEof`] とする。
async fn read_head<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
) -> Result<Option<(RequestHead, usize)>, RequestError> {
    loop {
        match parse_request_head(buf.unread())? {
            ParseOutcome::Complete { head, consumed } => return Ok(Some((head, consumed))),
            ParseOutcome::Incomplete => {
                let started_empty = buf.unread().is_empty();
                let n = buf.read_chunk(reader).await.map_err(RequestError::Io)?;
                if n == 0 {
                    if started_empty {
                        return Ok(None);
                    }
                    return Err(RequestError::UnexpectedEof);
                }
            }
        }
    }
}

/// `body_length_with_limit` で確定した `n` バイトちょうどの body を読み取る。
///
/// `n` は呼び出し元の `max_body_bytes` 以下であることが [`body_length_with_limit`] により
/// 検証済みのため、通常は無制限のバッファ成長は起きない。ただし `max_body_bytes` は利用者が
/// `Server::max_body_bytes` で任意の `u64` へ上書きでき、32-bit ターゲット等では `n` が
/// `usize` に収まらない場合がある。変換失敗を「上限なし」に読み替えず、メモリ確保前に
/// [`RequestError::Body`]`(`[`BodyError::BodyTooLarge`]`)` として拒否する
/// （フェイルクローズ、.claude/rules/security.md）。
async fn read_body<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
    n: u64,
) -> Result<Vec<u8>, RequestError> {
    let n = usize::try_from(n).map_err(|_| RequestError::Body(BodyError::BodyTooLarge))?;

    while buf.unread().len() < n {
        let read = buf.read_chunk(reader).await.map_err(RequestError::Io)?;
        if read == 0 {
            return Err(RequestError::UnexpectedEof);
        }
    }

    if let Some(body) = buf.take_exact(n) {
        return Ok(body);
    }

    // パイプライン済み残余がある部分一致ケースはコピーで対応する。
    let body = buf.unread()[..n].to_vec();
    buf.consume(n);
    Ok(body)
}

/// chunked transfer-coding の body を [`ChunkedDecoder`] へ委譲して読み取る。
///
/// [`body_length_with_limit`] が `BodyLength::Chunked` を返した場合にのみ
/// 呼ばれる。`buf.unread()` を毎回デコーダへ渡し、消費できた分だけ
/// `buf.consume` でカーソルを前進させる。終端（`0` チャンク + 空 trailer +
/// CRLF）まで正確に消費するため、パイプライン済み次リクエストの先頭バイトは
/// [`crate::buffer::RecvBuffer`] に残ったまま返る（本モジュール冒頭の
/// keep-alive 契約を維持）。復号総量はデコーダ内部で `max_body_bytes`
/// （呼び出し元 [`read_request_with_limit`] から伝搬）に有界化済みのため、
/// 無制限のバッファ成長は発生しない。
async fn read_body_chunked<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut RecvBuffer,
    max_body_bytes: u64,
    max_chunk_count: u64,
) -> Result<Vec<u8>, RequestError> {
    let mut decoder =
        ChunkedDecoder::with_max_body_bytes(max_body_bytes).max_chunk_count(max_chunk_count);
    let mut body = Vec::new();
    loop {
        let outcome = decoder.decode(buf.unread(), &mut body)?;
        match outcome {
            DecodeOutcome::Complete { consumed } => {
                buf.consume(consumed);
                return Ok(body);
            }
            DecodeOutcome::Incomplete { consumed } => {
                buf.consume(consumed);
                let n = buf.read_chunk(reader).await.map_err(RequestError::Io)?;
                if n == 0 {
                    return Err(RequestError::UnexpectedEof);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{ParseOutcome, parse_request_head};

    fn head_of(buf: &[u8]) -> RequestHead {
        match parse_request_head(buf).expect("parse should succeed") {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("expected Complete"),
        }
    }

    #[test]
    fn expects_continue_matches_members_case_insensitively() {
        let yes = [
            "Expect: 100-continue",
            "expect:   100-CONTINUE  ",
            "Expect: foo, 100-continue",
            "Expect: foo\r\nExpect: 100-continue",
        ];
        for h in yes {
            let raw = format!("POST / HTTP/1.1\r\nHost: h\r\n{h}\r\n\r\n");
            assert!(expects_continue(&head_of(raw.as_bytes())), "{h}");
        }
        let no = [
            "Expect: 100-continuex",
            "Expect: foo",
            "X: 100-continue",
            "",
        ];
        for h in no {
            let raw = format!("POST / HTTP/1.1\r\nHost: h\r\n{h}\r\n\r\n");
            assert!(!expects_continue(&head_of(raw.as_bytes())), "{h}");
        }
        let v10 = b"POST / HTTP/1.0\r\nExpect: 100-continue\r\n\r\n";
        assert!(!expects_continue(&head_of(v10)));
        assert_eq!(CONTINUE_RESPONSE, b"HTTP/1.1 100 Continue\r\n\r\n");
    }

    #[tokio::test]
    async fn wait_for_request_start_does_not_read_when_unread_exists() {
        let mut buf = RecvBuffer::new();
        let mut first = &b"GET / HTTP/1.1\r\n"[..];
        assert!(wait_for_request_start(&mut first, &mut buf).await.unwrap());
        // 読んでいれば EOF の `false` になる。未読があるので読まない。
        let mut eof = &b""[..];
        assert!(wait_for_request_start(&mut eof, &mut buf).await.unwrap());
        assert_eq!(buf.unread(), b"GET / HTTP/1.1\r\n");
    }

    #[tokio::test]
    async fn wait_for_request_start_returns_false_on_eof_with_empty_buffer() {
        let mut buf = RecvBuffer::new();
        let mut eof = &b""[..];
        assert!(!wait_for_request_start(&mut eof, &mut buf).await.unwrap());
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn wait_for_request_start_then_read_request_parses() {
        let mut reader = &b"GET /x HTTP/1.1\r\nHost: a\r\n\r\n"[..];
        let mut buf = RecvBuffer::new();
        assert!(wait_for_request_start(&mut reader, &mut buf).await.unwrap());
        let req = read_request(&mut reader, &mut buf).await.unwrap().unwrap();
        assert_eq!(req.head.target(), "/x");
    }

    #[tokio::test]
    async fn eof_in_head_after_request_start_is_unexpected_eof() {
        let mut reader = &b"GET / HT"[..];
        let mut buf = RecvBuffer::new();
        assert!(wait_for_request_start(&mut reader, &mut buf).await.unwrap());
        let err = read_request(&mut reader, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::UnexpectedEof));
    }

    #[test]
    fn http11_defaults_to_keep_alive() {
        let head = head_of(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(should_keep_alive(&head));
    }

    #[test]
    fn http11_connection_close_disables_keep_alive() {
        let head = head_of(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
        assert!(!should_keep_alive(&head));
    }

    #[test]
    fn http11_connection_close_case_insensitive() {
        let head = head_of(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: CLOSE\r\n\r\n");
        assert!(!should_keep_alive(&head));
    }

    #[test]
    fn http10_defaults_to_close() {
        let head = head_of(b"GET / HTTP/1.0\r\n\r\n");
        assert!(!should_keep_alive(&head));
    }

    #[test]
    fn http10_connection_keep_alive_enables_keep_alive() {
        let head = head_of(b"GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n");
        assert!(should_keep_alive(&head));
    }

    #[test]
    fn http10_connection_keep_alive_and_close_disables_keep_alive() {
        // `close` トークンが含まれる場合は HTTP/1.0 でも keep-alive を無効化する
        // （`keep-alive, close` の close トークン無視を防ぐ回帰テスト）。
        let head = head_of(b"GET / HTTP/1.0\r\nConnection: keep-alive, close\r\n\r\n");
        assert!(!should_keep_alive(&head));
    }

    #[test]
    fn connection_header_list_is_parsed() {
        let head = head_of(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: keep-alive, upgrade\r\n\r\n");
        assert!(should_keep_alive(&head));

        let head = head_of(b"GET / HTTP/1.1\r\nHost: h\r\nConnection: upgrade, close\r\n\r\n");
        assert!(!should_keep_alive(&head));
    }

    #[test]
    fn multiple_connection_headers_are_all_considered() {
        let head = head_of(
            b"GET / HTTP/1.1\r\nHost: h\r\nConnection: upgrade\r\nConnection: close\r\n\r\n",
        );
        assert!(!should_keep_alive(&head));
    }

    #[tokio::test]
    async fn reads_request_without_body() {
        let mut socket: &[u8] = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let req = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.head.method(), "GET");
        assert!(req.body.is_empty());
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn reads_request_with_body() {
        let mut socket: &[u8] = b"POST /items HTTP/1.1\r\nHost: h\r\nContent-Length: 4\r\n\r\nabcd";
        let mut buf = RecvBuffer::new();
        let req = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.head.method(), "POST");
        assert_eq!(req.body, b"abcd");
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn reads_request_split_across_multiple_chunks() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let payload = b"POST /items HTTP/1.1\r\nHost: h\r\nContent-Length: 4\r\n\r\nabcd";

        let write_task = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            for chunk in payload.chunks(3) {
                client.write_all(chunk).await.unwrap();
                client.flush().await.unwrap();
            }
        });

        let mut buf = RecvBuffer::new();
        let req = read_request(&mut server, &mut buf)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.head.method(), "POST");
        assert_eq!(req.body, b"abcd");

        write_task.await.unwrap();
    }

    #[tokio::test]
    async fn pipelined_requests_leave_remainder_in_buf() {
        let mut socket: &[u8] =
            b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let mut buf = RecvBuffer::new();

        let first = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("first request should be present");
        assert_eq!(first.head.target(), "/a");

        let second = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("second request should be present");
        assert_eq!(second.head.target(), "/b");
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn immediate_eof_returns_none() {
        let mut socket: &[u8] = b"";
        let mut buf = RecvBuffer::new();
        let req = read_request(&mut socket, &mut buf).await.unwrap();
        assert!(req.is_none());
    }

    #[tokio::test]
    async fn eof_mid_head_is_unexpected_eof() {
        let mut socket: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::UnexpectedEof));
    }

    #[tokio::test]
    async fn eof_mid_body_is_unexpected_eof() {
        let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 10\r\n\r\nabc";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::UnexpectedEof));
    }

    #[tokio::test]
    async fn parse_error_is_propagated() {
        let mut socket: &[u8] = b"G@T / HTTP/1.1\r\nHost: h\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::Parse(_)));
    }

    #[tokio::test]
    async fn body_error_is_propagated() {
        // `gzip` は chunked 以外の coding のため BodyError::TransferEncodingUnsupported
        // として拒否される（単独 `chunked` はイシュー #181 で受理対象になった
        // ため、本テストの入力から除外した）。
        let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: gzip\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::Body(_)));
    }

    #[tokio::test]
    async fn reads_chunked_request_body() {
        // イシュー #181: RFC 9112 §7.1 の chunked encoding の例（Wikipedia の
        // 記事から）を最小化した end-to-end 検証。
        let mut socket: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let req = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.body, b"Wikipedia");
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn chunked_pipelined_requests_leave_remainder_in_buf() {
        // chunked body の終端 CRLF までを正確に消費し、パイプライン済み次
        // リクエストが RecvBuffer に残ることを固定する（keep-alive 契約維持）。
        let mut socket: &[u8] = b"POST /a HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let mut buf = RecvBuffer::new();

        let first = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("first request should be present");
        assert_eq!(first.head.target(), "/a");
        assert_eq!(first.body, b"abcd");

        let second = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("second request should be present");
        assert_eq!(second.head.target(), "/b");
        assert!(buf.unread().is_empty());
    }

    #[tokio::test]
    async fn chunked_body_split_across_multiple_socket_chunks() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let payload =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n0\r\n\r\n";

        let write_task = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            for chunk in payload.chunks(5) {
                client.write_all(chunk).await.unwrap();
                client.flush().await.unwrap();
            }
        });

        let mut buf = RecvBuffer::new();
        let req = read_request(&mut server, &mut buf)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.body, b"Wiki");

        write_task.await.unwrap();
    }

    #[tokio::test]
    async fn chunked_error_is_propagated() {
        let mut socket: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\nZZZ\r\n";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::Chunked(_)));
    }

    #[tokio::test]
    async fn eof_mid_chunked_body_is_unexpected_eof() {
        let mut socket: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWi";
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::UnexpectedEof));
    }

    #[test]
    fn request_error_display_wraps_source_messages() {
        // 上位（コアループ・plugin-webrtc-proxy 等）はこの Display 文言を
        // ログ・エラー応答生成に使いうるため、内包エラーの文言が連結される
        // ことを固定する（PoC-9 教訓）。
        let parse_err = RequestError::from(ParseError::InvalidRequestLine);
        assert_eq!(
            parse_err.to_string(),
            "request parse error: invalid request line"
        );

        let body_err = RequestError::from(BodyError::BodyTooLarge);
        assert_eq!(
            body_err.to_string(),
            "request body error: Content-Length exceeds MAX_BODY_BYTES"
        );

        let chunked_err = RequestError::from(ChunkedError::TooManyChunks);
        assert_eq!(
            chunked_err.to_string(),
            "chunked body error: chunk count exceeds the limit"
        );

        assert_eq!(
            RequestError::UnexpectedEof.to_string(),
            "unexpected EOF while reading request"
        );

        let io_err = RequestError::Io(std::io::Error::other("boom"));
        assert_eq!(io_err.to_string(), "I/O error while reading request: boom");
    }

    #[test]
    fn request_error_source_exposes_underlying_error() {
        use std::error::Error;

        let parse_err = RequestError::from(ParseError::InvalidHeader);
        assert!(parse_err.source().is_some());

        let body_err = RequestError::from(BodyError::DuplicateContentLength);
        assert!(body_err.source().is_some());

        let chunked_err = RequestError::from(ChunkedError::InvalidChunkSize);
        assert!(chunked_err.source().is_some());

        // UnexpectedEof はこれ自体が終端要因であり、内包エラーを持たない契約。
        assert!(RequestError::UnexpectedEof.source().is_none());

        let io_err = RequestError::Io(std::io::Error::other("boom"));
        assert!(io_err.source().is_some());
    }

    #[tokio::test]
    async fn pipelined_second_request_parse_error_does_not_affect_first() {
        // 1 リクエスト目が正常でも、パイプライン済みの 2 リクエスト目が不正なら
        // 2 回目の read_request 呼び出しでのみエラーになることを固定する。
        let mut socket: &[u8] =
            b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nG@T /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let mut buf = RecvBuffer::new();

        let first = read_request(&mut socket, &mut buf)
            .await
            .unwrap()
            .expect("first request should be present");
        assert_eq!(first.head.target(), "/a");

        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::Parse(_)));
    }

    #[tokio::test]
    async fn read_request_with_limit_accepts_fixed_body_at_boundary() {
        let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 4\r\n\r\nabcd";
        let mut buf = RecvBuffer::new();
        let req = read_request_with_limit(&mut socket, &mut buf, 4)
            .await
            .unwrap()
            .expect("request should be present");
        assert_eq!(req.body, b"abcd");
    }

    #[tokio::test]
    async fn read_request_with_limit_rejects_fixed_body_over_boundary() {
        let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nabcde";
        let mut buf = RecvBuffer::new();
        let err = read_request_with_limit(&mut socket, &mut buf, 4)
            .await
            .unwrap_err();
        assert!(matches!(err, RequestError::Body(BodyError::BodyTooLarge)));
    }

    #[tokio::test]
    async fn read_request_with_limit_propagates_limit_to_chunked_decoder() {
        // カスタム上限が固定長経路だけでなく chunked 経路にも伝搬することを
        // 固定する（読み取りステップ 3「chunked 経路への limit 伝搬」）。
        let mut socket: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabcde\r\n0\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let err = read_request_with_limit(&mut socket, &mut buf, 4)
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            RequestError::Chunked(ChunkedError::BodyTooLarge)
        ));
    }

    #[tokio::test]
    async fn read_request_with_limit_zero_rejects_body_but_accepts_bodyless() {
        let mut socket: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\n\r\nx";
        let mut buf = RecvBuffer::new();
        let err = read_request_with_limit(&mut socket, &mut buf, 0)
            .await
            .unwrap_err();
        assert!(matches!(err, RequestError::Body(BodyError::BodyTooLarge)));

        let mut socket: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        let mut buf = RecvBuffer::new();
        let req = read_request_with_limit(&mut socket, &mut buf, 0)
            .await
            .unwrap()
            .expect("bodyless request should be present");
        assert!(req.body.is_empty());
    }

    #[tokio::test]
    async fn read_request_default_matches_max_body_bytes_limit() {
        // read_request が MAX_BODY_BYTES を渡す薄い wrapper であることの固定
        // （body.rs / chunked.rs の同種テストと同一方針）。
        let value = (MAX_BODY_BYTES + 1).to_string();
        let payload = format!("POST / HTTP/1.1\r\nHost: h\r\nContent-Length: {value}\r\n\r\n");
        let mut socket: &[u8] = payload.as_bytes();
        let mut buf = RecvBuffer::new();
        let err = read_request(&mut socket, &mut buf).await.unwrap_err();
        assert!(matches!(err, RequestError::Body(BodyError::BodyTooLarge)));
    }

    /// token の前後から取り除くのは OWS（空白とタブ）だけ（RFC 9110 5.6.3）。
    #[test]
    fn connection_tokens_trim_only_ows() {
        let keep = |version: &str, value: &str| {
            let raw = format!("GET / HTTP/{version}\r\nHost: h\r\nConnection: {value}\r\n\r\n");
            should_keep_alive(&head_of(raw.as_bytes()))
        };
        assert!(!keep("1.1", "x,\t close \t,y"));
        assert!(keep("1.0", "x,\t keep-alive \t,y"));
        for space in ["\u{a0}", "\u{3000}", "\u{85}"] {
            assert!(keep("1.1", &format!("x,{space}close")), "{space:?}");
            assert!(!keep("1.0", &format!("x,{space}keep-alive")), "{space:?}");
        }
    }

    /// 本文の上限を上げただけでは既定のチャンク数の上限を超える本文は読めず、チャンク数の上限を設定で上げたときだけ読める。
    #[tokio::test]
    async fn chunk_count_limit_is_raised_only_by_the_setting() {
        let count = crate::chunked::MAX_CHUNK_COUNT + 1;
        let mut payload =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        payload.extend(b"1\r\nA\r\n".repeat(usize::try_from(count).unwrap()));
        payload.extend_from_slice(b"0\r\n\r\n");

        for result in [
            read_request(&mut payload.as_slice(), &mut RecvBuffer::new()).await,
            read_request_with_limit(
                &mut payload.as_slice(),
                &mut RecvBuffer::new(),
                64 * MAX_BODY_BYTES,
            )
            .await,
            read_request_with_limits(
                &mut payload.as_slice(),
                &mut RecvBuffer::new(),
                MAX_BODY_BYTES,
                count - 1,
            )
            .await,
        ] {
            assert!(matches!(
                result,
                Err(RequestError::Chunked(ChunkedError::TooManyChunks))
            ));
        }
        let req = read_request_with_limits(
            &mut payload.as_slice(),
            &mut RecvBuffer::new(),
            MAX_BODY_BYTES,
            count,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(req.body.len(), usize::try_from(count).unwrap());
    }

    #[tokio::test]
    async fn read_request_head_leaves_body_and_pipelined_rest_in_buf() {
        let mut r: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\nhiGET / HTTP/1.1\r\n";
        let mut buf = RecvBuffer::new();
        let head = read_request_head(&mut r, &mut buf).await.unwrap().unwrap();
        assert!(buf.unread().starts_with(b"hi"));
        let body = read_request_body(&mut r, &mut buf, &head, 16, 10)
            .await
            .unwrap();
        assert_eq!(body, b"hi");
        assert_eq!(buf.unread(), b"GET / HTTP/1.1\r\n");
    }

    #[tokio::test]
    async fn read_request_head_returns_none_on_clean_eof() {
        let mut buf = RecvBuffer::new();
        assert!(
            read_request_head(&mut &b""[..], &mut buf)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn read_request_body_handles_none_chunked_and_too_large() {
        let mut buf = RecvBuffer::new();
        let mut r: &[u8] = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        let head = read_request_head(&mut r, &mut buf).await.unwrap().unwrap();
        assert!(
            read_request_body(&mut r, &mut buf, &head, 4, 4)
                .await
                .unwrap()
                .is_empty()
        );

        let mut r: &[u8] =
            b"POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n";
        let head = read_request_head(&mut r, &mut buf).await.unwrap().unwrap();
        assert_eq!(
            read_request_body(&mut r, &mut buf, &head, 16, 4)
                .await
                .unwrap(),
            b"ab"
        );

        let mut r: &[u8] = b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nabcde";
        let head = read_request_head(&mut r, &mut buf).await.unwrap().unwrap();
        let err = read_request_body(&mut r, &mut buf, &head, 4, 4)
            .await
            .unwrap_err();
        assert!(matches!(err, RequestError::Body(BodyError::BodyTooLarge)));
    }
}

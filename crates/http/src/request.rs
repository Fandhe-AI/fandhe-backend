//! HTTP/1.1 リクエストライン・ヘッダの sans-IO パーサ。
//!
//! [`parse_request_head`] はソケット I/O を持たない純関数（`&[u8]` → 構造体）。ソケット読み取り
//! ループと責務を分離でき、I/O なしでそのまま fuzz・doc test・単体テストに供せる。
//!
//! body の読み取り・keep-alive 判定・`Content-Length` / `Transfer-Encoding` の意味解釈は
//! 本モジュールの責務外。`headers()` で同名ヘッダ全件を出現順で取得できる API を提供し、
//! 重複 `Content-Length` 等の意味検証は呼び出し側ができる構造にとどめる（`Host` の重複・形・
//! HTTP/1.1 での欠落だけはここで検査する）。
//!
//! [`RequestHead`] はヒープアロケーションをヘッダ本数 N に依存しない定数個へ抑えるため、
//! ヘッド部を 1 個の所有バッファ（`Box<str>`）へコピーし、method / target / 各ヘッダ名・値は
//! そのバッファへの `Range<usize>` として保持する（設計は
//! `docs/design/zero-copy-request-head.md` の案 B。ライフタイムパラメータは持ち込まない）。
//! フィールドは非公開で、[`RequestHead::method`] / [`RequestHead::target`] のアクセサ経由
//! でのみ `&str` を取得させる。

use std::ops::Range;
use std::sync::LazyLock;

use crate::extensions::RequestExtensions;

/// リクエストヘッド（リクエストライン + ヘッダ + 空行）として許容するバイト数上限。
///
/// この上限はリソース枯渇（DoS）対策であり、`\r\n\r\n`（ヘッダ終端）に到達しない
/// まま累積バイト数がこの値を超えた場合も [`ParseError::HeaderSectionTooLarge`]
/// を返し、無限バッファ成長を防ぐ。
pub const MAX_HEADER_BYTES: usize = 16 * 1024;

/// 1 リクエストで許容するヘッダの最大本数。
///
/// ヘッダ本数を無制限に許すとパース処理・後段のヘッダ格納がリソース枯渇の
/// 攻撃対象になるため、超過時は [`ParseError::TooManyHeaders`] を返す。
pub const MAX_HEADER_COUNT: usize = 100;

/// リクエストラインで受理する HTTP バージョン。
///
/// HTTP/1.0・HTTP/1.1 以外（HTTP/0.9・HTTP/2 等）は
/// [`ParseError::UnsupportedVersion`] として拒否する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpVersion {
    /// `HTTP/1.0`
    Http10,
    /// `HTTP/1.1`
    Http11,
}

/// パース済みリクエストヘッド（body は含まない）。
///
/// body の読み取りは呼び出し元（ソケット I/O 層）の責務。
///
/// # 内部表現
///
/// `method` / `target` / 各ヘッダ名・値は個別の `String` ではなく、ヘッド部全体を 1 回だけ
/// コピーした所有バッファ `buf`（`Box<str>`、構築時に UTF-8 検証済み）への `Range<usize>` として
/// 保持する。1 リクエストあたりの追加ヒープアロケーションは `buf` 1 + `headers`（`Vec`）1 の
/// **ヘッダ本数 N に依存しない定数個**になる。
///
/// `Range` の境界はすべて UTF-8 文字境界であることをパース時の不変条件とする（区切りバイト
/// （SP・`:`・OWS・`\r\n`）は ASCII で UTF-8 継続バイト `0x80..=0xBF` と重ならないため、
/// マルチバイト文字の途中を切らない）。
///
/// `method` / `target` は非公開で、[`RequestHead::method`] / [`RequestHead::target`] 経由でのみ
/// `&str` を取得させる。ヘッダも非公開で出現順を保ち、[`RequestHead::header`] /
/// [`RequestHead::headers`] 経由でのみアクセスさせる。`version` は `Copy` 型のため `pub`。
#[derive(Debug, Clone)]
pub struct RequestHead {
    /// ヘッド部（リクエストライン + ヘッダ、末尾の空行 `\r\n\r\n` を含まない）の
    /// 所有コピー。構築時に UTF-8 として検証済み。以下の各 `Range` はすべて
    /// この文字列のバイトオフセットを指す。
    buf: Box<str>,
    /// `buf` 中の method の範囲（RFC 9110 tchar のみで構成される token として検証済み）。
    method: Range<usize>,
    /// `buf` 中の request-target の範囲（SP・制御文字・`#` を含まないことを検証済み）。
    target: Range<usize>,
    /// リクエストバージョン（HTTP/1.0 または HTTP/1.1 のみ）。
    pub version: HttpVersion,
    /// 出現順を保持したヘッダ列（`buf` 中の (名前, 値) の範囲。名前は大小文字を
    /// 区別せず比較する契約）。
    headers: Vec<(Range<usize>, Range<usize>)>,
    /// `RequestGate` が入れたリクエスト単位の値（イシュー #924）。パーサは常に
    /// 空で構築する。`PartialEq` の比較対象には含めない。
    extensions: RequestExtensions,
}

impl RequestHead {
    /// ゲートがこのリクエスト用に入れた値の拡張領域を返す（イシュー #924）。
    ///
    /// パーサが構築した直後は常に空で、コアが全ゲート通過後にのみ値を移す。
    /// 後段（ハンドラ等）は `&RequestHead` しか持たないため読み取り専用になる。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let ParseOutcome::Complete { head, .. } =
    ///     parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
    /// else { unreachable!() };
    /// assert!(head.extensions().is_empty());
    /// ```
    #[must_use]
    pub fn extensions(&self) -> &RequestExtensions {
        &self.extensions
    }

    /// 拡張領域への可変参照を返す。
    ///
    /// 本番経路で書き込むのはコアだけ（全ゲート通過後に器を移す）。`&RequestHead`
    /// しか受け取らない後段は書けない。ハンドラの単体テストで値を仕込む用途にも使う。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let ParseOutcome::Complete { mut head, .. } =
    ///     parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
    /// else { unreachable!() };
    /// head.extensions_mut().insert(42_u32).unwrap();
    /// assert_eq!(head.extensions().get::<u32>(), Some(&42));
    /// ```
    pub fn extensions_mut(&mut self) -> &mut RequestExtensions {
        &mut self.extensions
    }

    /// リクエストメソッドを返す（RFC 9110 tchar のみで構成される token として検証済み）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.method(), "GET");
    /// ```
    pub fn method(&self) -> &str {
        &self.buf[self.method.clone()]
    }

    /// request-target を返す（SP・制御文字・`#` を含まないことを検証済み、無正規化・非デコード）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET /items HTTP/1.1\r\nHost: example.com\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.target(), "/items");
    /// ```
    pub fn target(&self) -> &str {
        &self.buf[self.target.clone()]
    }

    /// 大文字小文字を無視して先頭一致するヘッダ値を取得する。
    ///
    /// 同名ヘッダが複数存在する場合は最初の 1 件のみを返す。全件が必要なら
    /// [`RequestHead::headers`] を使う。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.header("host"), Some("example.com"));
    /// assert_eq!(head.header("HOST"), Some("example.com"));
    /// assert_eq!(head.header("missing"), None);
    /// ```
    pub fn header(&self, name: &str) -> Option<&str> {
        self.header_values(name).next()
    }

    /// `name`（ASCII 大文字小文字を無視）に一致するヘッダの値を、出現順にすべて返す。
    ///
    /// 名前で絞る検索の唯一の実装。1 件だけ許すヘッダの重複の検査は呼び出し元が行う。
    pub(crate) fn header_values(&self, name: &str) -> impl Iterator<Item = &str> + Clone {
        self.headers
            .iter()
            .filter(move |(k, _)| self.buf[k.clone()].eq_ignore_ascii_case(name))
            .map(|(_, v)| &self.buf[v.clone()])
    }

    /// カンマ区切りのヘッダ `name`（複数行も可）に、要素 `member` があるかを返す。
    ///
    /// 要素は前後の OWS を除き、ASCII 大文字小文字を無視して比べる。
    pub(crate) fn has_list_member(&self, name: &str, member: &str) -> bool {
        self.header_values(name)
            .flat_map(|value| value.split(','))
            .any(|m| trim_ows_str(m).eq_ignore_ascii_case(member))
    }

    /// 全ヘッダを出現順に走査するイテレータを返す。
    ///
    /// 同名のヘッダはまとめず、受け取った行ごとに 1 件ずつ返す。ヘッドの解析は同名の
    /// ヘッダを拒否しない。`Content-Length` と `Transfer-Encoding` の重複は
    /// [`body_length`](crate::body::body_length) が拒否する。ほかのヘッダで重複を
    /// 許さない場合は、呼び出し側が件数を確かめて拒否する。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 1\r\nX-B: 2\r\nX-A: 3\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// let all: Vec<_> = head.headers().collect();
    /// assert_eq!(all, vec![("Host", "h"), ("X-A", "1"), ("X-B", "2"), ("X-A", "3")]);
    /// ```
    pub fn headers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.headers
            .iter()
            .map(move |(k, v)| (&self.buf[k.clone()], &self.buf[v.clone()]))
    }

    /// `target` からクエリ文字列を除いたパス部分を返す。
    ///
    /// 分離は `target` 中の**最初の `?` の 1 点のみ**で行う（`?` が存在しな
    /// ければ `target` 全体を返す）。上位層（`fandhe-backend-routes` の
    /// `Router::dispatch`）はこのパスをルート照合キーとして使う契約とし、
    /// クエリ文字列付きリクエスト（`GET /search?q=x`）が静的・パラメータ
    /// ルートの双方に一致できるようにする（イシュー #258）。
    ///
    /// % デコード・末尾スラッシュ正規化等は一切行わない。既存の
    /// 「target は無正規化・非デコードのまま保持する」契約を踏襲し、
    /// デコード差異によるルート一致のずれ（OWASP A01 正規化バイパス）を
    /// 生じさせない。デコード・再検証はハンドラの責務。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET /search?q=x&limit=10 HTTP/1.1\r\nHost: example.com\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.path(), "/search");
    /// assert_eq!(head.query(), Some("q=x&limit=10"));
    /// ```
    pub fn path(&self) -> &str {
        let target = self.target();
        match target.split_once('?') {
            Some((path, _)) => path,
            None => target,
        }
    }

    /// `target` からクエリ文字列（最初の `?` より後）を返す。
    ///
    /// `?` が存在しなければ `None`。`?` のみで値が空（`/search?`）の場合は
    /// `Some("")` を返し、「クエリ区切り自体の有無」を呼び出し側が区別
    /// できるようにする。生文字列のまま返し、% デコード・key-value 分解は
    /// 行わない（呼び出し元の責務、イシュー #258）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET /search HTTP/1.1\r\nHost: example.com\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.query(), None);
    /// ```
    pub fn query(&self) -> Option<&str> {
        self.target().split_once('?').map(|(_, query)| query)
    }

    /// 全 `Cookie` ヘッダ（大小文字無視）を出現順に結合し、cookie-pair の列へ分解する。
    ///
    /// 複数ヘッダは `"; "` で結合してから分解した場合と同一の結果を返す（RFC 6265bis の想定）。
    ///
    /// - 上限: `MAX_COOKIE_COUNT` / `MAX_COOKIE_STRING_BYTES`（[`crate::cookie`]）は**複数ヘッダの
    ///   累積値**へ適用する（分割送信で迂回させない。fail-closed、`.claude/rules/security.md`）
    /// - ヘッダ無し: 空の `Vec`（未送信は構文違反ではなく、`parse_cookie_header` の空文字列エラーとは別）
    /// - 不正な cookie-pair: スキップせず [`crate::cookie::CookieError::InvalidCookiePair`]
    ///   （fail-closed。[`crate::cookie`] モジュール doc の「読み取り側」節を参照）
    ///
    /// # Examples
    ///
    /// 単一 `Cookie` ヘッダを分解する:
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nCookie: a=1; b=2\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.cookies().unwrap(), vec![("a", "1"), ("b", "2")]);
    /// ```
    ///
    /// 複数 `Cookie` ヘッダは `"; "` 結合と等価に扱う:
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nCookie: a=1\r\nCookie: b=2\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.cookies().unwrap(), vec![("a", "1"), ("b", "2")]);
    /// ```
    ///
    /// `Cookie` ヘッダが無ければ空を返す:
    ///
    /// ```
    /// use fandhe_backend_http::request::parse_request_head;
    ///
    /// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
    /// let outcome = parse_request_head(buf).unwrap();
    /// let head = match outcome {
    ///     fandhe_backend_http::request::ParseOutcome::Complete { head, .. } => head,
    ///     _ => unreachable!(),
    /// };
    /// assert_eq!(head.cookies().unwrap(), Vec::<(&str, &str)>::new());
    /// ```
    pub fn cookies(&self) -> Result<Vec<(&str, &str)>, crate::cookie::CookieError> {
        let mut values = self.header_values("cookie").peekable();
        if values.peek().is_none() {
            return Ok(Vec::new());
        }
        crate::cookie::parse_cookie_values(values)
    }
}

/// 意味的等価性で比較する（`derive` は使わない）。
///
/// `buf` は OWS（ヘッダ値前後の SP/HTAB）の量が違うだけでバイト列が不一致になりうる
/// （`trim_ows` 適用後の値は等価）。`derive(PartialEq)` で `buf` を直接比較すると意味的に
/// 等価なヘッドが不等と判定されるため、[`RequestHead::method`]・[`RequestHead::target`]・
/// `version`・[`RequestHead::headers`] のアクセサ経由で、内部表現に関わらず値の等価性のみを
/// 判定する。ワイヤ上の値ではない [`RequestHead::extensions`] は比較対象に含めない。
impl PartialEq for RequestHead {
    fn eq(&self, other: &Self) -> bool {
        self.method() == other.method()
            && self.target() == other.target()
            && self.version == other.version
            && self.headers().eq(other.headers())
    }
}

impl Eq for RequestHead {}

/// [`parse_request_head`] の成功時の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum ParseOutcome {
    /// ヘッド解析が完了した。
    ///
    /// `consumed` は `buf` 先頭からヘッダ終端の空行（`\r\n\r\n`）までの
    /// 消費バイト数。呼び出し元は `buf[..consumed]` を読み捨て、残り
    /// （パイプライン済みの次リクエストや body 先頭）を保持する契約。
    Complete {
        /// 解析済みリクエストヘッド。
        head: RequestHead,
        /// ヘッダ終端までの消費バイト数。
        consumed: usize,
    },
    /// ヘッダ終端（`\r\n\r\n`）に未到達。呼び出し元は追加のバイト列を
    /// 読み取ってから再試行する（sans-IO 設計につき本関数はリトライしない）。
    Incomplete,
}

/// [`parse_request_head`] が返しうるエラー。
#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// ヘッダ部が [`MAX_HEADER_BYTES`] を超過した（リソース枯渇対策）。
    HeaderSectionTooLarge,
    /// ヘッダ本数が [`MAX_HEADER_COUNT`] を超過した（リソース枯渇対策）。
    TooManyHeaders,
    /// リクエストラインが `method SP target SP version` の形式に違反する（target の `#` を含む）。
    InvalidRequestLine,
    /// HTTP/1.0・HTTP/1.1 以外のバージョンが指定された。
    UnsupportedVersion,
    /// ヘッダ名・ヘッダ値が構文違反（tchar 違反・制御文字混入・obs-fold 等）、または `Host` が
    /// 重複しているか `uri-host [":" port]` の形でない、HTTP/1.1 で `Host` がない（RFC 9112 3.2）。
    InvalidHeader,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = match self {
            ParseError::HeaderSectionTooLarge => "header section exceeds MAX_HEADER_BYTES",
            ParseError::TooManyHeaders => "header count exceeds MAX_HEADER_COUNT",
            ParseError::InvalidRequestLine => "invalid request line",
            ParseError::UnsupportedVersion => "unsupported HTTP version",
            ParseError::InvalidHeader => "invalid header",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for ParseError {}

/// `buf` 先頭から 1 リクエスト分のヘッド（リクエストライン + ヘッダ）を解析する。
///
/// sans-IO な純関数であり、ソケット読み取りは行わない。呼び出し元（#67）が
/// ソケットから読み取ったバイト列をそのまま渡し、[`ParseOutcome::Incomplete`]
/// が返れば追加読み取り後に再試行する契約。
///
/// # 受理する構文
///
/// - 行終端は `\r\n` のみ（bare LF・bare CR は拒否）
/// - リクエストラインは `method SP target SP version` の 3 要素固定
/// - メソッドは RFC 9110 tchar のみ、request-target は SP・制御文字・`#` を含まない
/// - ヘッダ名は tchar のみ（コロン前の空白は tchar 違反として拒否）、値は
///   前後の OWS を trim し、trim 後の値に HTAB 以外の制御文字を含まない
/// - 継続行（obs-fold）は拒否する
/// - `Host` は高々 1 つで、値は `uri-host [":" port]`（空・IPv6 リテラルも可）。
///   HTTP/1.1 では必須（ない要求は `InvalidHeader`）、HTTP/1.0 では任意
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::request::{parse_request_head, HttpVersion, ParseOutcome};
///
/// let buf = b"POST /items HTTP/1.1\r\nHost: example.com\r\nContent-Length: 4\r\n\r\nbody";
/// match parse_request_head(buf).unwrap() {
///     ParseOutcome::Complete { head, consumed } => {
///         assert_eq!(head.method(), "POST");
///         assert_eq!(head.target(), "/items");
///         assert_eq!(head.version, HttpVersion::Http11);
///         // "body" はヘッダ終端より後ろにあるため consumed に含まれない。
///         assert_eq!(&buf[consumed..], b"body");
///     }
///     ParseOutcome::Incomplete => unreachable!(),
/// }
/// ```
///
/// HTTP/1.1 で `Host` がない要求は拒否し、HTTP/1.0 は受理する。
///
/// ```
/// use fandhe_backend_http::request::{parse_request_head, ParseError, ParseOutcome};
///
/// assert!(matches!(
///     parse_request_head(b"GET / HTTP/1.1\r\n\r\n"),
///     Err(ParseError::InvalidHeader)
/// ));
/// assert!(matches!(
///     parse_request_head(b"GET / HTTP/1.0\r\n\r\n"),
///     Ok(ParseOutcome::Complete { .. })
/// ));
/// ```
pub fn parse_request_head(buf: &[u8]) -> Result<ParseOutcome, ParseError> {
    parse_head_impl(buf, true)
}

/// [`parse_request_head`] の本体。`use_bulk_utf8` が `false` のときは常に span 単位の
/// UTF-8 検証経路を通る（差分テストの参照実装。本番は `true`）。
fn parse_head_impl(buf: &[u8], use_bulk_utf8: bool) -> Result<ParseOutcome, ParseError> {
    const TERMINATOR: &[u8] = b"\r\n\r\n";

    let terminator_pos = TERMINATOR_FINDER.find(buf);

    let header_end = match terminator_pos {
        Some(pos) => {
            let consumed = pos + TERMINATOR.len();
            if consumed > MAX_HEADER_BYTES {
                return Err(ParseError::HeaderSectionTooLarge);
            }
            pos
        }
        None => {
            if buf.len() >= MAX_HEADER_BYTES {
                return Err(ParseError::HeaderSectionTooLarge);
            }
            return Ok(ParseOutcome::Incomplete);
        }
    };

    let header_section = &buf[..header_end];
    // ヘッド部全体を 1 回だけ UTF-8 検証する。通れば、区切り（SP・`:`・OWS・`\r\n`）が
    // すべて ASCII のため各 span も有効な UTF-8 で、span ごとの検証は不要。失敗時は
    // span 単位の検証経路でエラーの種別と優先順位を従来どおり決める。
    let validated: Option<&str> = if use_bulk_utf8 {
        std::str::from_utf8(header_section).ok()
    } else {
        None
    };
    let spans_checked = validated.is_some();
    let mut lines = split_by_crlf(header_section);

    // リクエストライン・ヘッダ行の解析は `header_section` 内のバイトオフセット
    // （= 後で構築する `RequestHead::buf` 内のオフセットと一致）を `Range` で
    // 返す。各行パーサは行の先頭を 0 とした相対 `Range` を返すため、
    // `shift_range` で行の絶対開始位置を加算して `header_section` 全体基準へ
    // 揃える（イシュー #591。`buf` は `header_section` をそのままコピーする
    // ため、この絶対オフセットがそのまま `RequestHead` の Range になる）。
    let request_line_range = lines.next().ok_or(ParseError::InvalidRequestLine)?;
    let request_line = &header_section[request_line_range.clone()];
    let (method_rel, target_rel, version) = parse_request_line(request_line, spans_checked)?;
    let method = shift_range(&method_rel, request_line_range.start);
    let target = shift_range(&target_rel, request_line_range.start);

    // ヘッダ本数は「ヘッド部全体の `\r\n` 出現数」と一致する（リクエストライン
    // ～最初のヘッダの間・各ヘッダ間の区切りが 1 個ずつ、末尾ヘッダの後ろに
    // 区切りは無い（`header_section` は終端の空行を含まない）ため）。事前に
    // 数えて `Vec::with_capacity` することで、ヘッダ本数 N に応じた再確保を
    // 排除し alloc 回数を定数化する（設計文書 5.1 節の実測根拠）。
    //
    // `header_count` は最大 16 KiB の未信頼なヘッダ部に含まれる `\r\n` を
    // 単純カウントした値であり、`MAX_HEADER_COUNT` 検査（下のループ内）より
    // 前に確保処理へ渡すと、多数の空行等を送るだけで上限 100 件を大きく超える
    // 容量を検査前に確保できてしまう（並行接続によるメモリ枯渇 DoS の増幅）。
    // `MAX_HEADER_COUNT` で上限クランプしてから確保することで、最終的に `TooManyHeaders` として
    // 拒否されるリクエストでも確保量を定数上限内に抑える（fail-closed、[[security]]）。
    let header_count = CRLF_FINDER.find_iter(header_section).count();
    let capacity = header_count.min(MAX_HEADER_COUNT);
    let mut headers: Vec<(Range<usize>, Range<usize>)> = Vec::with_capacity(capacity);
    let mut host_seen = false;
    for line_range in lines {
        if headers.len() >= MAX_HEADER_COUNT {
            return Err(ParseError::TooManyHeaders);
        }
        let line = &header_section[line_range.clone()];
        let (name_rel, value_rel) = parse_header_line(line, spans_checked)?;
        // 重複した `Host` と不正な値は 400 にする（RFC 9112 3.2）。
        if line[name_rel.clone()].eq_ignore_ascii_case(b"host") {
            if host_seen || !crate::host::is_valid_host(&line[value_rel.clone()]) {
                return Err(ParseError::InvalidHeader);
            }
            host_seen = true;
        }
        headers.push((
            shift_range(&name_rel, line_range.start),
            shift_range(&value_rel, line_range.start),
        ));
    }
    // HTTP/1.1 は `Host` が必須（RFC 9112 3.2）。HTTP/1.0 はなくてよい。
    if version == HttpVersion::Http11 && !host_seen {
        return Err(ParseError::InvalidHeader);
    }

    // ヘッド部全体を 1 回だけコピーして所有バッファ化する。一括検証に失敗した
    // 経路では span 検証を通過していても `Err` を返す（`.expect()` を避けた
    // フェイルクローズ、設計文書 6.3 節）。
    let buf: Box<str> = match validated {
        Some(s) => Box::from(s),
        None => match std::str::from_utf8(header_section) {
            Ok(s) => Box::from(s),
            Err(_) => return Err(ParseError::InvalidHeader),
        },
    };

    let head = RequestHead {
        buf,
        method,
        target,
        version,
        headers,
        extensions: RequestExtensions::new(),
    };
    Ok(ParseOutcome::Complete {
        head,
        consumed: header_end + TERMINATOR.len(),
    })
}

/// `range` の開始・終了双方に `offset` を加算した `Range` を返す。
///
/// 各行パーサ（[`parse_request_line`] / [`parse_header_line`]）が返す
/// span はその行の先頭を 0 とした相対オフセットのため、[`parse_request_head`]
/// が行の絶対開始位置（`header_section` 基準）を加算して揃える。
fn shift_range(range: &Range<usize>, offset: usize) -> Range<usize> {
    (range.start + offset)..(range.end + offset)
}

/// ヘッド終端 `\r\n\r\n` の探索器。リクエストごとの構築を避けるため 1 回だけ作る。
static TERMINATOR_FINDER: LazyLock<memchr::memmem::Finder<'static>> =
    LazyLock::new(|| memchr::memmem::Finder::new(b"\r\n\r\n"));

/// ヘッダ行区切り `\r\n` の探索器（行分割とヘッダ本数の事前算出で共有）。
/// 探索は `memmem` のため最悪でも O(haystack) で、状態を持たず入力に依存しない。
static CRLF_FINDER: LazyLock<memchr::memmem::Finder<'static>> =
    LazyLock::new(|| memchr::memmem::Finder::new(b"\r\n"));

/// `haystack` 中で `needle` が最初に現れる位置を返す（見つからなければ `None`）。
///
/// 本番経路は静的な探索器（[`TERMINATOR_FINDER`] / [`CRLF_FINDER`]）を使う。これは
/// 探索器を都度構築する `memmem::find` の挙動を参照実装と突き合わせるテスト用。
#[cfg(test)]
pub(crate) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    memchr::memmem::find(haystack, needle)
}

/// ヘッダ部（末尾の空行を含まない）を `\r\n` 区切りで分割し、各行の
/// `section` 内 `Range<usize>` を返すイテレータを返す。
///
/// 分割はリテラル `\r\n` の出現位置でのみ行う。bare LF・bare CR はどの区切り
/// にも一致しないため区切られずセグメント内に残り、後続の tchar / 制御文字
/// 検証（[`parse_request_line`] / [`parse_header_line`]）で拒否される。これに
/// より obs-fold（継続行）も、先頭が SP/HTAB で始まる非 token セグメントとして
/// 自然に拒否される。
///
/// スライス（`&[u8]`）ではなく `Range<usize>` を返す。呼び出し元（[`parse_request_head`]）が
/// `header_section` 内の絶対オフセットとしてそのまま `RequestHead::buf` の `Range` に転用する。
fn split_by_crlf(section: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    CrlfSplit {
        section,
        pos: Some(0),
    }
}

/// [`split_by_crlf`] の内部イテレータ実装。オフセット追跡型（`section` 自体は
/// 縮小せず、走査開始位置 `pos` のみを進める）。
struct CrlfSplit<'a> {
    section: &'a [u8],
    pos: Option<usize>,
}

impl Iterator for CrlfSplit<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.pos?;
        let rest = &self.section[start..];
        match CRLF_FINDER.find(rest) {
            Some(rel_pos) => {
                let end = start + rel_pos;
                self.pos = Some(end + 2);
                Some(start..end)
            }
            None => {
                self.pos = None;
                Some(start..self.section.len())
            }
        }
    }
}

/// tchar 判定の定義（表 [`TCHAR_TABLE`] の生成元）。
const fn tchar_slow(b: u8) -> bool {
    matches!(
        b,
        b'!' | b'#'
            | b'$'
            | b'%'
            | b'&'
            | b'\''
            | b'*'
            | b'+'
            | b'-'
            | b'.'
            | b'^'
            | b'_'
            | b'`'
            | b'|'
            | b'~'
    ) || b.is_ascii_alphanumeric()
}

/// `tchar_slow` を全 256 値で評価した表（const 評価）。
static TCHAR_TABLE: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = tchar_slow(i as u8);
        i += 1;
    }
    t
};

/// RFC 9110 の tchar（token 構成文字）判定。
///
/// `!#$%&'*+-.^_`|~` と DIGIT・ALPHA のみを許容する。
fn is_tchar(b: u8) -> bool {
    TCHAR_TABLE[b as usize]
}

/// RFC 9110 の token（1 文字以上の tchar）判定。
///
/// ヘッダ名・メソッド・cookie 名の検証に使う。読み取り側と応答側で判定がずれないよう、
/// クレート内の token 検証はすべてここを通す。
pub(crate) fn is_token(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(|&b| is_tchar(b))
}

/// 制御文字（DoS・インジェクション対策で拒否する対象）判定。
///
/// `allow_htab` が `true` の場合のみ HTAB（0x09）を許容する
/// （ヘッダ値の内部 HTAB を許すため）。
pub(crate) fn is_forbidden_ctl(b: u8, allow_htab: bool) -> bool {
    if allow_htab && b == 0x09 {
        return false;
    }
    b < 0x20 || b == 0x7F
}

/// `line` を SP（`0x20`）区切りで分割し、各セグメントの `line` 内先頭
/// オフセットとスライスの組を返すイテレータを返す。
///
/// 連続する SP（例: `"GET  /"`）は間に長さ 0 のセグメントを生む（`str::split`
/// 同様、区切り文字を併合しない）。[`parse_request_line`] はこの性質を利用し、
/// 「3 要素固定・各要素非空」を検証する。
fn split_by_sp_with_offset(line: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut next = 0;
    std::iter::from_fn(move || {
        let start = next;
        // 最後のセグメントを返した後は `next` が行末を越え、`get` が `None` になる。
        let rest = line.get(start..)?;
        let len = rest.iter().position(|&b| b == b' ').unwrap_or(rest.len());
        next = start + len + 1;
        Some((start, &rest[..len]))
    })
}

/// リクエストライン 1 行を `(method, target, version)` に分解する。
///
/// `method` / `target` は `line` 先頭を 0 とした相対 `Range<usize>` で返す
/// （呼び出し元 [`parse_request_head`] が `header_section` 内の絶対位置へ
/// シフトする、イシュー #591）。`version` はその場で [`HttpVersion`] へ変換
/// するため所有権を要さず `Range` を返す必要がない。
fn parse_request_line(
    line: &[u8],
    utf8_checked: bool,
) -> Result<(Range<usize>, Range<usize>, HttpVersion), ParseError> {
    if line.iter().any(|&b| is_forbidden_ctl(b, false)) {
        return Err(ParseError::InvalidRequestLine);
    }

    let mut parts = split_by_sp_with_offset(line);
    // 要素は 3 個に固定する。空の要素は、下の要素ごとの検査が同じエラーで拒否する。
    let (Some((_, method)), Some((target_start, target)), Some((_, version)), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ParseError::InvalidRequestLine);
    };

    if !is_token(method) {
        return Err(ParseError::InvalidRequestLine);
    }
    // request-target: SP は split で既に除外済み。制御文字は上で行全体を検査済み。
    // RFC 9112 3.2: request-target にフラグメントは含まれない。`%23` は対象外（非デコード）。
    if target.is_empty() || target.contains(&b'#') {
        return Err(ParseError::InvalidRequestLine);
    }

    let http_version = parse_version(version)?;

    // method は tchar（ASCII）検査済み。target は一括検証済み（`utf8_checked`）でなければ
    // span 単位で検証する（設計文書 6.3 節）。
    if !utf8_checked && std::str::from_utf8(target).is_err() {
        return Err(ParseError::InvalidRequestLine);
    }

    let target_range = target_start..(target_start + target.len());

    Ok((0..method.len(), target_range, http_version))
}

/// バージョン token（例: `HTTP/1.1`）を [`HttpVersion`] に変換する。
///
/// `HTTP/` prefix を持たない場合は構文違反として [`ParseError::InvalidRequestLine`]、
/// prefix はあるが 1.0/1.1 以外の場合は [`ParseError::UnsupportedVersion`] を返す。
fn parse_version(version: &[u8]) -> Result<HttpVersion, ParseError> {
    const PREFIX: &[u8] = b"HTTP/";
    if !version.starts_with(PREFIX) {
        return Err(ParseError::InvalidRequestLine);
    }
    match &version[PREFIX.len()..] {
        b"1.1" => Ok(HttpVersion::Http11),
        b"1.0" => Ok(HttpVersion::Http10),
        _ => Err(ParseError::UnsupportedVersion),
    }
}

/// ヘッダ行 1 行を `(name, value)` に分解する。
///
/// - ヘッダ名は tchar のみ（コロン直前の空白は tchar 違反として自然に拒否される）
/// - 値は前後の OWS（SP/HTAB）を trim し、trim 後に HTAB 以外の制御文字が
///   残っていれば拒否する
/// - obs-fold（SP/HTAB で始まる継続行）はコロン欠如または名前の tchar 違反として拒否される
/// - 制御文字チェックは RFC 9110 の `obs-text`（0x80–0xFF）を通過させるが、これは
///   UTF-8 マルチバイト列の後続バイトを許容するためであり、生の obs-text を
///   オペークなバイト列として保持する意図ではない。値は本関数の戻り値が
///   `String`（= 有効な UTF-8 保証）であることに従い、最終的に厳密な UTF-8 として
///   検証する。マルチバイト列として不正な生の obs-text（例: 単独の `0xE9`）は
///   [`ParseError::InvalidHeader`] として拒否する
///
/// `name` / `value` は `line` 先頭を 0 とした相対 `Range<usize>` で返す
/// （呼び出し元 [`parse_request_head`] が `header_section` 内の絶対位置へ
/// シフトする、イシュー #591）。
fn parse_header_line(
    line: &[u8],
    utf8_checked: bool,
) -> Result<(Range<usize>, Range<usize>), ParseError> {
    let colon_pos = line
        .iter()
        .position(|&b| b == b':')
        .ok_or(ParseError::InvalidHeader)?;
    let (name, value_raw) = (&line[..colon_pos], &line[colon_pos + 1..]);

    if !is_token(name) {
        return Err(ParseError::InvalidHeader);
    }

    let value_rel = trim_ows_range(value_raw);
    let value = &value_raw[value_rel.clone()];
    if value.iter().any(|&b| is_forbidden_ctl(b, true)) {
        return Err(ParseError::InvalidHeader);
    }

    // name は tchar（ASCII）検査済み。value は一括検証済み（`utf8_checked`）でなければ
    // span 単位で検証する（設計文書 6.3 節）。
    if !utf8_checked && std::str::from_utf8(value).is_err() {
        return Err(ParseError::InvalidHeader);
    }

    let name_range = 0..colon_pos;
    let value_start = colon_pos + 1 + value_rel.start;
    let value_end = colon_pos + 1 + value_rel.end;

    Ok((name_range, value_start..value_end))
}

/// 前後の OWS（SP `0x20` / HTAB `0x09`）を取り除いた範囲を `bytes` 内の相対
/// `Range<usize>` として返す。
fn trim_ows_range(bytes: &[u8]) -> Range<usize> {
    let is_ows = |b: &u8| *b == b' ' || *b == b'\t';
    let start = bytes.iter().position(|b| !is_ows(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !is_ows(b))
        .map_or(start, |p| p + 1);
    start..end
}

/// `&str` 版の OWS（SP `0x20` / HTAB `0x09`）trim。
///
/// `str::trim()` は Unicode の空白文字全般（NBSP・BOM 等）を除去してしまい、
/// HTTP OWS（RFC 9110 §5.6.3 の SP/HTAB のみ）の定義より広くトリムしてしまう。
/// `Cookie` ヘッダの pair 分割（[`crate::cookie::parse_cookie_header`]・
/// [`RequestHead::cookies`]）では OWS 以外の Unicode 空白を trim してはならない
/// （trim 後の値が意図せず変化し、本来 `InvalidCookiePair` になるべき pair が
/// 誤って受理される fail-closed 契約の後退を防ぐ）。
///
/// SP/HTAB は ASCII の 1 バイト文字であり UTF-8 の継続バイト（`0x80..=0xBF`）とは
/// 重ならないため、バイト境界での trim は UTF-8 境界を破壊しない。
pub(crate) fn trim_ows_str(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || c == '\t')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(buf: &[u8]) -> (RequestHead, usize) {
        match parse_request_head(buf).expect("parse should succeed") {
            ParseOutcome::Complete { head, consumed } => (head, consumed),
            ParseOutcome::Incomplete => panic!("expected Complete, got Incomplete"),
        }
    }

    /// パーサは常に空の拡張領域で構築する（クライアント入力から器へ値が入らない）。
    #[test]
    fn parsed_head_has_empty_extensions() {
        let (head, _) = complete(b"GET / HTTP/1.1\r\nHost: h\r\nX-Test-User: alice\r\n\r\n");
        assert!(head.extensions().is_empty());
    }

    /// 拡張領域は `PartialEq` の比較対象外、`Debug` は値を出さない、`Clone` は共有する。
    #[test]
    fn extensions_are_ignored_by_eq_and_hidden_from_debug() {
        let raw = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n";
        let (plain, _) = complete(raw);
        let (mut with_ext, _) = complete(raw);
        with_ext
            .extensions_mut()
            .insert(String::from("super-secret-claims"))
            .unwrap();
        assert_eq!(plain, with_ext);
        assert!(!format!("{with_ext:?}").contains("super-secret"));
        let cloned = with_ext.clone();
        assert_eq!(
            cloned.extensions().get::<String>().map(String::as_str),
            Some("super-secret-claims")
        );
    }

    #[test]
    fn request_head_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RequestHead>();
    }

    #[test]
    fn get_without_headers() {
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, consumed) = complete(buf);
        assert_eq!(head.method(), "GET");
        assert_eq!(head.target(), "/");
        assert_eq!(head.version, HttpVersion::Http11);
        assert_eq!(head.headers().count(), 1);
        assert_eq!(consumed, buf.len());
    }

    #[test]
    fn get_with_multiple_headers() {
        let buf = b"GET /path HTTP/1.1\r\nHost: example.com\r\nAccept: */*\r\n\r\n";
        let (head, consumed) = complete(buf);
        assert_eq!(head.method(), "GET");
        assert_eq!(head.target(), "/path");
        assert_eq!(head.header("host"), Some("example.com"));
        assert_eq!(head.header("Accept"), Some("*/*"));
        assert_eq!(consumed, buf.len());
    }

    #[test]
    fn post_with_body_is_not_consumed() {
        let buf = b"POST /items HTTP/1.1\r\nHost: h\r\nContent-Length: 4\r\n\r\nabcd";
        let (head, consumed) = complete(buf);
        assert_eq!(head.method(), "POST");
        assert_eq!(head.header("content-length"), Some("4"));
        assert_eq!(&buf[consumed..], b"abcd");
    }

    #[test]
    fn http_10_is_accepted() {
        let buf = b"GET / HTTP/1.0\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.version, HttpVersion::Http10);
    }

    #[test]
    fn consumed_excludes_pipelined_next_request() {
        let buf = b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nGET /b HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, consumed) = complete(buf);
        assert_eq!(head.target(), "/a");
        assert_eq!(&buf[consumed..], b"GET /b HTTP/1.1\r\nHost: h\r\n\r\n");
    }

    #[test]
    fn header_lookup_is_case_insensitive_and_preserves_order() {
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 1\r\nX-B: 2\r\nX-A: 3\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.header("x-a"), Some("1"));
        let all: Vec<_> = head.headers().collect();
        assert_eq!(
            all,
            vec![("Host", "h"), ("X-A", "1"), ("X-B", "2"), ("X-A", "3")]
        );
    }

    #[test]
    fn path_and_query_without_query_string() {
        let buf = b"GET /search HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "/search");
        assert_eq!(head.query(), None);
    }

    #[test]
    fn path_and_query_with_query_string() {
        let buf = b"GET /search?q=x&limit=10 HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "/search");
        assert_eq!(head.query(), Some("q=x&limit=10"));
    }

    #[test]
    fn path_and_query_with_empty_query_string() {
        // `?` のみ（値なし）は「クエリ区切りは存在するが空」を表す Some("") を返す。
        let buf = b"GET /search? HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "/search");
        assert_eq!(head.query(), Some(""));
    }

    #[test]
    fn path_and_query_split_on_first_question_mark_only() {
        // 2 個目以降の `?` はクエリ文字列側にそのまま残す（1 点分離の契約）。
        let buf = b"GET /a?b?c HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "/a");
        assert_eq!(head.query(), Some("b?c"));
    }

    #[test]
    fn path_does_not_percent_decode() {
        // % デコードは行わない契約。`%3F`（エンコード済み `?`）はパス側に残る。
        let buf = b"GET /a%3Fb HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "/a%3Fb");
        assert_eq!(head.query(), None);
    }

    #[test]
    fn path_and_query_for_asterisk_form() {
        let buf = b"OPTIONS * HTTP/1.1\r\nHost: h\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.path(), "*");
        assert_eq!(head.query(), None);
    }

    #[test]
    fn incomplete_on_empty_input() {
        assert_eq!(parse_request_head(b""), Ok(ParseOutcome::Incomplete));
    }

    #[test]
    fn incomplete_mid_request_line() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/1."),
            Ok(ParseOutcome::Incomplete)
        );
    }

    #[test]
    fn incomplete_just_before_terminator() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/1.1\r\n\r"),
            Ok(ParseOutcome::Incomplete)
        );
    }

    #[test]
    fn header_section_too_large_when_terminator_missing() {
        let mut buf = vec![b'a'; MAX_HEADER_BYTES];
        assert_eq!(
            parse_request_head(&buf),
            Err(ParseError::HeaderSectionTooLarge)
        );
        buf.truncate(MAX_HEADER_BYTES - 1);
        assert_eq!(parse_request_head(&buf), Ok(ParseOutcome::Incomplete));
    }

    #[test]
    fn header_section_too_large_when_terminator_found_over_budget() {
        let filler = vec![b'a'; MAX_HEADER_BYTES];
        let mut buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-Big: ".to_vec();
        buf.extend_from_slice(&filler);
        buf.extend_from_slice(b"\r\n\r\n");
        assert_eq!(
            parse_request_head(&buf),
            Err(ParseError::HeaderSectionTooLarge)
        );
    }

    /// `Host` を含めてちょうど `total` 本のヘッダを持つ要求を組み立てる。
    fn request_with_header_count(total: usize) -> Vec<u8> {
        let mut buf = b"GET / HTTP/1.1\r\nHost: h\r\n".to_vec();
        for i in 1..total {
            buf.extend_from_slice(format!("X-{i}: v\r\n").as_bytes());
        }
        buf.extend_from_slice(b"\r\n");
        buf
    }

    #[test]
    fn header_count_at_limit_is_accepted() {
        let buf = request_with_header_count(MAX_HEADER_COUNT);
        let ParseOutcome::Complete { head, consumed } = parse_request_head(&buf).unwrap() else {
            panic!("expected Complete");
        };
        assert_eq!(head.headers().count(), MAX_HEADER_COUNT);
        assert_eq!(consumed, buf.len());
    }

    /// 上限のすぐ外側（1 本だけ多い要求）を拒否する。
    #[test]
    fn too_many_headers() {
        let buf = request_with_header_count(MAX_HEADER_COUNT + 1);
        assert_eq!(parse_request_head(&buf), Err(ParseError::TooManyHeaders));
    }

    #[test]
    fn invalid_method_character() {
        let buf = b"G@T / HTTP/1.1\r\nHost: h\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidRequestLine));
    }

    #[test]
    fn request_line_missing_element() {
        assert_eq!(
            parse_request_head(b"GET /\r\n\r\n"),
            Err(ParseError::InvalidRequestLine)
        );
    }

    #[test]
    fn request_line_extra_element() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/1.1 extra\r\n\r\n"),
            Err(ParseError::InvalidRequestLine)
        );
    }

    #[test]
    fn split_by_sp_keeps_empty_segments_and_offsets() {
        let split = |line| split_by_sp_with_offset(line).collect::<Vec<_>>();
        assert_eq!(split(b""), [(0, &b""[..])]);
        assert_eq!(split(b"a"), [(0, &b"a"[..])]);
        assert_eq!(split(b"a "), [(0, &b"a"[..]), (2, b"")]);
        assert_eq!(split(b" a"), [(0, &b""[..]), (1, b"a")]);
        assert_eq!(split(b"ab  c"), [(0, &b"ab"[..]), (3, b""), (4, b"c")]);
    }

    /// 要素の数と空の要素の検査は、バージョンの検査（`UnsupportedVersion`）より先に効く。
    #[test]
    fn request_line_shape_is_checked_before_version() {
        for line in [
            "",
            "GET",
            "GET /",
            "GET / ",
            "GET  HTTP/2.0",
            " / HTTP/2.0",
            " GET / HTTP/2.0",
            "GET  / HTTP/2.0",
            "GET /  HTTP/2.0",
            "GET / HTTP/2.0 ",
            "GET / HTTP/2.0 x",
        ] {
            assert_eq!(
                parse_request_line(line.as_bytes(), true),
                Err(ParseError::InvalidRequestLine),
                "{line:?}"
            );
        }
        assert_eq!(
            parse_request_line(b"GET /a HTTP/2.0", true),
            Err(ParseError::UnsupportedVersion)
        );
        assert_eq!(
            parse_request_line(b"GET /a HTTP/1.1", true),
            Ok((0..3, 4..6, HttpVersion::Http11))
        );
    }

    #[test]
    fn unsupported_version_http_2() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/2.0\r\n\r\n"),
            Err(ParseError::UnsupportedVersion)
        );
    }

    #[test]
    fn unsupported_version_http_0_9() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/0.9\r\n\r\n"),
            Err(ParseError::UnsupportedVersion)
        );
    }

    #[test]
    fn malformed_version_prefix() {
        assert_eq!(
            parse_request_head(b"GET / FOO/1.1\r\n\r\n"),
            Err(ParseError::InvalidRequestLine)
        );
    }

    #[test]
    fn bare_lf_in_request_line_is_rejected() {
        assert_eq!(
            parse_request_head(b"GET / HTTP/1.1\nHost: x\r\n\r\n"),
            Err(ParseError::InvalidRequestLine)
        );
    }

    #[test]
    fn colon_before_space_in_header_name_is_rejected() {
        let buf = b"GET / HTTP/1.1\r\nHost : example.com\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn obs_fold_is_rejected() {
        let buf = b"GET / HTTP/1.1\r\nHost: example.com\r\n value\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn fragment_in_target_is_rejected() {
        for t in ["/#a", "/#", "/a#", "/a?b#c", "http://h/p#f"] {
            let buf = format!("GET {t} HTTP/1.1\r\nHost: h\r\n\r\n");
            assert_eq!(
                parse_request_head(buf.as_bytes()),
                Err(ParseError::InvalidRequestLine),
                "{t}"
            );
        }
    }

    #[test]
    fn percent_encoded_hash_and_header_hash_are_accepted() {
        let ParseOutcome::Complete { head, .. } =
            parse_request_head(b"GET /a%23b?q=%23 HTTP/1.1\r\nHost: h\r\nX-A: a#b\r\n\r\n")
                .unwrap()
        else {
            panic!("incomplete")
        };
        assert_eq!(head.target(), "/a%23b?q=%23");
    }

    #[test]
    fn nul_byte_in_target_is_rejected() {
        let buf = b"GET /\0 HTTP/1.1\r\nHost: h\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidRequestLine));
    }

    #[test]
    fn control_char_in_header_value_is_rejected() {
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-Bad: a\0b\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn header_missing_colon_is_rejected() {
        let buf = b"GET / HTTP/1.1\r\nHostexample.com\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn valid_utf8_multibyte_header_value_is_accepted() {
        // "café" の "é" は UTF-8 で 0xC3 0xA9（obs-text 範囲だが正当なマルチバイト列）。
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-Name: caf\xC3\xA9\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(
            head.headers().find(|(n, _)| *n == "X-Name").map(|(_, v)| v),
            Some("café")
        );
    }

    #[test]
    fn lone_obs_text_byte_in_header_value_is_rejected() {
        // 単独の 0xE9 は有効な UTF-8 マルチバイト列を構成しないため拒否する。
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-Bad: a\xE9b\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn parse_error_display_messages_are_stable() {
        // エラーメッセージが上位層（RequestError::Display 等）で連結される契約
        // であり、文言が意図せず変わっていないことを固定する（PoC-9 教訓:
        // Display 文言はステータス行同様に検証すべき出力の一部）。
        assert_eq!(
            ParseError::HeaderSectionTooLarge.to_string(),
            "header section exceeds MAX_HEADER_BYTES"
        );
        assert_eq!(
            ParseError::TooManyHeaders.to_string(),
            "header count exceeds MAX_HEADER_COUNT"
        );
        assert_eq!(
            ParseError::InvalidRequestLine.to_string(),
            "invalid request line"
        );
        assert_eq!(
            ParseError::UnsupportedVersion.to_string(),
            "unsupported HTTP version"
        );
        assert_eq!(ParseError::InvalidHeader.to_string(), "invalid header");
    }

    #[test]
    fn parse_error_implements_std_error() {
        // `RequestError::source()`（connection.rs）が `&dyn std::error::Error` として
        // 返せることをコンパイル時に固定する。
        fn assert_error<E: std::error::Error>() {}
        assert_error::<ParseError>();
    }

    #[test]
    fn http_version_variants_are_distinct() {
        assert_ne!(HttpVersion::Http10, HttpVersion::Http11);
        assert_eq!(HttpVersion::Http11, HttpVersion::Http11);
    }

    #[test]
    fn crlf_only_terminator_with_bare_lf_body_boundary_is_rejected() {
        // ヘッダ終端は必ず `\r\n\r\n` のみで判定する。ヘッダ部内に bare LF が
        // 混入した場合、行分割が崩れて tchar 違反として拒否されることを固定する
        // （リクエストスマグリング対策の一環）。
        let buf = b"GET / HTTP/1.1\r\nHost: example.com\nX-A: 1\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidHeader));
    }

    #[test]
    fn cookies_header_name_lookup_is_case_insensitive() {
        // ヘッダ名の大文字小文字混在（`cookie` / `Cookie`）でも同一ヘッダ集合
        // として拾えることを固定する（`RequestHead::cookies` の `headers()`
        // フィルタは `eq_ignore_ascii_case` を使う契約）。
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\ncookie: a=1\r\nCOOKIE: b=2\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.cookies().unwrap(), vec![("a", "1"), ("b", "2")]);
    }

    #[test]
    fn cookies_unicode_whitespace_around_pair_is_not_trimmed() {
        // NBSP（U+00A0）は HTTP OWS（SP/HTAB）ではないため `RequestHead::cookies`
        // でも trim してはならない（`crate::cookie` の同名テストと対の固定、
        // `str::trim()` の Unicode 空白全般 trim を使わない契約の回帰防止）。
        let buf = "GET / HTTP/1.1\r\nHost: h\r\ncookie: a=1;\u{a0}b=2\r\n\r\n".as_bytes();
        let (head, _) = complete(buf);
        assert_eq!(
            head.cookies().unwrap_err(),
            crate::cookie::CookieError::InvalidCookiePair
        );
    }

    #[test]
    fn cookies_pair_count_cumulative_across_headers_exactly_at_max_is_accepted() {
        // 複数 `Cookie` ヘッダに跨って組数がちょうど上限に達する場合は受理する
        // （累積上限の境界値。`crate::cookie::MAX_COOKIE_COUNT` 参照）。
        let half = crate::cookie::MAX_COOKIE_COUNT / 2;
        let rest = crate::cookie::MAX_COOKIE_COUNT - half;
        let header_a = (0..half)
            .map(|i| format!("a{i}=v"))
            .collect::<Vec<_>>()
            .join("; ");
        let header_b = (0..rest)
            .map(|i| format!("b{i}=v"))
            .collect::<Vec<_>>()
            .join("; ");
        let buf = format!(
            "GET / HTTP/1.1\r\nHost: h\r\nCookie: {header_a}\r\nCookie: {header_b}\r\n\r\n"
        );
        let (head, _) = complete(buf.as_bytes());
        assert_eq!(
            head.cookies().unwrap().len(),
            crate::cookie::MAX_COOKIE_COUNT
        );
    }

    #[test]
    fn cookies_pair_count_cumulative_across_headers_exceeding_max_is_rejected() {
        // 単一ヘッダでは上限を超えないが、複数 `Cookie` ヘッダを合算すると
        // 超過するケース。ヘッダ分割による上限迂回を防ぐ契約を固定する。
        let half = crate::cookie::MAX_COOKIE_COUNT / 2;
        let rest = crate::cookie::MAX_COOKIE_COUNT - half + 1;
        let header_a = (0..half)
            .map(|i| format!("a{i}=v"))
            .collect::<Vec<_>>()
            .join("; ");
        let header_b = (0..rest)
            .map(|i| format!("b{i}=v"))
            .collect::<Vec<_>>()
            .join("; ");
        let buf = format!(
            "GET / HTTP/1.1\r\nHost: h\r\nCookie: {header_a}\r\nCookie: {header_b}\r\n\r\n"
        );
        let (head, _) = complete(buf.as_bytes());
        assert_eq!(
            head.cookies().unwrap_err(),
            crate::cookie::CookieError::TooManyCookies
        );
    }

    #[test]
    fn cookies_byte_length_cumulative_across_headers_exceeding_max_is_rejected() {
        // 単一ヘッダでは上限バイト数を超えないが、複数 `Cookie` ヘッダの
        // 結合後の長さ（`"; "` 結合込み）で超過するケースを固定する。
        let half_len = crate::cookie::MAX_COOKIE_STRING_BYTES / 2;
        let value_a = "a".repeat(half_len - 2);
        let value_b = "b".repeat(half_len);
        let header_a = format!("k={value_a}");
        let header_b = format!("k={value_b}");
        let buf = format!(
            "GET / HTTP/1.1\r\nHost: h\r\nCookie: {header_a}\r\nCookie: {header_b}\r\n\r\n"
        );
        let (head, _) = complete(buf.as_bytes());
        assert_eq!(
            head.cookies().unwrap_err(),
            crate::cookie::CookieError::CookieStringTooLarge
        );
    }

    /// [`find_subslice`] を memmem ベースへ変更する前の参照実装
    /// （イシュー #586）。差分テストでのみ使用し、新実装との返値完全一致を
    /// 検証する（リクエストスマグリング防止: ヘッド終端位置が 1 バイトでも
    /// ずれるとヘッダ/ボディ境界の解釈差につながるため）。
    fn find_subslice_reference(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return None;
        }
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    #[test]
    fn find_subslice_matches_reference_implementation() {
        let needle_variants: &[&[u8]] = &[b"\r\n\r\n", b"\r\n", b"X"];
        let cases: &[&[u8]] = &[
            b"",
            b"\r",
            b"\r\n",
            b"\r\n\r",
            b"\r\n\r\n",
            b"a\r\n\r\nb",
            b"\r\r\r\r",
            b"\r\n\r\r\n\r\n",
            b"\r\n\r\nX",
            b"X\r\n\r\n",
            b"\r\n\r",
            b"\n\r\n\r\n",
            b"aaaa",
            b"\r\n\r\n\r\n\r\n",
        ];
        for needle in needle_variants {
            for case in cases {
                assert_eq!(
                    find_subslice(case, needle),
                    find_subslice_reference(case, needle),
                    "haystack={case:?} needle={needle:?}"
                );
            }
        }

        // needle が haystack と同長・haystack より長いケース
        let haystack = b"\r\n\r\n";
        assert_eq!(
            find_subslice(haystack, b"\r\n\r\n"),
            find_subslice_reference(haystack, b"\r\n\r\n")
        );
        assert_eq!(
            find_subslice(haystack, b"\r\n\r\n\r\n"),
            find_subslice_reference(haystack, b"\r\n\r\n\r\n")
        );

        // 空 needle・空 haystack
        assert_eq!(find_subslice(b"", b""), find_subslice_reference(b"", b""));
        assert_eq!(
            find_subslice(b"abc", b""),
            find_subslice_reference(b"abc", b"")
        );
    }

    /// 静的探索器版 [`split_by_crlf`] が、逐次 `find_subslice` 版と同じ行範囲を返す。
    #[test]
    fn split_by_crlf_matches_sequential_reference() {
        fn reference(section: &[u8]) -> Vec<Range<usize>> {
            let mut out = Vec::new();
            let mut start = 0;
            loop {
                match find_subslice(&section[start..], b"\r\n") {
                    Some(rel) => {
                        out.push(start..start + rel);
                        start += rel + 2;
                    }
                    None => {
                        out.push(start..section.len());
                        return out;
                    }
                }
            }
        }
        let cases: &[&[u8]] = &[
            b"",
            b"a",
            b"a\r\nb",
            b"a\rb\nc",
            b"a\r\r\nb",
            b"a\r\n",
            b"a\r",
            b"\r\n\r\n\r\n",
            b"\n\r\n\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: y",
        ];
        for case in cases {
            let got: Vec<_> = split_by_crlf(case).collect();
            assert_eq!(got, reference(case), "{case:?}");
        }
    }

    #[test]
    fn find_subslice_empty_needle_is_none() {
        assert_eq!(find_subslice(b"abc", b""), None);
        assert_eq!(find_subslice(b"", b""), None);
    }

    #[test]
    fn parse_request_head_terminator_split_across_reads() {
        // ヘッド終端 `\r\n\r\n` が読み取り単位の境界をまたぐケース（バッファ
        // 分割着弾）を固定する。1 回目は終端直前の `\r` までしか届かず
        // Incomplete、`\n` 到着後の 2 回目で Complete になることを検証する
        // （memmem 化後も探索対象バッファ全体を都度再走査する前提は不変）。
        let full = b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n";
        let split_at = full.len() - 1; // 末尾の `\n` の直前で分割
        let (head_part, _) = full.split_at(split_at);

        assert!(matches!(
            parse_request_head(head_part),
            Ok(ParseOutcome::Incomplete)
        ));

        let (head, consumed) = complete(full);
        assert_eq!(head.method(), "GET");
        assert_eq!(head.target(), "/x");
        assert_eq!(consumed, full.len());
    }

    #[test]
    fn method_and_target_utf8_boundary_case() {
        // method / target 単独では非 ASCII は tchar / 制御文字検証で事実上
        // 拒否されるが、target は非 ASCII を許容しうる経路（tchar 検証は
        // method のみに適用）のため、マルチバイト UTF-8 を含む target で
        // アクセサが文字境界 panic しないことを固定する（イシュー #591、
        // `RequestHead::buf` の `Range` インデックスが UTF-8 境界を破壊
        // しない不変条件の回帰防止）。
        let buf = "GET /caf\u{e9} HTTP/1.1\r\nHost: h\r\n\r\n".as_bytes();
        let (head, _) = complete(buf);
        assert_eq!(head.target(), "/caf\u{e9}");
    }

    #[test]
    fn invalid_utf8_in_target_is_rejected() {
        // 単独の 0xE9（有効な UTF-8 マルチバイト列を構成しない）を target に
        // 混入した場合、span 単位の UTF-8 検証（`parse_request_line`）で
        // 拒否されることを固定する（設計文書 6.3 節の 2 段検証のうち
        // span 検証側の回帰防止）。
        let buf = b"GET /a\xE9b HTTP/1.1\r\nHost: h\r\n\r\n";
        assert_eq!(parse_request_head(buf), Err(ParseError::InvalidRequestLine));
    }

    #[test]
    fn partial_eq_is_semantic_not_byte_identical() {
        // `buf`（ヘッド部の生バイト列コピー）は OWS 量の違いでバイト列として
        // 不一致になりうるが、`PartialEq` はアクセサ経由の意味的等価性で
        // 比較する（`derive` を使わない手動実装、イシュー #591）。ヘッダ値の
        // 前後 OWS 量だけが異なる 2 つのヘッドが等価と判定されることを固定する。
        let a = complete(b"GET / HTTP/1.1\r\nHost: h\r\nX-A: value\r\n\r\n").0;
        let b = complete(b"GET / HTTP/1.1\r\nHost: h\r\nX-A:   value  \r\n\r\n").0;
        assert_eq!(a, b);
    }

    #[test]
    fn partial_eq_detects_header_value_difference() {
        let a = complete(b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 1\r\n\r\n").0;
        let b = complete(b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 2\r\n\r\n").0;
        assert_ne!(a, b);
    }

    #[test]
    fn headers_vec_capacity_matches_header_count() {
        // ヘッダ本数の事前算出（`CRLF_FINDER.find_iter(..).count()`）が実際のヘッダ本数と一致し、
        // 過不足なく `Vec::with_capacity` されることを固定する（イシュー #591、
        // 性能改善ツリー #579 Phase 3 の alloc 定数化の前提）。
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 1\r\nX-B: 2\r\nX-C: 3\r\n\r\n";
        let (head, _) = complete(buf);
        assert_eq!(head.headers().count(), 4);
    }

    // ---- 一括 UTF-8 検証と span 単位検証の差分テスト（イシュー #1221） ----

    /// 参照実装（常に span 単位検証）と本番経路の結果・アクセサ動作が一致することを確かめる。
    fn assert_same_as_reference(buf: &[u8]) {
        let fast = parse_head_impl(buf, true);
        let reference = parse_head_impl(buf, false);
        assert_eq!(fast, reference, "input: {buf:?}");
        if let Ok(ParseOutcome::Complete { head, .. }) = &fast {
            // 範囲インデックスが文字境界に乗ることをアクセサ呼び出しで確かめる。
            let _ = head.method();
            let _ = head.target();
            for (n, v) in head.headers() {
                assert!(head.header(n).is_some());
                let _ = v;
            }
        }
    }

    #[test]
    fn bulk_utf8_matches_reference_on_handwritten_cases() {
        let cases: &[&[u8]] = &[
            b"GET /\xff HTTP/2.0\r\n\r\n",
            b"GET / HTTP/1.\xff\r\n\r\n",
            b"GET /\xff HTTP/1.1\r\nHost: h\r\n\r\n",
            b"G\xffT / HTTP/1.1\r\nHost: h\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX-\xff: a\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX-A: a\xffb\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nbad line\xff\r\nX: 1\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xff\r\nbad line\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \x01\xff\r\n\r\n",
            b"GET /\xe3\x81 HTTP/1.1\r\nHost: h\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xe3\x81 \r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xc0\xaf\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xed\xa0\x80\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xf4\x90\x80\x80\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \x80\r\n\r\n",
            b"GET /\xe6\x97\xa5\xe6\x9c\xac HTTP/1.1\r\nHost: h\r\nX:\t\xf0\x9f\x98\x80\ta\tb \r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: a\r\n\r\n\xff\xff",
            b"GET / HTTP/1.1\r\nHost: h\r\nX: \xff",
            b"GET / HTTP/1.1\r\nHost: h\r\n\r\n",
            b"\xff",
        ];
        for c in cases {
            assert_same_as_reference(c);
        }
        // 終端なしで上限超過
        let mut big = b"GET / HTTP/1.1\r\nHost: h\r\nX: \xff".to_vec();
        big.resize(MAX_HEADER_BYTES + 8, b'a');
        assert_same_as_reference(&big);
    }

    #[test]
    fn bulk_utf8_error_priority_with_header_count_limit() {
        for bad_at in [2usize, 100, 101, 102] {
            let mut buf = b"GET / HTTP/1.1\r\n".to_vec();
            for i in 1..=105usize {
                if i == 1 {
                    buf.extend_from_slice(b"Host: h\r\n");
                } else if i == bad_at {
                    buf.extend_from_slice(b"X: \xff\r\n");
                } else {
                    buf.extend_from_slice(b"X: a\r\n");
                }
            }
            buf.extend_from_slice(b"\r\n");
            assert_same_as_reference(&buf);
            let r = parse_request_head(&buf);
            let expected = if bad_at <= MAX_HEADER_COUNT {
                ParseError::InvalidHeader
            } else {
                ParseError::TooManyHeaders
            };
            assert_eq!(r, Err(expected), "bad_at={bad_at}");
        }
    }

    #[test]
    fn bulk_utf8_matches_reference_on_mutations() {
        let seeds: &[&[u8]] = &[
            b"GET /a/b?c=d HTTP/1.1\r\nHost: example.com\r\nX-A:  v \r\n\r\nbody",
            b"POST /\xe6\x97\xa5 HTTP/1.0\r\nX: \xf0\x9f\x98\x80\r\nY:\t1\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: h\r\n\r\n",
        ];
        let inserts: &[&[u8]] = &[
            b"\r\n",
            b" ",
            b":",
            b"\t",
            b"\xff",
            b"\xe3\x81",
            b"\x80",
            b"\xc0\xaf",
            b"\r",
            b"\n",
            b"\0",
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for seed in seeds {
            for _ in 0..20_000 {
                let mut v = seed.to_vec();
                for _ in 0..(1 + next() % 3) {
                    if v.is_empty() {
                        break;
                    }
                    let pos = (next() as usize) % v.len();
                    match next() % 4 {
                        0 => v[pos] = 0x80 | (next() as u8),
                        1 => {
                            let ins = inserts[(next() as usize) % inserts.len()];
                            v.splice(pos..pos, ins.iter().copied());
                        }
                        2 => {
                            v.remove(pos);
                        }
                        _ => v.truncate(pos),
                    }
                }
                assert_same_as_reference(&v);
            }
        }
    }

    /// fuzz corpus（`parse_request_head` / `head_semantics`）を差分テストで再生する。
    #[test]
    fn bulk_utf8_matches_reference_on_fuzz_corpus() {
        for target in ["parse_request_head", "head_semantics"] {
            let dir = format!("{}/fuzz/corpus/{target}", env!("CARGO_MANIFEST_DIR"));
            // crates.io 配布物には fuzz/ が含まれないため、無ければスキップする。
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            let entries: Vec<_> = read.collect();
            for entry in entries {
                let path = entry.expect("dir entry").path();
                let data = std::fs::read(&path).expect("read corpus file");
                assert_same_as_reference(&data);
                if let Ok(ParseOutcome::Complete { head, .. }) = parse_request_head(&data) {
                    let _ = crate::body::body_length(&head);
                    let _ = crate::connection::should_keep_alive(&head);
                }
            }
        }
    }

    #[test]
    fn tchar_table_matches_definition_for_all_bytes() {
        for b in 0..=255u8 {
            assert_eq!(is_tchar(b), tchar_slow(b), "byte {b:#x}");
        }
    }

    #[test]
    fn token_is_one_or_more_tchars() {
        assert!(is_token(b"X-Custom_1"));
        assert!(is_token(b"*"));
        assert!(!is_token(b""));
        for bad in [
            &b"a b"[..],
            b"a,b",
            b"a:",
            b"\ta",
            b"a\x7f",
            b"\xe3\x81\x82",
        ] {
            assert!(!is_token(bad), "{bad:?}");
        }
    }

    #[test]
    fn header_values_returns_all_matches_in_order() {
        let buf =
            b"GET / HTTP/1.1\r\nHost: h\r\nX-A: 1\r\nX-Ab: no\r\nx-a:\r\nX: no\r\nX-A: 3\r\n\r\n";
        let (head, _) = complete(buf);
        let all: Vec<_> = head.header_values("x-A").collect();
        assert_eq!(all, ["1", "", "3"]);
        assert_eq!(head.header("x-A"), Some("1"));
        assert_eq!(head.header_values("missing").count(), 0);
    }

    #[test]
    fn has_list_member_checks_every_line_and_whole_members() {
        let buf = b"GET / HTTP/1.1\r\nHost: h\r\nX-L: a, Bee\r\nx-l: ,\tc \r\nY: d\r\n\r\n";
        let (head, _) = complete(buf);
        for member in ["a", "bee", "C"] {
            assert!(head.has_list_member("X-L", member), "{member}");
        }
        // 部分一致・別のヘッダの要素は数えない。
        for member in ["be", "a, bee", "d"] {
            assert!(!head.has_list_member("X-L", member), "{member}");
        }
    }

    /// 連結後の長さは、ヘッダの間の `"; "`（2 バイト）を含めて数える。
    #[test]
    fn cookies_joined_length_boundary_counts_separators() {
        let max = crate::cookie::MAX_COOKIE_STRING_BYTES;
        for (total, ok) in [(max, true), (max + 1, false)] {
            // 3 本: `a=1` + `"; "` + `b=2` + `"; "` + `c=…`
            let last = format!("c={}", "x".repeat(total - 3 - 2 - 3 - 2 - 2));
            let buf = format!(
                "GET / HTTP/1.1\r\nHost: h\r\nCookie: a=1\r\nCookie: b=2\r\nCookie: {last}\r\n\r\n"
            );
            let (head, _) = complete(buf.as_bytes());
            match head.cookies() {
                Ok(pairs) => assert!(ok && pairs.len() == 3, "{total}"),
                Err(e) => {
                    assert!(!ok, "{total}");
                    assert_eq!(e, crate::cookie::CookieError::CookieStringTooLarge);
                }
            }
        }
    }

    /// 空の `Cookie` 行は「ヘッダなし」と違い、空の pair として拒否する。
    #[test]
    fn cookies_empty_line_is_rejected_unlike_missing_header() {
        for lines in ["Cookie:\r\n", "Cookie: a=1\r\nCookie:\r\n"] {
            let buf = format!("GET / HTTP/1.1\r\nHost: h\r\n{lines}\r\n");
            let (head, _) = complete(buf.as_bytes());
            assert_eq!(
                head.cookies().unwrap_err(),
                crate::cookie::CookieError::InvalidCookiePair,
                "{lines:?}"
            );
        }
    }

    fn with_host_lines(version: &str, lines: &str) -> Result<ParseOutcome, ParseError> {
        parse_request_head(format!("GET / HTTP/{version}\r\n{lines}\r\n").as_bytes())
    }

    /// 受理する `Host` の形（空・ポート付き・IPv6 リテラル・アンダースコア等）。
    #[test]
    fn valid_host_values_are_accepted() {
        for host in [
            "",
            "example.com",
            "example.com.",
            "example.com:8080",
            "example.com:",
            ":8080",
            "my_service:8080",
            "xn--wgv71a.example",
            "127.0.0.1:3000",
            "a%20b",
            "a,b;c=d",
            "[::1]",
            "[::1]:8080",
            "[2001:db8::1]:",
            "[::ffff:192.0.2.1]",
            "[v1.a:b]",
        ] {
            for version in ["1.0", "1.1"] {
                let got = with_host_lines(version, &format!("hOsT: \t{host} \r\n"));
                let Ok(ParseOutcome::Complete { head, .. }) = got else {
                    panic!("{host:?}: {got:?}");
                };
                assert_eq!(head.header("host"), Some(host));
            }
        }
    }

    #[test]
    fn invalid_host_values_are_rejected() {
        for host in [
            "a b",
            "a, b",
            "a/b",
            "http://a",
            "user@a",
            "a?b",
            "a#b",
            "a\\b",
            "a\tb",
            "a:b",
            "a:80:90",
            "a:-1",
            "::1",
            "a%2",
            "a%zz",
            "\u{e9}.example",
            "\u{a0}a",
            "[::1",
            "::1]",
            "[]",
            "[::1]a",
            "[::1]:x",
            "[127.0.0.1]",
            "[fe80::1%25en0]",
            "[v1.]",
            "[v.a]",
            "a[::1]",
        ] {
            for version in ["1.0", "1.1"] {
                assert_eq!(
                    with_host_lines(version, &format!("Host: {host}\r\n")),
                    Err(ParseError::InvalidHeader),
                    "{host:?}"
                );
            }
        }
    }

    /// 値が同じでも、名前の大文字小文字が違っても、2 つ目の `Host` は受け付けない。
    #[test]
    fn repeated_host_is_rejected() {
        for lines in [
            "Host: a\r\nHost: a\r\n",
            "Host: a\r\nX: 1\r\nhOST: b\r\n",
            "Host:\r\nHost:\r\n",
        ] {
            for version in ["1.0", "1.1"] {
                assert_eq!(
                    with_host_lines(version, lines),
                    Err(ParseError::InvalidHeader),
                    "{lines:?}"
                );
            }
        }
    }

    /// HTTP/1.1 では `Host` がない（似た名前だけの）要求を拒否する。
    #[test]
    fn missing_host_is_rejected_on_http11() {
        for lines in ["", "Hos: a b\r\nHosts: a b\r\nX-Host: a b\r\n"] {
            assert_eq!(
                with_host_lines("1.1", lines).map(|_| ()),
                Err(ParseError::InvalidHeader),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn missing_host_is_accepted_on_http10() {
        for lines in ["", "Hos: a b\r\nHosts: a b\r\nX-Host: a b\r\n"] {
            let got = with_host_lines("1.0", lines);
            assert!(matches!(got, Ok(ParseOutcome::Complete { .. })), "{got:?}");
        }
    }

    /// 本数超過・行の構文違反は、欠落より先に判定される。
    #[test]
    fn host_absence_is_checked_after_per_line_errors() {
        let many = "X: 1\r\n".repeat(MAX_HEADER_COUNT + 1);
        assert_eq!(
            with_host_lines("1.1", &many).map(|_| ()),
            Err(ParseError::TooManyHeaders)
        );
    }
}

//! `application/x-www-form-urlencoded` ボディパーサ（sans-IO、イシュー #308）。
//!
//! 上位層 `fandhe-backend-routes` クレートの `RouteHandler`
//! （`Box<dyn Fn(&RequestHead, &[u8]) -> Response>`）は
//! ボディを `&[u8]` のまま渡す契約であり、フォーム POST（`k=v&k2=v2`）の解釈は
//! ハンドラ側の責務として残されていた。本モジュールはその分解処理を
//! `crates/http` クレート内へ集約し、[`crate::query`]（`&`/`=` 分解、イシュー #306）・
//! [`crate::percent`]（percent-decode、イシュー #307）の既存 sans-IO 純関数を
//! 合成して提供する。新規依存は追加しない（pay-for-what-you-use）。
//!
//! # 呼び出し契約
//!
//! [`parse_form`] はハンドラが Content-Type を [`is_form_content_type`] で
//! 確認した**後**にのみ、生の body `&[u8]` を渡して呼ぶ想定。
//! Content-Type を確認せずに任意ボディを渡すとパーサ混乱（意図しない
//! media type を form として誤解釈するリスク）につながるため避けること。
//!
//! ```text
//! head.header("content-type").is_some_and(form::is_form_content_type)
//!     .then(|| form::parse_form(body))
//! ```
//!
//! # form-urlencoded 固有のデコード仕様
//!
//! [`crate::query::parse_query`]・[`crate::percent`] は `+` を変換しない
//! 非デコード契約だが、`application/x-www-form-urlencoded`（WHATWG URL 仕様）
//! は `+` を半角スペースへ変換する固有仕様を持つ。[`parse_form`] は
//! **`+` → 半角スペース置換を percent-decode より先に適用する**。この順序が
//! 逆だと `%2B`（percent-encode された literal `+`）が誤って空白化される
//! （`%2B` → `+` → decode で誤って空白になる）ため、実装上の不変条件として
//! 固定する。
//!
//! # 二重デコード禁止・デコード後の再検証（[`crate::percent`] と同一契約）
//!
//! [`parse_form`] は key/value それぞれに 1 回だけデコードを適用する。返した
//! `Vec<(String, String)>` の値を再度デコードに通さないこと（多重エンコードに
//! よるフィルタ回避を防ぐ、OWASP A03）。デコード結果には `%00`・制御文字等が
//! 現れうるため、ファイルパス・ログ・下流システムへ渡す前の再検証は呼び出し元
//! （ハンドラ）の責務とする。
//!
//! # DoS 耐性（`.claude/rules/security.md` リソース枯渇対策）
//!
//! [`chunked`](crate::chunked)・[`query`](crate::query) と同じ「バッファ確保前に
//! 上限を検査し fail-closed で拒否する」方針を踏襲する。既定値
//! （[`MAX_FORM_BYTES`] = 8 KiB・[`MAX_FORM_PAIRS`] = 256 組）は据え置きつつ、
//! 呼び出し側が [`FormLimits`] + [`parse_form_with_limit`] で上限を指定できる
//! （クエリ文字列の上限とは独立。内部では上限引数版のクエリ分解へ委譲するため
//! 二重判定で食い違わない）。既定上限は percent-encode 後のバイト数に掛かる
//! （判定単位は入力本文のバイト数。3 バイト文字を全て `%XX` にした場合は 1 文字 9 バイトで
//! 約 910 文字が目安、[`MAX_FORM_BYTES`] 参照）。既定値を本文上限（1 MiB）へ揃える案・ルートごとの
//! 本文上限は、解析コストと DoS 耐性の後退を理由に採らない。上限超過時は
//! 部分結果を一切返さない。
//!
//! # HTTP 応答への変換
//!
//! [`FormError`] は [`IntoResponse`] を実装し、上限超過は 413、UTF-8 不正・
//! percent-decode 失敗は 400 の固定メッセージ JSON 応答になる。
//! `Result<Response, HttpError>` を返すハンドラでは `parse_form(body)?` と書ける。

use crate::error::{HttpError, IntoResponse};
use crate::percent::{PercentDecodeError, decode_str};
use crate::query::{QueryError, parse_query_with_limits};
use crate::response::Response;

/// [`parse_form`] / [`FormLimits::DEFAULT`] が使うフォームボディの既定最大バイト数。
///
/// クエリ文字列の上限（[`crate::query::MAX_QUERY_BYTES`]）とは独立した定数
/// （現時点では同値）。[`parse_form_with_limit`] で呼び出し側が上書きできる。
///
/// # percent-encode 後のバイト数に掛かる
///
/// 判定対象は生 body の `body.len()`、つまり percent-encode **後**のバイト数であり、
/// decode 後の文字数ではない。ASCII 以外の文字は UTF-8 の 1 バイトが `%XX` の
/// 3 バイトになるため、8 KiB に入る文字数は次のように少なくなる。
///
/// | 文字の種類 | UTF-8 | encode 後 | 8 KiB に入る文字数（概算） |
/// |---|---|---|---|
/// | 英数字・`*`・`-`・`.`・`_` | 1 | 1 | 8,192 |
/// | 2 バイト文字（アクセント付きラテン文字など） | 2 | 6 | 約 1,365 |
/// | 3 バイト文字（日本語など） | 3 | 9 | 約 910 |
/// | 4 バイト文字（絵文字など） | 4 | 12 | 約 682 |
///
/// 上表は「ブラウザーのフォームシリアライザーが未エスケープで出す文字（英数字・`*`・`-`・
/// `.`・`_`。空白は `+`）は 1 バイト、それ以外（`~` も `%7E` の 3 バイト）と多バイト文字は
/// UTF-8 の各バイトを `%XX` にした場合」の目安である（`%XX` にする ASCII 文字は 1 文字 3 バイトとなり、
/// 8 KiB に入るのは 2,730 文字）。文字数はキー名・`=`・`&` を差し引く前の概算で、
/// たとえば `a=` の値に入るのは 1 バイト文字でも最大 8,190 文字である。未エスケープの非 ASCII 文字は入力中でも UTF-8 の
/// バイト数（日本語は 3 バイト）で数える。
///
/// キー名・`=`・`&` も同じ上限を消費する。日本語主体の本文を受ける場合は
/// [`parse_form_with_limit`] と [`FormLimits::with_max_bytes`] で上限を引き上げる
/// （`parse_form_with_limit` は任意の `&[u8]` を受ける sans-IO API で、関数内で適用するのは
/// [`FormLimits`] の上限だけである。サーバー側の本文上限 `Server::max_body_bytes`（既定 1 MiB）は、
/// その `Server` の本文読み取り処理を通った本文にのみ効き、本関数を単独で使う場合は適用されない。
/// 解析コストが増えるため必要最小にとどめること）。
///
/// ```
/// use fandhe_backend_http::form::{parse_form, FormError};
///
/// // `a=` の 2 バイト + 910 × 9 バイト = 8,192 バイトちょうどで受理される。
/// let ok = format!("a={}", "%E3%81%82".repeat(910));
/// assert_eq!(ok.len(), 8192);
/// assert!(parse_form(ok.as_bytes()).is_ok());
///
/// // 日本語 911 文字は 8,201 バイトとなり超過する。
/// let ng = format!("a={}", "%E3%81%82".repeat(911));
/// assert_eq!(parse_form(ng.as_bytes()).unwrap_err(), FormError::BodyTooLong);
///
/// // 4 バイト文字（絵文字）は 12 バイトを消費し、682 個で 2 + 8,184 バイト。
/// let emoji_ok = format!("a={}", "%F0%9F%98%80".repeat(682));
/// assert!(parse_form(emoji_ok.as_bytes()).is_ok());
/// let emoji_ng = format!("a={}", "%F0%9F%98%80".repeat(683));
/// assert_eq!(parse_form(emoji_ng.as_bytes()).unwrap_err(), FormError::BodyTooLong);
/// ```
pub const MAX_FORM_BYTES: usize = 8 * 1024;

/// [`parse_form`] / [`FormLimits::DEFAULT`] が使う key-value 組数の既定上限。
///
/// クエリ文字列の上限（[`crate::query::MAX_QUERY_PAIRS`]）とは独立した定数
/// （現時点では同値）。[`parse_form_with_limit`] で呼び出し側が上書きできる。
pub const MAX_FORM_PAIRS: usize = 256;

/// [`parse_form_with_limit`] に渡すフォームの上限（バイト数・組数）。
///
/// 取り違えやすい `usize` 2 個を名前付き指定にするための値型。
/// [`FormLimits::DEFAULT`] は [`parse_form`] と同じ既定値
/// （[`MAX_FORM_BYTES`]・[`MAX_FORM_PAIRS`]）。
///
/// ```
/// use fandhe_backend_http::form::{FormLimits, MAX_FORM_BYTES, MAX_FORM_PAIRS};
///
/// let limits = FormLimits::DEFAULT.with_max_bytes(64 * 1024).with_max_pairs(1024);
/// assert_eq!(limits.max_bytes(), 64 * 1024);
/// assert_eq!(limits.max_pairs(), 1024);
/// assert_eq!(FormLimits::default().max_bytes(), MAX_FORM_BYTES);
/// assert_eq!(FormLimits::default().max_pairs(), MAX_FORM_PAIRS);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormLimits {
    max_bytes: usize,
    max_pairs: usize,
}

impl FormLimits {
    /// [`parse_form`] と同じ既定上限（[`MAX_FORM_BYTES`]・[`MAX_FORM_PAIRS`]）。
    pub const DEFAULT: FormLimits = FormLimits {
        max_bytes: MAX_FORM_BYTES,
        max_pairs: MAX_FORM_PAIRS,
    };

    /// ボディ最大バイト数を差し替えた値を返す。
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// key-value 組数の上限を差し替えた値を返す。
    #[must_use]
    pub const fn with_max_pairs(mut self, max_pairs: usize) -> Self {
        self.max_pairs = max_pairs;
        self
    }

    /// ボディ最大バイト数を返す。
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// key-value 組数の上限を返す。
    #[must_use]
    pub const fn max_pairs(&self) -> usize {
        self.max_pairs
    }
}

impl Default for FormLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// [`parse_form`] が返しうるエラー。
///
/// `Display` 実装はボディ内容・キー値を含めない（位置情報のみ。ログへの
/// 機密混入防止、`.claude/rules/security.md`）。
///
/// # HTTP 応答への対応づけ（イシュー #831）
///
/// [`IntoResponse`] と `From<FormError> for` [`HttpError`] を実装する。
/// ステータスとボディのメッセージは次の固定表で、`Decode` の位置情報や
/// ボディ内容は応答に含めない（`error` モジュールと同じ情報漏えい対策）。
///
/// | variant | status | message |
/// |---|---|---|
/// | `BodyTooLong` | 413 | `form body too large` |
/// | `TooManyPairs` | 413 | `too many form fields` |
/// | `InvalidUtf8Body` | 400 | `form body is not valid UTF-8` |
/// | `Decode(_)` | 400 | `invalid form encoding` |
///
/// ```
/// use fandhe_backend_http::error::{HttpError, IntoResponse};
/// use fandhe_backend_http::form::{parse_form, FormError, MAX_FORM_BYTES};
/// use fandhe_backend_http::response::Response;
///
/// fn handler(body: &[u8]) -> Result<Response, HttpError> {
///     let pairs = parse_form(body)?;
///     Ok(Response::new(200, pairs.len().to_string().into_bytes()))
/// }
///
/// let too_long = "a".repeat(MAX_FORM_BYTES + 1);
/// let res = handler(too_long.as_bytes()).into_response();
/// assert_eq!(res.status, 413);
///
/// let res = handler(b"a=%ZZ").into_response();
/// assert_eq!(res.status, 400);
/// assert_eq!(res.body, br#"{"error":"invalid form encoding"}"#);
///
/// assert_eq!(FormError::TooManyPairs.into_response().status, 413);
/// ```
#[derive(Debug, PartialEq, Eq)]
pub enum FormError {
    /// フォームボディ全体が上限（[`parse_form`] では [`MAX_FORM_BYTES`]、
    /// [`parse_form_with_limit`] では指定値）を超過した。
    BodyTooLong,
    /// key-value 組数が上限（[`parse_form`] では [`MAX_FORM_PAIRS`]、
    /// [`parse_form_with_limit`] では指定値）を超過した。
    TooManyPairs,
    /// 生ボディが UTF-8 として不正（percent-decode 前の検査）。
    InvalidUtf8Body,
    /// key または value の percent-decode に失敗した。
    Decode(PercentDecodeError),
}

impl std::fmt::Display for FormError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormError::BodyTooLong => f.write_str("form body exceeds MAX_FORM_BYTES"),
            FormError::TooManyPairs => f.write_str("form pair count exceeds MAX_FORM_PAIRS"),
            FormError::InvalidUtf8Body => f.write_str("form body is not valid UTF-8"),
            FormError::Decode(err) => write!(f, "form field percent-decode failed: {err}"),
        }
    }
}

impl std::error::Error for FormError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FormError::Decode(err) => Some(err),
            _ => None,
        }
    }
}

impl From<FormError> for HttpError {
    /// 対応表は [`FormError`] の doc を参照。網羅的 `match` により variant 追加時に
    /// 未対応をコンパイルエラーにする。メッセージは `&'static str` の固定文言のみ。
    fn from(err: FormError) -> Self {
        match err {
            FormError::BodyTooLong => HttpError::new(413, "form body too large"),
            FormError::TooManyPairs => HttpError::new(413, "too many form fields"),
            FormError::InvalidUtf8Body => HttpError::new(400, "form body is not valid UTF-8"),
            FormError::Decode(_) => HttpError::new(400, "invalid form encoding"),
        }
    }
}

impl IntoResponse for FormError {
    /// [`HttpError`] へ変換して JSON エラー応答（413 / 400）にする。
    fn into_response(self) -> Response {
        HttpError::from(self).into_response()
    }
}

impl From<QueryError> for FormError {
    fn from(err: QueryError) -> Self {
        match err {
            QueryError::QueryTooLong => FormError::BodyTooLong,
            QueryError::TooManyPairs => FormError::TooManyPairs,
        }
    }
}

/// `+` → 半角スペース置換ののち percent-decode を適用する（モジュール doc
/// comment の「form-urlencoded 固有のデコード仕様」節の順序を実装する内部
/// ヘルパ）。
fn decode_form_component(component: &str) -> Result<String, PercentDecodeError> {
    // `+` は percent-encode されないため単純な文字置換で安全に処理できる
    // （`replace` は `%2B` のような既存の percent-encode 列には触れない）。
    let space_normalized = component.replace('+', " ");
    decode_str(&space_normalized)
}

/// `application/x-www-form-urlencoded` ボディを key-value 組へ分解する
/// sans-IO 純関数。
///
/// 処理順（WHATWG URL `application/x-www-form-urlencoded` パーサ準拠）:
///
/// 1. `body.len() > `[`MAX_FORM_BYTES`]` → `Err(BodyTooLong)`（バッファ確保前に検査。`body.len()` は percent-encode 後のバイト数）
/// 2. `body` を UTF-8 として検証（失敗時 `Err(InvalidUtf8Body)`）
/// 3. [`crate::query::parse_query`] で `&`/`=` 分解（組数上限も同関数が検査）
/// 4. 各 key/value に `+` → 空白 → percent-decode を適用
///
/// 出現順の `Vec<(String, String)>` を返す。重複キーは保持し、除重・上書きは
/// 呼び出し側の責務（[`crate::query::parse_query`] と同一セマンティクス）。
///
/// # Errors
///
/// 上限超過・不正な UTF-8・不正な percent-encoding のいずれかで `Err` を返し、
/// 部分結果は一切生成しない（fail-closed、モジュール doc comment参照）。
///
/// # Examples
///
/// todo 追加フォームの解析例（受け入れ条件 4）:
///
/// ```
/// use fandhe_backend_http::form::{is_form_content_type, parse_form};
///
/// assert!(is_form_content_type("application/x-www-form-urlencoded; charset=UTF-8"));
/// let pairs = parse_form(b"title=Buy+milk&done=false").unwrap();
/// assert_eq!(
///     pairs,
///     vec![
///         ("title".to_string(), "Buy milk".to_string()),
///         ("done".to_string(), "false".to_string()),
///     ]
/// );
/// ```
///
/// percent-decode された日本語値の復元例:
///
/// ```
/// use fandhe_backend_http::form::parse_form;
///
/// let pairs = parse_form("title=%E7%89%9B%E4%B9%B3".as_bytes()).unwrap();
/// assert_eq!(pairs, vec![("title".to_string(), "牛乳".to_string())]);
/// ```
///
/// # 上限と日本語本文
///
/// 本文長の上限（[`MAX_FORM_BYTES`]）は percent-encode **後**の生バイト数に掛かる。
/// 判定単位は入力本文のバイト数で、3 バイト文字（日本語など）を全て `%XX` に
/// エンコードすると 1 文字 9 バイトになるため既定では約 910 文字が目安となる
/// （未エスケープの文字は入力中でも UTF-8 のバイト数で数える）。多めの
/// 日本語を受けるなら [`parse_form_with_limit`] で上限を引き上げる。
///
/// 上限超過は fail-closed で `Err` を返す:
///
/// ```
/// use fandhe_backend_http::form::{parse_form, FormError, MAX_FORM_BYTES};
///
/// let body = "a".repeat(MAX_FORM_BYTES + 1);
/// assert_eq!(parse_form(body.as_bytes()).unwrap_err(), FormError::BodyTooLong);
/// ```
pub fn parse_form(body: &[u8]) -> Result<Vec<(String, String)>, FormError> {
    parse_form_with_limit(body, FormLimits::DEFAULT)
}

/// 上限（バイト数・組数）を呼び出し側が指定する [`parse_form`]。
///
/// 処理順・fail-closed 契約は [`parse_form`] と同一で、上限だけを `limits` に
/// 差し替える。クエリ文字列の上限とは独立に設定できる。
///
/// - 本関数は任意のバイト列を受ける sans-IO API で、関数内で適用するのは
///   `limits` の上限だけである。サーバーの本文層の上限（既定 1 MiB、
///   `Server::max_body_bytes` で変更可）は、サーバーの本文読み取り処理を通った
///   本文にのみ上から効く。それ以外の経路で得たバイト列には効かないため、
///   バイト数上限に `usize::MAX` を渡すとバイト数の上限なしで解析する
///   （組数の上限は別で、既定 256 組のまま残る。解除するには `with_max_pairs`
///   でも指定する。既定のままなら 257 組以上は `TooManyPairs`）。
/// - 大きな上限は解析コスト増につながるため、必要最小にとどめること。
/// - バイト数上限 0 は空ボディのみ受理する。組数上限 0（`with_max_pairs(0)`）
///   では、`&` だけの非空本文も空セグメント除去で 0 組となり受理される。
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::form::{parse_form_with_limit, FormError, FormLimits, MAX_FORM_BYTES};
///
/// // 既定より大きい上限なら 8 KiB 超のボディも受理される。
/// let body = format!("a={}", "x".repeat(MAX_FORM_BYTES));
/// let big = FormLimits::DEFAULT.with_max_bytes(body.len());
/// assert!(parse_form_with_limit(body.as_bytes(), big).is_ok());
///
/// // 日本語 3,000 文字（percent-encode 後 27,002 バイト）も上限を引き上げれば通る。
/// let jp = format!("a={}", "%E3%81%82".repeat(3000));
/// let jp_limits = FormLimits::DEFAULT.with_max_bytes(jp.len());
/// assert!(parse_form_with_limit(jp.as_bytes(), jp_limits).is_ok());
///
/// // 小さい上限では超過で拒否される。
/// let small = FormLimits::DEFAULT.with_max_pairs(1);
/// assert_eq!(
///     parse_form_with_limit(b"a=1&b=2", small).unwrap_err(),
///     FormError::TooManyPairs
/// );
/// ```
pub fn parse_form_with_limit(
    body: &[u8],
    limits: FormLimits,
) -> Result<Vec<(String, String)>, FormError> {
    if body.len() > limits.max_bytes() {
        return Err(FormError::BodyTooLong);
    }
    let body_str = std::str::from_utf8(body).map_err(|_| FormError::InvalidUtf8Body)?;
    let pairs = parse_query_with_limits(body_str, limits.max_bytes(), limits.max_pairs())?;

    let mut out = Vec::new();
    for (key, value) in pairs {
        let decoded_key = decode_form_component(key).map_err(FormError::Decode)?;
        let decoded_value = decode_form_component(value).map_err(FormError::Decode)?;
        out.push((decoded_key, decoded_value));
    }
    Ok(out)
}

/// `Content-Type` ヘッダ値が `application/x-www-form-urlencoded`（パラメータ
/// 付き可）かどうかを判定する。
///
/// media-type 部分（最初の `;` より前）を前後 OWS（optional whitespace）
/// トリムのうえ ASCII 大文字小文字非区別で厳密一致比較する（RFC 9110:
/// media type は case-insensitive）。前置一致（`application/
/// x-www-form-urlencoded-extra` 等）や別 media type（`multipart/form-data`
/// 等）はパーサ混乱防止のため `false` を返す。
///
/// 呼び出し側は次の形で使う想定:
///
/// ```text
/// head.header("content-type").is_some_and(is_form_content_type)
/// ```
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::form::is_form_content_type;
///
/// assert!(is_form_content_type("application/x-www-form-urlencoded"));
/// assert!(is_form_content_type(
///     "application/x-www-form-urlencoded; charset=UTF-8"
/// ));
/// assert!(is_form_content_type(
///     "  APPLICATION/X-WWW-FORM-URLENCODED  ; charset=UTF-8"
/// ));
/// assert!(!is_form_content_type("multipart/form-data"));
/// assert!(!is_form_content_type(
///     "application/x-www-form-urlencoded-extra"
/// ));
/// assert!(!is_form_content_type(""));
/// ```
pub fn is_form_content_type(content_type: &str) -> bool {
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    media_type.eq_ignore_ascii_case("application/x-www-form-urlencoded")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 既定上限は入力本文のバイト数に掛かる（全て `%XX` にした日本語は 910 文字が境界）。
    #[test]
    fn default_limit_counts_percent_encoded_bytes() {
        let ok = format!("a={}", "%E3%81%82".repeat(910));
        assert_eq!(ok.len(), MAX_FORM_BYTES);
        let pairs = parse_form(ok.as_bytes()).unwrap();
        assert_eq!(pairs, vec![("a".to_string(), "あ".repeat(910))]);

        let ng = format!("a={}", "%E3%81%82".repeat(911));
        assert_eq!(
            parse_form(ng.as_bytes()).unwrap_err(),
            FormError::BodyTooLong
        );
    }

    #[test]
    fn plus_is_decoded_to_space() {
        assert_eq!(
            parse_form(b"title=Buy+milk").unwrap(),
            vec![("title".to_string(), "Buy milk".to_string())]
        );
    }

    #[test]
    fn percent_encoded_plus_survives_as_literal_plus() {
        // `%2B` → decode 前に `+` へ置換されてはならない（順序の固定）。
        assert_eq!(
            parse_form(b"expr=1%2B2").unwrap(),
            vec![("expr".to_string(), "1+2".to_string())]
        );
    }

    #[test]
    fn percent_decoded_japanese_value_round_trips() {
        assert_eq!(
            parse_form("k=%E6%97%A5%E6%9C%AC%E8%AA%9E".as_bytes()).unwrap(),
            vec![("k".to_string(), "日本語".to_string())]
        );
    }

    #[test]
    fn duplicate_keys_are_all_returned_in_order() {
        assert_eq!(
            parse_form(b"a=1&a=2").unwrap(),
            vec![
                ("a".to_string(), "1".to_string()),
                ("a".to_string(), "2".to_string())
            ]
        );
    }

    #[test]
    fn empty_segments_are_skipped() {
        assert_eq!(
            parse_form(b"a=1&&b=2").unwrap(),
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "2".to_string())
            ]
        );
    }

    #[test]
    fn key_without_equals_has_empty_value() {
        assert_eq!(
            parse_form(b"a").unwrap(),
            vec![("a".to_string(), "".to_string())]
        );
    }

    #[test]
    fn empty_key_and_empty_value_are_preserved() {
        assert_eq!(
            parse_form(b"=v&b=").unwrap(),
            vec![
                ("".to_string(), "v".to_string()),
                ("b".to_string(), "".to_string())
            ]
        );
    }

    #[test]
    fn empty_body_yields_no_pairs() {
        assert_eq!(parse_form(b"").unwrap(), Vec::<(String, String)>::new());
    }

    #[test]
    fn body_exactly_at_max_bytes_is_accepted() {
        let body = "a".repeat(MAX_FORM_BYTES);
        assert!(parse_form(body.as_bytes()).is_ok());
    }

    #[test]
    fn body_exceeding_max_bytes_is_rejected() {
        let body = "a".repeat(MAX_FORM_BYTES + 1);
        assert_eq!(
            parse_form(body.as_bytes()).unwrap_err(),
            FormError::BodyTooLong
        );
    }

    #[test]
    fn pair_count_exactly_at_max_is_accepted() {
        let body = vec!["a=1"; MAX_FORM_PAIRS].join("&");
        assert!(parse_form(body.as_bytes()).is_ok());
    }

    #[test]
    fn pair_count_exceeding_max_is_rejected() {
        let body = vec!["a=1"; MAX_FORM_PAIRS + 1].join("&");
        assert_eq!(
            parse_form(body.as_bytes()).unwrap_err(),
            FormError::TooManyPairs
        );
    }

    #[test]
    fn fail_closed_rejection_yields_no_partial_pairs() {
        let body = vec!["a=1"; MAX_FORM_PAIRS + 1].join("&");
        assert!(parse_form(body.as_bytes()).is_err());
    }

    #[test]
    fn non_utf8_body_is_rejected() {
        let body: &[u8] = &[b'a', b'=', 0xFF, 0xFE];
        assert_eq!(parse_form(body).unwrap_err(), FormError::InvalidUtf8Body);
    }

    #[test]
    fn truncated_percent_escape_is_rejected() {
        // `at` は value 部分文字列（`%2`）内での位置。`%` が先頭のため 0。
        assert_eq!(
            parse_form(b"a=%2").unwrap_err(),
            FormError::Decode(PercentDecodeError::TruncatedEscape { at: 0 })
        );
    }

    #[test]
    fn invalid_hex_digit_is_rejected() {
        // `at` は value 部分文字列（`%ZZ`）内での位置。不正な桁は index 1。
        assert_eq!(
            parse_form(b"a=%ZZ").unwrap_err(),
            FormError::Decode(PercentDecodeError::InvalidHexDigit { at: 1 })
        );
    }

    #[test]
    fn invalid_utf8_after_decode_is_rejected() {
        // %FF は単独では有効な UTF-8 バイト列にならない。
        assert_eq!(
            parse_form(b"a=%FF").unwrap_err(),
            FormError::Decode(PercentDecodeError::InvalidUtf8)
        );
    }

    #[test]
    fn form_error_display_messages_are_stable() {
        assert_eq!(
            FormError::BodyTooLong.to_string(),
            "form body exceeds MAX_FORM_BYTES"
        );
        assert_eq!(
            FormError::TooManyPairs.to_string(),
            "form pair count exceeds MAX_FORM_PAIRS"
        );
        assert_eq!(
            FormError::InvalidUtf8Body.to_string(),
            "form body is not valid UTF-8"
        );
    }

    #[test]
    fn form_error_implements_std_error() {
        fn assert_error<E: std::error::Error>() {}
        assert_error::<FormError>();
    }

    #[test]
    fn is_form_content_type_matches_exact() {
        assert!(is_form_content_type("application/x-www-form-urlencoded"));
    }

    #[test]
    fn is_form_content_type_is_case_insensitive() {
        assert!(is_form_content_type("APPLICATION/X-WWW-FORM-URLENCODED"));
    }

    #[test]
    fn is_form_content_type_accepts_parameters() {
        assert!(is_form_content_type(
            "application/x-www-form-urlencoded; charset=UTF-8"
        ));
    }

    #[test]
    fn is_form_content_type_trims_ows() {
        assert!(is_form_content_type(
            "  application/x-www-form-urlencoded  ; charset=UTF-8"
        ));
    }

    #[test]
    fn is_form_content_type_rejects_multipart() {
        assert!(!is_form_content_type("multipart/form-data"));
    }

    #[test]
    fn is_form_content_type_rejects_prefix_trap() {
        assert!(!is_form_content_type(
            "application/x-www-form-urlencoded-extra"
        ));
    }

    #[test]
    fn is_form_content_type_rejects_empty_string() {
        assert!(!is_form_content_type(""));
    }

    fn json_body(res: &Response) -> String {
        String::from_utf8(res.body.clone()).unwrap()
    }

    /// 応答を直列化し、ステータス行・`Content-Type`・`Content-Length`・ボディを検証する。
    fn assert_wire(res: &Response, status: u16, body: &str) {
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(
            text.starts_with(&format!("HTTP/1.1 {status} ")),
            "status line: {text}"
        );
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(text.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert!(text.ends_with(&format!("\r\n\r\n{body}")));
    }

    #[test]
    fn form_error_maps_to_status_and_fixed_message() {
        type Case = (fn() -> FormError, u16, &'static str);
        let cases: [Case; 4] = [
            (|| FormError::BodyTooLong, 413, "form body too large"),
            (|| FormError::TooManyPairs, 413, "too many form fields"),
            (
                || FormError::InvalidUtf8Body,
                400,
                "form body is not valid UTF-8",
            ),
            (
                || FormError::Decode(PercentDecodeError::TruncatedEscape { at: 7 }),
                400,
                "invalid form encoding",
            ),
        ];
        for (make, status, msg) in cases {
            let http = HttpError::from(make());
            assert_eq!(http.status(), status);
            assert_eq!(http.message(), msg);
            let res = make().into_response();
            assert_eq!(res.status, status);
            let body = format!("{{\"error\":\"{msg}\"}}");
            assert_eq!(json_body(&res), body);
            assert_wire(&res, status, &body);
        }
    }

    #[test]
    fn question_mark_propagates_into_http_error() {
        fn h(body: &[u8]) -> Result<Response, HttpError> {
            let p = parse_form(body)?;
            Ok(Response::new(200, p.len().to_string().into_bytes()))
        }
        let long = "a".repeat(MAX_FORM_BYTES + 1);
        let too_long = h(long.as_bytes()).into_response();
        assert_eq!(too_long.status, 413);
        assert_wire(&too_long, 413, "{\"error\":\"form body too large\"}");
        let bad = h(b"a=%ZZ").into_response();
        assert_eq!(bad.status, 400);
        assert_wire(&bad, 400, "{\"error\":\"invalid form encoding\"}");
        let ok = h(b"a=1").into_response();
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body, b"1");
        let text = String::from_utf8(ok.serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 "));
        assert!(text.contains("Content-Length: 1\r\n"));
        assert!(!text.contains("Content-Type:"));
    }

    #[test]
    fn default_limits_are_unchanged() {
        assert_eq!(MAX_FORM_BYTES, 8 * 1024);
        assert_eq!(MAX_FORM_PAIRS, 256);
        assert_eq!(FormLimits::default(), FormLimits::DEFAULT);
        assert_eq!(FormLimits::DEFAULT.max_bytes(), MAX_FORM_BYTES);
        assert_eq!(FormLimits::DEFAULT.max_pairs(), MAX_FORM_PAIRS);
    }

    #[test]
    fn with_limit_bytes_boundary_small_and_large() {
        for n in [16usize, MAX_FORM_BYTES + 1, 64 * 1024] {
            let limits = FormLimits::DEFAULT.with_max_bytes(n);
            let ok = "a".repeat(n);
            assert!(parse_form_with_limit(ok.as_bytes(), limits).is_ok());
            let ng = "a".repeat(n + 1);
            assert_eq!(
                parse_form_with_limit(ng.as_bytes(), limits).unwrap_err(),
                FormError::BodyTooLong
            );
        }
    }

    #[test]
    fn with_limit_pairs_boundary_small_and_large() {
        for m in [2usize, MAX_FORM_PAIRS + 1] {
            let limits = FormLimits::DEFAULT.with_max_pairs(m);
            let ok = vec!["a=1"; m].join("&");
            assert_eq!(
                parse_form_with_limit(ok.as_bytes(), limits).unwrap().len(),
                m
            );
            let ng = vec!["a=1"; m + 1].join("&");
            assert_eq!(
                parse_form_with_limit(ng.as_bytes(), limits).unwrap_err(),
                FormError::TooManyPairs
            );
        }
    }

    #[test]
    fn with_limit_zero_accepts_only_empty_body() {
        let zero = FormLimits::DEFAULT.with_max_bytes(0);
        assert_eq!(parse_form_with_limit(b"", zero).unwrap(), vec![]);
        assert_eq!(
            parse_form_with_limit(b"a", zero).unwrap_err(),
            FormError::BodyTooLong
        );
    }

    #[test]
    fn parse_form_equals_with_default_limits() {
        let body = b"a=1&b=%E6%97%A5";
        assert_eq!(
            parse_form(body).unwrap(),
            parse_form_with_limit(body, FormLimits::DEFAULT).unwrap()
        );
    }
}

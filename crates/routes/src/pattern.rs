//! `{name}` パスパラメータのパターンパース・セグメント照合（TASK-176、#176）。
//!
//! `crates/routes::Router` の `route_param` / `dispatch` から呼ばれる内部実装を
//! 切り出したモジュール。公開 API（[`PathParams`] / [`RoutePatternError`] /
//! [`Segment`] / [`ParamRoute`]）は `lib.rs` から re-export される。
//! 本モジュール単体では `fandhe-backend-http` の型に依存しない（`ParamRoute::handler` の
//! シグネチャのみ `lib.rs` 側の `ParamRouteHandler` 型を利用する）。

use std::error::Error;
use std::fmt;

/// パス上のパラメータ名 → 値の抽出結果。
///
/// 値は % デコードしない生の文字列スライスで、`RequestHead::target`（借用元）と
/// 同じライフタイムを持つ。パラメータ名も `Router` が保持するパース済み
/// [`Segment`] から借用するため、文字列の複製は発生しない（確保は束縛を
/// 保持する `Vec` の 1 回のみで、マッチ成立時に限る）。
/// デコードが必要な場合は呼び出し側（ハンドラ）の責務で行い、デコード後の値を
/// 再検証すること（正規化バイパス対策、モジュール doc「マッチング方針」節）。
#[derive(Debug, Default)]
pub struct PathParams<'a> {
    params: Vec<(&'a str, &'a str)>,
}

impl<'a> PathParams<'a> {
    /// `name` に対応する値を返す。未束縛または存在しないパラメータ名なら `None`。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new()
    ///     .route_param("GET", "/users/{id}", |_head, params, _body| {
    ///         assert_eq!(params.get("id"), Some("42"));
    ///         assert_eq!(params.get("missing"), None);
    ///         fandhe_backend_http::response::Response::empty(200)
    ///     })
    ///     .unwrap();
    /// let head = match parse_request_head(b"GET /users/42 HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// // doc test は crate の dev-dependencies（tokio、イシュー #315）を利用できる。
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 200);
    /// ```
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
    }

    /// 束縛済みの `(name, value)` を登録順（パターン上の出現順）に返す。
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.params.iter().map(|(k, v)| (*k, *v))
    }

    /// 束縛済みパラメータ数。
    #[must_use]
    pub fn len(&self) -> usize {
        self.params.len()
    }

    /// 束縛済みパラメータが 1 つもないか。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

/// パターン登録時（[`super::Router::route_param`]）の検証エラー。
///
/// `fandhe-backend-routes` は外部依存ゼロを維持する契約（`crates/routes/Cargo.toml` 参照）の
/// ため、`thiserror` を使わず `std::error::Error` を手実装する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutePatternError {
    /// パターンが `/` で始まっていない。
    MissingLeadingSlash,
    /// `{}`（パラメータ名が空）のセグメントがあった。
    EmptyParamName,
    /// パラメータ名に `[A-Za-z0-9_]` 以外の文字が含まれていた。
    InvalidParamName(String),
    /// `a{b}` のように 1 セグメント内でリテラルと `{name}` が混在していた。
    MixedSegment(String),
    /// 同一パターン内で同じパラメータ名が複数回使われていた。
    DuplicateParamName(String),
    /// `//`（連続スラッシュ）や末尾 `/` により空セグメントが生じた
    /// （`/hello//{name}`・`/hello/{name}/` 等）。空セグメントを `Literal("")`
    /// として受理すると、`route()` の静的パスがそのような URL を要求しない
    /// 通常のリクエスト（`/hello/alice` 等）を誤って 404 にしてしまうため、
    /// 登録時点で fail-closed に拒否する（セグメント数不変条件、モジュール doc
    /// 「マッチング方針」節）。
    EmptySegment,
    /// `{name}` セグメントを 1 つも含まないパターンが渡された
    /// （完全一致ルートは [`super::Router::route`] を使う責務分界のため）。
    NoParamSegment,
    /// `{*name}`（ワイルドカードセグメント）がパターンの最終セグメント以外に
    /// 現れた（イシュー #317）。`/a/{*w}/b` のように中間へ配置すると後続
    /// セグメントの意味論が曖昧になる（どこまでワイルドカードが吸収するか
    /// 決定不能）ため、登録時に fail-closed で拒否する。
    WildcardNotLast(String),
}

impl fmt::Display for RoutePatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingLeadingSlash => write!(f, "パターンは '/' で始まる必要があります"),
            Self::EmptyParamName => {
                write!(f, "パラメータ名が空のセグメント '{{}}' は許可されません")
            }
            Self::InvalidParamName(name) => {
                write!(
                    f,
                    "パラメータ名 '{name}' に使用できない文字が含まれています（[A-Za-z0-9_] のみ許可）"
                )
            }
            Self::MixedSegment(seg) => {
                write!(
                    f,
                    "セグメント '{seg}' はリテラルと {{name}} の混在が許可されません"
                )
            }
            Self::DuplicateParamName(name) => {
                write!(f, "パラメータ名 '{name}' が同一パターン内で重複しています")
            }
            Self::EmptySegment => {
                write!(
                    f,
                    "連続スラッシュ・末尾スラッシュによる空セグメントは許可されません"
                )
            }
            Self::NoParamSegment => {
                write!(
                    f,
                    "{{name}} セグメントを含まないパターンは route() を使ってください"
                )
            }
            Self::WildcardNotLast(seg) => {
                write!(
                    f,
                    "ワイルドカードセグメント '{seg}' はパターンの最終セグメントにのみ配置できます"
                )
            }
        }
    }
}

impl Error for RoutePatternError {}

/// パース済みパターンの 1 セグメント。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// リテラル文字列との完全一致を要求するセグメント。
    Literal(String),
    /// `{name}` — 非空の 1 セグメントにマッチしパラメータとして束縛する。
    Param(String),
    /// `{*name}` — パターンの最終セグメントにのみ配置できるワイルドカード
    /// （イシュー #317）。残り target セグメントのうち **1 個以上**の非空
    /// セグメント列に一致し、束縛値は `/` を含む残りパス全体になる
    /// （0 セグメントは不一致。空マッチを許すと `/static` 単体を意図せず
    /// 捕捉してしまうため保守側に倒す、`match_segments` doc comment 参照）。
    Wildcard(String),
}

/// 登録済みのパラメータ付きルート 1 件（method + パース済みパターン + ハンドラ）。
pub struct ParamRoute {
    pub(crate) method: String,
    pub(crate) segments: Vec<Segment>,
    pub(crate) handler: super::ParamRouteHandler,
}

/// `pattern`（先頭 `/` を持つことが呼び出し元 [`parse_pattern`] で保証済み）を
/// `/` 区切りでセグメント分割する。
///
/// 先頭の `/` は空セグメントを生まないよう取り除く（`"/a/b"` → `["a", "b"]`）。
/// `fandhe-backend-http` は target の % デコード・正規化を行わないため、ここでの分割も
/// バイト列（UTF-8 として妥当な範囲の `str`）をそのまま `/` で割るのみに留める。
///
/// 本関数はパターン文字列専用であり、リクエストの `target` 分割には使わない
/// （先頭 `/` の有無を検証しないため、origin-form 以外の `target` を受理してしまう）。
/// `target` の照合には [`matches`] / [`bind`] を使うこと。
pub(crate) fn split_segments(pattern: &str) -> Vec<&str> {
    let trimmed = pattern.strip_prefix('/').unwrap_or(pattern);
    if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    }
}

/// `pattern` をパースし [`Segment`] 列に変換する。登録時検証（fail-closed）。
///
/// `{name}` に加え末尾ワイルドカード `{*name}`（イシュー #317）を受理する。
/// 名前の文字種検証（`[A-Za-z0-9_]`）・空名チェック・重複チェックは `{name}` /
/// `{*name}` で共通の名前空間を使う（`/{x}/{*x}` は [`RoutePatternError::DuplicateParamName`]）。
/// `{*name}` が最終セグメント以外に現れた場合は [`RoutePatternError::WildcardNotLast`]。
pub(crate) fn parse_pattern(pattern: &str) -> Result<Vec<Segment>, RoutePatternError> {
    if !pattern.starts_with('/') {
        return Err(RoutePatternError::MissingLeadingSlash);
    }

    let raw_segments = split_segments(pattern);
    let last_index = raw_segments.len().saturating_sub(1);
    let mut segments = Vec::with_capacity(raw_segments.len());
    let mut seen_names: Vec<&str> = Vec::new();
    let mut has_param = false;

    for (index, raw) in raw_segments.into_iter().enumerate() {
        if raw.is_empty() {
            return Err(RoutePatternError::EmptySegment);
        }
        let starts = raw.starts_with('{');
        let ends = raw.ends_with('}');
        if starts && ends && raw.len() >= 2 {
            let inner = &raw[1..raw.len() - 1];
            // `{*name}` はワイルドカード、それ以外は従来どおり単一セグメント
            // パラメータ（`{name}`）として扱う。
            let (is_wildcard, name) = match inner.strip_prefix('*') {
                Some(rest) => (true, rest),
                None => (false, inner),
            };
            if name.is_empty() {
                return Err(RoutePatternError::EmptyParamName);
            }
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(RoutePatternError::InvalidParamName(name.to_string()));
            }
            if seen_names.contains(&name) {
                return Err(RoutePatternError::DuplicateParamName(name.to_string()));
            }
            if is_wildcard && index != last_index {
                return Err(RoutePatternError::WildcardNotLast(raw.to_string()));
            }
            seen_names.push(name);
            has_param = true;
            segments.push(if is_wildcard {
                Segment::Wildcard(name.to_string())
            } else {
                Segment::Param(name.to_string())
            });
        } else if raw.contains('{') || raw.contains('}') {
            // 混在（`a{b}` 等）・片方だけの `{` / `}` はすべて不正パターンとして
            // 拒否する（暗黙のリテラル解釈によるサイレントな挙動変化を避ける）。
            return Err(RoutePatternError::MixedSegment(raw.to_string()));
        } else {
            segments.push(Segment::Literal(raw.to_string()));
        }
    }

    if !has_param {
        return Err(RoutePatternError::NoParamSegment);
    }

    Ok(segments)
}

/// セグメント値がパラメータ束縛として安全か判定する（フェイルクローズの入力検証、
/// モジュール doc「マッチング方針」節）。[`Segment::Param`] の 1 セグメント値・
/// [`Segment::Wildcard`] が吸収する各セグメント値の両方に同一基準を適用する
/// （イシュー #317: ワイルドカード導入でパス走査対策の対象セグメント数が
/// 増えるため、判定ロジックを共通化して漏れを防ぐ）:
///
/// - 非空であること
/// - `.` / `..` と一致しないこと（パス走査対策）
/// - `?` / `#` を含まないこと（クエリ・フラグメントの過剰キャプチャ防止）
fn is_safe_segment_value(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && !value.contains('?')
        && !value.contains('#')
}

/// `path`（`RequestHead::path()`）を `/` 区切りで走査するイテレータを返す。
///
/// origin-form（先頭 `/`）でなければ `None`（`*`・先頭 `/` を欠く不正形式は
/// パラメータルートに一致させない fail-closed、モジュール doc「マッチング方針」節）。
/// `/` だけの path は 0 セグメント（空のイテレータ）として扱う。
fn target_segments(path: &str) -> Option<impl Iterator<Item = &str>> {
    let rest = path.strip_prefix('/')?;
    Some(
        (!rest.is_empty())
            .then(|| rest.split('/'))
            .into_iter()
            .flatten(),
    )
}

/// パース済み `segments` が `path` に一致するかを、ヒープ確保なしで判定する。
///
/// 末尾が [`Segment::Wildcard`] でなければセグメント数の一致を要求し、
/// [`Segment::Wildcard`] なら残りが**1 個以上**であることを要求する
/// （0 セグメントは不一致、[`Segment::Wildcard`] doc comment 参照）。各セグメントは
/// [`Segment::Literal`] ならバイト完全一致、[`Segment::Param`] / [`Segment::Wildcard`]
/// が吸収する各値は [`is_safe_segment_value`] を満たす場合のみ一致する。
/// origin-form でない `path` は常に不一致。
pub(crate) fn matches(segments: &[Segment], path: &str) -> bool {
    let Some(mut values) = target_segments(path) else {
        return false;
    };
    let (prefix, wildcard) = match segments.split_last() {
        Some((Segment::Wildcard(_), prefix)) => (prefix, true),
        _ => (segments, false),
    };
    for segment in prefix {
        let Some(value) = values.next() else {
            return false;
        };
        match segment {
            Segment::Literal(lit) => {
                if lit != value {
                    return false;
                }
            }
            Segment::Param(_) => {
                if !is_safe_segment_value(value) {
                    return false;
                }
            }
            // `parse_pattern` が最終以外の `Wildcard` を拒否済み。防御的に不一致へ倒す。
            Segment::Wildcard(_) => return false,
        }
    }
    if wildcard {
        let mut count = 0usize;
        for value in values {
            if !is_safe_segment_value(value) {
                return false;
            }
            count += 1;
        }
        count >= 1
    } else {
        values.next().is_none()
    }
}

/// [`matches`] が `true` を返した `segments` / `path` の組からパラメータを束縛する。
///
/// 確保は束縛を保持する `Vec`（容量はパラメータ数）の 1 回のみ。名前は `segments`、
/// 値は `path` から借用する。末尾の [`Segment::Wildcard`] の値は、プレフィックスの
/// バイト長を積算したオフセットから `path` を切り出した残りパス全体（`/` を含む）。
/// 前提を満たさない入力に対しては、束縛できた分だけを返す（panic しない）。
pub(crate) fn bind<'a>(segments: &'a [Segment], path: &'a str) -> PathParams<'a> {
    let capacity = segments
        .iter()
        .filter(|s| matches!(s, Segment::Param(_) | Segment::Wildcard(_)))
        .count();
    let mut params = Vec::with_capacity(capacity);
    if let Some(mut values) = target_segments(path) {
        // 先頭 `/` の 1 バイト分から、各セグメント長 + 区切り `/` を積算する。
        let mut start = 1usize;
        for segment in segments {
            if let Segment::Wildcard(name) = segment {
                if let Some(tail) = path.get(start..) {
                    params.push((name.as_str(), tail));
                }
                break;
            }
            let Some(value) = values.next() else {
                break;
            };
            if let Segment::Param(name) = segment {
                params.push((name.as_str(), value));
            }
            start += value.len() + 1;
        }
    }
    PathParams { params }
}

/// [`matches`] してから [`bind`] する（テスト用）。
#[cfg(test)]
pub(crate) fn match_segments<'a>(segments: &'a [Segment], path: &'a str) -> Option<PathParams<'a>> {
    matches(segments, path).then(|| bind(segments, path))
}

/// 2 つのパラメータルートが「同じ形状」（衝突とみなすべき）かを判定する
/// （[`super::Router::merge`]、イシュー #722）。
///
/// `Literal` 同士は文字列が一致すること、`Param` 同士・`Wildcard` 同士は
/// パラメータ名を問わず種別が一致することのみを要求する（`/a/{id}` と
/// `/a/{name}` は名前が違うだけで同じ URL 集合を奪い合うため衝突、
/// [`super::Router::merge`] doc comment 参照）。種別が異なる
/// （`Param` と `Wildcard` 等）・セグメント数が異なる場合は非等価（衝突ではない）。
/// 衝突としない部分的な重なり（`/a/{x}` と `/a/{*rest}` 等）は `Router::dispatch`
/// の既存優先順位（登録順の線形走査）に委ねる、モジュール doc「マッチング方針」節参照。
pub(crate) fn segments_equivalent(a: &[Segment], b: &[Segment]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| match (x, y) {
        (Segment::Literal(lx), Segment::Literal(ly)) => lx == ly,
        (Segment::Param(_), Segment::Param(_)) => true,
        (Segment::Wildcard(_), Segment::Wildcard(_)) => true,
        _ => false,
    })
}

/// パース済み [`Segment`] 列をパターン文字列表現へ復元する（[`RouterMergeError`]
/// のメッセージ用、[`super::Router::merge`] 参照）。`route_param` が受理する
/// 元表記（`{name}` / `{*name}`）へ 1 対 1 で戻せる（`parse_pattern` の逆変換）。
pub(crate) fn render_segments(segments: &[Segment]) -> String {
    let mut out = String::new();
    for segment in segments {
        out.push('/');
        match segment {
            Segment::Literal(lit) => out.push_str(lit),
            Segment::Param(name) => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            Segment::Wildcard(name) => {
                out.push_str("{*");
                out.push_str(name);
                out.push('}');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pattern_rejects_missing_leading_slash() {
        assert_eq!(
            parse_pattern("hello/{name}"),
            Err(RoutePatternError::MissingLeadingSlash)
        );
    }

    #[test]
    fn parse_pattern_rejects_empty_param_name() {
        assert_eq!(
            parse_pattern("/hello/{}"),
            Err(RoutePatternError::EmptyParamName)
        );
    }

    #[test]
    fn parse_pattern_rejects_invalid_param_name_chars() {
        assert_eq!(
            parse_pattern("/hello/{na-me}"),
            Err(RoutePatternError::InvalidParamName("na-me".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_mixed_segment() {
        assert_eq!(
            parse_pattern("/hello/a{name}"),
            Err(RoutePatternError::MixedSegment("a{name}".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_duplicate_param_name() {
        assert_eq!(
            parse_pattern("/a/{id}/b/{id}"),
            Err(RoutePatternError::DuplicateParamName("id".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_consecutive_slash_empty_segment() {
        // '/hello//{name}' は '/' split で中間に空セグメントを生む。
        assert_eq!(
            parse_pattern("/hello//{name}"),
            Err(RoutePatternError::EmptySegment)
        );
    }

    #[test]
    fn parse_pattern_rejects_trailing_slash_empty_segment() {
        // '/hello/{name}/' は末尾 '/' により末尾に空セグメントを生む。
        assert_eq!(
            parse_pattern("/hello/{name}/"),
            Err(RoutePatternError::EmptySegment)
        );
    }

    #[test]
    fn parse_pattern_rejects_pattern_without_param() {
        assert_eq!(
            parse_pattern("/hello/world"),
            Err(RoutePatternError::NoParamSegment)
        );
    }

    #[test]
    fn parse_pattern_accepts_multiple_params() {
        let segments = parse_pattern("/users/{id}/posts/{post_id}").unwrap();
        assert_eq!(
            segments,
            vec![
                Segment::Literal("users".to_string()),
                Segment::Param("id".to_string()),
                Segment::Literal("posts".to_string()),
                Segment::Param("post_id".to_string()),
            ]
        );
    }

    #[test]
    fn match_segments_rejects_segment_count_mismatch() {
        let segments = parse_pattern("/hello/{name}").unwrap();
        assert!(match_segments(&segments, "/hello/a/b").is_none());
        assert!(match_segments(&segments, "/hello").is_none());
    }

    #[test]
    fn match_segments_rejects_empty_segment() {
        let segments = parse_pattern("/hello/{name}").unwrap();
        assert!(match_segments(&segments, "/hello/").is_none());
    }

    #[test]
    fn match_segments_rejects_dot_and_dotdot_path_traversal() {
        let segments = parse_pattern("/hello/{name}").unwrap();
        assert!(match_segments(&segments, "/hello/.").is_none());
        assert!(match_segments(&segments, "/hello/..").is_none());
    }

    #[test]
    fn match_segments_rejects_query_and_fragment_chars() {
        let segments = parse_pattern("/hello/{name}").unwrap();
        assert!(match_segments(&segments, "/hello/a?b").is_none());
        assert!(match_segments(&segments, "/hello/a#b").is_none());
    }

    #[test]
    fn match_segments_binds_param_value() {
        let segments = parse_pattern("/hello/{name}").unwrap();
        let params = match_segments(&segments, "/hello/alice").unwrap();
        assert_eq!(params.get("name"), Some("alice"));
        assert_eq!(params.len(), 1);
        assert!(!params.is_empty());
    }

    #[test]
    fn match_segments_does_not_decode_percent_encoding() {
        // 非デコード契約（モジュール doc「マッチング方針」節）を固定化するテスト。
        // `%2e%2e` は literal な文字列としてそのまま束縛され、`..` として
        // 解釈・拒否されない（デコードは呼び出し側責務）。
        let segments = parse_pattern("/hello/{name}").unwrap();
        let params = match_segments(&segments, "/hello/%2e%2e").unwrap();
        assert_eq!(params.get("name"), Some("%2e%2e"));
    }

    #[test]
    fn split_segments_handles_root_and_leading_slash() {
        assert_eq!(split_segments("/"), Vec::<&str>::new());
        assert_eq!(split_segments("/a/b"), vec!["a", "b"]);
    }

    // --- ワイルドカードパスパラメータ `{*name}`（イシュー #317） ---

    #[test]
    fn parse_pattern_accepts_trailing_wildcard() {
        let segments = parse_pattern("/static/{*path}").unwrap();
        assert_eq!(
            segments,
            vec![
                Segment::Literal("static".to_string()),
                Segment::Wildcard("path".to_string()),
            ]
        );
    }

    #[test]
    fn parse_pattern_accepts_wildcard_only_pattern() {
        let segments = parse_pattern("/{*rest}").unwrap();
        assert_eq!(segments, vec![Segment::Wildcard("rest".to_string())]);
    }

    #[test]
    fn parse_pattern_accepts_wildcard_after_param_segment() {
        let segments = parse_pattern("/a/{id}/{*rest}").unwrap();
        assert_eq!(
            segments,
            vec![
                Segment::Literal("a".to_string()),
                Segment::Param("id".to_string()),
                Segment::Wildcard("rest".to_string()),
            ]
        );
    }

    #[test]
    fn parse_pattern_rejects_wildcard_not_last() {
        assert_eq!(
            parse_pattern("/a/{*w}/b"),
            Err(RoutePatternError::WildcardNotLast("{*w}".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_empty_wildcard_name() {
        assert_eq!(
            parse_pattern("/{*}"),
            Err(RoutePatternError::EmptyParamName)
        );
    }

    #[test]
    fn parse_pattern_rejects_invalid_wildcard_name_chars() {
        assert_eq!(
            parse_pattern("/{*na-me}"),
            Err(RoutePatternError::InvalidParamName("na-me".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_duplicate_name_between_param_and_wildcard() {
        // `{name}` と `{*name}` は名前空間を共有する。
        assert_eq!(
            parse_pattern("/{x}/{*x}"),
            Err(RoutePatternError::DuplicateParamName("x".to_string()))
        );
    }

    #[test]
    fn parse_pattern_rejects_mixed_wildcard_segment() {
        assert_eq!(
            parse_pattern("/a/x{*w}"),
            Err(RoutePatternError::MixedSegment("x{*w}".to_string()))
        );
    }

    #[test]
    fn match_segments_wildcard_binds_multi_segment_value_with_slashes() {
        let segments = parse_pattern("/static/{*path}").unwrap();
        let params = match_segments(&segments, "/static/css/app.css").unwrap();
        assert_eq!(params.get("path"), Some("css/app.css"));
    }

    #[test]
    fn match_segments_wildcard_binds_single_segment_value() {
        let segments = parse_pattern("/static/{*path}").unwrap();
        let params = match_segments(&segments, "/static/app.css").unwrap();
        assert_eq!(params.get("path"), Some("app.css"));
    }

    #[test]
    fn match_segments_wildcard_rejects_zero_segments() {
        // ワイルドカードは 1 個以上のセグメントを要求する（0 セグメント不一致）。
        let segments = parse_pattern("/static/{*path}").unwrap();
        assert!(match_segments(&segments, "/static").is_none());
    }

    #[test]
    fn match_segments_wildcard_rejects_trailing_slash_empty_tail_segment() {
        // 末尾スラッシュは空セグメントを生み `is_safe_segment_value` で拒否される。
        let segments = parse_pattern("/static/{*path}").unwrap();
        assert!(match_segments(&segments, "/static/").is_none());
    }

    #[test]
    fn match_segments_wildcard_rejects_dot_dotdot_in_tail_segments() {
        // 吸収する全セグメントにパス走査対策が個別適用される（受け入れ条件 2）。
        let segments = parse_pattern("/static/{*path}").unwrap();
        assert!(match_segments(&segments, "/static/..").is_none());
        assert!(match_segments(&segments, "/static/a/..").is_none());
    }

    #[test]
    fn match_segments_wildcard_rejects_query_and_fragment_in_tail_segments() {
        let segments = parse_pattern("/static/{*path}").unwrap();
        assert!(match_segments(&segments, "/static/a?b").is_none());
        assert!(match_segments(&segments, "/static/a/b#c").is_none());
    }

    #[test]
    fn match_segments_wildcard_does_not_decode_percent_encoding() {
        // 非デコード契約（モジュール doc「マッチング方針」節）はワイルドカードにも
        // 適用される。`%2e%2e` はリテラルのまま束縛され `..` として解釈されない。
        let segments = parse_pattern("/static/{*path}").unwrap();
        let params = match_segments(&segments, "/static/%2e%2e").unwrap();
        assert_eq!(params.get("path"), Some("%2e%2e"));
    }

    // --- segments_equivalent / render_segments（Router::merge、イシュー #722） ---

    #[test]
    fn segments_equivalent_ignores_param_names() {
        let a = parse_pattern("/a/{id}").unwrap();
        let b = parse_pattern("/a/{name}").unwrap();
        assert!(segments_equivalent(&a, &b));
    }

    #[test]
    fn segments_equivalent_ignores_wildcard_names() {
        let a = parse_pattern("/static/{*path}").unwrap();
        let b = parse_pattern("/static/{*rest}").unwrap();
        assert!(segments_equivalent(&a, &b));
    }

    #[test]
    fn segments_equivalent_distinguishes_param_and_wildcard() {
        // 種別が異なれば名前を問わず非等価（`/a/{x}` と `/a/{*rest}` は
        // 衝突ではなく既存優先順位（登録順）に委ねる対象、モジュール doc参照）。
        let param = parse_pattern("/a/{x}").unwrap();
        let wildcard = parse_pattern("/a/{*rest}").unwrap();
        assert!(!segments_equivalent(&param, &wildcard));
    }

    #[test]
    fn segments_equivalent_detects_literal_difference() {
        let a = parse_pattern("/a/{id}").unwrap();
        let b = parse_pattern("/b/{id}").unwrap();
        assert!(!segments_equivalent(&a, &b));
    }

    #[test]
    fn segments_equivalent_detects_length_difference() {
        let a = parse_pattern("/a/{id}").unwrap();
        let b = parse_pattern("/a/{id}/{sub}").unwrap();
        assert!(!segments_equivalent(&a, &b));
    }

    #[test]
    fn render_segments_reconstructs_pattern_string() {
        let segments = parse_pattern("/a/{id}/{*rest}").unwrap();
        assert_eq!(render_segments(&segments), "/a/{id}/{*rest}");
    }

    #[test]
    fn matches_rejects_non_origin_form_and_root() {
        let segments = parse_pattern("/{name}").unwrap();
        assert!(!matches(&segments, "*"));
        assert!(!matches(&segments, "hello"));
        assert!(!matches(&segments, "/"));
        assert!(matches(&segments, "/hello"));
    }

    #[test]
    fn matches_rejects_literal_mismatch_after_param() {
        let segments = parse_pattern("/a/{x}/zzz").unwrap();
        assert!(!matches(&segments, "/a/1/b"));
        assert!(matches(&segments, "/a/1/zzz"));
    }

    #[test]
    fn bind_wildcard_after_param_and_literal_offsets() {
        let segments = parse_pattern("/a/{id}/{*rest}").unwrap();
        let params = match_segments(&segments, "/a/1/x/y").unwrap();
        assert_eq!(params.get("id"), Some("1"));
        assert_eq!(params.get("rest"), Some("x/y"));
        assert_eq!(params.len(), 2);
        let segments = parse_pattern("/a/b/{id}/c/{*rest}").unwrap();
        let params = match_segments(&segments, "/a/b/42/c/d/e/f").unwrap();
        assert_eq!(params.get("id"), Some("42"));
        assert_eq!(params.get("rest"), Some("d/e/f"));
    }
}

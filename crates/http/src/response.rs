//! HTTP/1.1 レスポンス直列化。
//!
//! コアの接続ループ（`crates/core/src/server.rs`）がハンドラ結果・エラー応答を直列化する
//! 唯一の経路で、ステータス行（reason phrase 付与等）の組み立てもこのモジュールが担う。
//!
//! # セキュリティ設計（レスポンス分割対策）
//!
//! [`Response`] は任意のヘッダ名・値を無検証で受け取る API を**持たない**。ステータスは `u16`、
//! reason phrase は固定テーブル、body は `Content-Length` 付きの生バイト列のため、CRLF を含む
//! 文字列がヘッダとして書き出される経路が構造的に存在しない（`.claude/rules/security.md`）。
//! 動的な値を受ける例外は次の API だけで、いずれも構築時検証（またはフェイルクローズの
//! 検証）で同じ水準を保つ。
//!
//! - [`Response::with_content_type`] — 値を `&'static str` に限定
//! - [`Response::with_allow`] — 構築時検証済み専用型 [`AllowedMethods`]
//! - [`Response::with_header`] — 名前・値を検証し、フレーミング管理ヘッダの上書きを拒否
//! - [`Response::with_set_cookie`] — 構築時検証済み専用型 [`crate::cookie::SetCookie`]
//! - [`Response::see_other`] — 構築時検証済み専用型 [`crate::location::SameOriginLocation`]
//!
//! [`Response::redirect`] は `with_header` を薄くラップしたヘルパで、新たな送出経路を増やさない。
//! 検証なしで動的な値をヘッダとして送出する経路は、今後も追加しない。
//!
//! # `Date` ヘッダ（RFC 9110 6.6.1）
//!
//! 既存の `serialize*` は `Date` を出さない（sans-IO のため時計に触れない）。`*_with_date` 版へ
//! [`HttpDate`] を渡すと `Date` を 1 つ付ける。コアの接続ループは全経路で付与する。方針は次のとおり。
//!
//! - 2xx・3xx・4xx は付ける（MUST）。5xx も付ける（MAY。経路を分けず単純にするため）
//! - 1xx（WebSocket の 101 等）は付けない（MAY）。コアの接続ループは 1xx を最終応答として送らない
//! - 利用者が [`Response::with_header`] で `Date` を設定した場合はその値を優先し、重複させない

use crate::date::HttpDate;
use crate::request::{HttpVersion, is_forbidden_ctl, is_token, trim_ows_str};

/// `Allow` ヘッダ用の検証済みメソッド集合（TASK-177 / #177）。
///
/// RFC 9110 §15.5.6 / §10.2.1 は 405 応答に許可メソッド一覧を `Allow` ヘッダで
/// 示すことを要求する。この値は `crates/routes` の `Router::dispatch` が
/// 登録済みルートから動的に集めるため `Response::with_content_type` の
/// `&'static str` 限定手法が使えない。代わりに**構築時検証**で同等の型レベル
/// 保証を実現する: [`AllowedMethods::from_methods`] を通過した値のみが
/// この型のインスタンスになり、CRLF・SP・`:` 等の区切り文字を構造的に
/// 含まない（tchar のみで構成される）ことが保証される。
///
/// 直列化時（[`Response::serialize`]）はソート済み・重複排除済みの順序で
/// `", "` 区切りに結合する（決定的な出力・テスト安定性のため）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedMethods {
    // 昇順ソート・重複排除済み。`from_methods` の唯一の構築経路がこの不変条件
    // を保証する（フィールドは非公開、直接構築不可）。
    methods: Vec<String>,
}

impl AllowedMethods {
    /// `methods` から検証済みの [`AllowedMethods`] を構築する。
    ///
    /// 各要素は非空かつ RFC 9110 tchar（`crate::request` の `is_token` と
    /// 同一判定基準）のみで構成される必要がある。1 件でも不正な token が
    /// あれば `None` を返す（フェイルクローズ。部分的に妥当な要素だけを
    /// 採用する緩和は行わない）。`methods` が空の場合も `None`（`Allow` は
    /// 最低 1 メソッドを示す必要がある）。
    ///
    /// 結果はソート + 重複排除され、直列化順序が呼び出し順に依存しない
    /// （`crates/routes` の `HashMap` 由来の非決定的な列挙順を安定化する）。
    ///
    /// ```
    /// use fandhe_backend_http::response::AllowedMethods;
    ///
    /// let allowed = AllowedMethods::from_methods(["POST".to_string(), "GET".to_string()]).unwrap();
    /// assert_eq!(allowed.to_header_value(), "GET, POST");
    ///
    /// // CRLF を含む値は構築段階で拒否される（レスポンス分割対策）。
    /// assert!(AllowedMethods::from_methods(["GET\r\nX-Evil: 1".to_string()]).is_none());
    ///
    /// // 空集合も拒否する。
    /// assert!(AllowedMethods::from_methods(Vec::<String>::new()).is_none());
    /// ```
    #[must_use]
    pub fn from_methods(methods: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut methods: Vec<String> = methods.into_iter().collect();
        if methods.is_empty() {
            return None;
        }
        if methods.iter().any(|m| !is_token(m.as_bytes())) {
            return None;
        }
        methods.sort();
        methods.dedup();
        Some(Self { methods })
    }

    /// `Allow` ヘッダ値として直列化する（`", "` 区切り、ソート済み）。
    ///
    /// ```
    /// use fandhe_backend_http::response::AllowedMethods;
    ///
    /// let allowed = AllowedMethods::from_methods(["POST".to_string(), "GET".to_string()]).unwrap();
    /// assert_eq!(allowed.to_header_value(), "GET, POST");
    /// ```
    #[must_use]
    pub fn to_header_value(&self) -> String {
        self.methods.join(", ")
    }
}

/// [`Response::with_header`] の検証失敗理由（フェイルクローズ、イシュー #301）。
///
/// いずれの variant も `Response` を変更せずに `Err` を返す契約であり、
/// 呼び出し元は検証済みでない値がヘッダとして送出される心配をせずに
/// `?` で伝播できる。`Display` は拒否理由のみを述べ、拒否対象の値そのもの
/// は含めない（ログインジェクション・機密混入防止、`.claude/rules/security.md`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderError {
    /// ヘッダ名が空、または RFC 9110 tchar 以外の文字を含む。
    InvalidName,
    /// ヘッダ値が CR / LF / NUL、または HTAB 以外の制御文字を含む。
    InvalidValue,
    /// フレームワークがフレーミングを管理するヘッダ（`Content-Length` /
    /// `Connection` / `Transfer-Encoding`）を上書きしようとした。
    ReservedName,
}

impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match self {
            Self::InvalidName => "ヘッダ名が空、または RFC 9110 tchar 以外の文字を含む",
            Self::InvalidValue => "ヘッダ値が CR/LF/NUL、または制御文字を含む",
            Self::ReservedName => {
                "Content-Length / Connection / Transfer-Encoding はフレームワーク管理のため上書きできない"
            }
        };
        f.write_str(reason)
    }
}

impl std::error::Error for HeaderError {}

/// [`Response::redirect`] の構築失敗理由（フェイルクローズ、イシュー #302）。
///
/// `HeaderError` と同様、いずれの variant も `Display` は拒否理由のみを述べ、
/// 拒否対象の値そのもの（Location 文字列）は含めない（ログインジェクション・
/// 機密混入防止、`.claude/rules/security.md`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedirectError {
    /// 301 / 302 / 303 / 307 / 308 以外のステータスコードを渡した。
    /// リダイレクト非対応ステータスでの `Location` 付与は意味を成さないため、
    /// `AllowedMethods::from_methods` と同じくフェイルクローズで拒否する。
    UnsupportedStatus,
    /// `location` が空文字列。リダイレクト先未指定は意味を成さない。
    EmptyLocation,
    /// `location` が [`Response::with_header`] の検証（CR / LF / NUL・HTAB
    /// 以外の制御文字拒否）に落ちた。レスポンス分割対策をそのまま継承する。
    InvalidLocation(HeaderError),
}

impl std::fmt::Display for RedirectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedStatus => {
                f.write_str("301/302/303/307/308 以外のステータスはリダイレクトに使えない")
            }
            Self::EmptyLocation => f.write_str("Location が空文字列（リダイレクト先未指定）"),
            Self::InvalidLocation(inner) => write!(f, "Location の値が不正: {inner}"),
        }
    }
}

impl std::error::Error for RedirectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidLocation(inner) => Some(inner),
            _ => None,
        }
    }
}

/// 直列化対象の 1 レスポンス。
///
/// `status` は HTTP ステータスコード、`body` はレスポンスボディの生バイト列。
/// ヘッダは `Content-Length`（1xx・204 と `body` が空の 304 を除く）・`Connection`（`serialize` の
/// `keep_alive` 引数に応じて）・`Allow`（[`Response::with_allow`] 設定時）・
/// [`Response::with_header`] で追加した任意ヘッダのみを自動付与し、
/// それ以外のヘッダを持たない最小構成とする（本モジュールの doc を参照）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP ステータスコード。
    pub status: u16,
    /// レスポンスボディの生バイト列。1xx・204・205・304 では設定しても送らない（[`Response::serialize`] を参照）。
    pub body: Vec<u8>,
    /// `Content-Type` ヘッダ値。`None` の場合はヘッダ自体を出力しない
    /// （TASK-1.4-2 / #70 時点の既定挙動を保つ）。[`Response::with_content_type`]
    /// の doc を参照。
    content_type: Option<&'static str>,
    /// `Allow` ヘッダ値。`None` の場合はヘッダ自体を出力しない。
    /// [`Response::with_allow`] の doc を参照（TASK-177 / #177）。
    allow: Option<AllowedMethods>,
    /// [`Response::with_header`] で追加した検証済み任意ヘッダ（挿入順）。
    /// 構築経路は `with_header` のみのため、ここに入る値は常に検証済み
    /// （`AllowedMethods` と同一の不変条件パターン、イシュー #301）。
    extra_headers: Vec<(String, String)>,
}

impl Response {
    /// `status` と `body` から [`Response`] を組み立てる。`Content-Type` は
    /// 未設定（ヘッダを出力しない）。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::new(200, b"ok".to_vec());
    /// assert_eq!(res.status, 200);
    /// ```
    #[must_use]
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            body,
            content_type: None,
            allow: None,
            extra_headers: Vec::new(),
        }
    }

    /// body なしの `status` レスポンスを組み立てる。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::empty(404);
    /// assert!(res.body.is_empty());
    /// ```
    #[must_use]
    pub fn empty(status: u16) -> Self {
        Self::new(status, Vec::new())
    }

    /// `Content-Type` ヘッダ値を設定する。
    ///
    /// 値を `&'static str` に限定することで、外部入力（リクエストヘッダ・body
    /// 等）に由来する動的な文字列を渡す経路を型レベルで排除する（本モジュール
    /// 冒頭の doc・`.claude/rules/security.md` のレスポンス分割対策を参照）。
    /// 呼び出し元はソースコード上の文字列リテラルのみを渡せるため、値は常に
    /// このクレート・上位クレートの開発者が静的に書いたものに限られる。
    ///
    /// それでも CRLF を含む値が渡された場合（開発者の誤り）は、レスポンス
    /// 分割を未然に防ぐため `debug_assert!` でパニックさせ、デバッグビルドで
    /// 早期に検知する（リリースビルドでは呼び出し元が `&'static str` リテラル
    /// のみを渡す契約を信頼し、コストのかかる実行時チェックを省く）。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::new(200, b"{}".to_vec()).with_content_type("application/json");
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.contains("Content-Type: application/json\r\n"));
    /// ```
    #[must_use]
    pub fn with_content_type(mut self, content_type: &'static str) -> Self {
        debug_assert!(
            !content_type.contains(['\r', '\n']),
            "Content-Type に CRLF を含む値を渡そうとした（レスポンス分割の危険、呼び出し元の実装ミス）"
        );
        self.content_type = Some(content_type);
        self
    }

    /// `Allow` ヘッダを設定する（405 応答用、TASK-177 / #177）。
    ///
    /// [`AllowedMethods`] は構築時に tchar 検証済みのため、ここで CRLF を
    /// 含む値が渡される経路は型レベルで存在しない（本モジュール冒頭の doc・
    /// `.claude/rules/security.md` のレスポンス分割対策を参照）。呼び出し元
    /// （`crates/routes` の `Router::dispatch`）は 405 応答にのみ使う想定だが、
    /// API 上はステータスコードを問わず設定可能。
    ///
    /// ```
    /// use fandhe_backend_http::response::{AllowedMethods, Response};
    ///
    /// let allowed = AllowedMethods::from_methods(["GET".to_string(), "POST".to_string()]).unwrap();
    /// let res = Response::empty(405).with_allow(allowed);
    /// let text = String::from_utf8(res.serialize(false)).unwrap();
    /// assert!(text.contains("Allow: GET, POST\r\n"));
    /// ```
    #[must_use]
    pub fn with_allow(mut self, allow: AllowedMethods) -> Self {
        self.allow = Some(allow);
        self
    }

    /// 検証付きで任意ヘッダを追加する（CORS・`Set-Cookie`・`Location` 等、実行時に決まるヘッダ用）。
    ///
    /// # 検証（フェイルクローズ）
    ///
    /// 失敗時は `Response` を変更せず `Err` を返す。
    /// - 名前: 非空かつ RFC 9110 tchar（`request.rs` の `is_token`）のみ。[`HeaderError::InvalidName`]
    /// - 値: CR・LF・NUL と HTAB 以外の制御文字（0x00–0x1F, 0x7F）を拒否。[`HeaderError::InvalidValue`]
    /// - 予約名: `Content-Length` / `Connection` / `Transfer-Encoding`（大文字小文字無視）は
    ///   本クレートがフレーミングを一元管理するため拒否。[`HeaderError::ReservedName`]
    ///
    /// # 専用フィールドとの優先順位
    ///
    /// 同名ヘッダは上書きせず挿入順に**追記**する（`Set-Cookie` の複数行用）。ただし
    /// `with_content_type` / `with_allow` が設定済みなら、同名のヘッダは直列化時にスキップする。
    ///
    /// # 呼び出し元の責務
    ///
    /// ヘッダ数・値長の上限は設けない。外部入力由来の値は呼び出し元でサイズ制限すること
    /// （DoS 対策、`.claude/rules/security.md`）。
    ///
    /// ```
    /// use fandhe_backend_http::response::{HeaderError, Response};
    ///
    /// // 正常系。
    /// let res = Response::empty(302).with_header("Location", "/login").unwrap();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.contains("Location: /login\r\n"));
    ///
    /// // CRLF を含む値は拒否される（レスポンス分割対策）。
    /// let err = Response::empty(200).with_header("X-Test", "v\r\nX-Evil: 1").unwrap_err();
    /// assert_eq!(err, HeaderError::InvalidValue);
    ///
    /// // フレームワーク管理ヘッダの上書きは拒否される。
    /// let err = Response::empty(200).with_header("content-length", "0").unwrap_err();
    /// assert_eq!(err, HeaderError::ReservedName);
    ///
    /// // 専用 API（with_content_type）が設定済みなら with_header 側は出力されない。
    /// let res = Response::new(200, b"{}".to_vec())
    ///     .with_content_type("application/json")
    ///     .with_header("content-type", "text/html")
    ///     .unwrap();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.contains("Content-Type: application/json\r\n"));
    /// assert!(!text.contains("text/html"));
    /// ```
    pub fn with_header(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self, HeaderError> {
        let name = name.into();
        let value = value.into();

        if !is_token(name.as_bytes()) {
            return Err(HeaderError::InvalidName);
        }
        if value.bytes().any(|b| is_forbidden_ctl(b, true)) {
            return Err(HeaderError::InvalidValue);
        }
        const RESERVED: [&str; 3] = ["content-length", "connection", "transfer-encoding"];
        if RESERVED.iter().any(|r| name.eq_ignore_ascii_case(r)) {
            return Err(HeaderError::ReservedName);
        }

        self.extra_headers.push((name, value));
        Ok(self)
    }

    /// `Vary` へ `field_name` を重複なく宣言する（イシュー #829、RFC 9110 §12.5.5）。
    ///
    /// 利用者ごと・リクエストヘッダごとに内容が変わる応答が、共有キャッシュで
    /// 別の利用者へ誤配信されないよう `Vary` を宣言するための補助。`Vary` は
    /// 複数行でもカンマ区切りの 1 行でも同じ意味になるが、[`Response::header`] は
    /// 先頭の 1 行しか返さないため、呼び出し側の自前判定では 2 行目以降の
    /// トークンや `Vary: *` を見落とす。本メソッドは同名の**すべての行**を走査する。
    ///
    /// - 既存のいずれかの行に `*` がある、または `field_name` が（大文字小文字を
    ///   区別せず）既にある場合は何もしない（冪等）
    /// - 上記以外は既存行へマージせず**新しい `Vary` 行**を足す
    ///   （既存の行構成を変えないため、他プラグインの出力と干渉しない）
    /// - `field_name` は `*` 単体、または非空で tchar のみの文字列に限る。
    ///   カンマ・空白・制御文字を含む入力は [`HeaderError::InvalidValue`]
    ///   （重複判定の回避とヘッダインジェクションの防止）
    ///
    /// 呼び出し元の責務として、外部入力を直接渡さないこと（渡されても上記検証で
    /// 注入は拒否される）。
    ///
    /// ```
    /// use fandhe_backend_http::response::{HeaderError, Response};
    ///
    /// let res = Response::empty(200)
    ///     .with_vary("Origin").unwrap()
    ///     .with_vary("origin").unwrap() // 大文字小文字違いは重複扱い
    ///     .with_vary("Accept-Encoding").unwrap();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert_eq!(text.matches("Vary: Origin\r\n").count(), 1);
    /// assert!(text.contains("Vary: Accept-Encoding\r\n"));
    ///
    /// // `Vary: *` があれば何も足さない。
    /// let res = Response::empty(200).with_vary("*").unwrap().with_vary("Origin").unwrap();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert_eq!(text.matches("Vary:").count(), 1);
    ///
    /// // カンマ区切りは拒否する。
    /// let err = Response::empty(200).with_vary("A, B").unwrap_err();
    /// assert_eq!(err, HeaderError::InvalidValue);
    /// ```
    pub fn with_vary(self, field_name: &str) -> Result<Self, HeaderError> {
        // `*` 単体も tchar なので、この検証をそのまま通る。
        if !is_token(field_name.as_bytes()) {
            return Err(HeaderError::InvalidValue);
        }
        let already = self
            .extra_headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("vary"))
            .flat_map(|(_, v)| list_members(v))
            .any(|m| m == "*" || m.eq_ignore_ascii_case(field_name));
        if already {
            return Ok(self);
        }
        self.with_header("Vary", field_name)
    }

    /// `Cache-Control: no-store` を付ける（何度呼んでも 1 つだけ、イシュー #829）。
    ///
    /// 利用者ごとに変わる応答（認証済み画面）や `Set-Cookie` を含む応答
    /// （セッション発行・ログイン応答）が共有キャッシュに保存され、別の利用者へ
    /// 配信されることを防ぐ。**フレームワークは自動では付けない**ため、
    /// `Set-Cookie` を含む応答には本メソッドの呼び出しを推奨する。
    ///
    /// 同名ヘッダのすべての行のディレクティブ名を大文字小文字を区別せず走査し
    /// （引用符付き文字列内のカンマ・文字列はディレクティブとして扱わない）、
    /// `no-store` が既にあれば何もしない。なければ新しい `Cache-Control` 行を足す。
    /// 既存の `max-age` 等は消さない（RFC 9111 §5.2.2.5 により `no-store` が
    /// 1 つでもあればキャッシュは保存しないため、行を足すだけで意味が保たれる）。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::empty(200)
    ///     .with_header("Cache-Control", "private").unwrap()
    ///     .with_no_store()
    ///     .with_no_store();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert_eq!(text.matches("Cache-Control: no-store\r\n").count(), 1);
    /// assert!(text.contains("Cache-Control: private\r\n"));
    /// ```
    #[must_use]
    pub fn with_no_store(mut self) -> Self {
        let already = self
            .extra_headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("cache-control"))
            .any(|(_, v)| has_directive(v, "no-store"));
        if !already {
            // 名前・値とも固定リテラルで `with_header` の検証を必ず通過するため、
            // 検証を再実行せず直接積む（`with_set_cookie` と同じ根拠）。
            self.extra_headers
                .push(("Cache-Control".to_string(), "no-store".to_string()));
        }
        self
    }

    /// 設定済みヘッダの値を読み取る（大文字小文字無視、イシュー #321）。
    ///
    /// レスポンス後処理型プラグイン（`crates/core/src/plugin.rs` の
    /// `finalize_response`）が、既に確定した他プラグイン・ハンドラの応答を
    /// 検査してから振る舞いを決める用途を想定する（例:
    /// `fandhe-backend-plugin-compression` が実効 `Content-Type` を見て
    /// 圧縮対象か判定し、`Content-Encoding` の有無で二重圧縮を避ける）。
    ///
    /// [`Response::serialize`] のヘッダ出力優先順位（専用フィールドが
    /// 設定済みの同名ヘッダは `extra_headers` 側をスキップする）と同じ解決
    /// 順序で返す: `Content-Type` は専用フィールドを優先し、それ以外は
    /// `with_header` で追加した `extra_headers` から探す（挿入順で最初に
    /// 一致した値。複数値を持ちうる `Set-Cookie` 等の全件列挙には使えない）。
    /// `Allow` は [`AllowedMethods`] が `&str` を保持しない（直列化のたびに
    /// `String` を構築する）ため本メソッドの対象外とし、`extra_headers` にも
    /// 積まれない値のため一致せず `None` を返す。一致するヘッダがなければ
    /// `None`。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::new(200, b"{}".to_vec()).with_content_type("application/json");
    /// assert_eq!(res.header("content-type"), Some("application/json"));
    ///
    /// let res = Response::empty(302).with_header("Location", "/login").unwrap();
    /// assert_eq!(res.header("LOCATION"), Some("/login"));
    ///
    /// assert_eq!(Response::empty(200).header("X-Missing"), None);
    /// ```
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        if name.eq_ignore_ascii_case("content-type")
            && let Some(content_type) = self.content_type
        {
            return Some(content_type);
        }
        self.extra_headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// [`Response::with_header`] で追加した同名ヘッダ（大文字小文字無視）をすべて取り除き、値を追加順に返す。
    ///
    /// レスポンス後処理型プラグインが、既存の値を確かめてから付け直すために使う。
    /// 該当がなければ何も変えず、空の `Vec` を返す（メモリ確保なし）。
    /// [`Response::with_content_type`] / [`Response::with_allow`] で設定した値は対象外。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let mut res = Response::empty(200)
    ///     .with_header("ETag", "\"v1\"").unwrap()
    ///     .with_header("X-Other", "1").unwrap();
    /// assert_eq!(res.take_headers("etag"), ["\"v1\""]);
    /// assert_eq!(res.header("etag"), None);
    /// assert_eq!(res.header("x-other"), Some("1"));
    /// assert!(res.take_headers("etag").is_empty());
    /// ```
    #[must_use]
    pub fn take_headers(&mut self, name: &str) -> Vec<String> {
        let mut taken = Vec::new();
        self.extra_headers.retain_mut(|(n, v)| {
            let matched = n.eq_ignore_ascii_case(name);
            if matched {
                taken.push(std::mem::take(v));
            }
            !matched
        });
        taken
    }

    /// 検証済みの `Set-Cookie` を追加する。
    ///
    /// [`crate::cookie::SetCookie`] は構築時に RFC 6265 の cookie-name / cookie-value /
    /// path-value 文法で検証済みのため、この呼び出しは **infallible**。複数回呼ぶと
    /// 複数の `Set-Cookie` 行を挿入順に出力する。
    ///
    /// # セキュリティ推奨（`.claude/rules/security.md`）
    ///
    /// シークレット（セッション ID 等）を載せる cookie には [`crate::cookie::SetCookie::http_only`]
    /// （XSS による窃取防止）を**強く推奨**し、[`crate::cookie::SetCookie::secure`]（平文送出防止）・
    /// [`crate::cookie::SetCookie::same_site`]（CSRF 緩和）も推奨する。いずれも既定 off で、
    /// この API は既定を強制しない（cookie の性質に応じて呼び出し元が選ぶ）。
    ///
    /// ```
    /// use fandhe_backend_http::cookie::SetCookie;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let cookie = SetCookie::new("session", "abc123")
    ///     .unwrap()
    ///     .path("/")
    ///     .unwrap()
    ///     .max_age(3600)
    ///     .http_only()
    ///     .secure();
    /// let res = Response::empty(200).with_set_cookie(cookie);
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.contains("Set-Cookie: session=abc123; Path=/; Max-Age=3600; Secure; HttpOnly\r\n"));
    ///
    /// // 複数回の呼び出しで複数 Set-Cookie 行を挿入順に出力する。
    /// let res = Response::empty(200)
    ///     .with_set_cookie(SetCookie::new("a", "1").unwrap())
    ///     .with_set_cookie(SetCookie::new("b", "2").unwrap());
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// let first = text.find("Set-Cookie: a=1\r\n").unwrap();
    /// let second = text.find("Set-Cookie: b=2\r\n").unwrap();
    /// assert!(first < second);
    /// ```
    ///
    /// `Set-Cookie` を含む応答には、共有キャッシュでの誤配信を防ぐため
    /// [`Response::with_no_store`] の併用を推奨する（自動では付けない）。
    /// `__Host-`/`__Secure-` 接頭辞付き cookie は `SetCookie::host_prefixed` / `secure_prefixed`
    /// で構築すれば条件充足が型で保証されるため、本メソッドは infallible のまま渡せる。
    #[must_use]
    pub fn with_set_cookie(mut self, cookie: crate::cookie::SetCookie) -> Self {
        // `SetCookie::to_header_value` が出力しうる文字集合（tchar な名前 /
        // cookie-octet な値 / path-value なパス / 固定属性リテラル / i64 の
        // 数字表現）は `with_header` の値検証（CR/LF/NUL + 制御文字拒否）が
        // 許可する範囲の真部分集合であるため、ここで検証を再実行しなくても
        // `with_header` が拒否するような行がワイヤに出ることはない。
        // 将来 Domain/Expires 等ゆるい入力を追加する際はこの前提が崩れる点に注意。
        self.extra_headers
            .push(("Set-Cookie".to_string(), cookie.to_header_value()));
        self
    }

    /// POST 後の 303 See Other 応答を組み立てる（イシュー #828）。
    ///
    /// 構築時検証済みの [`crate::location::SameOriginLocation`]（同一オリジン相対パス）
    /// のみを受け取るため、オープンリダイレクトとヘッダ注入が型で防がれ infallible。
    /// body なしで `Location` を設定する。[`Response::redirect`] の挙動は変えない。
    ///
    /// ```
    /// use fandhe_backend_http::location::SameOriginLocation;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::see_other(SameOriginLocation::new("/todos").unwrap());
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 303 See Other\r\n"));
    /// assert!(text.contains("Location: /todos\r\n"));
    /// assert!(text.contains("Content-Length: 0\r\n"));
    /// assert!(SameOriginLocation::new("//evil.com").is_err());
    /// ```
    #[must_use]
    pub fn see_other(location: crate::location::SameOriginLocation) -> Self {
        let mut res = Self::empty(303);
        // `SameOriginLocation` の受理集合（制御文字・`\` を含まない）は `with_header` の
        // 値検証（HTAB 以外の C0 と DEL を拒否）が許可する範囲の真部分集合のため、
        // 検証を再実行せず直接積む（`with_set_cookie` と同じ根拠）。
        res.extra_headers
            .push(("Location".to_string(), location.into_string()));
        res
    }

    /// 3xx リダイレクト応答を組み立てる。
    ///
    /// `status` は 301 / 302 / 303 / 307 / 308 に限定し、body なしの [`Response`] に
    /// `Location` を設定して返す。それ以外のステータス・空の `location`・不正な値は
    /// `Err` で拒否する（フェイルクローズ）。
    ///
    /// `location` の検証は [`Response::with_header`] の検証経路を再利用し（CR / LF / NUL・
    /// HTAB 以外の制御文字を拒否）、失敗は [`RedirectError::InvalidLocation`] で包んで返す。
    ///
    /// # 呼び出し元の責務（オープンリダイレクト対策）
    ///
    /// 検証するのはワイヤフォーマット上の妥当性だけで、リダイレクト先の意味的妥当性は
    /// 判定できない。外部入力（クエリパラメータ・フォーム値等）由来の `location` をそのまま
    /// 渡すと任意サイトへ誘導されるオープンリダイレクトになる（OWASP Top 10、
    /// `.claude/rules/security.md`）。呼び出し元で許可リスト検証を行うこと。相対パスに
    /// 限るなら [`crate::location::SameOriginLocation`] と [`Response::see_other`] を使う。
    ///
    /// POST-Redirect-GET の例（フォーム送信後に 303 で GET へ誘導する）:
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// // POST /todos の処理完了後、303 See Other で GET /todos へリダイレクトする。
    /// let res = Response::redirect(303, "/todos").unwrap();
    /// let text = String::from_utf8(res.serialize(true)).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 303 See Other\r\n"));
    /// assert!(text.contains("Location: /todos\r\n"));
    /// assert!(text.ends_with("\r\n\r\n"));
    ///
    /// // CRLF を含む Location は拒否される（レスポンス分割対策）。
    /// assert!(Response::redirect(303, "/x\r\nSet-Cookie: evil=1").is_err());
    ///
    /// // リダイレクト系以外のステータスは拒否される（フェイルクローズ）。
    /// assert!(Response::redirect(200, "/x").is_err());
    /// ```
    pub fn redirect(status: u16, location: impl Into<String>) -> Result<Self, RedirectError> {
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(RedirectError::UnsupportedStatus);
        }
        let location = location.into();
        if location.is_empty() {
            return Err(RedirectError::EmptyLocation);
        }
        Self::empty(status)
            .with_header("Location", location)
            .map_err(RedirectError::InvalidLocation)
    }

    /// HTTP/1.1 ワイヤフォーマットへ直列化する。
    ///
    /// `keep_alive` が `false` のときだけ `Connection: close` を付与する（HTTP/1.1 は keep-alive
    /// が既定のため）。呼び出し元はコアループの `should_keep_alive` の判定結果をそのまま渡す。
    ///
    /// `Content-Length` と body を出力する。[`Response::is_bodyless_status`] が真なら body を書かず、
    /// 1xx・204 では `Content-Length` も書かない（RFC 9110 8.6）。205 は body を書かず、
    /// `Content-Length: 0` を出す。304 の `Content-Length` は、
    /// `body` が空でないときだけ出す。200 で返す本文をそのまま渡すと、その長さになる。
    ///
    /// 要求のメソッドは受け取らないため、`HEAD` への応答でも body を書く。`crates/core` の接続ループは
    /// 送信時に body を落とす。直接使う場合は、呼び出し元がヘッダ部だけを送ること。
    ///
    /// # ヘッダ出力順
    ///
    /// status line → `Content-Type` → `Allow` → [`Response::with_header`] の任意ヘッダ
    /// （挿入順。専用フィールド設定済みの同名ヘッダはスキップ）→ `Content-Length` →
    /// `Connection`（必要時）→ 空行 → body。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::new(200, b"hi".to_vec());
    /// let bytes = res.serialize(true);
    /// let text = String::from_utf8(bytes).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    /// assert!(text.contains("Content-Length: 2\r\n"));
    /// assert!(text.ends_with("\r\n\r\nhi"));
    /// assert!(!text.contains("Connection: close"));
    /// ```
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::empty(400);
    /// let bytes = res.serialize(false);
    /// let text = String::from_utf8(bytes).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    /// assert!(text.contains("Connection: close\r\n"));
    /// ```
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let bytes = Response::empty(204).serialize(true);
    /// assert_eq!(bytes, b"HTTP/1.1 204 No Content\r\n\r\n");
    /// ```
    #[must_use]
    pub fn serialize(&self, keep_alive: bool) -> Vec<u8> {
        let mut out = Vec::new();
        self.serialize_into(keep_alive, &mut out);
        out
    }

    /// [`Response::serialize`] と同一のワイヤバイト列を `out` へ書く、バッファ再利用向けの直列化 API。
    ///
    /// コアの接続ループ（`crates/core/src/server.rs`）が keep-alive 接続で応答ごとに新規 `Vec` を
    /// 確保するコストを避けるため、接続単位のバッファを渡して繰り返し呼ぶ契約。
    ///
    /// # `out` の扱い（レスポンス分割対策）
    ///
    /// 呼び出し直後に**必ず `out.clear()` する**。前応答の残留バイトが次応答の先頭へ混入する
    /// 経路（キープアライブ接続上のレスポンス分割）を、呼び出し元が clear を怠っても生じさせない
    /// フェイルクローズ契約（`.claude/rules/security.md`）。汚れたバッファでも `serialize` と
    /// 同一出力になることをテストで検証している。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::new(200, b"hi".to_vec());
    /// let mut buf = Vec::new();
    /// // 前応答の残留バイトが混入しないことを確認する（clear 契約）。
    /// buf.extend_from_slice(b"STALE-PREVIOUS-RESPONSE-BYTES");
    /// res.serialize_into(true, &mut buf);
    /// assert_eq!(buf, res.serialize(true));
    /// ```
    pub fn serialize_into(&self, keep_alive: bool, out: &mut Vec<u8>) {
        self.serialize_into_with_date(keep_alive, None, out);
    }

    /// [`Response::serialize_into`] に `Date` ヘッダ（RFC 9110 6.6.1）を付ける版。
    ///
    /// `date` が `Some` のとき、`Date: <IMF-fixdate>` を `Content-Length` の直前へ 1 つ出す。
    /// 利用者が [`Response::with_header`] で `Date`（大小無視）を設定済みの場合は重複させず、
    /// 利用者の値を優先して自動付与をスキップする。`None` は [`Response::serialize_into`] と
    /// 同一出力。時計には触れず、日付の決定は呼び出し側（`crates/core`）の責務。
    ///
    /// 1xx は `Date` が任意（MAY）、2xx・3xx・4xx は必須（MUST）、5xx は任意だが、本メソッドは
    /// ステータスで分岐せず `Some` なら常に付ける。1xx を付けたくない呼び出し側は `None` を渡す。
    /// `out.clear()` 契約は [`Response::serialize_into`] と同一。
    ///
    /// ```
    /// use fandhe_backend_http::date::HttpDate;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let date = HttpDate::from_unix_secs(784_111_777);
    /// let mut buf = Vec::new();
    /// Response::new(200, b"hi".to_vec()).serialize_into_with_date(true, Some(&date), &mut buf);
    /// let text = String::from_utf8(buf).unwrap();
    /// assert_eq!(
    ///     text,
    ///     "HTTP/1.1 200 OK\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\nContent-Length: 2\r\n\r\nhi"
    /// );
    ///
    /// // 利用者設定の Date があれば重複させない。
    /// let mut buf = Vec::new();
    /// Response::empty(200)
    ///     .with_header("date", "custom")
    ///     .unwrap()
    ///     .serialize_into_with_date(true, Some(&date), &mut buf);
    /// let text = String::from_utf8(buf).unwrap();
    /// assert_eq!(text, "HTTP/1.1 200 OK\r\ndate: custom\r\nContent-Length: 0\r\n\r\n");
    /// ```
    pub fn serialize_into_with_date(
        &self,
        keep_alive: bool,
        date: Option<&HttpDate>,
        out: &mut Vec<u8>,
    ) {
        self.serialize_into_for_version(HttpVersion::Http11, keep_alive, date, out);
    }

    /// 要求の版に合わせて `Connection` を決める [`Response::serialize_into_with_date`]。
    ///
    /// HTTP/1.0 は接続を閉じるのが既定なので、維持するときは `Connection: keep-alive` を返す
    /// （RFC 9112 9.3）。HTTP/1.1 では [`Response::serialize_into_with_date`] と同じ出力になる。
    /// `version` は要求の版で、ステータス行は常に `HTTP/1.1`。
    ///
    /// ```
    /// use fandhe_backend_http::request::HttpVersion;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let mut buf = Vec::new();
    /// Response::empty(200).serialize_into_for_version(HttpVersion::Http10, true, None, &mut buf);
    /// assert_eq!(
    ///     buf,
    ///     b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n"
    /// );
    /// ```
    pub fn serialize_into_for_version(
        &self,
        version: HttpVersion,
        keep_alive: bool,
        date: Option<&HttpDate>,
        out: &mut Vec<u8>,
    ) {
        out.clear();
        // `Date: ` + 29 バイト + CRLF = 37 バイトぶんを先に見込み、`Date` 付きでも再確保を増やさない。
        let date_len = if date.is_some() { 37 } else { 0 };
        // body を持てない応答に body を書くと、次の応答の先頭と誤読される（レスポンス分割）。
        let body: &[u8] = if Self::omits_content(self.status) {
            &[]
        } else {
            &self.body
        };
        out.reserve(64 + date_len + body.len());
        self.write_status_and_headers(out, date);
        if !forbids_content_length(self.status, self.body.len()) {
            out.extend_from_slice(b"Content-Length: ");
            // 304 は送らない本文の長さを残す。205 は送る本文がないので 0 になる。
            let len = if self.status == 304 {
                self.body.len()
            } else {
                body.len()
            };
            write_decimal(out, len);
            out.extend_from_slice(b"\r\n");
        }
        if !keep_alive {
            out.extend_from_slice(b"Connection: close\r\n");
        } else if version == HttpVersion::Http10 {
            out.extend_from_slice(b"Connection: keep-alive\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
    }

    /// ステータス行・`Content-Type`・`Allow`・利用者ヘッダ・`Date` を出力順どおり書く
    /// （3 直列化経路で共有）。
    ///
    /// 長さと `Connection` は経路ごとに意味が違うため、呼び出し元が続けて書く。
    /// ステータス行は `HTTP/1.1` 固定で、応答の版を要求の版へ追従させない。
    /// 専用フィールド設定済みの同名ヘッダは重複を避けて飛ばす（専用側を優先）。`Date` は
    /// 利用者が同名ヘッダを設定済みなら自動付与せず、利用者の値を優先する。
    fn write_status_and_headers(&self, out: &mut Vec<u8>, date: Option<&HttpDate>) {
        out.extend_from_slice(b"HTTP/1.1 ");
        write_decimal(out, usize::from(self.status));
        out.push(b' ');
        out.extend_from_slice(reason_phrase(self.status).as_bytes());
        out.extend_from_slice(b"\r\n");
        if let Some(content_type) = self.content_type {
            out.extend_from_slice(b"Content-Type: ");
            out.extend_from_slice(content_type.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if let Some(allow) = &self.allow {
            out.extend_from_slice(b"Allow: ");
            out.extend_from_slice(allow.to_header_value().as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        let mut user_date = false;
        for (name, value) in &self.extra_headers {
            if self.content_type.is_some() && name.eq_ignore_ascii_case("content-type") {
                continue;
            }
            if self.allow.is_some() && name.eq_ignore_ascii_case("allow") {
                continue;
            }
            user_date |= name.eq_ignore_ascii_case("date");
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if let (Some(date), false) = (date, user_date) {
            out.extend_from_slice(b"Date: ");
            out.extend_from_slice(date.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }

    /// RFC 9112 §6.3 が「body を持ち得ない」と定める応答（1xx・204・304）かどうかを判定する。
    ///
    /// [`Response::serialize_chunked_head`] が `Transfer-Encoding: chunked` を抑制する判定と、
    /// `crates/core/src/server.rs` の `write_streaming_response` が chunked body・終端チャンクの
    /// 送出をスキップする判定で共有する。ヘッダ・body 双方を出さないことで、終端チャンク
    /// （`0\r\n\r\n` 等）が次応答の先頭と誤読されるレスポンス分割
    /// （キープアライブ接続上のスマグリング）を防ぐ。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// assert!(Response::is_bodyless_status(100));
    /// assert!(Response::is_bodyless_status(204));
    /// assert!(Response::is_bodyless_status(304));
    /// assert!(!Response::is_bodyless_status(200));
    /// assert!(!Response::is_bodyless_status(404));
    /// ```
    #[must_use]
    pub fn is_bodyless_status(status: u16) -> bool {
        matches!(status, 100..=199 | 204 | 304)
    }

    /// 本文を送らない応答（1xx・204・205・304）かどうかを判定する。
    ///
    /// [`Response::is_bodyless_status`] に 205（RFC 9110 15.3.6）を加えたもの。205 は本文を送らないが、
    /// 長さは要るため、直列化は `Content-Length: 0` を出す。直列化・本文の送出・圧縮の判定はこれを使う。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// assert!(Response::omits_content(204));
    /// assert!(Response::omits_content(205));
    /// assert!(!Response::is_bodyless_status(205));
    /// assert!(!Response::omits_content(200));
    /// ```
    #[must_use]
    pub fn omits_content(status: u16) -> bool {
        Self::is_bodyless_status(status) || status == 205
    }

    /// 最終応答に使えないステータス（200〜999 以外）なら空の 500 へ置き換え、元のステータスを返す。
    ///
    /// 1xx は途中経過の応答で、続けて最終応答が要る（RFC 9110 15.2）。最終応答として送ると、
    /// クライアントは待ち続け、keep-alive では次の応答を取り違える。元のヘッダと body は引き継がない。
    /// 999 を超える値は、3 桁と決まっているステータス行に書けない（RFC 9112 4）。
    /// 200〜999 なら何も変えず `None` を返す。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let mut res = Response::new(101, b"x".to_vec());
    /// assert_eq!(res.replace_non_final(), Some(101));
    /// assert_eq!((res.status, res.body.len()), (500, 0));
    ///
    /// let mut ok = Response::new(200, b"ok".to_vec());
    /// assert_eq!(ok.replace_non_final(), None);
    /// assert_eq!((ok.status, ok.body.as_slice()), (200, &b"ok"[..]));
    /// ```
    pub fn replace_non_final(&mut self) -> Option<u16> {
        if (200..=999).contains(&self.status) {
            return None;
        }
        let original = self.status;
        *self = Self::empty(500);
        Some(original)
    }

    /// chunked ストリーミング応答のヘッド部のみを直列化する。
    ///
    /// コアの書き出しループ（`crates/core/src/server.rs`）が `Handler::handle_streaming` で
    /// `Some` を得たときに [`Response::serialize`] の代わりに使う。出力順は `serialize` と同一
    /// （`Set-Cookie` も同経路）で、末尾だけ `Content-Length` の代わりに
    /// `Transfer-Encoding: chunked` を出す（[`Response::is_bodyless_status`] が真なら出さない）。
    ///
    /// # スマグリング対策（RFC 9112 §6.3）
    ///
    /// - `Content-Length` と `Transfer-Encoding` の両方を同一応答へ出す経路は、直列化メソッドが
    ///   `serialize`（CL のみ）と本メソッド（TE のみ）に分かれているため構造的に存在しない
    /// - 1xx・204・304 では `Transfer-Encoding` を出さない。呼び出し元（`write_streaming_response`）
    ///   が chunked body・終端チャンクも送らない契約と対で安全になる（終端チャンクだけ送ると、
    ///   strict なクライアントが空行直後で応答終了と解釈し、続くチャンクを次応答の先頭と誤読する）
    ///
    /// 205 は `Transfer-Encoding` の代わりに `Content-Length: 0` を出す。[`Response::omits_content`] が
    /// 真なら、呼び出し元は chunked body も終端チャンクも送らない。
    ///
    /// `self.body` は使わない。chunked の実データは戻り値に含まれず、呼び出し元が
    /// [`crate::chunked::encode_chunk`] / [`crate::chunked::encode_terminator`] で書く契約で、
    /// 非空のまま呼ぶのは契約違反（デバッグビルドでは `debug_assert!` で検知する）。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::empty(200).with_content_type("text/event-stream");
    /// let head = res.serialize_chunked_head(true);
    /// let text = String::from_utf8(head).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    /// assert!(text.contains("Content-Type: text/event-stream\r\n"));
    /// assert!(text.contains("Transfer-Encoding: chunked\r\n"));
    /// assert!(!text.contains("Content-Length"));
    /// assert!(text.ends_with("\r\n\r\n"));
    /// ```
    #[must_use]
    pub fn serialize_chunked_head(&self, keep_alive: bool) -> Vec<u8> {
        self.serialize_chunked_head_with_date(keep_alive, None)
    }

    /// [`Response::serialize_chunked_head`] に `Date` ヘッダを付ける版。
    ///
    /// `date` の扱い（利用者設定の `Date` を優先して重複させない・`None` は従来出力）は
    /// [`Response::serialize_into_with_date`] と同一。`Date` は `Transfer-Encoding` の直前に出す。
    ///
    /// ```
    /// use fandhe_backend_http::date::HttpDate;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let date = HttpDate::from_unix_secs(0);
    /// let head = Response::empty(200).serialize_chunked_head_with_date(true, Some(&date));
    /// let text = String::from_utf8(head).unwrap();
    /// assert_eq!(
    ///     text,
    ///     "HTTP/1.1 200 OK\r\nDate: Thu, 01 Jan 1970 00:00:00 GMT\r\nTransfer-Encoding: chunked\r\n\r\n"
    /// );
    /// ```
    #[must_use]
    pub fn serialize_chunked_head_with_date(
        &self,
        keep_alive: bool,
        date: Option<&HttpDate>,
    ) -> Vec<u8> {
        debug_assert!(
            self.body.is_empty(),
            "serialize_chunked_head は self.body を送出しない契約（呼び出し元の誤用）"
        );
        let mut out = Vec::with_capacity(96);
        self.write_status_and_headers(&mut out, date);
        // RFC 9112 §6.3: 1xx・204・304 は body を持ち得ないため
        // `Transfer-Encoding` を含めない（呼び出し元の `write_streaming_response`
        // 側もこれらのステータスでは chunked body・終端チャンクの送出自体を
        // 行わない契約、`Response::is_bodyless_status` の doc を参照）。
        if !Self::omits_content(self.status) {
            out.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
        } else if !Self::is_bodyless_status(self.status) {
            // 205: 本文は送らないが、長さ 0 を示す（RFC 9110 15.3.6）。
            out.extend_from_slice(b"Content-Length: 0\r\n");
        }
        if !keep_alive {
            out.extend_from_slice(b"Connection: close\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out
    }

    /// HTTP/1.0 向けストリーミング応答（イシュー #319）のヘッド部を直列化する。
    ///
    /// HTTP/1.0 は `Transfer-Encoding: chunked` を理解しない前提のクライアントが
    /// 存在するため（RFC 9112 は chunked を HTTP/1.1 以降の機能と位置づける）、
    /// コアの書き出しループは HTTP/1.0 リクエストへストリーミング応答する際に
    /// [`Response::serialize_chunked_head`] の代わりに本メソッドを使う。
    /// `Content-Length` も `Transfer-Encoding` も出力しない代わりに body を
    /// EOF（接続クローズ）で終端する古典的な HTTP/1.0 の応答形式であり、常に
    /// `Connection: close` を伴う（HTTP/1.0 は keep-alive が既定で無効なため
    /// 呼び出し元に選択肢を与えない）。呼び出し元はヘッド送出後、chunk
    /// フレーミングを介さず生データをそのまま `write_all` し、送信完了後に
    /// 接続を閉じる契約。
    ///
    /// ```
    /// use fandhe_backend_http::response::Response;
    ///
    /// let res = Response::empty(200).with_content_type("text/plain");
    /// let head = res.serialize_streaming_head_http10();
    /// let text = String::from_utf8(head).unwrap();
    /// assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    /// assert!(text.contains("Content-Type: text/plain\r\n"));
    /// assert!(text.contains("Connection: close\r\n"));
    /// assert!(!text.contains("Content-Length"));
    /// assert!(!text.contains("Transfer-Encoding"));
    /// assert!(text.ends_with("\r\n\r\n"));
    /// ```
    #[must_use]
    pub fn serialize_streaming_head_http10(&self) -> Vec<u8> {
        self.serialize_streaming_head_http10_with_date(None)
    }

    /// [`Response::serialize_streaming_head_http10`] に `Date` ヘッダを付ける版。
    ///
    /// `date` の扱いは [`Response::serialize_into_with_date`] と同一。`Date` は
    /// `Connection: close` の直前に出す。
    ///
    /// ```
    /// use fandhe_backend_http::date::HttpDate;
    /// use fandhe_backend_http::response::Response;
    ///
    /// let date = HttpDate::from_unix_secs(0);
    /// let head = Response::empty(200).serialize_streaming_head_http10_with_date(Some(&date));
    /// let text = String::from_utf8(head).unwrap();
    /// assert_eq!(
    ///     text,
    ///     "HTTP/1.1 200 OK\r\nDate: Thu, 01 Jan 1970 00:00:00 GMT\r\nConnection: close\r\n\r\n"
    /// );
    /// ```
    #[must_use]
    pub fn serialize_streaming_head_http10_with_date(&self, date: Option<&HttpDate>) -> Vec<u8> {
        debug_assert!(
            self.body.is_empty(),
            "serialize_streaming_head_http10 は self.body を送出しない契約（呼び出し元の誤用）"
        );
        let mut out = Vec::with_capacity(96);
        self.write_status_and_headers(&mut out, date);
        out.extend_from_slice(b"Connection: close\r\n");
        out.extend_from_slice(b"\r\n");
        out
    }
}

/// `Content-Length` を送ってはならない応答かどうか（RFC 9110 8.6）。
///
/// - 1xx・204: 常に禁止
/// - 304: 200 のときの長さと一致する値だけ送れる。`body_len` が 0 なら長さを知らないとみなして省く
fn forbids_content_length(status: u16, body_len: usize) -> bool {
    Response::is_bodyless_status(status) && (status != 304 || body_len == 0)
}

/// 非負整数 `n` を 10 進 ASCII として `out` へ追記する。
///
/// [`Response::serialize_into`] がステータス・`Content-Length` の直列化に使う非公開ヘルパ
/// （`to_string()` の heap alloc を避ける）。`unsafe` は使わない。
///
/// `Content-Length` の直列化はここが唯一の経路で、誤りはフレーミング desync
/// （レスポンス分割・スマグリング）に直結するため、テストで `to_string()` との一致を
/// 境界値込みで検証している（`.claude/rules/security.md`）。
fn write_decimal(out: &mut Vec<u8>, mut n: usize) {
    // u64/usize の 10 進表現は最大 20 桁（u64::MAX = 18446744073709551615）。
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    loop {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[i..]);
}

/// 既知ステータスコードの reason phrase を返す固定テーブル。
///
/// - 収載: RFC 9110 の 2xx〜5xx（非推奨の 305 と未使用の 306・418 を除く）と、IANA 登録のうち
///   アプリが普通に返すもの。1xx は最終応答でないため載せない（WebSocket の 101 は
///   `plugin-websocket` が固定のバイト列で直接送り、この表を通らない）
/// - 413 は RFC 9110 の "Content Too Large" でなく、既存の "Payload Too Large" を保つ
/// - 未知のコード: 空文字列（`HTTP/1.1 <code> \r\n`。RFC 9112 4 節で省略可能）
fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        511 => "Network Authentication Required",
        _ => "",
    }
}

/// カンマ区切りのヘッダ値を、前後 OWS（SP / HTAB）を除いた非空要素に分解する。
///
/// `Vary` / `Cache-Control` の重複判定（`with_vary` / `with_no_store`）専用。
fn list_members(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(trim_ows_str).filter(|m| !m.is_empty())
}

/// `Cache-Control` 値に指定ディレクティブがあるか判定する。
/// 引用符付き文字列（`private="a,no-store"` 等）の内部はディレクティブとみなさない。
fn has_directive(value: &str, name: &str) -> bool {
    let mut in_quote = false;
    let mut escaped = false;
    let mut start = 0;
    let check = |seg: &str| {
        seg.split('=')
            .next()
            .is_some_and(|d| trim_ows_str(d).eq_ignore_ascii_case(name))
    };
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
        } else if in_quote && c == '\\' {
            escaped = true;
        } else if c == '"' {
            in_quote = !in_quote;
        } else if c == ',' && !in_quote {
            if check(&value[start..i]) {
                return true;
            }
            start = i + 1;
        }
    }
    check(&value[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_store_ignores_directive_inside_quoted_string() {
        let res = Response::empty(200)
            .with_header("Cache-Control", "private=\"a,no-store\"")
            .unwrap()
            .with_no_store();
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert_wire_ok(&text);
        assert_eq!(text.matches("\r\nCache-Control: ").count(), 2);
        assert_eq!(text.matches("\r\nCache-Control: no-store\r\n").count(), 1);
        assert_eq!(
            text.matches("\r\nCache-Control: private=\"a,no-store\"\r\n")
                .count(),
            1
        );
    }

    #[test]
    fn with_date_none_is_identical_to_plain_serialize() {
        let res = Response::empty(200)
            .with_content_type("text/plain")
            .with_header("X-A", "1")
            .unwrap();
        let mut buf = Vec::new();
        res.serialize_into_with_date(true, None, &mut buf);
        assert_eq!(buf, res.serialize(true));
        assert_eq!(
            res.serialize_chunked_head_with_date(true, None),
            res.serialize_chunked_head(true)
        );
        assert_eq!(
            res.serialize_streaming_head_http10_with_date(None),
            res.serialize_streaming_head_http10()
        );
    }

    #[test]
    fn with_date_emits_exactly_one_date_on_all_three_paths() {
        let date = HttpDate::from_unix_secs(784_111_777);
        let res = Response::empty(200).with_content_type("text/plain");
        let mut buf = Vec::new();
        res.serialize_into_with_date(false, Some(&date), &mut buf);
        // Content-Length 経路: ステータス行・全ヘッダ・空ボディまで完全一致。
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
             Date: Sun, 06 Nov 1994 08:49:37 GMT\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
        );
        // chunked ヘッド: 本文なしの経路のためヘッド終端の後は空。
        assert_eq!(
            String::from_utf8(res.serialize_chunked_head_with_date(false, Some(&date))).unwrap(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
             Date: Sun, 06 Nov 1994 08:49:37 GMT\r\nTransfer-Encoding: chunked\r\n\
             Connection: close\r\n\r\n"
        );
        // HTTP/1.0 ストリーミングヘッド: 同上。
        assert_eq!(
            String::from_utf8(res.serialize_streaming_head_http10_with_date(Some(&date))).unwrap(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
             Date: Sun, 06 Nov 1994 08:49:37 GMT\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn with_date_serializes_body_and_bodyless_statuses_exactly() {
        let date = HttpDate::from_unix_secs(784_111_777);
        let mut buf = Vec::new();
        Response::new(200, b"hi".to_vec()).serialize_into_with_date(true, Some(&date), &mut buf);
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "HTTP/1.1 200 OK\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\n\
             Content-Length: 2\r\n\r\nhi"
        );
        // 204・304 のチャンクヘッドは Transfer-Encoding を持たず、ヘッド終端の後が空。
        for (status, reason) in [(204, "No Content"), (304, "Not Modified")] {
            let head = Response::empty(status).serialize_chunked_head_with_date(true, Some(&date));
            assert_eq!(
                String::from_utf8(head).unwrap(),
                format!(
                    "HTTP/1.1 {status} {reason}\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\n\r\n"
                )
            );
        }
    }

    #[test]
    fn user_supplied_date_is_not_duplicated_on_all_three_paths() {
        let date = HttpDate::from_unix_secs(0);
        // 大小無視で重複判定する（`with_header` は名前を検証のうえそのまま保持する）。
        let res = Response::empty(200).with_header("dAtE", "custom").unwrap();
        let mut buf = Vec::new();
        res.serialize_into_with_date(true, Some(&date), &mut buf);
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "HTTP/1.1 200 OK\r\ndAtE: custom\r\nContent-Length: 0\r\n\r\n"
        );
        assert_eq!(
            String::from_utf8(res.serialize_chunked_head_with_date(true, Some(&date))).unwrap(),
            "HTTP/1.1 200 OK\r\ndAtE: custom\r\nTransfer-Encoding: chunked\r\n\r\n"
        );
        assert_eq!(
            String::from_utf8(res.serialize_streaming_head_http10_with_date(Some(&date))).unwrap(),
            "HTTP/1.1 200 OK\r\ndAtE: custom\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn serialize_includes_status_and_reason() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    /// ステータス行と共通のヘッダは、3 つの直列化経路で同じバイト列になる。
    #[test]
    fn status_line_and_common_headers_are_identical_on_all_paths() {
        let date = HttpDate::from_unix_secs(0);
        for (status, line) in [
            (200, "HTTP/1.1 200 OK\r\n"),
            (299, "HTTP/1.1 299 \r\n"),
            (7, "HTTP/1.1 7 \r\n"),
            (u16::MAX, "HTTP/1.1 65535 \r\n"),
        ] {
            let res = Response::empty(status)
                .with_content_type("text/plain")
                .with_header("X-A", "1")
                .unwrap();
            let common = format!(
                "{line}Content-Type: text/plain\r\nX-A: 1\r\nDate: Thu, 01 Jan 1970 00:00:00 GMT\r\n"
            );
            let mut buf = Vec::new();
            res.serialize_into_with_date(true, Some(&date), &mut buf);
            for (out, rest) in [
                (buf, "Content-Length: 0\r\n\r\n"),
                (
                    res.serialize_chunked_head_with_date(true, Some(&date)),
                    "Transfer-Encoding: chunked\r\n\r\n",
                ),
                (
                    res.serialize_streaming_head_http10_with_date(Some(&date)),
                    "Connection: close\r\n\r\n",
                ),
            ] {
                assert_eq!(String::from_utf8(out).unwrap(), format!("{common}{rest}"));
            }
        }
    }

    #[test]
    fn serialize_unknown_status_has_empty_reason() {
        let res = Response::empty(999);
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 999 \r\n"));
    }

    /// 理由句の表の全件と、表に無いコードが空のままであることを、ステータス行・ヘッダ・ボディで確かめる。
    #[test]
    fn status_line_reason_matches_table_for_all_codes() {
        let expected = std::collections::BTreeMap::from([
            (200, "OK"),
            (201, "Created"),
            (202, "Accepted"),
            (203, "Non-Authoritative Information"),
            (204, "No Content"),
            (205, "Reset Content"),
            (206, "Partial Content"),
            (207, "Multi-Status"),
            (300, "Multiple Choices"),
            (301, "Moved Permanently"),
            (302, "Found"),
            (303, "See Other"),
            (304, "Not Modified"),
            (307, "Temporary Redirect"),
            (308, "Permanent Redirect"),
            (400, "Bad Request"),
            (401, "Unauthorized"),
            (402, "Payment Required"),
            (403, "Forbidden"),
            (404, "Not Found"),
            (405, "Method Not Allowed"),
            (406, "Not Acceptable"),
            (407, "Proxy Authentication Required"),
            (408, "Request Timeout"),
            (409, "Conflict"),
            (410, "Gone"),
            (411, "Length Required"),
            (412, "Precondition Failed"),
            (413, "Payload Too Large"),
            (414, "URI Too Long"),
            (415, "Unsupported Media Type"),
            (416, "Range Not Satisfiable"),
            (417, "Expectation Failed"),
            (421, "Misdirected Request"),
            (422, "Unprocessable Content"),
            (423, "Locked"),
            (424, "Failed Dependency"),
            (425, "Too Early"),
            (426, "Upgrade Required"),
            (428, "Precondition Required"),
            (429, "Too Many Requests"),
            (431, "Request Header Fields Too Large"),
            (451, "Unavailable For Legal Reasons"),
            (500, "Internal Server Error"),
            (501, "Not Implemented"),
            (502, "Bad Gateway"),
            (503, "Service Unavailable"),
            (504, "Gateway Timeout"),
            (505, "HTTP Version Not Supported"),
            (507, "Insufficient Storage"),
            (511, "Network Authentication Required"),
        ]);
        for status in 100..=999 {
            let reason = expected.get(&status).copied().unwrap_or("");
            let text = String::from_utf8(Response::empty(status).serialize(true)).unwrap();
            let (head, body) = text.split_once("\r\n\r\n").unwrap();
            let mut lines = head.split("\r\n");
            assert_eq!(
                lines.next(),
                Some(format!("HTTP/1.1 {status} {reason}").as_str())
            );
            let headers: Vec<_> = lines.collect();
            // 1xx・204 と、本文が空の 304 は Content-Length を持たない（RFC 9110 8.6）。205 は出す。
            let want: &[&str] = if matches!(status, 100..=199 | 204 | 304) {
                &[]
            } else {
                &["Content-Length: 0"]
            };
            assert_eq!(headers, want, "status {status}");
            assert_eq!(body, "", "status {status}");
        }
    }

    /// 1xx・204 は、ボディを誤って載せても Content-Length とボディのどちらも書かない。
    #[test]
    fn serialize_omits_content_length_and_body_for_1xx_and_204() {
        let date = HttpDate::from_unix_secs(784_111_777);
        for (status, reason) in [(100, ""), (101, ""), (199, ""), (204, "No Content")] {
            for body in [&b""[..], b"must not be sent"] {
                let res = Response::new(status, body.to_vec())
                    .with_header("X-A", "b")
                    .unwrap();
                let head = format!("HTTP/1.1 {status} {reason}\r\nX-A: b\r\n");
                for (keep_alive, connection) in [(true, ""), (false, "Connection: close\r\n")] {
                    let want = format!("{head}{connection}\r\n");
                    assert_eq!(res.serialize(keep_alive), want.as_bytes());
                    let mut buf = b"stale".to_vec();
                    res.serialize_into(keep_alive, &mut buf);
                    assert_eq!(buf, want.as_bytes());
                    res.serialize_into_with_date(keep_alive, Some(&date), &mut buf);
                    let want =
                        format!("{head}Date: Sun, 06 Nov 1994 08:49:37 GMT\r\n{connection}\r\n");
                    assert_eq!(buf, want.as_bytes());
                }
            }
        }
    }

    /// 304 はボディを書かず、空でないときだけ Content-Length にその長さを残す（RFC 9110 8.6）。
    #[test]
    fn serialize_304_keeps_content_length_only_for_non_empty_body() {
        assert_eq!(
            Response::new(304, b"must not be sent".to_vec()).serialize(true),
            b"HTTP/1.1 304 Not Modified\r\nContent-Length: 16\r\n\r\n"
        );
        assert_eq!(
            Response::empty(304).serialize(true),
            b"HTTP/1.1 304 Not Modified\r\n\r\n"
        );
    }

    #[test]
    fn serialize_keeps_content_length_for_205() {
        assert_eq!(
            Response::empty(205).serialize(true),
            b"HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\n\r\n"
        );
    }

    #[test]
    fn serialize_content_length_matches_body() {
        let res = Response::new(200, b"hello".to_vec());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Content-Length: 5\r\n"));
        assert!(text.ends_with("hello"));
    }

    #[test]
    fn serialize_close_adds_connection_close_header() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Connection: close\r\n"));
    }

    #[test]
    fn serialize_keep_alive_omits_connection_header() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(!text.contains("Connection:"));
    }

    #[test]
    fn serialize_omits_content_type_by_default() {
        let res = Response::new(200, b"hi".to_vec());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(!text.contains("Content-Type:"));
    }

    #[test]
    fn serialize_includes_content_type_when_set() {
        let res = Response::new(200, b"{}".to_vec()).with_content_type("application/json");
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Content-Type: application/json\r\n"));
    }

    #[test]
    fn serialize_bad_gateway_and_gateway_timeout_have_reason_phrase() {
        // TASK-2.1 / #18: crates/plugin-webrtc-proxy が上流中継失敗時に払い出す
        // 502/504 が空 reason phrase に劣化しないことを確認する（PoC-9 教訓）。
        let bad_gateway = String::from_utf8(Response::empty(502).serialize(false)).unwrap();
        assert!(bad_gateway.starts_with("HTTP/1.1 502 Bad Gateway\r\n"));

        let gateway_timeout = String::from_utf8(Response::empty(504).serialize(false)).unwrap();
        assert!(gateway_timeout.starts_with("HTTP/1.1 504 Gateway Timeout\r\n"));
    }

    #[test]
    fn serialize_service_unavailable_has_reason_phrase() {
        // crates/plugin-webrtc が同時接続数上限到達時に払い出す 503 が
        // 空 reason phrase に劣化しないことを確認する。
        let service_unavailable = String::from_utf8(Response::empty(503).serialize(false)).unwrap();
        assert!(service_unavailable.starts_with("HTTP/1.1 503 Service Unavailable\r\n"));
    }

    #[test]
    fn serialize_too_many_requests_has_reason_phrase() {
        // イシュー #424: `GateOutcome::Reject` がヘッダ付き拒否応答を運べる
        // ようになり、レート制限実装が実際に 429 を返せるようになった。
        // 429 が空 reason phrase に劣化しないことを確認する。
        let too_many_requests = String::from_utf8(Response::empty(429).serialize(false)).unwrap();
        assert!(too_many_requests.starts_with("HTTP/1.1 429 Too Many Requests\r\n"));
    }

    #[test]
    fn allowed_methods_from_methods_sorts_and_dedups() {
        let allowed = AllowedMethods::from_methods([
            "POST".to_string(),
            "GET".to_string(),
            "POST".to_string(),
        ])
        .unwrap();
        assert_eq!(allowed.to_header_value(), "GET, POST");
    }

    #[test]
    fn allowed_methods_rejects_empty_set() {
        assert!(AllowedMethods::from_methods(Vec::<String>::new()).is_none());
    }

    #[test]
    fn allowed_methods_rejects_empty_string_element() {
        assert!(AllowedMethods::from_methods([String::new()]).is_none());
    }

    #[test]
    fn allowed_methods_rejects_crlf_injection() {
        // レスポンス分割回帰テスト（TASK-177 / #177）: CRLF を含む method を
        // 混入させても構築自体が失敗し、`Allow` ヘッダから絶対に出てこない。
        assert!(AllowedMethods::from_methods(["GET\r\nX-Evil: injected".to_string()]).is_none());
    }

    #[test]
    fn allowed_methods_rejects_space_colon_and_control_chars() {
        assert!(AllowedMethods::from_methods(["GET POST".to_string()]).is_none());
        assert!(AllowedMethods::from_methods(["GET:".to_string()]).is_none());
        assert!(AllowedMethods::from_methods(["GE\u{0}T".to_string()]).is_none());
        assert!(AllowedMethods::from_methods(["caf\u{e9}".to_string()]).is_none());
    }

    #[test]
    fn serialize_includes_allow_header_when_set() {
        let allowed =
            AllowedMethods::from_methods(["POST".to_string(), "GET".to_string()]).unwrap();
        let res = Response::empty(405).with_allow(allowed);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, POST\r\n"));
    }

    #[test]
    fn serialize_omits_allow_header_by_default() {
        let res = Response::empty(405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Allow:"));
    }

    #[test]
    fn serialize_ends_headers_with_blank_line_before_body() {
        let res = Response::new(201, b"body".to_vec());
        let bytes = res.serialize(true);
        let text = String::from_utf8(bytes).unwrap();
        let header_body_split = text.split_once("\r\n\r\n").expect("blank line separator");
        assert_eq!(header_body_split.1, "body");
    }

    // --- with_header（イシュー #301） ---

    #[test]
    fn with_header_serializes_the_given_name_and_value() {
        let res = Response::empty(302)
            .with_header("Location", "/login")
            .unwrap();
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Location: /login\r\n"));
    }

    #[test]
    fn with_header_appends_repeated_calls_in_insertion_order() {
        // Set-Cookie のような複数値ヘッダは追記（上書きしない）。
        let res = Response::empty(200)
            .with_header("Set-Cookie", "a=1")
            .unwrap()
            .with_header("Set-Cookie", "b=2")
            .unwrap();
        let text = String::from_utf8(res.serialize(true)).unwrap();
        let first = text
            .find("Set-Cookie: a=1\r\n")
            .expect("first cookie present");
        let second = text
            .find("Set-Cookie: b=2\r\n")
            .expect("second cookie present");
        assert!(first < second, "挿入順に出力されること");
    }

    #[test]
    fn with_header_rejects_empty_name() {
        assert_eq!(
            Response::empty(200).with_header("", "v").unwrap_err(),
            HeaderError::InvalidName
        );
    }

    #[test]
    fn with_header_rejects_names_with_space_colon_or_non_ascii() {
        assert_eq!(
            Response::empty(200).with_header("X Test", "v").unwrap_err(),
            HeaderError::InvalidName
        );
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test:", "v")
                .unwrap_err(),
            HeaderError::InvalidName
        );
        assert_eq!(
            Response::empty(200)
                .with_header("X-Caf\u{e9}", "v")
                .unwrap_err(),
            HeaderError::InvalidName
        );
    }

    #[test]
    fn with_header_rejects_crlf_injection_in_value() {
        // レスポンス分割回帰テスト: CRLF を含む値は構築段階で拒否され、
        // 追加ヘッダとしてワイヤに出てくることは絶対にない。
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test", "v\r\nX-Evil: injected")
                .unwrap_err(),
            HeaderError::InvalidValue
        );
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test", "v\ronly-cr")
                .unwrap_err(),
            HeaderError::InvalidValue
        );
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test", "v\nonly-lf")
                .unwrap_err(),
            HeaderError::InvalidValue
        );
    }

    #[test]
    fn with_header_rejects_nul_and_other_control_chars_but_allows_htab() {
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test", "v\u{0}nul")
                .unwrap_err(),
            HeaderError::InvalidValue
        );
        assert_eq!(
            Response::empty(200)
                .with_header("X-Test", "v\u{1}ctrl")
                .unwrap_err(),
            HeaderError::InvalidValue
        );
        // HTAB・SP は制御文字扱いせず許可する。
        assert!(Response::empty(200).with_header("X-Test", "v\tw x").is_ok());
    }

    #[test]
    fn with_header_rejects_reserved_names_case_insensitively() {
        assert_eq!(
            Response::empty(200)
                .with_header("Content-Length", "0")
                .unwrap_err(),
            HeaderError::ReservedName
        );
        assert_eq!(
            Response::empty(200)
                .with_header("content-length", "0")
                .unwrap_err(),
            HeaderError::ReservedName
        );
        assert_eq!(
            Response::empty(200)
                .with_header("Connection", "keep-alive")
                .unwrap_err(),
            HeaderError::ReservedName
        );
        assert_eq!(
            Response::empty(200)
                .with_header("Transfer-Encoding", "chunked")
                .unwrap_err(),
            HeaderError::ReservedName
        );
    }

    #[test]
    fn with_header_yields_to_dedicated_content_type_field() {
        let res = Response::new(200, b"{}".to_vec())
            .with_content_type("application/json")
            .with_header("content-type", "text/html")
            .unwrap();
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(!text.contains("text/html"));
    }

    #[test]
    fn with_header_yields_to_dedicated_allow_field() {
        let allowed = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let res = Response::empty(405)
            .with_allow(allowed)
            .with_header("allow", "POST")
            .unwrap();
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET\r\n"));
        assert!(!text.contains("POST"));
    }

    #[test]
    fn with_header_is_used_when_dedicated_field_is_unset() {
        // 専用フィールド未設定時は with_header 側がそのまま出力される。
        let res = Response::empty(200)
            .with_header("Content-Type", "text/plain")
            .unwrap();
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Content-Type: text/plain\r\n"));
    }

    #[test]
    fn serialize_without_with_header_is_unchanged_from_baseline() {
        // 後方互換回帰: extra_headers 未設定時の出力は現行仕様と同一
        // （既存フィールドのみのレスポンスが無修正で通ることを兼ねる）。
        let res = Response::new(200, b"hi".to_vec());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert_eq!(text, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
    }

    // --- with_set_cookie（イシュー #303） ---

    #[test]
    fn take_headers_removes_all_matching_lines_and_keeps_the_rest() {
        let mut res = Response::empty(200)
            .with_content_type("text/plain")
            .with_header("X-A", "1")
            .unwrap()
            .with_header("X-B", "2")
            .unwrap()
            .with_header("x-a", "3")
            .unwrap();
        assert_eq!(res.take_headers("X-a"), ["1", "3"]);
        assert!(res.take_headers("content-type").is_empty());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(!text.to_ascii_lowercase().contains("x-a:"), "{text}");
        assert!(text.contains("X-B: 2\r\n"), "{text}");
        assert!(text.contains("Content-Type: text/plain\r\n"), "{text}");
    }

    #[test]
    fn with_set_cookie_serializes_name_and_value() {
        let cookie = crate::cookie::SetCookie::new("session", "abc").unwrap();
        let res = Response::empty(200).with_set_cookie(cookie);
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains("Set-Cookie: session=abc\r\n"));
    }

    #[test]
    fn with_set_cookie_allows_multiple_cookies_in_insertion_order() {
        // 受け入れ基準 2: 同一レスポンスへの複数 Set-Cookie 付与。
        let res = Response::empty(200)
            .with_set_cookie(crate::cookie::SetCookie::new("a", "1").unwrap())
            .with_set_cookie(crate::cookie::SetCookie::new("b", "2").unwrap());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        let first = text
            .find("Set-Cookie: a=1\r\n")
            .expect("first cookie present");
        let second = text
            .find("Set-Cookie: b=2\r\n")
            .expect("second cookie present");
        assert!(first < second, "挿入順に出力されること");
    }

    #[test]
    fn with_set_cookie_serializes_all_attributes_in_fixed_order() {
        let cookie = crate::cookie::SetCookie::new("session", "abc")
            .unwrap()
            .path("/")
            .unwrap()
            .max_age(3600)
            .same_site(crate::cookie::SameSite::Lax)
            .secure()
            .http_only();
        let res = Response::empty(200).with_set_cookie(cookie);
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.contains(
            "Set-Cookie: session=abc; Path=/; Max-Age=3600; SameSite=Lax; Secure; HttpOnly\r\n"
        ));
    }

    #[test]
    fn with_set_cookie_never_produces_a_value_with_crlf() {
        // レスポンス分割回帰: SetCookie は構築段階で CRLF を含む name/value/path
        // を拒否するため、with_set_cookie を経由してワイヤに CRLF が混入する
        // 経路は存在しない（構築失敗する側を確認する）。
        assert!(crate::cookie::SetCookie::new("session\r\nX-Evil", "v").is_err());
        assert!(crate::cookie::SetCookie::new("session", "v\r\nX-Evil: 1").is_err());
    }

    // --- see_other（イシュー #828） ---

    #[test]
    fn see_other_sets_303_and_location() {
        let loc = crate::location::SameOriginLocation::new("/todos?x=1").unwrap();
        let res = Response::see_other(loc);
        assert_eq!(res.status, 303);
        assert!(res.body.is_empty());
        assert_eq!(res.header("location"), Some("/todos?x=1"));
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 303 See Other\r\n"));
        assert!(text.contains("Location: /todos?x=1\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[test]
    fn see_other_does_not_decode_percent_escapes() {
        let loc = crate::location::SameOriginLocation::new("/%2F%2Fevil.com").unwrap();
        let text = String::from_utf8(Response::see_other(loc).serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 303 See Other\r\n"));
        assert!(text.contains("Location: /%2F%2Fevil.com\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        let (_, body) = text.split_once("\r\n\r\n").expect("ヘッダ終端が存在する");
        assert!(body.is_empty(), "ボディは空であること");
    }

    // --- redirect（イシュー #302） ---

    #[test]
    fn serialize_redirect_statuses_have_reason_phrase() {
        // reason phrase が空に劣化しないことを 5 コードすべてで確認する
        // （PoC-9 教訓、`serialize_bad_gateway_and_gateway_timeout_have_reason_phrase` と同型）。
        let cases = [
            (301, "Moved Permanently"),
            (302, "Found"),
            (303, "See Other"),
            (307, "Temporary Redirect"),
            (308, "Permanent Redirect"),
        ];
        for (status, reason) in cases {
            let text = String::from_utf8(Response::empty(status).serialize(true)).unwrap();
            assert!(
                text.starts_with(&format!("HTTP/1.1 {status} {reason}\r\n")),
                "status {status} の reason phrase が想定と異なる: {text}"
            );
        }
    }

    #[test]
    fn redirect_sets_status_and_location() {
        let res = Response::redirect(303, "/todos").unwrap();
        assert_eq!(res.status, 303);
        assert!(res.body.is_empty());
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 303 See Other\r\n"));
        assert!(text.contains("Location: /todos\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
    }

    #[test]
    fn redirect_rejects_crlf_in_location() {
        // レスポンス分割回帰テスト: `with_header` の検証経路を再利用しているため
        // CRLF を含む Location は構築段階で拒否される。
        let err = Response::redirect(303, "/x\r\nSet-Cookie: evil=1").unwrap_err();
        assert_eq!(
            err,
            RedirectError::InvalidLocation(HeaderError::InvalidValue)
        );
    }

    #[test]
    fn redirect_rejects_unsupported_status() {
        for status in [200, 404, 300, 304] {
            assert_eq!(
                Response::redirect(status, "/x").unwrap_err(),
                RedirectError::UnsupportedStatus,
                "status {status} は UnsupportedStatus で拒否されるべき"
            );
        }
    }

    #[test]
    fn redirect_rejects_empty_location() {
        assert_eq!(
            Response::redirect(302, "").unwrap_err(),
            RedirectError::EmptyLocation
        );
    }

    #[test]
    fn redirect_accepts_all_supported_statuses() {
        for status in [301, 302, 303, 307, 308] {
            let res = Response::redirect(status, "/ok").unwrap();
            assert_eq!(res.status, status);
        }
    }

    // --- serialize_chunked_head（イシュー #319） ---

    #[test]
    fn serialize_chunked_head_uses_transfer_encoding_not_content_length() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize_chunked_head(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Transfer-Encoding: chunked\r\n"));
        assert!(!text.contains("Content-Length"));
        assert!(!text.contains("Connection: close"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[test]
    fn serialize_chunked_head_closes_connection_when_not_keep_alive() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize_chunked_head(false)).unwrap();
        assert!(text.contains("Connection: close\r\n"));
    }

    #[test]
    fn serialize_chunked_head_includes_content_type_and_extra_headers() {
        let res = Response::empty(200)
            .with_content_type("text/event-stream")
            .with_header("X-Stream-Id".to_string(), "abc".to_string())
            .unwrap();
        let text = String::from_utf8(res.serialize_chunked_head(true)).unwrap();
        assert!(text.contains("Content-Type: text/event-stream\r\n"));
        assert!(text.contains("X-Stream-Id: abc\r\n"));
        assert!(text.contains("Transfer-Encoding: chunked\r\n"));
    }

    #[test]
    fn serialize_chunked_head_never_emits_content_length_alongside_transfer_encoding() {
        // RFC 9112 §6.3 スマグリング対策: 両ヘッダの共存を構造的に排除
        // していることの固定回帰。ステータスは 200（body を持てる）を使い、
        // 「1xx/204/304 は Transfer-Encoding 自体を出さない」判定
        // （`is_bodyless_status_suppresses_transfer_encoding`）とは独立に
        // 検証する。
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize_chunked_head(true)).unwrap();
        assert!(text.contains("Transfer-Encoding: chunked"));
        assert!(!text.contains("Content-Length"));
    }

    #[test]
    fn serialize_chunked_head_suppresses_transfer_encoding_for_bodyless_status() {
        // 1xx・204・304 は RFC 9112 §6.3 が「body を持ち得ない」と定めるため、
        // `Transfer-Encoding` 自体を出力しない（`Response::is_bodyless_status` の doc を参照）。
        for status in [100u16, 101, 204, 304] {
            let res = Response::empty(status);
            let text = String::from_utf8(res.serialize_chunked_head(true)).unwrap();
            assert!(
                !text.contains("Transfer-Encoding"),
                "status {status} で Transfer-Encoding を出力してはならない"
            );
            assert!(!text.contains("Content-Length"));
        }
    }

    #[test]
    fn replace_non_final_turns_only_statuses_outside_200_to_999_into_a_bare_500() {
        let build = |status| {
            Response::new(status, b"body".to_vec())
                .with_content_type("text/plain")
                .with_header("X-Old", "1")
                .unwrap()
        };
        for status in [0, 99, 100, 101, 199, 1000, u16::MAX] {
            let mut res = build(status);
            assert_eq!(res.replace_non_final(), Some(status));
            assert_eq!(
                String::from_utf8(res.serialize(true)).unwrap(),
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n",
                "{status}"
            );
        }
        for status in [200, 204, 304, 500, 999] {
            let mut res = build(status);
            let before = res.serialize(true);
            assert_eq!(res.replace_non_final(), None);
            assert_eq!(res.serialize(true), before, "{status}");
        }
    }

    #[test]
    fn is_bodyless_status_matches_rfc9112_6_3_set() {
        assert!(Response::is_bodyless_status(100));
        assert!(Response::is_bodyless_status(199));
        assert!(Response::is_bodyless_status(204));
        assert!(Response::is_bodyless_status(304));
        assert!(!Response::is_bodyless_status(200));
        assert!(!Response::is_bodyless_status(404));
        assert!(!Response::is_bodyless_status(500));
    }

    // --- serialize_streaming_head_http10（イシュー #319） ---

    #[test]
    fn serialize_streaming_head_http10_always_closes_and_omits_framing_headers() {
        let res = Response::empty(200);
        let text = String::from_utf8(res.serialize_streaming_head_http10()).unwrap();
        assert!(text.contains("Connection: close\r\n"));
        assert!(!text.contains("Content-Length"));
        assert!(!text.contains("Transfer-Encoding"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[test]
    fn serialize_streaming_head_http10_includes_content_type() {
        let res = Response::empty(200).with_content_type("application/octet-stream");
        let text = String::from_utf8(res.serialize_streaming_head_http10()).unwrap();
        assert!(text.contains("Content-Type: application/octet-stream\r\n"));
    }

    // --- write_decimal（イシュー #584。Content-Length / ステータスの
    //     手書き 10 進直列化。誤りはフレーミング desync に直結するため
    //     境界値を to_string() との一致で網羅する） ---

    #[test]
    fn write_decimal_matches_to_string_for_boundary_values() {
        for n in [0usize, 1, 9, 10, 99, 100, 999, 1000, 65535, usize::MAX] {
            let mut out = Vec::new();
            write_decimal(&mut out, n);
            assert_eq!(
                out,
                n.to_string().as_bytes(),
                "write_decimal({n}) が to_string() と不一致"
            );
        }
    }

    #[test]
    fn write_decimal_appends_without_clearing_existing_content() {
        let mut out = b"Content-Length: ".to_vec();
        write_decimal(&mut out, 42);
        assert_eq!(out, b"Content-Length: 42");
    }

    // --- serialize_into（イシュー #584。serialize とのバイト完全同一性・
    //     clear 契約の検証） ---

    #[test]
    fn serialize_into_matches_serialize_for_representative_cases() {
        let cases: Vec<Response> = vec![
            Response::new(200, b"hi".to_vec()),
            Response::empty(404),
            Response::new(999, b"unknown status".to_vec()),
            Response::empty(200).with_content_type("application/json"),
            Response::empty(405)
                .with_allow(AllowedMethods::from_methods(vec!["GET".to_string()]).unwrap()),
            Response::empty(200)
                .with_header("X-Custom", "value")
                .expect("valid header"),
            // extra_headers に専用フィールドと同名ヘッダを積んでスキップ経路も
            // 経由させる（with_header の優先順位テストと同種の組み合わせ）。
            Response::empty(200)
                .with_content_type("text/plain")
                .with_header("Content-Type", "should-be-skipped")
                .expect("valid header"),
            Response::empty(200).with_set_cookie(
                crate::cookie::SetCookie::new("session", "abc123").expect("valid cookie"),
            ),
            Response::new(200, vec![0xff, 0x00, 0x10, 0x80]),
        ];

        for keep_alive in [true, false] {
            for res in &cases {
                let expected = res.serialize(keep_alive);
                let mut actual = Vec::new();
                res.serialize_into(keep_alive, &mut actual);
                assert_eq!(
                    actual, expected,
                    "serialize_into と serialize の出力が不一致（keep_alive={keep_alive}）"
                );
            }
        }
    }

    #[test]
    fn serialize_into_clears_stale_bytes_from_a_reused_buffer() {
        // 接続単位で再利用されるバッファを模し、前応答の残留バイトが
        // 混入しないこと（レスポンス分割対策の clear 契約）を検証する。
        let first = Response::new(200, b"first response body".to_vec());
        let second = Response::empty(404);

        let mut reused = Vec::new();
        first.serialize_into(true, &mut reused);
        second.serialize_into(true, &mut reused);

        assert_eq!(reused, second.serialize(true));
    }

    /// 通常応答（空 body の 200）の全体形を検証する共通ヘルパー。
    /// ステータス行・`Content-Length: 0` の 1 回出現・ヘッド終端直後に body が無いことを
    /// 確認したうえで、`needle` の出現回数を返す。
    fn assert_wire_ok(text: &str) {
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text:?}");
        assert_eq!(text.matches("\r\nContent-Length: 0\r\n").count(), 1);
        assert!(text.ends_with("\r\n\r\n"), "{text:?}");
        assert_eq!(text.matches("\r\n\r\n").count(), 1);
    }

    fn count(res: Response, needle: &str) -> usize {
        let text = String::from_utf8(res.serialize(true)).unwrap();
        assert_wire_ok(&text);
        text.matches(needle).count()
    }

    #[test]
    fn with_vary_adds_line_when_no_vary_exists() {
        let r = Response::empty(200).with_vary("Origin").unwrap();
        assert_eq!(count(r, "\r\nVary: Origin\r\n"), 1);
    }

    #[test]
    fn with_vary_noop_when_token_in_single_line_case_insensitive() {
        let r = Response::empty(200)
            .with_header("Vary", "Accept-Encoding")
            .unwrap()
            .with_vary("accept-encoding")
            .unwrap();
        assert_eq!(count(r, "\r\nVary: "), 1);
    }

    #[test]
    fn with_vary_appends_new_line_when_other_token_exists() {
        let r = Response::empty(200)
            .with_header("Vary", "Origin")
            .unwrap()
            .with_vary("Accept-Encoding")
            .unwrap();
        assert_eq!(count(r, "\r\nVary: "), 2);
    }

    #[test]
    fn with_vary_detects_token_in_later_line() {
        let r = Response::empty(200)
            .with_header("Vary", "Origin")
            .unwrap()
            .with_header("vary", "Accept-Encoding")
            .unwrap()
            .with_vary("ACCEPT-ENCODING")
            .unwrap();
        assert_eq!(count(r, "ary: "), 2);
    }

    #[test]
    fn with_vary_detects_token_in_comma_list_with_ows() {
        let r = Response::empty(200)
            .with_header("Vary", "Origin ,\tAccept-Encoding")
            .unwrap()
            .with_vary("accept-encoding")
            .unwrap();
        assert_eq!(count(r, "\r\nVary: "), 1);
    }

    #[test]
    fn with_vary_noop_when_star_exists() {
        for v in ["*", "Origin, *"] {
            let r = Response::empty(200)
                .with_header("Vary", v)
                .unwrap()
                .with_vary("Origin")
                .unwrap();
            assert_eq!(count(r, "\r\nVary: "), 1, "{v}");
        }
    }

    #[test]
    fn with_vary_star_adds_once_and_is_idempotent() {
        let r = Response::empty(200)
            .with_vary("*")
            .unwrap()
            .with_vary("*")
            .unwrap();
        assert_eq!(count(r, "\r\nVary: *\r\n"), 1);
        let r = Response::empty(200)
            .with_vary("Origin")
            .unwrap()
            .with_vary("Origin")
            .unwrap()
            .with_vary("Origin")
            .unwrap();
        assert_eq!(count(r, "\r\nVary: "), 1);
    }

    #[test]
    fn with_vary_rejects_invalid_tokens() {
        for t in ["", "A, B", "A,B", "A B", "A\r\nX: 1", "é", "a*b\t"] {
            assert_eq!(
                Response::empty(200).with_vary(t).unwrap_err(),
                HeaderError::InvalidValue,
                "{t:?}"
            );
        }
        assert!(Response::empty(200).with_vary("a*b").is_ok());
    }

    #[test]
    fn with_no_store_adds_once() {
        let r = Response::empty(200).with_no_store().with_no_store();
        assert_eq!(count(r, "\r\nCache-Control: no-store\r\n"), 1);
    }

    #[test]
    fn with_no_store_detects_existing_directive_case_insensitively() {
        let r = Response::empty(200)
            .with_header("Cache-Control", "private, No-Store")
            .unwrap()
            .with_no_store();
        assert_eq!(count(r, "\r\nCache-Control: "), 1);
        let r = Response::empty(200)
            .with_header("Cache-Control", "max-age=1")
            .unwrap()
            .with_header("cache-control", "no-store")
            .unwrap()
            .with_no_store();
        assert_eq!(count(r, "ontrol: "), 2);
    }

    #[test]
    fn with_no_store_coexists_with_other_directives() {
        let r = Response::empty(200)
            .with_header("Cache-Control", "max-age=60")
            .unwrap()
            .with_no_store();
        assert_eq!(count(r.clone(), "\r\nCache-Control: max-age=60\r\n"), 1);
        assert_eq!(count(r, "\r\nCache-Control: no-store\r\n"), 1);
    }

    #[test]
    fn with_no_store_does_not_match_similar_directive() {
        let r = Response::empty(200)
            .with_header("Cache-Control", "no-store-extra")
            .unwrap()
            .with_no_store();
        assert_eq!(count(r, "\r\nCache-Control: "), 2);
    }

    #[test]
    fn with_vary_and_no_store_appear_in_chunked_head() {
        let r = Response::empty(200)
            .with_vary("Origin")
            .unwrap()
            .with_no_store();
        let text = String::from_utf8(r.serialize_chunked_head(true)).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text:?}");
        assert_eq!(
            text.matches("\r\nTransfer-Encoding: chunked\r\n").count(),
            1
        );
        assert!(!text.contains("Content-Length"), "{text:?}");
        assert_eq!(text.matches("\r\nVary: Origin\r\n").count(), 1);
        assert_eq!(text.matches("\r\nCache-Control: no-store\r\n").count(), 1);
        // ヘッドのみで body（チャンク）は出力されない。
        assert!(text.ends_with("\r\n\r\n"), "{text:?}");
        assert_eq!(text.matches("\r\n\r\n").count(), 1);
    }

    /// 205 は本文を設定しても送らず、長さは 0 とする（RFC 9110 15.3.6）。
    #[test]
    fn serialize_205_drops_body_and_sends_zero_length() {
        for body in [&b""[..], b"must not be sent"] {
            let res = Response::new(205, body.to_vec());
            assert_eq!(
                res.serialize(true),
                b"HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\n\r\n"
            );
            assert_eq!(
                res.serialize(false),
                b"HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    }

    #[test]
    fn omits_content_is_bodyless_statuses_and_205() {
        for status in 0..=1000u16 {
            assert_eq!(
                Response::omits_content(status),
                Response::is_bodyless_status(status) || status == 205,
                "{status}"
            );
        }
    }

    /// 205 の chunked ヘッドは `Transfer-Encoding` を出さず、長さ 0 を示す。
    #[test]
    fn serialize_chunked_head_for_205_sends_zero_length() {
        for (keep_alive, connection) in [(true, ""), (false, "Connection: close\r\n")] {
            let head = Response::empty(205).serialize_chunked_head(keep_alive);
            assert_eq!(
                String::from_utf8(head).unwrap(),
                format!("HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\n{connection}\r\n")
            );
        }
    }
}

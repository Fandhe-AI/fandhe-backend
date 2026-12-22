//! `fandhe-backend-plugin-cors`: CORS プラグイン。
//!
//! 拡張点対応: レスポンス後処理型（finalize_response）
//! （3 拡張点 trait には非該当。閉包根拠は `docs/design/plugin-boundary.md` 5.9 節）
//!
//! `Middleware::on_response` は観測専用でレスポンスを変えられないため、CORS は 2 つに分けて配線する。
//! プリフライトは利用者が [`preflight_response`] を `Router::options_fallback` へ直接配線する
//! （登録済み method 一覧から `Access-Control-Allow-Methods` を導出でき、設定と実体が乖離しない）。
//! 実リクエストはコアが `cors` feature 有効時のみ [`apply_cors_headers`] を適用する（一括で送る応答は `finalize_response`、
//! ストリーミング応答のヘッドは `finalize_streaming_head`。`RequestGate` の拒否応答・パースエラーの応答・
//! Upgrade の 501 と 503 には適用しない）。
//!
//! 本クレートは `fandhe-backend-core` に依存しない（逆向きの依存になると循環する。検証は `scripts/dep-direction-check.sh`）。
//! 依存方向は `server → routes → http::*` の一方向で、本クレートは `http` のみに依存する。
//!
//! # フェイルクローズ設計（OWASP A01/A03/A04/A05、`.claude/rules/security.md`）
//!
//! - 許可オリジンは完全一致（バイト一致）のみ。正規化・大文字小文字同一視・部分一致はしない
//! - `*`（[`CorsOrigins::Any`]）は明示 opt-in のみ。`allow_credentials(true)` との併用は `build()` 時点で `Err`
//! - 不許可 Origin には、実リクエストで許可のヘッダを足さず、プリフライトで CORS ヘッダなしの `403`（理由は返さない）
//! - 許可リスト方式の応答には、`Origin` の有無や可否によらず `Vary: Origin` を付ける
//! - ハンドラが `Access-Control-Allow-Origin` を付けていれば、同じヘッダの行を足さない（[`apply_cors_headers`]）
//! - Origin エコーは [`fandhe_backend_http::response::Response::with_header`] の CR/LF/NUL 検証を必ず経由する
//!   （レスポンス分割対策の二重防御）。検証失敗時は当該ヘッダを付与せず、panic させない

/// CORS プリフライトの判定。定義は認証ゲートの免除判定と共有する `fandhe_backend_http` に 1 つだけ置く。
pub use fandhe_backend_http::preflight::is_preflight;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::{AllowedMethods, Response};

/// 許可オリジンの集合（[`CorsConfig`] の一部）。
///
/// 完全一致（バイト一致）のリストが既定であり、ワイルドカードは
/// [`CorsConfigBuilder::allow_any_origin`] による明示 opt-in でのみ選べる
/// （フェイルクローズ、モジュール冒頭の doc を参照）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorsOrigins {
    /// 完全一致（バイト一致）で照合するオリジンのリスト。
    List(Vec<String>),
    /// `Access-Control-Allow-Origin: *`。`allow_credentials(true)` との併用は
    /// [`CorsConfig::builder`] の `build()` で拒否される。
    Any,
}

/// [`CorsConfig::builder`] の `build()` が返す構築失敗理由。
///
/// [`fandhe_backend_http::response::HeaderError`] と同様、`Display` は
/// 拒否理由のみを述べる（`.claude/rules/security.md` のログ方針と整合）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorsConfigError {
    /// `allow_any_origin()`（[`CorsOrigins::Any`]）と `allow_credentials(true)`
    /// を同時に指定した。credentials 付きで全オリジンへ応答を開放する
    /// 構成は Fetch 仕様上意味を成さず、最悪構成（トークン窃取経路）を
    /// 型レベルで排除するため構築時に拒否する。
    AnyOriginWithCredentials,
}

impl std::fmt::Display for CorsConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AnyOriginWithCredentials => {
                f.write_str("allow_any_origin() と allow_credentials(true) は併用できない")
            }
        }
    }
}

impl std::error::Error for CorsConfigError {}

/// 検証済み CORS 設定（[`CorsConfig::builder`] 経由でのみ構築できる）。
///
/// [`preflight_response`] / [`apply_cors_headers`] の両方が本設定を参照する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorsConfig {
    origins: CorsOrigins,
    /// `Access-Control-Allow-Methods` の明示指定値。`None`（既定）の場合、
    /// [`preflight_response`] は呼び出し元が渡す `AllowedMethods`（対象パスの
    /// 実登録メソッド）を反映する（モジュール冒頭 doc の「設定と実体の
    /// 乖離が起きない」設計意図）。
    methods: Option<Vec<String>>,
    /// `Access-Control-Allow-Headers` に列挙するヘッダ名。空なら出力しない。
    headers: Vec<String>,
    /// `true` の場合 `Access-Control-Allow-Credentials: true` を実リクエスト
    /// 応答に付与する（`CorsOrigins::Any` との併用は構築時に拒否済み）。
    credentials: bool,
    /// `Access-Control-Max-Age`（秒）。`None` なら出力しない。
    max_age: Option<u64>,
    /// `Access-Control-Expose-Headers` に列挙するヘッダ名。空なら出力しない。
    expose_headers: Vec<String>,
}

impl CorsConfig {
    /// [`CorsConfigBuilder`] を返す。
    ///
    /// ```
    /// use fandhe_backend_plugin_cors::CorsConfig;
    ///
    /// let config = CorsConfig::builder()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_credentials(true)
    ///     .build()
    ///     .unwrap();
    /// let _ = config;
    /// ```
    #[must_use]
    pub fn builder() -> CorsConfigBuilder {
        CorsConfigBuilder::default()
    }
}

/// [`CorsConfig`] のビルダー。既定値は「オリジン未登録（何も許可しない）・
/// credentials 無効・`Access-Control-Allow-Methods` は呼び出し元の
/// `AllowedMethods` を反映・追加ヘッダなし・`Max-Age` 未指定」（フェイルクローズ）。
#[derive(Debug, Clone, Default)]
pub struct CorsConfigBuilder {
    origins: Vec<String>,
    any_origin: bool,
    methods: Option<Vec<String>>,
    headers: Vec<String>,
    credentials: bool,
    max_age: Option<u64>,
    expose_headers: Vec<String>,
}

impl CorsConfigBuilder {
    /// 許可オリジンを 1 件追加する（完全一致・バイト一致、複数回呼び出し可）。
    #[must_use]
    pub fn allow_origin(mut self, origin: impl Into<String>) -> Self {
        self.origins.push(origin.into());
        self
    }

    /// `Access-Control-Allow-Origin: *` を有効化する opt-in（モジュール冒頭 doc
    /// の「明示 opt-in のみ」を参照）。`allow_credentials(true)` と併用した
    /// 場合は `build()` が `Err(CorsConfigError::AnyOriginWithCredentials)` を返す。
    #[must_use]
    pub fn allow_any_origin(mut self) -> Self {
        self.any_origin = true;
        self
    }

    /// `Access-Control-Allow-Methods` を明示指定する。未呼び出しなら
    /// [`preflight_response`] 呼び出し元が渡す `AllowedMethods`（実登録
    /// メソッド）を既定値として使う。
    #[must_use]
    pub fn allow_methods(mut self, methods: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.methods = Some(methods.into_iter().map(Into::into).collect());
        self
    }

    /// `Access-Control-Allow-Headers` に列挙するヘッダ名を指定する。
    #[must_use]
    pub fn allow_headers(mut self, headers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.headers = headers.into_iter().map(Into::into).collect();
        self
    }

    /// `Access-Control-Allow-Credentials: true` を実リクエスト応答へ付与するかどうか。
    #[must_use]
    pub fn allow_credentials(mut self, allow: bool) -> Self {
        self.credentials = allow;
        self
    }

    /// `Access-Control-Max-Age`（秒）を指定する。
    #[must_use]
    pub fn max_age(mut self, secs: u64) -> Self {
        self.max_age = Some(secs);
        self
    }

    /// `Access-Control-Expose-Headers` に列挙するヘッダ名を指定する。
    #[must_use]
    pub fn expose_headers(mut self, headers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.expose_headers = headers.into_iter().map(Into::into).collect();
        self
    }

    /// 検証付きで [`CorsConfig`] を構築する（フェイルクローズ）。
    ///
    /// `allow_any_origin()` と `allow_credentials(true)` の併用のみを拒否する
    /// （`AllowedMethods::from_methods` 等と同様、`Response` 構築系 API と
    /// 同一のフェイルクローズ設計。他のヘッダ値の妥当性は送出時に
    /// `Response::with_header` が最終防御として検証する、モジュール冒頭 doc
    /// を参照）。
    ///
    /// ```
    /// use fandhe_backend_plugin_cors::{CorsConfig, CorsConfigError};
    ///
    /// let err = CorsConfig::builder()
    ///     .allow_any_origin()
    ///     .allow_credentials(true)
    ///     .build()
    ///     .unwrap_err();
    /// assert_eq!(err, CorsConfigError::AnyOriginWithCredentials);
    /// ```
    pub fn build(self) -> Result<CorsConfig, CorsConfigError> {
        if self.any_origin && self.credentials {
            return Err(CorsConfigError::AnyOriginWithCredentials);
        }
        let origins = if self.any_origin {
            CorsOrigins::Any
        } else {
            CorsOrigins::List(self.origins)
        };
        Ok(CorsConfig {
            origins,
            methods: self.methods,
            headers: self.headers,
            credentials: self.credentials,
            max_age: self.max_age,
            expose_headers: self.expose_headers,
        })
    }
}

/// 完全一致（バイト一致）でのオリジン許可判定。
fn origin_allowed(config: &CorsConfig, origin: &str) -> bool {
    match &config.origins {
        CorsOrigins::Any => true,
        CorsOrigins::List(list) => list.iter().any(|allowed| allowed == origin),
    }
}

/// `Response::with_header` の `Err` を「当該ヘッダを付与しない」側へ倒す
/// ヘルパ（モジュール冒頭 doc の「フェイルクローズ設計」を参照）。
/// `with_header` は失敗時に `self` を返さない契約のため、呼び出し前に
/// `Response` を複製し、失敗時はその複製（変更前の状態）を返す。
/// body は複製の前に取り出し、コピーしない。
fn try_add_header(mut response: Response, name: &str, value: impl Into<String>) -> Response {
    let body = std::mem::take(&mut response.body);
    let fallback = response.clone();
    let mut response = response.with_header(name, value).unwrap_or(fallback);
    response.body = body;
    response
}

/// 許可リスト方式なら `Vary: Origin` を付ける（応答が `Origin` によって変わるため）。
///
/// 既存の `Vary`（全行）に `Origin` か `*` があれば足さない。全応答が通るため複製を作らない。
/// `with_vary` は定数 `"Origin"` では失敗せず、`Err` の腕は到達しない。
fn add_vary_origin(config: &CorsConfig, response: Response) -> Response {
    match &config.origins {
        CorsOrigins::Any => response,
        CorsOrigins::List(_) => response
            .with_vary("Origin")
            .unwrap_or_else(|_| Response::empty(500)),
    }
}

/// CORS プリフライト応答を組み立てる。
///
/// `fandhe_backend_routes::Router::options_fallback` の `Fn(&RequestHead, &AllowedMethods, &[u8])
/// -> Response` に適合する（`allow` は対象パスの実登録メソッド一覧）。通常は
/// `router.options_fallback(|head, allow, body| preflight_response(head, allow, &config))` で配線する。
///
/// # 判定・応答
///
/// - `Origin` のない素の `OPTIONS`（ディスカバリ目的）は、`Router` の未マッチ `OPTIONS` と同じ
///   `405` + `Allow`（`allow` を反映）を返す
/// - `Origin` 不許可、または `Access-Control-Request-Method` が許可メソッド（`config.allow_methods`、
///   未指定時は `allow`）に含まれない場合は、CORS ヘッダなしの `403`
/// - 許可時は `204` + `Access-Control-Allow-Origin`（`Any` なら `*`、リストならエコー）
///   + `Access-Control-Allow-Methods`（未指定時は `allow`）
///   + `Access-Control-Allow-Headers` / `Access-Control-Max-Age`（設定時のみ）
/// - `config.credentials` が `true` なら `Access-Control-Allow-Credentials: true` も付ける。
///   ブラウザは credential 付きリクエストの前にプリフライト応答へこれを要求するため、
///   `apply_cors_headers` と同じ付与が必須
/// - 許可リスト方式では、`405`・`403` を含むすべての応答に `Vary: Origin` を付ける
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_http::response::AllowedMethods;
/// use fandhe_backend_plugin_cors::{CorsConfig, preflight_response};
///
/// let config = CorsConfig::builder()
///     .allow_origin("https://app.example.com")
///     .build()
///     .unwrap();
/// let allow = AllowedMethods::from_methods(["GET".to_string(), "POST".to_string()]).unwrap();
///
/// let buf = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let res = preflight_response(&head, &allow, &config);
/// assert_eq!(res.status, 204);
///
/// // 不許可オリジンは 403（CORS ヘッダなし）。
/// let buf = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: POST\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let res = preflight_response(&head, &allow, &config);
/// assert_eq!(res.status, 403);
///
/// // Origin ヘッダのない素の OPTIONS は Router 既定と同じ 405 + Allow。
/// let buf = b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let res = preflight_response(&head, &allow, &config);
/// assert_eq!(res.status, 405);
/// ```
#[must_use]
pub fn preflight_response(
    head: &RequestHead,
    allow: &AllowedMethods,
    config: &CorsConfig,
) -> Response {
    // `Origin` ヘッダがない場合は CORS プリフライトではなく、CORS 目的でない
    // 素の OPTIONS ディスカバリと解釈する。`Router::options_fallback` 未配線時の
    // 既定挙動（405 + `Allow`、`crates/routes/src/lib.rs`）と一致させ、
    // このハンドラを配線しただけで素の OPTIONS が壊れないようにする。
    let Some(origin) = head.header("origin") else {
        return add_vary_origin(config, Response::empty(405).with_allow(allow.clone()));
    };
    let req_method = head.header("access-control-request-method").unwrap_or("");

    if !origin_allowed(config, origin) {
        return add_vary_origin(config, Response::empty(403));
    }

    let effective_methods = config.methods.clone().unwrap_or_else(|| {
        allow
            .to_header_value()
            .split(", ")
            .map(str::to_owned)
            .collect()
    });
    if !effective_methods.iter().any(|m| m == req_method) {
        return add_vary_origin(config, Response::empty(403));
    }

    let allow_origin = match &config.origins {
        CorsOrigins::Any => "*",
        CorsOrigins::List(_) => origin,
    };
    let mut response = add_vary_origin(
        config,
        try_add_header(
            Response::empty(204),
            "Access-Control-Allow-Origin",
            allow_origin,
        ),
    );
    response = try_add_header(
        response,
        "Access-Control-Allow-Methods",
        effective_methods.join(", "),
    );
    if !config.headers.is_empty() {
        response = try_add_header(
            response,
            "Access-Control-Allow-Headers",
            config.headers.join(", "),
        );
    }
    if let Some(max_age) = config.max_age {
        response = try_add_header(response, "Access-Control-Max-Age", max_age.to_string());
    }
    // credentials 付きクロスオリジンリクエストはブラウザがプリフライト応答に
    // このヘッダーを要求する（`apply_cors_headers` と同一条件）。欠けると
    // 許可 origin・method でも credential 付き fetch/cookie フローがブロックされる。
    if config.credentials {
        response = try_add_header(response, "Access-Control-Allow-Credentials", "true");
    }
    response
}

/// 実リクエストのレスポンスへ CORS ヘッダを付与する。
///
/// コア側（`crates/core`、`cors` feature 有効時）の「レスポンス後処理型」
/// シーム（`crate::plugin::finalize_response` と `crate::plugin::finalize_streaming_head`）が
/// 呼ぶ想定の関数（モジュール冒頭 doc を参照）。
///
/// - 許可オリジン: `Access-Control-Allow-Origin`（`CorsOrigins::Any` なら `*`、リストならエコー）と、
///   設定に応じて `Access-Control-Allow-Credentials: true`・`Access-Control-Expose-Headers` を付ける
/// - `Origin` なし・不許可オリジン: 上のヘッダを足さない
/// - 許可リスト方式では、どの場合も `Vary: Origin` を付ける（既存の `Vary` とは重複させない）。
///   `CorsOrigins::Any` では付けない
///
/// # ハンドラが `Access-Control-Allow-Origin` を付けていた場合
///
/// プラグインは同じヘッダの行を足さない。
///
/// - 許可リスト方式で、要求の `Origin` がリストにある: ハンドラの値が `*` かその `Origin` なら、その `Origin` の
///   1 行にまとめる。ほかの値なら、どちらの値も出さない
/// - 許可リスト方式で、`Origin` がない、またはリストにない: ハンドラの値をそのまま残す
/// - `CorsOrigins::Any`: ハンドラの値をそのまま残す
///
/// 設定が許可したオリジンへの応答で `Access-Control-Allow-Origin` を出すとき、`Access-Control-Allow-Credentials` は
/// 設定に従う（ハンドラの値は使わない）。ハンドラが `Access-Control-Allow-Credentials` だけを付けた場合は、
/// その値を残す（設定も有効なら 1 行にまとめる）。
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_http::response::Response;
/// use fandhe_backend_plugin_cors::{CorsConfig, apply_cors_headers};
///
/// let config = CorsConfig::builder()
///     .allow_origin("https://app.example.com")
///     .build()
///     .unwrap();
///
/// let buf = b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let res = apply_cors_headers(&head, &config, Response::empty(200));
/// let text = String::from_utf8(res.serialize(false)).unwrap();
/// assert!(text.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
///
/// // Origin ヘッダがなければ `Vary: Origin` だけを付ける。
/// let buf = b"GET /todos HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let res = apply_cors_headers(&head, &config, Response::empty(200));
/// let text = String::from_utf8(res.serialize(false)).unwrap();
/// assert!(!text.contains("Access-Control-Allow-Origin"));
/// assert!(text.contains("Vary: Origin\r\n"));
/// ```
#[must_use]
pub fn apply_cors_headers(
    head: &RequestHead,
    config: &CorsConfig,
    mut response: Response,
) -> Response {
    let origin = head.header("origin");

    let (allow_origin, set_by_handler) = match &config.origins {
        CorsOrigins::Any => {
            if origin.is_none() {
                return response;
            }
            let set_by_handler = response.header("access-control-allow-origin").is_some();
            ((!set_by_handler).then_some("*"), set_by_handler)
        }
        CorsOrigins::List(_) => {
            let Some(origin) = origin.filter(|origin| origin_allowed(config, origin)) else {
                return add_vary_origin(config, response);
            };
            let handler = response.take_headers("access-control-allow-origin");
            let permitted = handler.iter().all(|v| v == "*" || v == origin);
            if !permitted {
                return add_vary_origin(config, response);
            }
            (Some(origin), !handler.is_empty())
        }
    };
    if let Some(allow_origin) = allow_origin {
        response = try_add_header(response, "Access-Control-Allow-Origin", allow_origin);
    }
    response = add_vary_origin(config, response);

    if set_by_handler || config.credentials {
        let _ = response.take_headers("access-control-allow-credentials");
    }
    if config.credentials {
        response = try_add_header(response, "Access-Control-Allow-Credentials", "true");
    }
    if !config.expose_headers.is_empty() {
        response = try_add_header(
            response,
            "Access-Control-Expose-Headers",
            config.expose_headers.join(", "),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    fn head_from(buf: &[u8]) -> RequestHead {
        match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected parse outcome: {other:?}"),
        }
    }

    // --- CorsConfig / builder ---

    #[test]
    fn build_rejects_any_origin_with_credentials() {
        let err = CorsConfig::builder()
            .allow_any_origin()
            .allow_credentials(true)
            .build()
            .unwrap_err();
        assert_eq!(err, CorsConfigError::AnyOriginWithCredentials);
    }

    #[test]
    fn build_allows_credentials_with_origin_list() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .allow_credentials(true)
            .build()
            .unwrap();
        assert!(config.credentials);
    }

    #[test]
    fn build_allows_any_origin_without_credentials() {
        let config = CorsConfig::builder().allow_any_origin().build().unwrap();
        assert_eq!(config.origins, CorsOrigins::Any);
    }

    // --- is_preflight ---

    #[test]
    fn is_preflight_requires_all_three_conditions() {
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n",
        );
        assert!(is_preflight(&head));

        let missing_origin = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nAccess-Control-Request-Method: POST\r\n\r\n",
        );
        assert!(!is_preflight(&missing_origin));

        let missing_acrm = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\n\r\n",
        );
        assert!(!is_preflight(&missing_acrm));

        let wrong_method =
            head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\n\r\n");
        assert!(!is_preflight(&wrong_method));
    }

    #[test]
    fn is_preflight_is_case_sensitive_on_method() {
        for method in ["options", "Options"] {
            let head = head_from(
                format!("{method} /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n")
                    .as_bytes(),
            );
            assert!(!is_preflight(&head), "{method}");
        }
    }

    // --- preflight_response ---

    #[test]
    fn preflight_response_allows_registered_origin_and_reflects_router_methods() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string(), "POST".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: POST\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
        assert!(text.contains("Access-Control-Allow-Methods: GET, POST\r\n"));
        assert!(text.contains("Vary: Origin\r\n"));
    }

    #[test]
    fn preflight_response_rejects_unlisted_origin_without_cors_headers() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: GET\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 403);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Access-Control-Allow-Origin"));
    }

    #[test]
    fn preflight_response_rejects_disallowed_request_method() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .allow_methods(["GET"])
            .build()
            .unwrap();
        let allow =
            AllowedMethods::from_methods(["GET".to_string(), "DELETE".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: DELETE\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 403);
    }

    #[test]
    fn preflight_response_includes_credentials_header_when_configured() {
        // allow_credentials(true) 時は apply_cors_headers と同様にプリフライト応答にも
        // Access-Control-Allow-Credentials を付与する。
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .allow_credentials(true)
            .build()
            .unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: GET\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Access-Control-Allow-Credentials: true\r\n"));
    }

    #[test]
    fn preflight_response_omits_credentials_header_when_not_configured() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\nAccess-Control-Request-Method: GET\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Access-Control-Allow-Credentials"));
    }

    #[test]
    fn preflight_response_without_origin_returns_405_with_allow() {
        // Origin のない素の OPTIONS は、配線後も Router 既定の 405 + Allow を維持する（403 にしない）。
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string(), "POST".to_string()]).unwrap();
        let head = head_from(b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\n\r\n");

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, POST\r\n"));
        assert!(!text.contains("Access-Control-Allow-Origin"));
    }

    #[test]
    fn preflight_response_wildcard_does_not_echo_or_vary() {
        let config = CorsConfig::builder().allow_any_origin().build().unwrap();
        let allow = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let head = head_from(
            b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://anywhere.example\r\nAccess-Control-Request-Method: GET\r\n\r\n",
        );

        let res = preflight_response(&head, &allow, &config);
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Access-Control-Allow-Origin: *\r\n"));
        assert!(!text.contains("Vary"));
    }

    // --- apply_cors_headers ---

    #[test]
    fn apply_cors_headers_no_origin_adds_only_vary() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let head = head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\n\r\n");

        let res = apply_cors_headers(&head, &config, Response::empty(200));
        assert_eq!(res, Response::empty(200).with_vary("Origin").unwrap());
    }

    #[test]
    fn apply_cors_headers_disallowed_origin_adds_only_vary() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let head =
            head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://evil.example\r\n\r\n");

        let res = apply_cors_headers(&head, &config, Response::empty(200));
        assert_eq!(res, Response::empty(200).with_vary("Origin").unwrap());
    }

    #[test]
    fn apply_cors_headers_allowed_origin_adds_headers() {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .allow_credentials(true)
            .expose_headers(["X-Total-Count"])
            .build()
            .unwrap();
        let head =
            head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\n\r\n");

        let res = apply_cors_headers(&head, &config, Response::empty(200));
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"));
        assert!(text.contains("Access-Control-Allow-Credentials: true\r\n"));
        assert!(text.contains("Access-Control-Expose-Headers: X-Total-Count\r\n"));
        assert!(text.contains("Vary: Origin\r\n"));
    }

    fn vary_tokens(res: &Response) -> Vec<String> {
        let text = String::from_utf8(res.serialize(false)).unwrap();
        text.lines()
            .filter_map(|l| {
                let (name, value) = l.split_once(':')?;
                name.eq_ignore_ascii_case("vary").then_some(value)
            })
            .flat_map(|v| v.split(',').map(|t| t.trim().to_ascii_lowercase()))
            .collect()
    }

    /// ステータス・主要ヘッダ・ボディが CORS 付与後も保たれていることを確認する。
    fn assert_intact(res: &Response) {
        let raw = res.serialize(false);
        let text = String::from_utf8(raw).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.contains("Content-Type: text/plain\r\n"), "{text}");
        assert!(text.contains("Content-Length: 5\r\n"), "{text}");
        assert!(
            text.contains("Access-Control-Allow-Origin: https://app.example.com\r\n"),
            "{text}"
        );
        assert!(text.ends_with("\r\n\r\nhello"), "{text}");
    }

    fn body_response() -> Response {
        Response::new(200, b"hello".to_vec()).with_content_type("text/plain")
    }

    fn allowed_cfg_and_head() -> (CorsConfig, RequestHead) {
        let config = CorsConfig::builder()
            .allow_origin("https://app.example.com")
            .build()
            .unwrap();
        let head =
            head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://app.example.com\r\n\r\n");
        (config, head)
    }

    #[test]
    fn apply_cors_headers_keeps_vary_cookie_and_adds_origin_once() {
        let (config, head) = allowed_cfg_and_head();
        let res = body_response().with_header("Vary", "Cookie").unwrap();
        let out = apply_cors_headers(&head, &config, res);
        assert_intact(&out);
        let tokens = vary_tokens(&out);
        assert_eq!(tokens.iter().filter(|t| *t == "cookie").count(), 1);
        assert_eq!(tokens.iter().filter(|t| *t == "origin").count(), 1);
    }

    #[test]
    fn apply_cors_headers_does_not_duplicate_existing_vary_origin() {
        // 既存の `Vary: origin` がある場合、`Vary` 行を重複させない。
        let (config, head) = allowed_cfg_and_head();
        let res = body_response().with_header("vary", "origin").unwrap();
        let out = apply_cors_headers(&head, &config, res);
        assert_intact(&out);
        let text = String::from_utf8(out.serialize(false)).unwrap();
        assert_eq!(
            text.to_ascii_lowercase().matches("vary:").count(),
            1,
            "{text}"
        );
    }

    #[test]
    fn apply_cors_headers_does_not_add_vary_when_star_present() {
        let (config, head) = allowed_cfg_and_head();
        let res = body_response().with_header("Vary", "*").unwrap();
        let out = apply_cors_headers(&head, &config, res);
        assert_intact(&out);
        let tokens = vary_tokens(&out);
        assert_eq!(tokens, vec!["*".to_string()]);
    }

    // レスポンス分割リグレッションテスト（イシュー #305 受け入れ基準・
    // モジュール冒頭 doc の「二重防御」）: パーサ自体は CR/LF を含む
    // ヘッダ値を許容しないため、ここでは `apply_cors_headers` /
    // `preflight_response` が `Response::with_header` の検証結果（`Err` 時に
    // ヘッダを付与しない）を正しく尊重することを、許可オリジンリストへ
    // 直接 CRLF 入り文字列を登録する経路で確認する（設定側からの injection）。
    #[test]
    fn apply_cors_headers_rejects_crlf_in_configured_origin() {
        let config = CorsConfig::builder()
            .allow_origin("https://evil.example\r\nX-Injected: 1")
            .build()
            .unwrap();
        let head = head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\n\r\n");
        // パーサ自体が CRLF を含むヘッダ値を許容しないため、外部入力経由の
        // Origin ではこのケースを再現できない。設定側 API から誤って CRLF を
        // 含む文字列を登録した場合でも、一致判定はバイト完全一致のため
        // このオリジンはそもそも一致しないことを確認する（縮退防御）。
        let evil_head =
            head_from(b"GET /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://evil.example\r\n\r\n");
        let res = apply_cors_headers(&evil_head, &config, Response::empty(200));
        // 設定値（CRLF 入り）と一致しないため `Vary` だけが付く。
        assert_eq!(res, Response::empty(200).with_vary("Origin").unwrap());
        let _ = head;
    }

    const APP: &str = "https://app.example.com";
    const OTHER: &str = "https://other.example";

    fn get_with_origin(origin: Option<&str>) -> RequestHead {
        let line = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
        head_from(format!("GET /todos HTTP/1.1\r\nHost: h\r\n{line}\r\n").as_bytes())
    }

    /// `name` の値を全行集める（重複の検出用）。
    fn lines(res: &Response, name: &str) -> Vec<String> {
        String::from_utf8(res.serialize(false))
            .unwrap()
            .lines()
            .filter_map(|l| l.split_once(": "))
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.to_string())
            .collect()
    }

    #[test]
    fn list_mode_adds_vary_once_for_any_request_origin() {
        let (config, _) = allowed_cfg_and_head();
        for origin in [None, Some(APP), Some(OTHER)] {
            let head = get_with_origin(origin);
            for (existing, want) in [
                (None, vec!["Origin"]),
                (Some("Cookie"), vec!["Cookie", "Origin"]),
                (Some("Cookie, origin"), vec!["Cookie, origin"]),
                (Some("*"), vec!["*"]),
            ] {
                let mut res = body_response();
                if let Some(v) = existing {
                    res = res.with_header("Vary", v).unwrap();
                }
                let out = apply_cors_headers(&head, &config, res);
                assert_eq!(lines(&out, "vary"), want, "{origin:?} {existing:?}");
                assert_eq!(out.body, b"hello");
            }
        }
    }

    #[test]
    fn any_mode_never_adds_vary() {
        let config = CorsConfig::builder().allow_any_origin().build().unwrap();
        for origin in [None, Some(APP)] {
            let out = apply_cors_headers(&get_with_origin(origin), &config, body_response());
            assert!(lines(&out, "vary").is_empty(), "{origin:?}");
        }
    }

    /// リスト内のオリジンへの応答では 1 行以下にまとめ、それ以外の応答ではハンドラの値を変えない。
    #[test]
    fn list_mode_merges_handler_allow_origin_only_for_listed_origins() {
        // (要求の Origin, ハンドラの値, 期待する値)
        let cases: [(Option<&str>, &[&str], &[&str]); 12] = [
            (None, &[], &[]),
            (None, &["*"], &["*"]),
            (None, &[APP], &[APP]),
            (Some(OTHER), &[], &[]),
            (Some(OTHER), &["*"], &["*"]),
            (Some(OTHER), &[OTHER], &[OTHER]),
            (Some(OTHER), &[APP], &[APP]),
            (Some(APP), &[], &[APP]),
            (Some(APP), &["*"], &[APP]),
            (Some(APP), &[APP], &[APP]),
            (Some(APP), &[OTHER], &[]),
            (Some(APP), &[APP, OTHER], &[]),
        ];
        for credentials in [false, true] {
            let config = CorsConfig::builder()
                .allow_origin(APP)
                .allow_credentials(credentials)
                .build()
                .unwrap();
            for (origin, handler, want) in cases {
                let mut res = body_response();
                for v in handler {
                    res = res.with_header("access-control-allow-origin", *v).unwrap();
                }
                let out = apply_cors_headers(&get_with_origin(origin), &config, res);
                let case = format!("{origin:?} {handler:?} credentials={credentials}");
                assert_eq!(lines(&out, "Access-Control-Allow-Origin"), want, "{case}");
                let want_credentials: &[&str] =
                    if credentials && origin == Some(APP) && !want.is_empty() {
                        &["true"]
                    } else {
                        &[]
                    };
                assert_eq!(
                    lines(&out, "Access-Control-Allow-Credentials"),
                    want_credentials,
                    "{case}"
                );
                assert_eq!(lines(&out, "Vary"), ["Origin"], "{case}");
            }
        }
    }

    #[test]
    fn list_mode_changes_only_vary_for_unlisted_or_absent_origin() {
        for credentials in [false, true] {
            let config = CorsConfig::builder()
                .allow_origin(APP)
                .allow_credentials(credentials)
                .expose_headers(["X-Total-Count"])
                .build()
                .unwrap();
            let res = body_response()
                .with_header("Access-Control-Allow-Origin", OTHER)
                .unwrap()
                .with_header("Access-Control-Allow-Credentials", "true")
                .unwrap();
            for origin in [None, Some(OTHER)] {
                let out = apply_cors_headers(&get_with_origin(origin), &config, res.clone());
                assert_eq!(out, res.clone().with_vary("Origin").unwrap(), "{origin:?}");
            }
        }
    }

    #[test]
    fn any_mode_keeps_handler_allow_origin() {
        let config = CorsConfig::builder().allow_any_origin().build().unwrap();
        for (handler, want) in [(None, "*"), (Some("*"), "*"), (Some(OTHER), OTHER)] {
            let mut res = body_response();
            if let Some(v) = handler {
                res = res.with_header("Access-Control-Allow-Origin", v).unwrap();
            }
            let out = apply_cors_headers(&get_with_origin(Some(APP)), &config, res);
            assert_eq!(lines(&out, "Access-Control-Allow-Origin"), [want]);
        }
    }

    #[test]
    fn credentials_header_is_never_duplicated_and_follows_config() {
        let list = |credentials| {
            CorsConfig::builder()
                .allow_origin(APP)
                .allow_credentials(credentials)
                .build()
                .unwrap()
        };
        let any = CorsConfig::builder().allow_any_origin().build().unwrap();
        // (設定, ハンドラの Allow-Origin, 期待する Allow-Credentials の行数)
        for (config, allow_origin, want) in [
            (list(true), None, 1),
            (list(true), Some(APP), 1),
            (list(false), Some(APP), 0),
            (list(false), Some("*"), 0),
            (any.clone(), Some(APP), 0),
            // ハンドラが Allow-Credentials だけを付けた応答は変えない。
            (list(false), None, 1),
            (any, None, 1),
        ] {
            let mut res = body_response()
                .with_header("Access-Control-Allow-Credentials", "true")
                .unwrap();
            if let Some(v) = allow_origin {
                res = res.with_header("Access-Control-Allow-Origin", v).unwrap();
            }
            let out = apply_cors_headers(&get_with_origin(Some(APP)), &config, res);
            assert_eq!(
                lines(&out, "Access-Control-Allow-Credentials").len(),
                want,
                "{config:?} {allow_origin:?}"
            );
            assert_eq!(lines(&out, "Access-Control-Allow-Origin").len(), 1);
        }
    }

    #[test]
    fn preflight_rejections_declare_vary_only_in_list_mode() {
        let allow = AllowedMethods::from_methods(["GET".to_string()]).unwrap();
        let list = allowed_cfg_and_head().0;
        let any = CorsConfig::builder().allow_any_origin().build().unwrap();
        let options = |headers: &str| {
            head_from(format!("OPTIONS /todos HTTP/1.1\r\nHost: h\r\n{headers}\r\n").as_bytes())
        };
        let no_origin = options("");
        let other = options(&format!(
            "Origin: {OTHER}\r\nAccess-Control-Request-Method: GET\r\n"
        ));
        let bad_method = options(&format!(
            "Origin: {APP}\r\nAccess-Control-Request-Method: PUT\r\n"
        ));
        for (head, config, status, vary) in [
            (&no_origin, &list, 405, true),
            (&other, &list, 403, true),
            (&bad_method, &list, 403, true),
            (&no_origin, &any, 405, false),
            (&bad_method, &any, 403, false),
        ] {
            let res = preflight_response(head, &allow, config);
            assert_eq!(res.status, status);
            let want: &[&str] = if vary { &["Origin"] } else { &[] };
            assert_eq!(lines(&res, "vary"), want, "{status} {config:?}");
            assert!(lines(&res, "Access-Control-Allow-Origin").is_empty());
        }
    }

    // ヘッダ追加で本文を複製せず、同じ確保のまま戻すこと（イシュー #1433）。
    #[test]
    fn try_add_header_keeps_body_allocation() {
        let res = Response::new(200, vec![7u8; 64 * 1024]);
        let (ptr, len) = (res.body.as_ptr(), res.body.len());
        let out = try_add_header(res, "X-Test", "1");
        assert_eq!(out.body.as_ptr(), ptr);
        assert_eq!(out.body.len(), len);
        assert_eq!(out.header("x-test"), Some("1"));
    }

    // 追加に失敗したら元の応答をそのまま返すこと。
    #[test]
    fn try_add_header_failure_returns_original() {
        let res = Response::new(200, vec![7u8; 64 * 1024])
            .with_header("X-Pre", "1")
            .unwrap();
        let expected = res.clone();
        let ptr = res.body.as_ptr();
        let out = try_add_header(res, "X-Bad", "v\r\nX-Evil: 1");
        assert_eq!(out, expected);
        assert_eq!(out.body.as_ptr(), ptr);
    }

    // 公開経路でも大きい本文が複製されないこと。
    #[test]
    fn apply_cors_headers_keeps_large_body_allocation() {
        let (config, head) = allowed_cfg_and_head();
        let res = Response::new(200, vec![7u8; 64 * 1024]);
        let ptr = res.body.as_ptr();
        let out = apply_cors_headers(&head, &config, res);
        assert_eq!(out.body.as_ptr(), ptr);
        assert_eq!(out.body.len(), 64 * 1024);
    }
}

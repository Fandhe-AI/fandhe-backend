//! `fandhe-backend-plugin-graphql`: パスインターセプト型 GraphQL プラグイン（`async-graphql` で実クエリを実行）。
//!
//! 拡張点対応: パスインターセプト型（try_intercept）
//! （3 拡張点 trait には非該当。閉包根拠は `docs/design/extension-closure-verification.md` 3.4 節、
//! 境界パターンは `docs/design/plugin-boundary.md` 4 節）
//!
//! # コアループへの配線
//!
//! 単体では HTTP のリスンループを持たない。`graphql` feature 有効時のみ
//! `fandhe_backend_core::plugin::try_intercept`（`crates/core/src/plugin.rs`）から
//! [`try_handle_graphql`] が呼ばれる。スキーマ未登録なら `POST /graphql` には応えず、
//! 次のプラグイン、既定 `Handler`（未登録なら 404）の順に進む。登録は `fandhe_backend_core::Server::graphql` に [`GraphQlConfig`] を渡す。
//!
//! # 認証結果を resolver で読む
//!
//! `RequestGate` が `RequestExtensions` に入れた検証結果は、[`GraphQlConfig::with_request_data`] で
//! 必要な値だけを resolver へ渡せる。動く例は `crates/core/examples/graphql_auth.rs`。
//!
//! # 依存方向と feature
//!
//! 依存方向は `server → routes → http::*` の一方向（検証は `scripts/dep-direction-check.sh`）。path 依存は `fandhe-backend-http` のみ。
//! feature 無効時は本クレートごと依存グラフから消え、`async-graphql` 系はビルドされない（`.claude/rules/pay-for-what-you-use.md`）。
//!
//! # Examples
//! 対象外パスは `None` を返し、無関係なリクエストへの性能影響がないことを示す。
//!
//! ```
//! use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
//! use fandhe_backend_plugin_graphql::{try_handle_graphql, GraphQlConfig};
//! use async_graphql::Value;
//! use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
//!
//! // `async_graphql::dynamic`（実行時スキーマ構築 API）で組み立てる。
//! // `#[Object]` 派生マクロは使わない（本クレート Cargo.toml の doc・
//! // `docs/design/unsafe-deny-lints.md` を参照。マクロが生成コードへ無条件
//! // 付与する `#[allow(clippy::all, ...)]` は workspace の forbid lint と
//! // 衝突するため、本クレートは動的スキーマ API のみを doc test・単体テストで
//! // 使い、workspace の forbid lint をそのまま継承する）。
//! let query = Object::new("Query").field(Field::new(
//!     "hello",
//!     TypeRef::named_nn(TypeRef::STRING),
//!     |_ctx| FieldFuture::new(async move { Ok(Some(Value::from("world"))) }),
//! ));
//! let schema = Schema::build(query.type_name(), None, None)
//!     .register(query)
//!     .finish()
//!     .unwrap();
//!
//! let buf = b"GET /health HTTP/1.1\r\nHost: h\r\n\r\n";
//! let head = match parse_request_head(buf).unwrap() {
//!     ParseOutcome::Complete { head, .. } => head,
//!     ParseOutcome::Incomplete => unreachable!(),
//! };
//!
//! let config = GraphQlConfig::new(schema);
//!
//! let runtime = tokio::runtime::Runtime::new().unwrap();
//! let result = runtime.block_on(try_handle_graphql(&head, b"", &config));
//! assert!(result.is_none());
//! ```

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_graphql::{Executor, Variables};
use fandhe_backend_http::extensions::RequestExtensions;
use fandhe_backend_http::request::RequestHead;
use serde::Deserialize;

/// 本プラグインがパスインターセプトの対象とするリクエストパス。
pub const GRAPHQL_PATH: &str = "/graphql";

/// [`try_handle_graphql`] が返す完結済み HTTP レスポンスの中間表現。
///
/// `crates/plugin-webrtc-proxy::handler::Response` と同型（ステータス・
/// `Content-Type`・body のみを保持する軽量な中間表現）。ソケットへの実書き込みは
/// 呼び出し元（コア接続ループ側）の責務とする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP ステータスコード。
    pub status: u16,
    /// `Content-Type` ヘッダ値（`&'static str` 限定。
    /// `fandhe_backend_http::response::Response::with_content_type` の制約に合わせる）。
    pub content_type: &'static str,
    /// レスポンス body。
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, body: Vec<u8>) -> Self {
        Response {
            status,
            content_type: "application/json",
            body,
        }
    }
}

/// 型消去済みの GraphQL 実行クロージャ。
///
/// `async_graphql::Executor::execute` は RPITIT（`impl Future` 戻り値）で
/// `dyn Executor` として扱えないため、`Schema<Q, M, S>` を `Fn` クロージャへ
/// 閉じ込めて型消去する。クロージャは `Executor` を `clone()`（`Arc` ベースの
/// 軽量クローンが `async-graphql` の実装契約）してから `async move` ブロックへ
/// move することで、`&self` を借用したまま `'static` な `Future` を返す借用
/// エラーを避ける。
///
/// 第 1 引数は要求の `RequestExtensions`。[`GraphQlConfig::with_request_data`] のフックだけが
/// 同期で参照し、`Future` へは持ち込まない。
type BoxExecuteFn = Arc<
    dyn Fn(
            &RequestExtensions,
            async_graphql::Request,
        ) -> Pin<Box<dyn Future<Output = async_graphql::Response> + Send>>
        + Send
        + Sync,
>;

/// [`try_handle_graphql`] が実行する GraphQL スキーマの登録設定。
///
/// `fandhe_backend_core::Server::graphql` に渡して有効化する（`webrtc-proxy`
/// feature の `ProxyConfig` 登録パターンと同型）。未登録時は `graphql` feature
/// が有効でも `POST /graphql` はフォールスルーする（本クレート crate doc を
/// 参照）。
///
/// # Examples
///
/// ```
/// use async_graphql::Value;
/// use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
/// use fandhe_backend_plugin_graphql::GraphQlConfig;
///
/// let query = Object::new("Query").field(Field::new(
///     "hello",
///     TypeRef::named_nn(TypeRef::STRING),
///     |_ctx| FieldFuture::new(async move { Ok(Some(Value::from("world"))) }),
/// ));
/// let schema = Schema::build(query.type_name(), None, None)
///     .register(query)
///     .finish()
///     .unwrap();
/// let _config = GraphQlConfig::new(schema);
/// ```
#[derive(Clone)]
pub struct GraphQlConfig {
    execute: BoxExecuteFn,
}

impl GraphQlConfig {
    /// 任意の `Schema<Q, M, S>`（[`Executor`] を実装する型）からスキーマ登録
    /// 設定を作る。
    ///
    /// `Executor` は `Clone + Send + Sync + 'static` を要求する
    /// （`async_graphql::Schema` はこれを満たす）。クエリ深さ・複雑度制限
    /// （`Schema::limit_depth` / `Schema::limit_complexity`）はスキーマ登録者
    /// （呼び出し元）の責務とする。本クレートは既定値を提供しない
    /// （リソース枯渇 DoS 対策の詳細は呼び出し元のスキーマ構築時に設定する。
    /// `.claude/rules/security.md`）。また introspection は `async-graphql`
    /// の既定で有効であるため、非開発環境で無効化したい場合は
    /// `Schema::disable_introspection` を呼び出し元が使う（`.claude/rules/security.md`
    /// A05 設定ミス観点）。
    ///
    /// resolver から認証結果などの要求ごとの値を読むには [`Self::with_request_data`] を使う。
    pub fn new<E>(executor: E) -> Self
    where
        E: Executor + Clone + Send + Sync + 'static,
    {
        Self::with_request_data(executor, |_extensions, request| request)
    }

    /// [`Self::new`] に加え、ゲートが [`RequestExtensions`] へ入れた値（認証済みの主体・テナント等）を
    /// resolver へ渡すフックを登録する。
    ///
    /// `attach` は要求ごとに、本文の解析に成功した後・実行の前に 1 回だけ同期で呼ばれる。必要な値を
    /// 取り出し、`async_graphql::Request::data` で載せて返す。resolver は `ctx.data_opt::<T>()` で読む。
    /// 載せた値はその要求の実行だけで使われ、他の要求からは見えない。
    ///
    /// # 渡る範囲
    ///
    /// `attach` が受け取るのは `RequestExtensions` だけで、`Authorization` や `Cookie` を含む要求の
    /// ヘッダは渡らない。本プラグインは載せられた値をログにも応答にも出さない。
    ///
    /// # 値がないとき（フェイルクローズ）
    ///
    /// ゲートが未登録なら値はない。`attach` は実行を拒否できないため、**resolver 側で値の不在を
    /// エラーにすること**。`ctx.data::<T>()` のエラーは Rust の型名を含み、そのまま応答に出る。
    /// `data_opt` と固定の文言を使う。認証そのものは `RequestGate` で強制する。
    ///
    /// # Examples
    ///
    /// ```
    /// use async_graphql::Value;
    /// use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_graphql::{GraphQlConfig, try_handle_graphql};
    /// use std::sync::Arc;
    ///
    /// /// 認証ゲートが入れる値（`JwtGate` なら `GateVerified`、`TenantGate` なら `TenantVerified`）。
    /// struct Principal(String);
    ///
    /// let query = Object::new("Query").field(Field::new(
    ///     "me",
    ///     TypeRef::named_nn(TypeRef::STRING),
    ///     |ctx| {
    ///         FieldFuture::new(async move {
    ///             let p = ctx.data_opt::<Arc<Principal>>().ok_or("unauthenticated")?;
    ///             Ok(Some(Value::from(p.0.as_str())))
    ///         })
    ///     },
    /// ));
    /// let schema = Schema::build(query.type_name(), None, None).register(query).finish().unwrap();
    /// let config = GraphQlConfig::with_request_data(schema, |extensions, request| {
    ///     match extensions.get_shared::<Principal>() {
    ///         Some(principal) => request.data(principal),
    ///         None => request,
    ///     }
    /// });
    ///
    /// let ParseOutcome::Complete { mut head, .. } =
    ///     parse_request_head(b"POST /graphql HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\r\n").unwrap() else { unreachable!() };
    /// // 実際の構成ではコアがゲートの値を移す。
    /// head.extensions_mut().insert(Principal("alice".into())).ok().unwrap();
    ///
    /// let runtime = tokio::runtime::Runtime::new().unwrap();
    /// let response = runtime
    ///     .block_on(try_handle_graphql(&head, br#"{"query":"{ me }"}"#, &config))
    ///     .unwrap();
    /// assert_eq!(response.body, br#"{"data":{"me":"alice"}}"#);
    /// ```
    pub fn with_request_data<E, F>(executor: E, attach: F) -> Self
    where
        E: Executor + Clone + Send + Sync + 'static,
        F: Fn(&RequestExtensions, async_graphql::Request) -> async_graphql::Request
            + Send
            + Sync
            + 'static,
    {
        GraphQlConfig {
            execute: Arc::new(move |extensions, request| {
                let request = attach(extensions, request);
                let executor = executor.clone();
                Box::pin(async move { executor.execute(request).await })
            }),
        }
    }
}

impl std::fmt::Debug for GraphQlConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphQlConfig").finish_non_exhaustive()
    }
}

/// HTTP body から受け取る GraphQL over HTTP POST リクエストの JSON 形状。
///
/// `GET /graphql`（GraphQL over HTTP の GET クエリ形式）は本タスクのスコープ
/// 外（`try_handle_graphql` の doc を参照）。
#[derive(Debug, Deserialize)]
struct GraphQlRequestBody {
    query: String,
    #[serde(default)]
    variables: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default, rename = "operationName")]
    operation_name: Option<String>,
}

/// パース失敗時の固定エラー応答 body（GraphQL エラー形式、
/// `{"errors":[{"message": "..."}]}`）。リクエスト由来の値を一切埋め込まない
/// （レスポンス分割・JSON インジェクション対策、`.claude/rules/security.md`）。
const INVALID_REQUEST_BODY: &str = "{\"errors\":[{\"message\":\"invalid request body\"}]}";

/// `Content-Type` が `application/json` でない要求への固定エラー応答 body。
/// 要求由来の値は埋め込まない。
const UNSUPPORTED_MEDIA_TYPE_BODY: &str = "{\"errors\":[{\"message\":\"unsupported media type\"}]}";

/// `Content-Type` 値のメディアタイプが `application/json` か（大文字小文字を
/// 区別せず、`;` 以降のパラメータは無視する）。前後は空白とタブ（OWS）だけ除く。
fn is_json_content_type(value: &str) -> bool {
    let media = value.split(';').next().unwrap_or("");
    media
        .trim_matches(|c| c == ' ' || c == '\t')
        .eq_ignore_ascii_case("application/json")
}

/// `Content-Type` ヘッダがちょうど 1 件で JSON か。欠落・重複は不可
/// （曖昧な要求を拒否し、解釈差を突かれないようにする）。
fn has_json_content_type(head: &RequestHead) -> bool {
    let mut it = head
        .headers()
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-type"));
    match (it.next(), it.next()) {
        (Some((_, v)), None) => is_json_content_type(v),
        _ => false,
    }
}

/// `POST /graphql` をパスインターセプトし、`config` に登録済みのスキーマで
/// GraphQL クエリを実行して結果 JSON を返す。
///
/// - メソッド・パスが対象外なら `None` を返す（呼び出し元は次のハンドラへ
///   フォールスルーする契約。`crates/plugin-webrtc-proxy::try_handle_rtc_offer`
///   と同型）
/// - `Content-Type` が `application/json`（パラメータ可・大文字小文字不問）の
///   ちょうど 1 件でなければ `415` + 固定 body `UNSUPPORTED_MEDIA_TYPE_BODY`
///   （ブラウザの単純リクエストによる CSRF を避ける）
/// - `variables` はオブジェクトか `null`・省略のみ許可し、他の型は `400`
/// - body を `{"query": String, "variables"?: Object, "operationName"?: String}`
///   としてパースする。JSON として不正、または `query` フィールドを欠く場合は
///   `400` + 固定 body `INVALID_REQUEST_BODY`（非公開定数）を返す（リクエスト
///   由来の値を一切エコーしない）
/// - パース成功後は `config` のスキーマで実行し、実行時エラー（GraphQL バリ
///   デーション・resolver エラー等）を含めて `200` + `application/json` で
///   返す（GraphQL over HTTP の慣行どおり、実行時エラーは応答 body の
///   `"errors"` フィールドで表現し、HTTP ステータスは変えない）
///
/// # Examples
///
/// ```
/// use async_graphql::Value;
/// use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
/// use fandhe_backend_plugin_graphql::{try_handle_graphql, GraphQlConfig};
///
/// let query = Object::new("Query").field(Field::new(
///     "hello",
///     TypeRef::named_nn(TypeRef::STRING),
///     |_ctx| FieldFuture::new(async move { Ok(Some(Value::from("world"))) }),
/// ));
/// let schema = Schema::build(query.type_name(), None, None)
///     .register(query)
///     .finish()
///     .unwrap();
///
/// let body = br#"{"query":"{ hello }"}"#;
/// let request = format!(
///     "POST /graphql HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
///     body.len()
/// );
/// let head = match parse_request_head(request.as_bytes()).unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
///
/// let config = GraphQlConfig::new(schema);
///
/// let runtime = tokio::runtime::Runtime::new().unwrap();
/// let response = runtime
///     .block_on(try_handle_graphql(&head, body, &config))
///     .expect("対象パスなので Some");
/// assert_eq!(response.status, 200);
/// assert_eq!(response.content_type, "application/json");
/// assert!(String::from_utf8(response.body).unwrap().contains("world"));
///
/// // Content-Type が無い要求は実行せず 415。
/// let raw = b"POST /graphql HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(raw).unwrap() else { unreachable!() };
/// let response = runtime.block_on(try_handle_graphql(&head, body, &config)).unwrap();
/// assert_eq!(response.status, 415);
/// ```
pub async fn try_handle_graphql(
    head: &RequestHead,
    body: &[u8],
    config: &GraphQlConfig,
) -> Option<self::Response> {
    if head.method() != "POST" || head.target() != GRAPHQL_PATH {
        return None;
    }

    if !has_json_content_type(head) {
        return Some(Response::json(
            415,
            UNSUPPORTED_MEDIA_TYPE_BODY.as_bytes().to_vec(),
        ));
    }

    let parsed: GraphQlRequestBody = match serde_json::from_slice(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return Some(Response::json(
                400,
                INVALID_REQUEST_BODY.as_bytes().to_vec(),
            ));
        }
    };

    let mut request = async_graphql::Request::new(parsed.query);
    if let Some(variables) = parsed.variables {
        request = request.variables(Variables::from_json(serde_json::Value::Object(variables)));
    }
    if let Some(operation_name) = parsed.operation_name {
        request = request.operation_name(operation_name);
    }

    let result = (config.execute)(head.extensions(), request).await;
    // `serde_json` の直列化に一貫して委ねる（手組み JSON を書かない、
    // `.claude/rules/security.md` A03 インジェクション対策）。
    let serialized =
        serde_json::to_vec(&result).unwrap_or_else(|_| INVALID_REQUEST_BODY.as_bytes().to_vec());
    Some(Response::json(200, serialized))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_graphql::Value;
    use async_graphql::dynamic::{Field, FieldFuture, InputValue, Object, Schema, TypeRef};
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    /// `hello`（引数なし）・`echo(value: String)` を持つ最小デモスキーマ。
    ///
    /// `async_graphql::dynamic`（実行時スキーマ構築 API、`Schema::build`）で
    /// 組み立てる。`#[Object]` 派生マクロは使わない（`crates/core/tests/
    /// plugin_graphql_boundary.rs` と同型のパターン。マクロが生成コードへ
    /// 無条件付与する `#[allow(clippy::all, ...)]` は workspace の forbid
    /// lint（`docs/design/unsafe-deny-lints.md` 第 1 層）と衝突するため、
    /// 本クレートは動的スキーマ API のみをテストで使い、workspace の forbid
    /// lint をそのまま継承する。本クレート自身の Cargo.toml も参照）。
    fn demo_config() -> GraphQlConfig {
        let query = Object::new("Query")
            .field(Field::new(
                "hello",
                TypeRef::named_nn(TypeRef::STRING),
                |_ctx| FieldFuture::new(async move { Ok(Some(Value::from("world"))) }),
            ))
            .field(
                Field::new("echo", TypeRef::named_nn(TypeRef::STRING), |ctx| {
                    FieldFuture::new(async move {
                        let value = ctx.args.try_get("value")?.string()?.to_owned();
                        Ok(Some(Value::from(value)))
                    })
                })
                .argument(InputValue::new("value", TypeRef::named_nn(TypeRef::STRING))),
            );

        let schema = Schema::build(query.type_name(), None, None)
            .register(query)
            .finish()
            .expect("デモスキーマの構築は静的に妥当なので必ず成功する");
        GraphQlConfig::new(schema)
    }

    fn head(raw: &[u8]) -> RequestHead {
        match parse_request_head(raw).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!(),
        }
    }

    fn post_request(body: &[u8]) -> Vec<u8> {
        let mut buf = format!(
            "POST /graphql HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        buf.extend_from_slice(body);
        buf
    }

    #[tokio::test]
    async fn executes_query_and_returns_result() {
        let body = br#"{"query":"{ hello }"}"#;
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config)
            .await
            .expect("対象パスなので Some");
        assert_eq!(response.status, 200);
        assert_eq!(response.content_type, "application/json");
        let json: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(json["data"]["hello"], "world");
    }

    #[tokio::test]
    async fn variables_are_applied() {
        let body = br#"{"query":"query($v: String!) { echo(value: $v) }","variables":{"v":"hi"}}"#;
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(json["data"]["echo"], "hi");
    }

    #[tokio::test]
    async fn operation_name_selects_named_operation() {
        let body = br#"{
            "query": "query A { hello } query B { echo(value: \"b\") }",
            "operationName": "B"
        }"#;
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(json["data"]["echo"], "b");
    }

    /// フックは本文の解析に成功した対象要求でだけ、要求の拡張領域を受け取って 1 回呼ばれる。
    #[tokio::test]
    async fn attach_hook_runs_once_per_executed_request() {
        use std::sync::Mutex;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let query =
            Object::new("Query").field(Field::new("n", TypeRef::named(TypeRef::INT), |ctx| {
                FieldFuture::new(async move { Ok(ctx.data_opt::<u32>().map(|n| Value::from(*n))) })
            }));
        let schema = Schema::build(query.type_name(), None, None)
            .register(query)
            .finish()
            .unwrap();
        let config = GraphQlConfig::with_request_data(schema, move |ext, request| {
            let n = ext.get::<u32>().copied();
            log.lock().unwrap().push(n);
            match n {
                Some(n) => request.data(n),
                None => request,
            }
        });
        let raw = post_request(b"");
        for (n, want) in [
            (Some(7), &br#"{"data":{"n":7}}"#[..]),
            (None, br#"{"data":{"n":null}}"#),
            (Some(8), br#"{"data":{"n":8}}"#),
        ] {
            let mut h = head(&raw);
            if let Some(n) = n {
                h.extensions_mut().insert::<u32>(n).unwrap();
            }
            let r = try_handle_graphql(&h, br#"{"query":"{ n }"}"#, &config)
                .await
                .unwrap();
            assert_eq!(r, Response::json(200, want.to_vec()));
            // 解析に失敗した要求ではフックを呼ばず、固定の 400 を返す。
            let r = try_handle_graphql(&h, b"broken", &config).await.unwrap();
            assert_eq!(r, Response::json(400, INVALID_REQUEST_BODY.into()));
            let r = try_handle_graphql(&h, br#"{"query":"{ n }","variables":[]}"#, &config)
                .await
                .unwrap();
            assert_eq!(r, Response::json(400, INVALID_REQUEST_BODY.into()));
            let bare = head(&raw_with_ct(&[]));
            let r = try_handle_graphql(&bare, br#"{"query":"{ n }"}"#, &config)
                .await
                .unwrap();
            assert_eq!(r, Response::json(415, UNSUPPORTED_MEDIA_TYPE_BODY.into()));
        }
        assert_eq!(*seen.lock().unwrap(), [Some(7), None, Some(8)]);
    }

    fn raw_with_ct(ct: &[&str]) -> Vec<u8> {
        let mut s = String::from("POST /graphql HTTP/1.1\r\nHost: h\r\n");
        for v in ct {
            s.push_str(&format!("Content-Type:{v}\r\n"));
        }
        s.push_str("\r\n");
        s.into_bytes()
    }

    #[tokio::test]
    async fn content_type_json_variants_are_accepted() {
        let config = demo_config();
        for v in [
            "application/json",
            " Application/JSON",
            " application/json; charset=utf-8",
            "\tapplication/json ;charset=UTF-8",
        ] {
            let raw = raw_with_ct(&[v]);
            let r = try_handle_graphql(&head(&raw), br#"{"query":"{ hello }"}"#, &config)
                .await
                .unwrap();
            assert_eq!(r.status, 200, "{v}");
            assert_eq!(r.content_type, "application/json", "{v}");
            assert_eq!(r.body, br#"{"data":{"hello":"world"}}"#, "{v}");
        }
    }

    #[tokio::test]
    async fn non_json_content_type_is_415() {
        let config = demo_config();
        let cases: Vec<Vec<&str>> = vec![
            vec![],
            vec![""],
            vec![" text/plain"],
            vec![" application/x-www-form-urlencoded"],
            vec![" application/graphql-response+json"],
            vec![" application/jsonx"],
            vec![" application/json-patch+json"],
            vec![" application/json, text/plain"],
            vec![" application/json", " application/json"],
            vec![" application/json", " text/plain"],
        ];
        for ct in cases {
            let raw = raw_with_ct(&ct);
            let r = try_handle_graphql(&head(&raw), br#"{"query":"{ hello }"}"#, &config)
                .await
                .unwrap();
            assert_eq!(
                r,
                Response::json(415, UNSUPPORTED_MEDIA_TYPE_BODY.into()),
                "{ct:?}"
            );
        }
        assert!(!is_json_content_type("\u{a0}application/json"));
        assert!(!is_json_content_type("application/json\u{a0}"));
    }

    #[tokio::test]
    async fn non_object_variables_are_400() {
        let config = demo_config();
        let raw = post_request(b"");
        for v in ["[]", "\"x\"", "1", "true", "false"] {
            let body = format!(r#"{{"query":"{{ hello }}","variables":{v}}}"#);
            let r = try_handle_graphql(&head(&raw), body.as_bytes(), &config)
                .await
                .unwrap();
            assert_eq!(r, Response::json(400, INVALID_REQUEST_BODY.into()), "{v}");
        }
        for v in ["null", "{}"] {
            let body = format!(r#"{{"query":"{{ hello }}","variables":{v}}}"#);
            let r = try_handle_graphql(&head(&raw), body.as_bytes(), &config)
                .await
                .unwrap();
            assert_eq!(r.status, 200, "{v}");
            assert_eq!(r.content_type, "application/json", "{v}");
            assert_eq!(r.body, br#"{"data":{"hello":"world"}}"#, "{v}");
        }
    }

    #[tokio::test]
    async fn invalid_json_body_is_rejected() {
        let body = b"not json";
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config).await.unwrap();
        assert_eq!(response.status, 400);
        assert_eq!(response.content_type, "application/json");
        assert_eq!(response.body, INVALID_REQUEST_BODY.as_bytes());
    }

    #[tokio::test]
    async fn missing_query_field_is_rejected() {
        let body = br#"{"variables":{}}"#;
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config).await.unwrap();
        assert_eq!(response.status, 400);
        assert_eq!(response.body, INVALID_REQUEST_BODY.as_bytes());
    }

    #[tokio::test]
    async fn graphql_execution_error_is_reported_as_200_with_errors_field() {
        // 未知フィールドへのクエリは GraphQL バリデーションエラーとなり、
        // HTTP ステータスは変えず `errors` フィールドで表現する
        // （GraphQL over HTTP の慣行、本関数 doc を参照）。
        let body = br#"{"query":"{ unknownField }"}"#;
        let raw = post_request(body);
        let h = head(&raw);
        let config = demo_config();

        let response = try_handle_graphql(&h, body, &config).await.unwrap();
        assert_eq!(response.status, 200);
        let json: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert!(json["errors"].is_array());
        assert!(!json["errors"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn falls_through_on_unrelated_path() {
        let h = head(b"GET /health HTTP/1.1\r\nHost: h\r\n\r\n");
        let config = demo_config();
        assert!(try_handle_graphql(&h, b"", &config).await.is_none());
    }

    /// メソッドが合っていてもパスが違えば処理しない。本文は `/graphql` なら 200 になるものを使う。
    #[tokio::test]
    async fn falls_through_on_post_to_other_path() {
        let config = demo_config();
        let body = br#"{"query":"{ hello }"}"#;
        for target in ["/", "/health", "/graphql/", "/graphqlx"] {
            let raw = format!(
                "POST {target} HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let response = try_handle_graphql(&head(raw.as_bytes()), body, &config).await;
            assert!(response.is_none(), "{target}");
        }
    }

    #[tokio::test]
    async fn falls_through_on_wrong_method() {
        // GET /graphql（GraphQL over HTTP の GET クエリ形式）は本実装の
        // 対象外とする（TASK-5.1 スコープ外、crate doc を参照）。
        let h = head(b"GET /graphql HTTP/1.1\r\nHost: h\r\n\r\n");
        let config = demo_config();
        assert!(try_handle_graphql(&h, b"", &config).await.is_none());
    }
}

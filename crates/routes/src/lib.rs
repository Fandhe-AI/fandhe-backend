//! `fandhe-backend-routes`: fandhe-backend の最小ルータ。
//!
//! `crates/core`（`server`）の既定ハンドラとして、パーサ層が検証済みの
//! [`fandhe_backend_http::request::RequestHead`] から
//! [`fandhe_backend_http::response::Response`] を組み立てる [`Router`] を提供する。
//! ソケット I/O・接続ライフサイクル管理は呼び出し元（`crates/core`）の責務。
//!
//! # 依存方向
//!
//! workspace 全体の依存方向は次の一方向を維持する（`scripts/dep-direction-check.sh` が機械検証）:
//!
//! ```text
//! server → routes → http::*
//! ```
//!
//! 本クレートは中間層で、下位層 `fandhe-backend-http` にのみ依存し、`crates/plugin-*` の
//! 固有シンボルには依存しない（pay-for-what-you-use）。
//!
//! # マッチング方針
//!
//! [`Router::route`] は method・`target` の完全一致、[`Router::route_param`] は `{name}`
//! セグメントを含むパターンを登録する。静的パスの誤り（先頭 `/` なし・`{}`・`?`・`#`）は
//! [`Router::try_route`] が `Err` で、`route` が debug ビルドの標準エラー出力への警告で知らせる。[`Router::dispatch`] は次の優先順位で解決する:
//!
//! 1. 静的ルート（完全一致）。`path` → `method` のネスト `FxHashMap` を `&str` の借用キーで
//!    2 段照合し、リクエストごとの `String` 確保を避ける。
//! 2. 静的ルートが miss した場合のみ、パラメータルートを**登録順**に線形走査し、最初の一致へ委譲する。
//!    一致の判定は確保せず、パラメータの束縛は一致が決まった後に 1 回だけ行う。
//! 3. `HEAD` は、1・2 で明示登録の `HEAD` が無ければ、`GET` のルートを同じ順（静的 → パラメータ）で
//!    照合して委譲する（RFC 9110 9.3.2）。
//!    ストリーミングルート（[`Router::route_streaming_erased`]）も同じ表に入り、この順序は共有する。
//! 4. いずれにも一致しなければ [`Router::fallback`] / [`Router::fallback_with`] の共通ハンドラへ委譲する。
//!    未登録なら 404 / 405 + `Allow`（「フェイルクローズ」節・[`FallbackPolicy`]）。
//!
//! - `{name}`: 非空の 1 セグメントにのみ一致する。
//! - `{*name}`: 末尾セグメントに限り置け、残りの全セグメント（**1 個以上**、`/` を含む）を
//!   1 つの値として束縛する。中間への配置は登録時エラー（[`RoutePatternError::WildcardNotLast`]）。
//! - % デコード・末尾スラッシュ正規化は行わない。正規化の差異はアクセス制御バイパスの典型経路
//!   （OWASP A01）のため、パーサが渡したバイト列をそのまま比較する。`%2e%2e` はリテラルとして
//!   通過するので、デコード後の再検証は利用側の責務。
//! - パス走査対策として `.` / `..` のセグメントと `?` / `#` を含むセグメントには一致しない
//!   （404 側に倒す）。`{*name}` は吸収する全セグメントに同じ検査を適用する。
//! - 照合は [`fandhe_backend_http::request::RequestHead::path`]（最初の `?` より前）で行い、
//!   クエリは [`fandhe_backend_http::request::RequestHead::query`] で参照する。静的・パラメータ照合と
//!   405 の `Allow` 集約は同一の `path()` を使うので、経路間で結果が食い違わない。
//!   `?` / `#` の拒否は `path()` 分離後は通常到達しない多層防御。`?` を含む path で `route`
//!   登録したルートは到達不能（[`Router::route`] の doc 参照）。
//!
//! # フェイルクローズ
//!
//! 一致するルートが無ければ 404、target（またはパターン形状）は一致するが method が一致しなければ
//! 405 を返す。デフォルト許可の経路は無い。fallback 未登録ならこの挙動は不変で、登録済みでも
//! 既定ポリシー（[`FallbackPolicy::NotFoundOnly`]）は 405 を fallback へ流さず `Allow` の開示量を増やさない。
//!
//! # ルータ合成
//!
//! 独立に組んだ複数の [`Router`] を [`Router::merge`] で 1 つに合成できる。重複登録は黙って上書きせず
//! エラーで検出する（意図しないハンドラの差し替えを防ぐ、OWASP A01。衝突の種別は [`Router::merge`] の doc）。
//! fallback は接頭辞に限定されず合成後のルータ全体に適用されるため、最上位ルータで登録する。

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::{AllowedMethods, Response};
use rustc_hash::FxHashMap;

mod pattern;

pub use pattern::{ParamRoute, PathParams, RoutePatternError, Segment};

/// ハンドラ実行の戻り値となる boxed future（イシュー #315、
/// `docs/design/async-handler.md` 採用案 (c)「拡張点は同期のまま、ハンドラのみ
/// async 化」）。
///
/// 型消去に `async-trait` 等の外部依存を追加せず、std のみで表現する
/// （pay-for-what-you-use、`.claude/rules/pay-for-what-you-use.md`）。ライフタイム
/// パラメータを持たない（常に `'static`）契約とする: [`Router::route`] /
/// [`Router::route_param`] の同期アダプタは `head` / `body` を借用したまま
/// `Response` を同期的に組み立て、その結果を所有する `std::future::ready` で
/// 包むため借用を future に持ち越さない。[`Router::route_async`] /
/// [`Router::route_param_async`] は利用者に `Fut: 'static`（引数の借用を
/// 持ち越さない）契約を要求することで、同じく `'static` に揃える。
/// この設計により `dispatch` 自体は同期関数のまま「ルーティング解決は同期・
/// ハンドラ本体の実行のみ非同期」を保てる（HRTB 不要、`docs/design/
/// async-handler.md` 6 節の実装ノート）。
pub type HandlerFuture = Pin<Box<dyn Future<Output = Response> + Send>>;

/// 登録済みルートのハンドラ型。
///
/// [`fandhe_backend_http::request::RequestHead`] と body（生バイト列）を受け取り
/// [`HandlerFuture`] を返す boxed-future 契約（イシュー #315。旧契約は
/// `Response` を直接返す同期関数だったが、`route`/`route_param` 経由で登録
/// する同期ハンドラは内部で `std::future::ready` にラップされ後方互換を保つ、
/// 詳細は [`HandlerFuture`] の doc）。`crates/core::server::Handler::handle`
/// と同一シグネチャだが、依存方向（`routes` は `core` に依存できない）の制約上
/// trait は共有せず、本クレート独自の型として定義する。`Send + Sync` は複数
/// コネクションタスクから共有参照される前提（`crates/core` のコアループ）。
pub type RouteHandler = Box<dyn Fn(&RequestHead, &[u8]) -> HandlerFuture + Send + Sync>;

/// `{name}` パスパラメータを含むルート（[`Router::route_param`]）のハンドラ型。
///
/// [`RouteHandler`] に加えて [`PathParams`] を受け取る点のみが異なる。
/// パラメータを明示的な引数として渡すのは、コア側の 3 拡張点
/// （`Middleware` / `UpgradeHandler` / `RequestGate`）が拡張コンテキストを
/// 引数で明示的に受け取る流儀と揃えるため（`RequestHead` にルーティング概念を
/// 持ち込まない、`.claude/rules/coding-rust.md` のレイヤ責務分離）。
pub type ParamRouteHandler =
    Box<dyn Fn(&RequestHead, &PathParams<'_>, &[u8]) -> HandlerFuture + Send + Sync>;

/// ストリーミングルートのハンドラが返す、型消去済みの値。
///
/// 中身の型は上位層（`fandhe-backend-core`）が決める。routes は tokio 等に依存できないため
/// （依存方向 server → routes → http）、`StreamingResponse` を型として書けず `Any` で運ぶ。
/// 利用者は通常 `fandhe_backend_core::RouterStreamingExt` を使い、直接は扱わない。
///
/// # Examples
///
/// ```
/// use fandhe_backend_routes::StreamingPayload;
///
/// let payload: StreamingPayload = Box::new(7u8);
/// // 取り出す側は登録時と同じ型で `downcast` する。違う型なら `Err` が返る。
/// assert!(payload.downcast_ref::<String>().is_none());
/// assert_eq!(*payload.downcast::<u8>().unwrap(), 7);
/// ```
pub type StreamingPayload = Box<dyn std::any::Any + Send>;

/// ストリーミングルートの内部ハンドラ型。静的ルートには空の [`PathParams`] が渡る。
///
/// # Examples
///
/// ```
/// use fandhe_backend_routes::{PathParams, StreamingRouteHandler};
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// let handler: StreamingRouteHandler =
///     Box::new(|head, _params, _body| Box::new(head.path().to_owned()));
/// let ParseOutcome::Complete { head, .. } =
///     parse_request_head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
/// else {
///     unreachable!()
/// };
/// let payload = handler(&head, &PathParams::default(), &[]);
/// assert_eq!(*payload.downcast::<String>().unwrap(), "/events");
/// ```
pub type StreamingRouteHandler =
    Box<dyn Fn(&RequestHead, &PathParams<'_>, &[u8]) -> StreamingPayload + Send + Sync>;

/// [`Router::dispatch_with_streaming`] の結果。ルートの解決は 1 回で、どちらか一方だけが返る。
///
/// 後から種類を足しても互換を保てるよう `#[non_exhaustive]` にしている（外のクレートで `match` するときは
/// `_` の腕が要る）。
///
/// ```
/// use fandhe_backend_routes::{RouteDispatch, Router};
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// let router = Router::new();
/// let ParseOutcome::Complete { head, .. } =
///     parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
/// else {
///     unreachable!()
/// };
/// let streaming = match router.dispatch_with_streaming(&head, &[]) {
///     RouteDispatch::Buffered(_) => false,
///     RouteDispatch::Streaming(_) => true,
///     // 外のクレートでは、後から足された種類のための腕が要る。
///     _ => false,
/// };
/// assert!(!streaming);
/// ```
#[non_exhaustive]
pub enum RouteDispatch {
    /// 通常のルート・404・405・fallback などの応答（[`Router::dispatch`] と同じ）。
    Buffered(HandlerFuture),
    /// ストリーミングルートのハンドラが返した型消去済みの値。
    Streaming(StreamingPayload),
}

/// 静的ルート 1 件のハンドラ。通常とストリーミングが同じ表に入るので、
/// 優先順位・405 の `Allow`・`merge` の重複検出は両者で同じ規則になる。
pub(crate) enum StaticRoute {
    Buffered(RouteHandler),
    Streaming(StreamingRouteHandler),
}

/// パラメータ付きルート 1 件のハンドラ（[`StaticRoute`] と同じ理由で enum）。
pub(crate) enum ParamHandler {
    Buffered(ParamRouteHandler),
    Streaming(StreamingRouteHandler),
}

/// `find_route` の解決結果。
enum Matched<'r> {
    Static(&'r StaticRoute),
    Param(&'r ParamRoute),
}

/// OPTIONS プリフライトのフォールバックハンドラ型（[`Router::options_fallback`]、
/// イシュー #304）。
///
/// 対象パスに登録済みの method 一覧（`AllowedMethods` 構築時 tchar 検証済み）と
/// body を受け取り、応答を組み立てる。CORS プラグイン（後続イシュー）が
/// `Access-Control-Allow-Methods` 等の CORS ヘッダを含む応答を組み立てる委譲先
/// として使う想定だが、本クレートは CORS ヘッダの意味論を一切知らない
/// （関心の分離、`.claude/rules/coding-rust.md` の拡張点方針）。
pub type OptionsFallbackHandler =
    Box<dyn Fn(&RequestHead, &AllowedMethods, &[u8]) -> Response + Send + Sync>;

/// [`Router::fallback_with`] が 405（メソッド不一致）を fallback ハンドラへ流すかを
/// 選択するポリシー（イシュー #316）。
///
/// 既定は [`FallbackPolicy::NotFoundOnly`]（`Default` 実装）。405 を fallback に
/// 委譲するのは [`FallbackPolicy::IncludeMethodNotAllowed`] を明示指定した場合のみで、
/// 既定は情報量の少ない安全側（`Allow` ヘッダで登録済み method を開示する 405 を
/// 維持する側）に倒す（`.claude/rules/security.md` A04 フェイルクローズ方針）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FallbackPolicy {
    /// 404（未登録パス）のみ fallback へ委譲する。メソッド不一致（従来 405）は
    /// 引き続き `405 + Allow` を返す（既定）。
    #[default]
    NotFoundOnly,
    /// 404 に加え、メソッド不一致（従来 405）も fallback へ委譲する。この場合
    /// `Allow` ヘッダは付与されない（method 開示の有無がハンドラ側の責務に移る）。
    IncludeMethodNotAllowed,
}

/// [`Router::merge`] が検出する合成時の衝突（イシュー #722）。
///
/// いずれのバリアントも「self（`merge` を呼ぶ側）と other（引数側）の間で
/// 同じ URL・method 集合を奪い合う登録が両方に存在する」ことを表す
/// （同一 `Router` 内での既存の後勝ち・先勝ち意味論は変えない、モジュール doc
/// 「ルータ合成」節参照）。`method`/`path`/`pattern` は開発者が起動時に登録した
/// 値であり、リクエスト由来ではないためログ出力してもインジェクション・情報
/// 漏洩の懸念は小さい（`.claude/rules/security.md`）。将来のバリアント追加に
/// 備え `#[non_exhaustive]` を付ける。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouterMergeError {
    /// 静的ルート（[`Router::route`] / [`Router::route_async`]）の
    /// `(method, path)` が self と other の両方に登録されていた。
    DuplicateRoute {
        /// 衝突した method（大文字小文字はそのまま、登録時の表記）。
        method: String,
        /// 衝突した path。
        path: String,
    },
    /// パラメータルート（[`Router::route_param`] / [`Router::route_param_async`]）が
    /// method 一致・セグメント形状等価（`pattern::segments_equivalent`）で
    /// self と other の両方に登録されていた。
    DuplicateParamRoute {
        /// 衝突した method。
        method: String,
        /// 衝突したパターンの復元表記（`{name}` / `{*name}` 形式、
        /// `pattern::render_segments` で再構成。self 側の表記を採用する）。
        pattern: String,
    },
    /// [`Router::fallback`] / [`Router::fallback_with`] が self と other の
    /// 両方に登録されていた。
    ConflictingFallback,
    /// [`Router::options_fallback`] が self と other の両方に登録されていた。
    ConflictingOptionsFallback,
}

impl fmt::Display for RouterMergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateRoute { method, path } => write!(
                f,
                "合成対象の両方の Router に同じ静的ルートが登録されています: {method} {path}"
            ),
            Self::DuplicateParamRoute { method, pattern } => write!(
                f,
                "合成対象の両方の Router に同じ形状のパラメータルートが登録されています: {method} {pattern}"
            ),
            Self::ConflictingFallback => write!(
                f,
                "合成対象の両方の Router に fallback ハンドラが登録されています"
            ),
            Self::ConflictingOptionsFallback => write!(
                f,
                "合成対象の両方の Router に options_fallback ハンドラが登録されています"
            ),
        }
    }
}

impl Error for RouterMergeError {}

/// [`Router::try_route`] / [`Router::try_route_async`] が拒否する静的パスの誤り。
///
/// 静的ルートは `dispatch` が `RequestHead::path()` と完全一致で照合するため、
/// ここで挙げる path は登録しても意図した要求に到達しないか、`route_param` を使うべき
/// 記述になっている。`Result` で受け取りたい場合に使う。
///
/// ```
/// use fandhe_backend_routes::{Router, RoutePathError};
///
/// let res = Router::new().try_route("GET", "/users/{id}", |_h, _b| {
///     fandhe_backend_http::response::Response::empty(200)
/// });
/// assert!(matches!(res, Err(RoutePathError::PatternSyntax)));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RoutePathError {
    /// path が空、または `/` で始まっていない（asterisk-form の `*` を除く）。
    MissingLeadingSlash,
    /// path に `{` または `}` が含まれる。パスパラメータは `route_param` で登録する。
    PatternSyntax,
    /// path に `?` または `#` が含まれる。`dispatch` はクエリより前の path で照合するため
    /// 到達できない。
    QueryOrFragment,
}

impl fmt::Display for RoutePathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingLeadingSlash => write!(f, "パスは '/' で始まる必要があります"),
            Self::PatternSyntax => write!(
                f,
                "パスに '{{' または '}}' を含められません（パスパラメータは route_param を使ってください）"
            ),
            Self::QueryOrFragment => write!(
                f,
                "パスに '?' または '#' を含められません（クエリ・フラグメントは照合対象外のため到達できません）"
            ),
        }
    }
}

impl Error for RoutePathError {}

/// 静的ルートの `path` が登録可能かを検査する（照合の意味は変えない）。
///
/// 先頭 `/` の後の空セグメント（`/a//b`・末尾 `/`）は到達可能な完全一致なので許可する。
fn validate_static_path(path: &str) -> Result<(), RoutePathError> {
    if path != "*" && !path.starts_with('/') {
        return Err(RoutePathError::MissingLeadingSlash);
    }
    if path.contains(['{', '}']) {
        return Err(RoutePathError::PatternSyntax);
    }
    if path.contains(['?', '#']) {
        return Err(RoutePathError::QueryOrFragment);
    }
    Ok(())
}

/// method + `target` の完全一致、および `{name}` パスパラメータ（TASK-176、#176）
/// でハンドラを解決する最小ルータ。
///
/// 登録は起動時のみを想定し、実行時にルートを追加・削除する API は持たない
/// （同期プリミティブ不要・[`Router::dispatch`] は登録数に対して予測可能な
/// コストで応答するため、リクエスト毎の挙動がリソース枯渇 DoS の攻撃対象に
/// なりにくい、`.claude/rules/security.md`）。
///
/// `crates/core::server::Server::handler` にそのまま登録して使う想定
/// （`crates/core/examples/minimal.rs` 参照）。
///
/// `RequestHead` は非公開フィールド（`headers`）を持ち構造体リテラルで直接
/// 組み立てられないため、doc test では `fandhe_backend_http::request::parse_request_head`
/// で生バイト列から生成する（`crates/core` のコアループが実運用で受け取る
/// 経路と同一）。
///
/// ```
/// use fandhe_backend_routes::Router;
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
///
/// let router = Router::new().route("GET", "/", |_head, _body| {
///     fandhe_backend_http::response::Response::new(200, b"ok".to_vec())
/// });
///
/// let head = match parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
///     ParseOutcome::Complete { head, .. } => head,
///     ParseOutcome::Incomplete => unreachable!(),
/// };
/// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
///     .block_on(router.dispatch(&head, &[]));
/// assert_eq!(res.status, 200);
/// ```
#[derive(Default)]
pub struct Router {
    // 静的ルートテーブル。外側キー = path（target）、内側キー = method のネスト map とし、
    // `dispatch` は `self.routes.get(head.path()).and_then(|m| m.get(head.method()))` の
    // 2 段 `&str` 借用照合でハンドラへ到達する（`Box<str>: Borrow<str>` で `String` を確保しない）。
    // method は登録時の大文字小文字を保持する（RFC 9110 上 method token は大小を区別するため、
    // 独自の正規化を持ち込まない）。外側を path にしたのは、405 判定時の `Allow` 集約が
    // `self.routes.get(head.path())` の 1 回参照で「そのパスの登録済み全 method」を得られ、
    // 全キーの線形走査を要さないため（`dispatch` 手順 3 参照）。
    //
    // ハッシャは既定の SipHash 1-3 ではなく `rustc-hash`（FxHash）を使う。
    // FxHash は衝突攻撃耐性を持たないが、本 map のキー（method・path）は
    // **起動時に開発者が登録する固定・小規模な集合**であり、リクエスト
    // （攻撃者が制御しうる method/path）は照合側（`&str` の参照）にしか現れない。
    // 攻撃者はキー挿入を制御できないため、ハッシュ衝突を意図的に発生させて
    // lookup を線形化する HashDoS は成立しない（`.claude/rules/security.md`
    // A05 観点。実行時にユーザー入力由来のキーを挿入する map へ本パターンを
    // 転用しないこと）。
    routes: FxHashMap<Box<str>, FxHashMap<Box<str>, StaticRoute>>,
    // `{name}` セグメントを含むパターンルート（TASK-176、#176）。登録順を保持する
    // 必要があるため（miss 時に登録順で線形走査し最初の一致を採用する意味論）
    // `HashMap` ではなく `Vec` で保持する。静的 `routes` の完全一致が常に優先され、
    // ここへは静的ルートが miss したときのみ到達する。
    param_routes: Vec<ParamRoute>,
    // OPTIONS プリフライトの opt-in フォールバックフック（イシュー #304）。
    // 未登録（`None`）なら追加コストは `dispatch` 内の `Option` 参照 1 回のみで、
    // 既定動作（405 + `Allow`）を完全に維持する（後方互換、pay-for-what-you-use）。
    options_fallback: Option<OptionsFallbackHandler>,
    // 静的・パラメータいずれのルートにも一致しなかった場合の共通フォールバック
    // （イシュー #316）。未登録（`None`）なら `dispatch` の追加コストは `Option`
    // 参照 1 回のみで、既定動作（404 / 405 + `Allow`）を完全に維持する
    // （後方互換、pay-for-what-you-use）。ポリシーは `FallbackPolicy` で 405 を
    // fallback に流すか個別に選択できる。
    fallback: Option<(FallbackPolicy, RouteHandler)>,
    // ストリーミングルートが 1 件でも残っているか（通常ルートで上書きしたら数え直す）。偽なら
    // `dispatch_streaming` は照合せず即 `None` を返し、ストリーミングを使わない `Router` に
    // 追加コストを払わせない。
    has_streaming: bool,
    // `find_route` を呼んだ回数（解決が 1 要求 1 回であることを単体テストで確かめる）。
    #[cfg(test)]
    resolve_count: std::sync::atomic::AtomicUsize,
}

impl Router {
    /// 空のルータを作る。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new();
    /// let head = match parse_request_head(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 404);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            routes: FxHashMap::default(),
            param_routes: Vec::new(),
            options_fallback: None,
            fallback: None,
            has_streaming: false,
            #[cfg(test)]
            resolve_count: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// `method` + `path` に完全一致するリクエストを `handler` へ委譲するよう登録する。
    ///
    /// 同一 `(method, path)` を複数回登録した場合は最後の登録が有効になる
    /// （`HashMap` の上書き挙動をそのまま踏襲する。起動時構築のみを想定するため
    /// 警告ログ等は出さない）。
    ///
    /// `path` は `/` で始まり、`{` `}` `?` `#` を含まないこと。`dispatch` はリクエスト
    /// 側の `target` を常に [`fandhe_backend_http::request::RequestHead::path`]
    /// （最初の `?` より前）に分離してから照合するため、`?` を含めて登録したルートは
    /// 到達不能になる（イシュー #258）。パスパラメータは [`Router::route_param`] を使う。
    ///
    /// # debug ビルドの警告
    ///
    /// debug ビルドのみ、上記に反する `path`（[`RoutePathError`]）を標準エラー出力へ警告する
    /// （panic しない）。警告後も `path` をリテラルとして登録する。release ビルドは
    /// 検査も警告もしない。`Result` で受け取るには [`Router::try_route`] を使う。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new().route("GET", "/health", |_head, _body| {
    ///     fandhe_backend_http::response::Response::new(200, b"ok".to_vec())
    /// });
    ///
    /// let head = match parse_request_head(b"GET /health HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 200);
    /// ```
    #[must_use]
    pub fn route(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Self {
        let path = path.into();
        Self::debug_assert_valid_path(&path);
        self.insert_static(method.into(), path, Self::adapt_sync(handler))
    }

    /// [`Router::route`] の検査付き版。`path` が [`RoutePathError`] に該当すれば登録せず
    /// `Err` を返す（method は検査しない）。release / debug を問わず同じ結果になる。
    ///
    /// ```
    /// use fandhe_backend_routes::{Router, RoutePathError};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let ok = Router::new().try_route("GET", "/health", |_h, _b| Response::empty(200));
    /// assert!(ok.is_ok());
    ///
    /// let err = Router::new().try_route("GET", "health", |_h, _b| Response::empty(200));
    /// assert!(matches!(err, Err(RoutePathError::MissingLeadingSlash)));
    /// ```
    pub fn try_route(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: impl Fn(&RequestHead, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Result<Self, RoutePathError> {
        let path = path.into();
        validate_static_path(&path)?;
        Ok(self.insert_static(method.into(), path, Self::adapt_sync(handler)))
    }

    /// 同期ハンドラを [`RouteHandler`]（boxed-future 契約）へ適合させるアダプタ
    /// （イシュー #315）。結果の `Response`（所有値）だけを `std::future::ready` で包むため、
    /// 返す future は借用を持ち越さない（`'static`）。
    fn adapt_sync(
        handler: impl Fn(&RequestHead, &[u8]) -> Response + Send + Sync + 'static,
    ) -> RouteHandler {
        Box::new(move |head: &RequestHead, body: &[u8]| -> HandlerFuture {
            Box::pin(std::future::ready(handler(head, body)))
        })
    }

    /// debug ビルドのみ、静的 `path` の誤りを標準エラー出力へ警告する（release は何もしない）。
    /// ライブラリ境界で panic しない（登録自体は呼び出し側で続行する）。
    fn debug_assert_valid_path(path: &str) {
        if cfg!(debug_assertions)
            && let Err(e) = validate_static_path(path)
        {
            use std::io::Write as _;
            // eprintln! は書き込み失敗で panic するため、結果を捨てて登録を続行する。
            let _ = writeln!(
                std::io::stderr(),
                "[警告] Router::route / route_async に不正な path {path:?} が渡されました: {e}（Result で受け取るには try_route を使ってください）"
            );
        }
    }

    /// 検査済みの静的ルートを登録する。
    ///
    /// ネスト map（イシュー #583）: 外側 path の entry を用意してから内側 method へ insert する。
    /// 同一 (method, path) の再登録は内側 `insert` の上書きで「後勝ち」を維持する。
    fn insert_static(self, method: String, path: String, handler: RouteHandler) -> Self {
        self.insert_static_route(method, path, StaticRoute::Buffered(handler))
    }

    fn insert_static_route(mut self, method: String, path: String, route: StaticRoute) -> Self {
        let replaced = self
            .routes
            .entry(path.into_boxed_str())
            .or_default()
            .insert(method.into_boxed_str(), route);
        // 後勝ちでストリーミングルートを置き換えたときだけ数え直す（通常ルートで上書きして
        // ストリーミングが無くなったら、`dispatch_streaming` の照合を止める）。
        if matches!(replaced, Some(StaticRoute::Streaming(_))) {
            self.has_streaming = self.contains_streaming();
        }
        self
    }

    /// ストリーミングルートが静的・パラメータのどちらかに 1 件でも残っているか。
    fn contains_streaming(&self) -> bool {
        self.routes
            .values()
            .flat_map(|methods| methods.values())
            .any(|route| matches!(route, StaticRoute::Streaming(_)))
            || self
                .param_routes
                .iter()
                .any(|route| matches!(route.handler, ParamHandler::Streaming(_)))
    }

    /// `method` + `path` に完全一致するリクエストを async ハンドラ `handler` へ
    /// 委譲するよう登録する（イシュー #315、`docs/design/async-handler.md`）。
    ///
    /// [`Router::route`] の非同期版。`handler` は `Future` を返す関数で、
    /// `sqlx` 等の非同期 I/O をハンドラ本体で直接 `.await` できる。
    /// `Fut: 'static` 契約のため、ハンドラは `head` / `body` から必要な値を
    /// 同期部で `clone` してから `async move` ブロックへ渡す設計にすること
    /// （引数の借用をそのまま future へ持ち越せない。axum/warp と同系の
    /// トレードオフ、詳細は `docs/design/async-handler.md` 6 節）。
    ///
    /// # debug ビルドの警告
    ///
    /// [`Router::route`] と同じく、debug ビルドのみ不正な `path` を標準エラー出力へ警告する
    /// （panic しない）。`Result` で受け取るには [`Router::try_route_async`] を使う。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let router = Router::new().route_async("GET", "/slow", |_head, _body| async {
    ///     // 実利用では tokio::time::sleep や DB クエリ等の非同期 I/O をここで await する。
    ///     Response::new(200, b"ok".to_vec())
    /// });
    ///
    /// let head = match parse_request_head(b"GET /slow HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// // doc test は crate の dev-dependencies（tokio、イシュー #315）を利用できる。
    /// // 実運用では `crates/core` のコアループが同じ future を `.await` する。
    /// let res = tokio::runtime::Builder::new_current_thread()
    ///     .build()
    ///     .unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 200);
    /// ```
    #[must_use]
    pub fn route_async<F, Fut>(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: F,
    ) -> Self
    where
        F: Fn(&RequestHead, &[u8]) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let path = path.into();
        Self::debug_assert_valid_path(&path);
        self.insert_static(method.into(), path, Self::adapt_async(handler))
    }

    /// [`Router::route_async`] の検査付き版。挙動は [`Router::try_route`] と同じ。
    ///
    /// ```
    /// use fandhe_backend_routes::{Router, RoutePathError};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let ok = Router::new()
    ///     .try_route_async("GET", "/slow", |_h, _b| async { Response::empty(200) });
    /// assert!(ok.is_ok());
    ///
    /// let err = Router::new()
    ///     .try_route_async("GET", "/a?b", |_h, _b| async { Response::empty(200) });
    /// assert!(matches!(err, Err(RoutePathError::QueryOrFragment)));
    /// ```
    pub fn try_route_async<F, Fut>(
        self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: F,
    ) -> Result<Self, RoutePathError>
    where
        F: Fn(&RequestHead, &[u8]) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let path = path.into();
        validate_static_path(&path)?;
        Ok(self.insert_static(method.into(), path, Self::adapt_async(handler)))
    }

    /// async ハンドラを [`RouteHandler`] へ適合させるアダプタ。
    fn adapt_async<F, Fut>(handler: F) -> RouteHandler
    where
        F: Fn(&RequestHead, &[u8]) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        Box::new(move |head: &RequestHead, body: &[u8]| -> HandlerFuture {
            Box::pin(handler(head, body))
        })
    }

    /// `method` + `pattern`（`{name}` セグメント・末尾 `{*name}` ワイルドカードを含む）に
    /// 一致するリクエストを `handler` へ委譲するよう登録する。
    ///
    /// - 前提: `pattern` は先頭 `/` で始まり、各セグメントが「リテラル」・「`{name}` 全体一致」・
    ///   最終セグメントに限り `{*name}` のいずれか（`a{b}` のような混在セグメントは不可）。
    /// - エラー: `{name}` / `{*name}` を 1 つも含まなければ [`RoutePatternError::NoParamSegment`]
    ///   （完全一致は [`Router::route`] を使う）。`{*name}` が最終以外なら
    ///   [`RoutePatternError::WildcardNotLast`]。panic はライブラリ境界を越えさせず `Result` で
    ///   伝播するので、ビルダーチェーンは `?` で継続できる。
    ///
    /// 優先順位・入力検証（パス走査対策等）はモジュール doc「マッチング方針」節を参照。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new()
    ///     .route_param("GET", "/hello/{name}", |_head, params, _body| {
    ///         let name = params.get("name").unwrap_or("world");
    ///         fandhe_backend_http::response::Response::new(200, format!("hello, {name}").into_bytes())
    ///     })
    ///     .unwrap();
    ///
    /// let head = match parse_request_head(b"GET /hello/alice HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 200);
    /// assert_eq!(res.body, b"hello, alice".to_vec());
    /// ```
    ///
    /// 末尾ワイルドカード（`{*path}`）で `/` を含む複数セグメントを 1 つの値として
    /// 束縛する例:
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new()
    ///     .route_param("GET", "/static/{*path}", |_head, params, _body| {
    ///         let path = params.get("path").unwrap_or("");
    ///         fandhe_backend_http::response::Response::new(200, path.as_bytes().to_vec())
    ///     })
    ///     .unwrap();
    ///
    /// let head = match parse_request_head(b"GET /static/css/app.css HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 200);
    /// assert_eq!(res.body, b"css/app.css".to_vec());
    /// ```
    pub fn route_param(
        mut self,
        method: impl Into<String>,
        pattern: impl Into<String>,
        handler: impl Fn(&RequestHead, &PathParams<'_>, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Result<Self, RoutePatternError> {
        let segments = pattern::parse_pattern(&pattern.into())?;
        // [`Router::route`] と同じ同期→boxed-future アダプタ（イシュー #315）。
        let adapted =
            move |head: &RequestHead, params: &PathParams<'_>, body: &[u8]| -> HandlerFuture {
                Box::pin(std::future::ready(handler(head, params, body)))
            };
        self.param_routes.push(ParamRoute {
            method: method.into(),
            segments,
            handler: ParamHandler::Buffered(Box::new(adapted)),
        });
        Ok(self)
    }

    /// `method` + `pattern`（`{name}` セグメントを含む）に一致するリクエストを
    /// async ハンドラ `handler` へ委譲するよう登録する（イシュー #315）。
    ///
    /// [`Router::route_param`] の非同期版。`Fut: 'static` 契約は
    /// [`Router::route_async`] と同じ（借用を持ち越さず、必要な値は同期部で
    /// `clone` してから `async move` へ渡す）。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let router = Router::new()
    ///     .route_param_async("GET", "/hello/{name}", |_head, params, _body| {
    ///         let name = params.get("name").unwrap_or("world").to_string();
    ///         async move { Response::new(200, format!("hello, {name}").into_bytes()) }
    ///     })
    ///     .unwrap();
    ///
    /// let head = match parse_request_head(b"GET /hello/alice HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread()
    ///     .build()
    ///     .unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.body, b"hello, alice".to_vec());
    /// ```
    pub fn route_param_async<F, Fut>(
        mut self,
        method: impl Into<String>,
        pattern: impl Into<String>,
        handler: F,
    ) -> Result<Self, RoutePatternError>
    where
        F: Fn(&RequestHead, &PathParams<'_>, &[u8]) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let segments = pattern::parse_pattern(&pattern.into())?;
        let adapted = move |head: &RequestHead,
                            params: &PathParams<'_>,
                            body: &[u8]|
              -> HandlerFuture { Box::pin(handler(head, params, body)) };
        self.param_routes.push(ParamRoute {
            method: method.into(),
            segments,
            handler: ParamHandler::Buffered(Box::new(adapted)),
        });
        Ok(self)
    }

    /// ストリーミング応答のルートを型消去したまま登録する低水準 API。
    ///
    /// 通常は `fandhe_backend_core::RouterStreamingExt::route_streaming` を使う（`StreamingResponse` を
    /// 型安全に返せる）。本メソッドは core が `Box<StreamingResponse>` を [`StreamingPayload`] として
    /// 渡すための入口で、他の型を登録しても core の `handle_streaming` は `None` を返し、
    /// 通常の `dispatch` が 500 にする（fail-closed）。core は要求ごとに診断
    /// `DiagnosticEvent::StreamingPayloadMismatch` を報告する。
    ///
    /// 通常のルートと同じ表に入るので、優先順位・405 の `Allow`・`HEAD` の `GET` 委譲・`merge` の
    /// 重複検出・再登録の後勝ちは [`Router::route`] と同じ。debug ビルドの path 警告も同じ。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new()
    ///     .route_streaming_erased("GET", "/events", Box::new(|_h, _p, _b| Box::new(42u32)));
    /// let head = match parse_request_head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let payload = router.dispatch_streaming(&head, &[]).unwrap();
    /// assert_eq!(*payload.downcast::<u32>().unwrap(), 42);
    /// ```
    #[must_use]
    pub fn route_streaming_erased(
        mut self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: StreamingRouteHandler,
    ) -> Self {
        let path = path.into();
        Self::debug_assert_valid_path(&path);
        self.has_streaming = true;
        self.insert_static_route(method.into(), path, StaticRoute::Streaming(handler))
    }

    /// [`Router::route_streaming_erased`] の検査付き版。`path` が [`RoutePathError`] に該当すれば
    /// 登録せず `Err` を返す（検査は [`Router::try_route`] と同じ。method は検査しない）。
    ///
    /// ```
    /// use fandhe_backend_routes::{RoutePathError, Router};
    ///
    /// let ok = Router::new()
    ///     .try_route_streaming_erased("GET", "/events", Box::new(|_h, _p, _b| Box::new(())));
    /// assert!(ok.is_ok());
    ///
    /// let err = Router::new()
    ///     .try_route_streaming_erased("GET", "events", Box::new(|_h, _p, _b| Box::new(())));
    /// assert!(matches!(err, Err(RoutePathError::MissingLeadingSlash)));
    /// ```
    pub fn try_route_streaming_erased(
        mut self,
        method: impl Into<String>,
        path: impl Into<String>,
        handler: StreamingRouteHandler,
    ) -> Result<Self, RoutePathError> {
        let path = path.into();
        validate_static_path(&path)?;
        self.has_streaming = true;
        Ok(self.insert_static_route(method.into(), path, StaticRoute::Streaming(handler)))
    }

    /// [`Router::route_streaming_erased`] のパラメータ付き版。`pattern` が不正なら `Err`。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// let router = Router::new()
    ///     .route_param_streaming_erased("GET", "/logs/{id}", Box::new(|_h, p, _b| {
    ///         Box::new(p.get("id").unwrap_or("").to_owned())
    ///     }))
    ///     .unwrap();
    /// let head = match parse_request_head(b"GET /logs/7 HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let payload = router.dispatch_streaming(&head, &[]).unwrap();
    /// assert_eq!(*payload.downcast::<String>().unwrap(), "7");
    /// ```
    pub fn route_param_streaming_erased(
        mut self,
        method: impl Into<String>,
        pattern: impl Into<String>,
        handler: StreamingRouteHandler,
    ) -> Result<Self, RoutePatternError> {
        let segments = pattern::parse_pattern(&pattern.into())?;
        self.has_streaming = true;
        self.param_routes.push(ParamRoute {
            method: method.into(),
            segments,
            handler: ParamHandler::Streaming(handler),
        });
        Ok(self)
    }

    /// OPTIONS プリフライトの opt-in フォールバックを登録する。
    ///
    /// `dispatch` が OPTIONS を静的・パラメータいずれのルートにも解決できず、かつ対象パスに
    /// 1 件以上のルートが登録されている場合、405 + `Allow` の代わりに `handler` へ委譲する。
    /// `handler` には対象パスの登録済み method 一覧（[`fandhe_backend_http::response::AllowedMethods`]、
    /// tchar 検証済み）が渡され、CORS プラグイン等が `Access-Control-Allow-Methods` 付きの応答を
    /// 組み立てる委譲先になる。
    ///
    /// - 明示登録した `route("OPTIONS", ..)` / `route_param("OPTIONS", ..)` は常にこのフォールバック
    ///   より優先する（利用者が意図した OPTIONS ハンドラを横取りしない、OWASP A05）。
    /// - 対象パスが未登録なら呼ばず 404（フェイルクローズ。既存の 405 + `Allow` 以上にパス列挙の
    ///   攻撃表面を広げない）。
    /// - `OPTIONS *`（asterisk-form）は対象外で常に 404（origin-form でないため `pattern::matches` が常に偽となり、
    ///   パラメータルート・405 集約のいずれにも到達しない）。
    /// - 未登録なら `dispatch` の追加コストは `Option` 参照 1 回のみで、既定動作を維持する。
    /// - 認証ゲートがプリフライトとして認証を免除した要求（[`CorsPreflight`] 付き）は、明示登録の
    ///   `OPTIONS` ルートと `fallback` を飛ばして必ずこの `handler` へ渡す。未登録なら 403。
    ///   `handler` は認証なしで呼ばれるため、プリフライト応答の組み立てだけを行うこと。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let router = Router::new()
    ///     .route("GET", "/todos", |_h, _b| Response::empty(200))
    ///     .route("POST", "/todos", |_h, _b| Response::empty(201))
    ///     .options_fallback(|_head, allow, _body| {
    ///         // CORS プラグイン相当の最小実装例: 204 + Allow のみを返す。
    ///         Response::empty(204).with_allow(allow.clone())
    ///     });
    ///
    /// let head = match parse_request_head(b"OPTIONS /todos HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap()
    ///     .block_on(router.dispatch(&head, &[]));
    /// assert_eq!(res.status, 204);
    /// let text = String::from_utf8(res.serialize(false)).unwrap();
    /// assert!(text.contains("Allow: GET, HEAD, POST\r\n"));
    /// ```
    #[must_use]
    pub fn options_fallback(
        mut self,
        handler: impl Fn(&RequestHead, &AllowedMethods, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Self {
        self.options_fallback = Some(Box::new(handler));
        self
    }

    /// 静的・パラメータいずれのルートにも一致しなかったリクエストの共通処理を登録する
    /// （イシュー #316）。ポリシーは既定の [`FallbackPolicy::NotFoundOnly`]（404 のみ
    /// 委譲、405 は従来どおり `Allow` 付きで返す）。405 も委譲したい場合は
    /// [`Router::fallback_with`] を使う。
    ///
    /// `handler` は `RequestHead` は受け取るが `PathParams` は渡されない
    /// （未マッチのためパラメータ束縛は存在しない）。`target` が origin-form
    /// （先頭 `/`）でない場合（`OPTIONS *` 等）もパラメータルート照合をスキップして
    /// 404 経路に入り fallback に到達しうるため、fallback ハンドラは「先頭 `/` の
    /// origin-form」を前提にしてはならない。本クレートの既存方針（% デコード・
    /// 正規化を行わない）は fallback にも踏襲され、デコードはハンドラ側の責務のまま
    /// になる。
    ///
    /// 複数回登録した場合は最後の登録が有効になる（[`Router::route`] と同一の
    /// 上書き意味論）。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// fn head(buf: &[u8]) -> fandhe_backend_http::request::RequestHead {
    ///     match parse_request_head(buf).unwrap() {
    ///         ParseOutcome::Complete { head, .. } => head,
    ///         ParseOutcome::Incomplete => unreachable!(),
    ///     }
    /// }
    ///
    /// let router = Router::new()
    ///     .route("GET", "/", |_h, _b| Response::empty(200))
    ///     .fallback(|_head, _body| Response::new(404, b"not found here".to_vec()));
    /// let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    ///
    /// // 未登録パス → fallback ハンドラの応答。
    /// let res = rt.block_on(router.dispatch(&head(b"GET /missing HTTP/1.1\r\nHost: h\r\n\r\n"), &[]));
    /// assert_eq!(res.status, 404);
    /// assert_eq!(res.body, b"not found here".to_vec());
    ///
    /// // 既定ポリシーではメソッド不一致は fallback を経由せず 405 + Allow のまま。
    /// let res = rt.block_on(router.dispatch(&head(b"POST / HTTP/1.1\r\nHost: h\r\n\r\n"), &[]));
    /// assert_eq!(res.status, 405);
    /// let text = String::from_utf8(res.serialize(false)).unwrap();
    /// assert!(text.contains("Allow: GET, HEAD\r\n"));
    /// ```
    #[must_use]
    pub fn fallback(
        self,
        handler: impl Fn(&RequestHead, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Self {
        self.fallback_with(FallbackPolicy::NotFoundOnly, handler)
    }

    /// [`Router::fallback`] のポリシー明示版（イシュー #316）。`policy` に
    /// [`FallbackPolicy::IncludeMethodNotAllowed`] を指定すると、405（メソッド不一致）
    /// も `handler` へ委譲する（`Allow` ヘッダは付与されない）。
    ///
    /// ```
    /// use fandhe_backend_routes::{FallbackPolicy, Router};
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// fn head(buf: &[u8]) -> fandhe_backend_http::request::RequestHead {
    ///     match parse_request_head(buf).unwrap() {
    ///         ParseOutcome::Complete { head, .. } => head,
    ///         ParseOutcome::Incomplete => unreachable!(),
    ///     }
    /// }
    ///
    /// let router = Router::new()
    ///     .route("GET", "/", |_h, _b| Response::empty(200))
    ///     .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_head, _body| {
    ///         Response::new(404, b"catch-all".to_vec())
    ///     });
    /// let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    ///
    /// // メソッド不一致も fallback に委譲され、Allow ヘッダは付与されない。
    /// let res = rt.block_on(router.dispatch(&head(b"POST / HTTP/1.1\r\nHost: h\r\n\r\n"), &[]));
    /// assert_eq!(res.status, 404);
    /// assert_eq!(res.body, b"catch-all".to_vec());
    /// let text = String::from_utf8(res.serialize(false)).unwrap();
    /// assert!(!text.contains("Allow:"));
    /// ```
    #[must_use]
    pub fn fallback_with(
        mut self,
        policy: FallbackPolicy,
        handler: impl Fn(&RequestHead, &[u8]) -> Response + Send + Sync + 'static,
    ) -> Self {
        // `Router::route` と同一の同期→非同期アダプタ（イシュー #315）。fallback
        // ハンドラは A05（アクセス制御バイパス）対策上 CORS/404 本文組み立て
        // のみを想定した軽量処理であり、同期契約のまま `HandlerFuture` へ包む。
        let adapted = move |head: &RequestHead, body: &[u8]| -> HandlerFuture {
            Box::pin(std::future::ready(handler(head, body)))
        };
        self.fallback = Some((policy, Box::new(adapted)));
        self
    }

    /// `self` と `other` を 1 つの [`Router`] に合成する（モジュール doc「ルータ合成」節）。
    ///
    /// `other` はムーブする（ハンドラは `Clone` できない）。`.merge(a)?.merge(b)?` と連鎖できる。
    /// `Err` の場合は `self` と `other` のどちらも返らず破棄される。
    ///
    /// # 衝突判定（フェイルクローズ）
    ///
    /// 変更前に全件を検査し、最初の衝突を `Err` で返す。検出するのは self と other の間の次の
    /// 4 種のみで、同一 `Router` 内の既存意味論（`route` は後勝ち、`route_param` は先勝ち）は変えない:
    ///
    /// - 静的ルートの `(method, path)` 完全一致 → [`RouterMergeError::DuplicateRoute`]
    /// - パラメータルートの method 一致 + セグメント形状等価（`/a/{id}` と `/a/{name}` は衝突、
    ///   `/a/{x}` と `/a/{*rest}` は種別が違うので衝突しない）→ [`RouterMergeError::DuplicateParamRoute`]
    /// - 両方に `fallback` → [`RouterMergeError::ConflictingFallback`]
    /// - 両方に `options_fallback` → [`RouterMergeError::ConflictingOptionsFallback`]
    ///
    /// # 引き継ぎ
    ///
    /// - 静的ルートは path ごとに method を合併し、405 の `Allow` にも両方を集約する。
    /// - パラメータルートは **self が先、other が後**。衝突しない重なりは既存の優先順位で解決する。
    /// - 片方だけの `fallback` / `options_fallback` は `FallbackPolicy` ごと引き継ぐ。
    ///   fallback は合成後のルータ全体に適用される。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// fn head(buf: &[u8]) -> fandhe_backend_http::request::RequestHead {
    ///     match parse_request_head(buf).unwrap() {
    ///         ParseOutcome::Complete { head, .. } => head,
    ///         ParseOutcome::Incomplete => unreachable!(),
    ///     }
    /// }
    ///
    /// let todos = Router::new().route("GET", "/todos", |_h, _b| {
    ///     Response::new(200, b"todos".to_vec())
    /// });
    /// let users = Router::new().route("GET", "/users", |_h, _b| {
    ///     Response::new(200, b"users".to_vec())
    /// });
    /// let router = todos.merge(users).unwrap();
    ///
    /// let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    /// assert_eq!(
    ///     rt.block_on(router.dispatch(&head(b"GET /todos HTTP/1.1\r\nHost: h\r\n\r\n"), &[])).body,
    ///     b"todos".to_vec()
    /// );
    /// assert_eq!(
    ///     rt.block_on(router.dispatch(&head(b"GET /users HTTP/1.1\r\nHost: h\r\n\r\n"), &[])).body,
    ///     b"users".to_vec()
    /// );
    /// ```
    ///
    /// 重複するルート登録はエラーになる:
    ///
    /// ```
    /// use fandhe_backend_routes::{Router, RouterMergeError};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let a = Router::new().route("GET", "/x", |_h, _b| Response::empty(200));
    /// let b = Router::new().route("GET", "/x", |_h, _b| Response::empty(200));
    /// let err = match a.merge(b) {
    ///     Ok(_) => panic!("expected merge to fail"),
    ///     Err(e) => e,
    /// };
    /// assert!(matches!(
    ///     err,
    ///     RouterMergeError::DuplicateRoute { ref method, ref path }
    ///         if method == "GET" && path == "/x"
    /// ));
    /// ```
    ///
    /// 片方にのみ登録された fallback は合成後も引き継がれる:
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// fn head(buf: &[u8]) -> fandhe_backend_http::request::RequestHead {
    ///     match parse_request_head(buf).unwrap() {
    ///         ParseOutcome::Complete { head, .. } => head,
    ///         ParseOutcome::Incomplete => unreachable!(),
    ///     }
    /// }
    ///
    /// let with_fallback = Router::new()
    ///     .route("GET", "/a", |_h, _b| Response::empty(200))
    ///     .fallback(|_h, _b| Response::new(404, b"custom-not-found".to_vec()));
    /// let plain = Router::new().route("GET", "/b", |_h, _b| Response::empty(200));
    /// let router = with_fallback.merge(plain).unwrap();
    ///
    /// let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    /// // `/b` 側のサブルータにしか無いパスの未マッチでも、引き継いだ fallback が
    /// // 合成後のルータ全体に適用される。
    /// let res = rt.block_on(router.dispatch(&head(b"GET /missing HTTP/1.1\r\nHost: h\r\n\r\n"), &[]));
    /// assert_eq!(res.body, b"custom-not-found".to_vec());
    /// ```
    pub fn merge(mut self, other: Router) -> Result<Self, RouterMergeError> {
        // (a) 衝突検査（変更を加える前に全件検査してから統合する 2 段階方式）。

        // 静的ルート: other の各 (path, method) が self に既に存在しないか。
        for (path, methods) in &other.routes {
            if let Some(self_methods) = self.routes.get(path) {
                for method in methods.keys() {
                    if self_methods.contains_key(method) {
                        return Err(RouterMergeError::DuplicateRoute {
                            method: method.to_string(),
                            path: path.to_string(),
                        });
                    }
                }
            }
        }

        // パラメータルート: other の各ルートが method 一致・形状等価で self に
        // 既に存在しないか（総当たり。件数は起動時登録の小規模集合のため問題ない）。
        for other_route in &other.param_routes {
            for self_route in &self.param_routes {
                if self_route.method == other_route.method
                    && pattern::segments_equivalent(&self_route.segments, &other_route.segments)
                {
                    return Err(RouterMergeError::DuplicateParamRoute {
                        method: self_route.method.clone(),
                        pattern: pattern::render_segments(&self_route.segments),
                    });
                }
            }
        }

        // fallback / options_fallback: 両方に登録されていれば衝突。
        if self.fallback.is_some() && other.fallback.is_some() {
            return Err(RouterMergeError::ConflictingFallback);
        }
        if self.options_fallback.is_some() && other.options_fallback.is_some() {
            return Err(RouterMergeError::ConflictingOptionsFallback);
        }

        // (b) 統合。
        for (path, methods) in other.routes {
            self.routes.entry(path).or_default().extend(methods);
        }
        self.param_routes.extend(other.param_routes);
        self.has_streaming |= other.has_streaming;
        self.fallback = self.fallback.or(other.fallback);
        self.options_fallback = self.options_fallback.or(other.options_fallback);

        Ok(self)
    }

    /// `head` の method + `target` に一致するハンドラへ委譲し、[`HandlerFuture`] を返す。
    ///
    /// ルーティング解決（優先順位判定・404/405/`Allow` 集約・OPTIONS フォールバック・未マッチ
    /// 共通フォールバック）はすべて同期で行い、ハンドラ本体の実行だけを future として呼び出し元に
    /// 委ねる（`dispatch` を `async fn` にする必要はない。[`HandlerFuture`] の doc・
    /// `docs/design/async-handler.md`）。
    ///
    /// - `target` に一致するルートが無ければ 404。
    /// - `HEAD` は明示登録のルートを優先し、無ければ同じパスの `GET` のハンドラへ委譲する。ハンドラに
    ///   渡す method は `HEAD` のまま。本文は落とさず返すので、送信側が落とす（`crates/core` は落とす）。
    /// - `target` は一致するが `method` が一致しなければ 405。RFC 9110 §15.5.6 / §10.2.1 に従い、
    ///   登録済みの全 method（`GET` があれば `HEAD` も）をソート・重複排除して `Allow` に付与する。
    ///   `AllowedMethods::from_methods` の tchar 検証で CRLF インジェクションは型レベルで排除され、
    ///   不正 token の method はその分だけ除外する。全滅時は `Allow` なしの 405（フェイルクローズ）。
    ///   パーサは tchar のみの method しか生成しないため、実運用でこの除外は起きない。
    ///   [`FallbackPolicy::IncludeMethodNotAllowed`] 登録済みなら `Allow` の有無によらず委譲する。
    /// - 一致するルートがあればそのハンドラの戻り値をそのまま返す。
    /// - 一致したのがストリーミングルート（`route_streaming_erased` 等で登録）なら、そのハンドラを
    ///   呼ばずに本文なしの 500 を返す（フェイルクローズ）。`fallback` へは委譲しない。ストリーミング
    ///   ルートに応答させるには [`Router::dispatch_with_streaming`] を使う。
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    ///
    /// fn head(buf: &[u8]) -> fandhe_backend_http::request::RequestHead {
    ///     match parse_request_head(buf).unwrap() {
    ///         ParseOutcome::Complete { head, .. } => head,
    ///         ParseOutcome::Incomplete => unreachable!(),
    ///     }
    /// }
    ///
    /// let router = Router::new()
    ///     .route("GET", "/", |_head, _body| {
    ///         fandhe_backend_http::response::Response::new(200, b"ok".to_vec())
    ///     })
    ///     .route("POST", "/", |_head, _body| {
    ///         fandhe_backend_http::response::Response::new(201, b"created".to_vec())
    ///     });
    /// let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    ///
    /// // 未登録パス → 404（Allow は付与されない）
    /// let miss = head(b"GET /missing HTTP/1.1\r\nHost: h\r\n\r\n");
    /// assert_eq!(rt.block_on(router.dispatch(&miss, &[])).status, 404);
    ///
    /// // `HEAD` は `GET` のハンドラが応答する
    /// let res = rt.block_on(router.dispatch(&head(b"HEAD / HTTP/1.1\r\nHost: h\r\n\r\n"), &[]));
    /// assert_eq!((res.status, res.body), (200, b"ok".to_vec()));
    ///
    /// // 登録済みパスだがメソッド不一致 → 405 + Allow: GET, HEAD, POST
    /// let wrong_method = head(b"DELETE / HTTP/1.1\r\nHost: h\r\n\r\n");
    /// let res = rt.block_on(router.dispatch(&wrong_method, &[]));
    /// assert_eq!(res.status, 405);
    /// let text = String::from_utf8(res.serialize(false)).unwrap();
    /// assert!(text.contains("Allow: GET, HEAD, POST\r\n"));
    /// ```
    pub fn dispatch(&self, head: &RequestHead, body: &[u8]) -> HandlerFuture {
        match self.route_request(head, body, false) {
            RouteDispatch::Buffered(future) => future,
            // `call_streaming = false` ではストリーミングのハンドラを呼ばないため来ない。来ても完了させない。
            RouteDispatch::Streaming(_) => Box::pin(std::future::ready(Response::empty(500))),
        }
    }

    /// ルートの解決を 1 回だけ行い、ストリーミングルートならそのハンドラの結果を、他は
    /// [`Router::dispatch`] と同じ応答の future を返す低水準 API。
    ///
    /// 通常は `fandhe_backend_core` の `Handler::respond`（`Router` 実装）が呼ぶ。
    /// [`Router::dispatch_streaming`] の後に [`Router::dispatch`] を呼ぶと、ストリーミングでない要求を
    /// 2 回解決する。本メソッドはそれを 1 回にする。認証免除のプリフライト要求はストリーミングに
    /// しない（`dispatch` と同じ応答）。ストリーミングルートが無い `Router` では `dispatch` と同じ経路。
    ///
    /// ```
    /// use fandhe_backend_routes::{RouteDispatch, Router};
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let router = Router::new()
    ///     .route_streaming_erased("GET", "/events", Box::new(|_h, _p, _b| Box::new(42u32)))
    ///     .route("GET", "/plain", |_h, _b| Response::new(200, b"plain".to_vec()));
    /// let head = |raw: &[u8]| match parse_request_head(raw).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    /// let RouteDispatch::Streaming(payload) =
    ///     router.dispatch_with_streaming(&head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n"), &[])
    /// else {
    ///     panic!("streaming route");
    /// };
    /// assert_eq!(*payload.downcast::<u32>().unwrap(), 42);
    ///
    /// let RouteDispatch::Buffered(future) =
    ///     router.dispatch_with_streaming(&head(b"GET /plain HTTP/1.1\r\nHost: h\r\n\r\n"), &[])
    /// else {
    ///     panic!("buffered route");
    /// };
    /// let res = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(future);
    /// assert_eq!((res.status, res.body), (200, b"plain".to_vec()));
    /// ```
    pub fn dispatch_with_streaming(&self, head: &RequestHead, body: &[u8]) -> RouteDispatch {
        self.route_request(head, body, true)
    }

    /// `dispatch` と `dispatch_with_streaming` の本体。`call_streaming` が偽ならストリーミングルートの
    /// ハンドラは呼ばず 500 にする（`Router` を直接 `dispatch` した場合で、通常の応答として完了させない）。
    fn route_request(
        &self,
        head: &RequestHead,
        body: &[u8],
        call_streaming: bool,
    ) -> RouteDispatch {
        // 認証ゲートがプリフライトとして免除した（＝認証されていない）要求か。真なら利用者コードは
        // `options_fallback` だけを呼び、ルートのハンドラと `fallback` は呼ばない。`Allow` の集約は
        // 通常の経路と共有する。`options_fallback` がなければ登録 method を明かさず 403。
        // 免除要求は `find_route` が一致を返さないため、ストリーミングにもならない。
        let exempt = head.extensions().contains::<CorsPreflight>();
        let ready = |response| -> HandlerFuture { Box::pin(std::future::ready(response)) };

        // 解決（静的の完全一致 → パラメータの登録順 → `HEAD` の `GET` 委譲）は
        // `dispatch_streaming` と共有する。形状だけ一致した（method 違い・免除要求の）
        // パラメータルートの method は 405 の `Allow` 集約用に集める。
        let mut param_methods: Vec<String> = Vec::new();
        let future = match self.find_route(head, exempt, |route| {
            param_methods.push(route.method.clone())
        }) {
            Some(Matched::Static(StaticRoute::Buffered(handler))) => handler(head, body),
            Some(Matched::Static(StaticRoute::Streaming(handler))) if call_streaming => {
                return RouteDispatch::Streaming(handler(head, &PathParams::default(), body));
            }
            Some(Matched::Static(StaticRoute::Streaming(_))) => ready(Response::empty(500)),
            // 束縛（`Vec` 確保）はハンドラを呼ぶと決まった後に 1 回だけ行う。
            Some(Matched::Param(route)) => match &route.handler {
                ParamHandler::Buffered(handler) => {
                    handler(head, &pattern::bind(&route.segments, head.path()), body)
                }
                ParamHandler::Streaming(handler) if call_streaming => {
                    let params = pattern::bind(&route.segments, head.path());
                    return RouteDispatch::Streaming(handler(head, &params, body));
                }
                ParamHandler::Streaming(_) => ready(Response::empty(500)),
            },
            None => self.dispatch_unmatched(head, body, exempt, param_methods),
        };
        RouteDispatch::Buffered(future)
    }

    /// どのルートにも一致しなかった要求の応答（404・405 + `Allow`・`options_fallback`・`fallback`・403）。
    fn dispatch_unmatched(
        &self,
        head: &RequestHead,
        body: &[u8],
        exempt: bool,
        param_methods: Vec<String>,
    ) -> HandlerFuture {
        let ready = |response| -> HandlerFuture { Box::pin(std::future::ready(response)) };

        // 静的ルート（target 一致）とパラメータルート（形状一致）の両方から 405 応答の `Allow`
        // 候補 method を集約する。ネスト map により `self.routes.get(head.path())` の 1 回参照で
        // 対象パスの登録済み全 method が得られ、コストは `O(対象パスの登録 method 数)`。
        let mut registered_methods: Vec<String> = self
            .routes
            .get(head.path())
            .into_iter()
            .flat_map(|methods| methods.keys().map(|m| m.to_string()))
            .chain(param_methods)
            .collect();

        if registered_methods.is_empty() {
            // 対象パスが 1 件も登録されていない。OPTIONS プリフライト用 `options_fallback` は
            // ここでは発火させず 404 のまま（フェイルクローズ・パス列挙攻撃表面の非拡大。
            // `options_fallback` の doc 参照）。未マッチ共通フォールバック（`Router::fallback`）は
            // 登録済みならポリシーによらず常に委譲する（404 側は両ポリシー共通で fallback 対象）。
            return match &self.fallback {
                _ if exempt => ready(Response::empty(404)),
                Some((_, handler)) => handler(head, body),
                None => Box::pin(std::future::ready(Response::empty(404))),
            };
        }

        // `GET` のあるパスは `HEAD` にも応答する（重複は `AllowedMethods` が除く）。
        if registered_methods.iter().any(|m| m == "GET") {
            registered_methods.push("HEAD".to_owned());
        }

        let Some(allow) = Self::build_allow(registered_methods) else {
            // 登録 method が全て不正 token だった場合のフェイルクローズ
            // フォールバック。`Allow` は省略するが 405 自体は変わらない。
            // `IncludeMethodNotAllowed` は「405 も handler へ委譲する」契約のため、
            // `Allow` 省略時もこの分岐だけ委譲判定を素通りしない
            // （パーサは tchar のみの method しか生成しないため実運用では到達しないが、
            // `route()` は method 文字列を検証せず登録するため自己登録次第で理論上到達しうる）。
            return match &self.fallback {
                _ if exempt => ready(Response::empty(403)),
                Some((FallbackPolicy::IncludeMethodNotAllowed, handler)) => handler(head, body),
                _ => Box::pin(std::future::ready(Response::empty(405))),
            };
        };

        // OPTIONS プリフライトかつフォールバック登録済みなら委譲する
        // （イシュー #304）。明示登録された OPTIONS ルートは手順 1・2 で
        // 既に応答済みのため、ここに到達するのは「OPTIONS が明示登録されて
        // いないが対象パスに他 method は登録されている」場合のみであり、
        // フォールバックが常に明示登録より劣後する（`options_fallback` doc
        // comment の A05 対策）。`Router::fallback` の `IncludeMethodNotAllowed`
        // より `options_fallback` を優先する（OPTIONS 専用の既存挙動を横取りしない）。
        // `options_fallback` ハンドラ自体は同期契約のまま（CORS ヘッダ組み立てのみで
        // 非同期 I/O を要しないため、既存 API を async 化しない、pay-for-what-you-use）。
        if head.method() == "OPTIONS"
            && let Some(fallback) = &self.options_fallback
        {
            return Box::pin(std::future::ready(fallback(head, &allow, body)));
        }

        if exempt {
            return ready(Response::empty(403));
        }

        // メソッド不一致（従来 405）を未マッチ共通フォールバックへ流すかは
        // `FallbackPolicy` の明示選択に従う。既定（`NotFoundOnly`）では従来どおり
        // `405 + Allow` を維持する（安全側、`FallbackPolicy` doc comment 参照）。
        if let Some((FallbackPolicy::IncludeMethodNotAllowed, handler)) = &self.fallback {
            return handler(head, body);
        }

        Box::pin(std::future::ready(Response::empty(405).with_allow(allow)))
    }

    /// ストリーミングルートに一致する要求のハンドラを呼び、型消去済みの結果を返す低水準 API。
    ///
    /// 通常は `fandhe_backend_core` の `Handler::handle_streaming`（`Router` 実装）が呼ぶ。
    /// 一致が通常のルート・未一致・404・405・fallback のとき、および認証免除のプリフライト要求は
    /// `None` を返し、呼び出し側が [`Router::dispatch`] に任せる。ストリーミングルートが
    /// 1 件も無い `Router` は照合せず即 `None`。確保も行わない。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_routes::Router;
    /// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
    /// use fandhe_backend_http::response::Response;
    ///
    /// let router = Router::new()
    ///     .route("GET", "/plain", |_h, _b| Response::empty(204))
    ///     .route_streaming_erased("GET", "/events", Box::new(|_h, _p, _b| Box::new(1u32)));
    /// let head = |raw: &[u8]| match parse_request_head(raw).unwrap() {
    ///     ParseOutcome::Complete { head, .. } => head,
    ///     ParseOutcome::Incomplete => unreachable!(),
    /// };
    ///
    /// let events = head(b"GET /events HTTP/1.1\r\nHost: h\r\n\r\n");
    /// assert_eq!(*router.dispatch_streaming(&events, &[]).unwrap().downcast::<u32>().unwrap(), 1);
    /// // 通常のルートと未一致は `None`（呼び出し側が `dispatch` に任せる）。
    /// let plain = head(b"GET /plain HTTP/1.1\r\nHost: h\r\n\r\n");
    /// assert!(router.dispatch_streaming(&plain, &[]).is_none());
    /// let missing = head(b"GET /none HTTP/1.1\r\nHost: h\r\n\r\n");
    /// assert!(router.dispatch_streaming(&missing, &[]).is_none());
    /// ```
    #[inline]
    pub fn dispatch_streaming(&self, head: &RequestHead, body: &[u8]) -> Option<StreamingPayload> {
        if !self.has_streaming || head.extensions().contains::<CorsPreflight>() {
            return None;
        }
        match self.find_route(head, false, |_| {})? {
            Matched::Static(StaticRoute::Streaming(handler)) => {
                Some(handler(head, &PathParams::default(), body))
            }
            Matched::Param(route) => match &route.handler {
                ParamHandler::Streaming(handler) => {
                    let params = pattern::bind(&route.segments, head.path());
                    Some(handler(head, &params, body))
                }
                ParamHandler::Buffered(_) => None,
            },
            Matched::Static(StaticRoute::Buffered(_)) => None,
        }
    }

    /// 要求に対するルートを解決する（`dispatch` と `dispatch_streaming` が共有）。
    ///
    /// 順序は、静的ルートの完全一致、パラメータルートの登録順、明示の `HEAD` が無ければ `GET` へ委譲。
    /// `exempt`（プリフライト免除要求）なら静的と `HEAD` 委譲を飛ばし、パラメータは形状一致の通知だけを行う。
    /// 形状は一致したが method が違う（または免除の）パラメータルートは `on_shape_only` へ渡す。
    /// `head` の method は `HEAD` のまま呼び出し側が渡す。
    #[inline]
    fn find_route<'r>(
        &'r self,
        head: &RequestHead,
        exempt: bool,
        mut on_shape_only: impl FnMut(&'r ParamRoute),
    ) -> Option<Matched<'r>> {
        #[cfg(test)]
        self.resolve_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !exempt
            && let Some(route) = self
                .routes
                .get(head.path())
                .and_then(|methods| methods.get(head.method()))
        {
            return Some(Matched::Static(route));
        }
        for route in &self.param_routes {
            // 形状判定は確保しない。
            if !pattern::matches(&route.segments, head.path()) {
                continue;
            }
            if !exempt && route.method == head.method() {
                return Some(Matched::Param(route));
            }
            on_shape_only(route);
        }
        if !exempt && head.method() == "HEAD" {
            let path = head.path();
            if let Some(route) = self.routes.get(path).and_then(|m| m.get("GET")) {
                return Some(Matched::Static(route));
            }
            return self
                .param_routes
                .iter()
                .find(|route| route.method == "GET" && pattern::matches(&route.segments, path))
                .map(Matched::Param);
        }
        None
    }

    /// 405 応答・OPTIONS フォールバックの双方が共有する `Allow` 構築ロジック
    /// （イシュー #304 でリファクタ抽出、TASK-177 / #177 の tchar 検証方針を
    /// そのまま踏襲）。
    ///
    /// `AllowedMethods::from_methods` は 1 件でも不正 token があれば全体を
    /// 構築失敗（`None`）とする all-or-nothing 契約（`response.rs` doc 参照）。
    /// 本ヘルパーは「不正 token を持つ登録ルートだけを Allow から除外し、
    /// 残りの正当な method は開示する」方針のため、要素単位で妥当性を
    /// 検証してから正当なものだけをまとめて構築する（パーサ（`fandhe-backend-http`）
    /// は tchar のみの method しか生成しないため、実運用でこの除外が
    /// 発生する経路はない）。全滅時は `None`（呼び出し元がフェイルクローズを判断する）。
    fn build_allow(registered_methods: Vec<String>) -> Option<AllowedMethods> {
        let valid_methods: Vec<String> = registered_methods
            .into_iter()
            .filter(|m| AllowedMethods::from_methods([m.clone()]).is_some())
            .collect();
        AllowedMethods::from_methods(valid_methods)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    // `route()` は debug ビルドで `{` を含む path を警告するため、`dispatch` が波括弧を
    // リテラルとして完全一致照合する意味は、検査を通らない `insert_static` で固定する。
    #[test]
    fn dispatch_treats_braces_in_static_path_as_literal() {
        let router = Router::new().insert_static(
            "GET".to_owned(),
            "/literal/{not-a-param}".to_owned(),
            Router::adapt_sync(|_h, _b| Response::empty(200)),
        );
        let hit = head_of("GET", "/literal/{not-a-param}");
        let miss = head_of("GET", "/literal/actual");
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let hit_res = rt.block_on(router.dispatch(&hit, &[]));
        assert_eq!(hit_res.status, 200);
        assert!(hit_res.body.is_empty());
        assert_eq!(hit_res.header("content-type"), None);
        let hit_wire = String::from_utf8(hit_res.serialize(true)).unwrap();
        assert!(hit_wire.contains("Content-Length: 0\r\n"), "{hit_wire}");
        let miss_res = rt.block_on(router.dispatch(&miss, &[]));
        assert_eq!(miss_res.status, 404);
        assert!(miss_res.body.is_empty());
        assert_eq!(miss_res.header("content-type"), None);
        let miss_wire = String::from_utf8(miss_res.serialize(true)).unwrap();
        assert!(miss_wire.contains("Content-Length: 0\r\n"), "{miss_wire}");
    }

    fn streaming_stub() -> StreamingRouteHandler {
        Box::new(|_h, _p, _b| Box::new(()))
    }

    // 静的ルートの後勝ちでストリーミングが無くなったら、照合を止める（フラグを戻す）。
    #[test]
    fn overwriting_static_streaming_route_with_buffered_clears_flag() {
        let router = Router::new().route_streaming_erased("GET", "/events", streaming_stub());
        assert!(router.has_streaming);
        let router = router.route("GET", "/events", |_h, _b| Response::empty(200));
        assert!(!router.has_streaming);
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/events"), &[])
                .is_none()
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let res = rt.block_on(router.dispatch(&head_of("GET", "/events"), &[]));
        assert_eq!(res.status, 200);
        assert!(res.body.is_empty());
        assert_eq!(res.header("content-type"), None);
    }

    // 別のストリーミングルートが残っていれば、1 件上書きしてもフラグは立ったまま。
    #[test]
    fn overwriting_one_of_several_streaming_routes_keeps_flag() {
        let router = Router::new()
            .route_streaming_erased("GET", "/a", streaming_stub())
            .route_streaming_erased("GET", "/b", streaming_stub())
            .route("GET", "/a", |_h, _b| Response::empty(200));
        assert!(router.has_streaming);
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/a"), &[])
                .is_none()
        );
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/b"), &[])
                .is_some()
        );
    }

    // ストリーミングをストリーミングで上書きしてもフラグは立ったまま。
    #[test]
    fn overwriting_streaming_route_with_streaming_keeps_flag() {
        let router = Router::new()
            .route_streaming_erased("GET", "/events", streaming_stub())
            .route_streaming_erased("GET", "/events", streaming_stub());
        assert!(router.has_streaming);
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/events"), &[])
                .is_some()
        );
    }

    // パラメータのストリーミングルートが残っていれば、静的側を上書きしてもフラグは立ったまま。
    #[test]
    fn overwriting_static_streaming_route_keeps_flag_for_param_streaming() {
        let router = Router::new()
            .route_param_streaming_erased("GET", "/logs/{id}", streaming_stub())
            .unwrap()
            .route_streaming_erased("GET", "/events", streaming_stub())
            .route("GET", "/events", |_h, _b| Response::empty(200));
        assert!(router.has_streaming);
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/logs/7"), &[])
                .is_some()
        );
    }

    // `dispatch_with_streaming` は通常一致・ストリーミング一致・未一致のどれも 1 回だけ解決する。
    #[test]
    fn dispatch_with_streaming_resolves_once_per_request() {
        let router = Router::new()
            .route_streaming_erased("GET", "/events", streaming_stub())
            .route_param_streaming_erased("GET", "/logs/{id}", streaming_stub())
            .unwrap()
            .route("GET", "/plain", |_h, _b| {
                Response::new(200, b"plain".to_vec())
            })
            .route_param("GET", "/items/{id}", |_h, _p, _b| Response::empty(204))
            .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let cases: [(&str, &str, Option<u16>); 6] = [
            ("GET", "/events", None),
            ("GET", "/logs/7", None),
            ("GET", "/plain", Some(200)),
            ("GET", "/items/7", Some(204)),
            ("GET", "/missing", Some(404)),
            ("POST", "/events", Some(405)),
        ];
        for (method, target, status) in cases {
            router
                .resolve_count
                .store(0, std::sync::atomic::Ordering::Relaxed);
            let outcome = router.dispatch_with_streaming(&head_of(method, target), &[]);
            assert_eq!(
                router
                    .resolve_count
                    .load(std::sync::atomic::Ordering::Relaxed),
                1,
                "{method} {target}"
            );
            match (outcome, status) {
                (RouteDispatch::Streaming(payload), None) => {
                    assert!(payload.downcast::<()>().is_ok(), "{target}");
                }
                (RouteDispatch::Buffered(future), Some(status)) => {
                    let res = rt.block_on(future);
                    assert_eq!(res.status, status, "{method} {target}");
                    assert_eq!(res.header("content-type"), None, "{target}");
                    let expected: &[u8] = if target == "/plain" { b"plain" } else { b"" };
                    assert_eq!(res.body, expected, "{target}");
                }
                _ => panic!("unexpected outcome for {method} {target}"),
            }
        }
    }

    // `dispatch` はストリーミングルートのハンドラを呼ばずに 500 を返す（`dispatch_with_streaming` と
    // 本体を共有しても変わらない）。
    #[test]
    fn dispatch_does_not_call_streaming_handlers() {
        let called = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&called);
        let router = Router::new().route_streaming_erased(
            "GET",
            "/events",
            Box::new(move |_h, _p, _b| {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Box::new(())
            }),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let res = rt.block_on(router.dispatch(&head_of("GET", "/events"), &[]));
        assert_eq!(res.status, 500);
        assert!(res.body.is_empty());
        assert_eq!(res.header("content-type"), None);
        assert_eq!(called.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    // パラメータルートは上書きされず登録順の先勝ちなので、同じ形の通常ルートを後から足しても
    // ストリーミングルートは残り、フラグも立ったまま。
    #[test]
    fn param_streaming_route_is_not_replaced_by_later_buffered_route() {
        let router = Router::new()
            .route_param_streaming_erased("GET", "/logs/{id}", streaming_stub())
            .unwrap()
            .route_param("GET", "/logs/{id}", |_h, _p, _b| Response::empty(200))
            .unwrap();
        assert!(router.has_streaming);
        assert!(
            router
                .dispatch_streaming(&head_of("GET", "/logs/7"), &[])
                .is_some()
        );
    }

    fn head_of(method: &str, target: &str) -> RequestHead {
        let raw = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
        match parse_request_head(raw.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => unreachable!(),
        }
    }

    // `Router` は `Debug` を実装しないため（内部にトレイトオブジェクトを保持）、
    // `Result<Router, RouterMergeError>::unwrap_err()` は使えない。テスト専用の
    // 手動抽出ヘルパで代替する（Router::merge 系テストのみが使う）。
    fn expect_merge_err(result: Result<Router, RouterMergeError>) -> RouterMergeError {
        match result {
            Ok(_) => panic!("expected merge to fail"),
            Err(e) => e,
        }
    }

    // `RequestHead` は非公開フィールドを持ち構造体リテラルで直接組み立てられない
    // ため、パーサ（`parse_request_head`）経由で生成する。他クレートのテスト
    // （`crates/core/src/extension.rs` の `head_from` 等）と同一パターン。
    fn head(method: &str, target: &str) -> RequestHead {
        let request_line = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
        match parse_request_head(request_line.as_bytes()).expect("parse should succeed") {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("expected Complete"),
        }
    }

    // AGENTS.md「アサーション網羅性」節（PoC-9 教訓: ボディのみ・ステータスのみの
    // 検証はレスポンス劣化を見逃す）に従い、ステータス行・`Content-Length`・
    // ボディの 3 点を 1 回で検証するヘルパ。`Router::merge`（イシュー #722）の
    // 統合テスト群専用（他のテストは既存の個別 assert パターンを維持する）。
    fn assert_response(res: &Response, status: u16, body: &[u8]) {
        assert_eq!(res.status, status);
        assert_eq!(res.body, body);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.starts_with(&format!("HTTP/1.1 {status} ")));
        let (head, _) = text.split_once("\r\n\r\n").unwrap();
        let content_length = head.lines().find(|l| l.starts_with("Content-Length:"));
        // 1xx・204 は Content-Length を持たない（RFC 9110 8.6）。
        let want =
            (!matches!(status, 100..=199 | 204)).then(|| format!("Content-Length: {}", body.len()));
        assert_eq!(content_length, want.as_deref());
    }

    #[tokio::test]
    async fn exact_match_dispatches_to_registered_handler() {
        let router = Router::new().route("GET", "/", |_h, _b| Response::new(200, b"root".to_vec()));
        let res = router.dispatch(&head("GET", "/"), &[]).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"root".to_vec());
    }

    #[tokio::test]
    async fn unregistered_target_returns_404() {
        let router = Router::new().route("GET", "/", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("GET", "/nope"), &[]).await;
        assert_eq!(res.status, 404);
        assert!(res.body.is_empty());
    }

    #[tokio::test]
    async fn registered_target_with_wrong_method_returns_405() {
        let router = Router::new().route("GET", "/", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("POST", "/"), &[]).await;
        assert_eq!(res.status, 405);
    }

    #[tokio::test]
    async fn empty_router_returns_404_for_any_request() {
        let router = Router::new();
        let res = router.dispatch(&head("GET", "/"), &[]).await;
        assert_eq!(res.status, 404);
    }

    #[tokio::test]
    async fn multiple_routes_are_independent_and_registration_order_does_not_matter() {
        let router = Router::new()
            .route("GET", "/a", |_h, _b| Response::new(200, b"a".to_vec()))
            .route("POST", "/b", |_h, _b| Response::new(201, b"b".to_vec()))
            .route("GET", "/b", |_h, _b| Response::new(200, b"b-get".to_vec()));

        assert_eq!(
            router.dispatch(&head("GET", "/a"), &[]).await.body,
            b"a".to_vec()
        );
        assert_eq!(router.dispatch(&head("POST", "/b"), &[]).await.status, 201);
        assert_eq!(
            router.dispatch(&head("GET", "/b"), &[]).await.body,
            b"b-get".to_vec()
        );
        // /a に登録されていない DELETE は 405（/a 自体は存在するため）。
        assert_eq!(
            router.dispatch(&head("DELETE", "/a"), &[]).await.status,
            405
        );
    }

    #[tokio::test]
    async fn handler_receives_body_bytes() {
        let router = Router::new().route("POST", "/echo", |_h, body| {
            Response::new(200, body.to_vec())
        });
        let res = router.dispatch(&head("POST", "/echo"), b"payload").await;
        assert_eq!(res.body, b"payload".to_vec());
    }

    #[tokio::test]
    async fn method_is_case_sensitive_and_not_normalized() {
        // RFC 9110 上メソッド token は大文字小文字を区別する。独自の正規化を
        // 持ち込まないという設計方針（本モジュール doc）を固定化するテスト。
        let router = Router::new().route("GET", "/", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("get", "/"), &[]).await;
        assert_eq!(res.status, 405);
    }

    #[tokio::test]
    async fn re_registering_same_method_and_path_overwrites_previous_handler() {
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::new(200, b"first".to_vec()))
            .route("GET", "/", |_h, _b| Response::new(200, b"second".to_vec()));
        let res = router.dispatch(&head("GET", "/"), &[]).await;
        assert_eq!(res.body, b"second".to_vec());
    }

    #[tokio::test]
    async fn method_mismatch_405_includes_sorted_allow_header() {
        // TASK-177 / #177: 405 応答に RFC 9110 §15.5.6 の Allow ヘッダを付与する。
        // 登録済み method（DELETE, GET）はソート済みで出力される。
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::empty(200))
            .route("DELETE", "/", |_h, _b| Response::empty(204));
        let res = router.dispatch(&head("POST", "/"), &[]).await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: DELETE, GET, HEAD\r\n"));
    }

    #[tokio::test]
    async fn method_mismatch_405_aggregates_multiple_registered_methods_for_same_target() {
        let router = Router::new()
            .route("GET", "/a", |_h, _b| Response::empty(200))
            .route("POST", "/a", |_h, _b| Response::empty(201))
            .route("PUT", "/a", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("DELETE", "/a"), &[]).await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD, POST, PUT\r\n"));
    }

    #[tokio::test]
    async fn unregistered_target_404_has_no_allow_header() {
        let router = Router::new().route("GET", "/", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("GET", "/missing"), &[]).await;
        assert_eq!(res.status, 404);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Allow:"));
    }

    #[tokio::test]
    async fn method_mismatch_405_allow_header_injection_regression() {
        // ヘッダインジェクション回帰テスト（TASK-177 / #177）: 不正な method
        // token（CRLF を含む文字列）が登録されていても、`AllowedMethods` の
        // 構築時検証で除外され、直列化バイト列に絶対に現れない。
        let router = Router::new()
            .route("GET\r\nX-Evil: 1", "/", |_h, _b| Response::empty(200))
            .route("GET", "/", |_h, _b| Response::empty(200));
        let res = router.dispatch(&head("DELETE", "/"), &[]).await;
        assert_eq!(res.status, 405);
        let bytes = res.serialize(false);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("X-Evil"));
        // 不正 token は除外され、正当な GET（と HEAD）のみが Allow に残る。
        assert!(text.contains("Allow: GET, HEAD\r\n"));
        // ヘッダ数が増えていない（インジェクションによる余分な行が無い）こと
        // を、ヘッダ/ボディ境界の空行が 1 箇所のみであることで確認する。
        assert_eq!(text.matches("\r\n\r\n").count(), 1);
    }

    // --- OPTIONS プリフライトフォールバック（イシュー #304） ---

    #[tokio::test]
    async fn options_without_fallback_registered_returns_405_and_allow_unchanged() {
        // フック未登録時は従来どおり 405 + Allow（後方互換の固定化）。
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::empty(200))
            .route("POST", "/", |_h, _b| Response::empty(201));
        let res = router.dispatch(&head("OPTIONS", "/"), &[]).await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD, POST\r\n"));
    }

    #[tokio::test]
    async fn options_with_fallback_registered_delegates_with_sorted_allowed_methods() {
        let router = Router::new()
            .route("GET", "/todos", |_h, _b| Response::empty(200))
            .route("POST", "/todos", |_h, _b| Response::empty(201))
            .route("DELETE", "/todos", |_h, _b| Response::empty(204))
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("OPTIONS", "/todos"), &[]).await;
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: DELETE, GET, HEAD, POST\r\n"));
    }

    #[tokio::test]
    async fn options_with_fallback_registered_but_unregistered_path_returns_404() {
        // 未登録パスへの OPTIONS はフックを発火させず 404 のまま
        // （フェイルクローズ・パス列挙攻撃表面の非拡大）。
        let router = Router::new()
            .route("GET", "/todos", |_h, _b| Response::empty(200))
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("OPTIONS", "/missing"), &[]).await;
        assert_eq!(res.status, 404);
    }

    #[tokio::test]
    async fn options_with_fallback_registered_other_method_mismatch_still_returns_405() {
        // OPTIONS 以外の method 不一致はフックを発火させず従来どおり 405 + Allow。
        let router = Router::new()
            .route("GET", "/todos", |_h, _b| Response::empty(200))
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("DELETE", "/todos"), &[]).await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD\r\n"));
    }

    #[tokio::test]
    async fn explicit_options_route_takes_priority_over_fallback() {
        // 明示登録された OPTIONS ルートは常にフォールバックより優先される
        // （利用者定義のプリフライト処理を横取りしない、A05 対策）。
        let router = Router::new()
            .route("GET", "/todos", |_h, _b| Response::empty(200))
            .route("OPTIONS", "/todos", |_h, _b| {
                Response::new(200, b"explicit".to_vec())
            })
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("OPTIONS", "/todos"), &[]).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"explicit".to_vec());
    }

    #[tokio::test]
    async fn options_with_fallback_registered_matches_param_route_methods() {
        // パラメータルートのみ一致するパスへの OPTIONS でもフックが発火し、
        // param route の method が一覧に含まれる。
        let router = Router::new()
            .route_param("GET", "/hello/{name}", |_h, _params, _b| {
                Response::empty(200)
            })
            .unwrap()
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("OPTIONS", "/hello/alice"), &[]).await;
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD\r\n"));
    }

    #[tokio::test]
    async fn options_fallback_allow_header_injection_regression() {
        // `method_mismatch_405_allow_header_injection_regression` の OPTIONS 版:
        // 不正 token（CRLF 入り method）はフック経由でも直列化バイト列に現れない。
        let router = Router::new()
            .route("GET\r\nX-Evil: 1", "/", |_h, _b| Response::empty(200))
            .route("GET", "/", |_h, _b| Response::empty(200))
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let res = router.dispatch(&head("OPTIONS", "/"), &[]).await;
        assert_eq!(res.status, 204);
        let bytes = res.serialize(false);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("X-Evil"));
        assert!(text.contains("Allow: GET, HEAD\r\n"));
        assert_eq!(text.matches("\r\n\r\n").count(), 1);
    }

    // --- fallback ハンドラ登録（イシュー #316） ---

    #[tokio::test]
    async fn fallback_unregistered_preserves_existing_404_405_behavior() {
        // 受け入れ条件 1: fallback 未登録時は既存挙動を完全維持する。
        let router = Router::new().route("GET", "/", |_h, _b| Response::empty(200));
        assert_eq!(
            router.dispatch(&head("GET", "/missing"), &[]).await.status,
            404
        );
        assert_eq!(router.dispatch(&head("POST", "/"), &[]).await.status, 405);
    }

    #[tokio::test]
    async fn fallback_default_policy_handles_404_only() {
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::empty(200))
            .fallback(|_h, _b| Response::new(404, b"fallback".to_vec()));

        let res = router.dispatch(&head("GET", "/missing"), &[]).await;
        assert_eq!(res.status, 404);
        assert_eq!(res.body, b"fallback".to_vec());
    }

    #[tokio::test]
    async fn fallback_default_policy_does_not_intercept_method_mismatch() {
        // 受け入れ条件 2: 既定ポリシー（NotFoundOnly）は 405 を fallback に流さない。
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::empty(200))
            .fallback(|_h, _b| Response::new(404, b"fallback".to_vec()));

        let res = router.dispatch(&head("POST", "/"), &[]).await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD\r\n"));
    }

    #[tokio::test]
    async fn fallback_include_method_not_allowed_policy_intercepts_405() {
        // 受け入れ条件 2: IncludeMethodNotAllowed 明示指定時は 405 も fallback へ。
        let router = Router::new()
            .route("GET", "/", |_h, _b| Response::empty(200))
            .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_h, _b| {
                Response::new(404, b"fallback".to_vec())
            });

        let res = router.dispatch(&head("POST", "/"), &[]).await;
        assert_eq!(res.status, 404);
        assert_eq!(res.body, b"fallback".to_vec());
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Allow:"));
    }

    #[tokio::test]
    async fn fallback_include_method_not_allowed_also_covers_param_route_shape_match() {
        // パラメータルート形状一致・メソッド不一致でも IncludeMethodNotAllowed なら
        // fallback へ委譲される。
        let router = Router::new()
            .route_param("GET", "/hello/{name}", |_h, _p, _b| Response::empty(200))
            .unwrap()
            .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_h, _b| {
                Response::new(404, b"fallback".to_vec())
            });

        let res = router.dispatch(&head("POST", "/hello/alice"), &[]).await;
        assert_eq!(res.status, 404);
        assert_eq!(res.body, b"fallback".to_vec());
    }

    #[tokio::test]
    async fn fallback_priority_static_then_param_then_fallback() {
        // 受け入れ条件 3: 静的 → パラメータ → fallback の優先順位を単一テストで固定化する。
        let router = Router::new()
            .route("GET", "/hello/world", |_h, _b| {
                Response::new(200, b"static".to_vec())
            })
            .route_param("GET", "/hello/{name}", |_h, params, _b| {
                let name = params.get("name").unwrap_or("");
                Response::new(200, format!("param:{name}").into_bytes())
            })
            .unwrap()
            .fallback(|_h, _b| Response::new(404, b"fallback".to_vec()));

        assert_eq!(
            router
                .dispatch(&head("GET", "/hello/world"), &[])
                .await
                .body,
            b"static".to_vec()
        );
        assert_eq!(
            router
                .dispatch(&head("GET", "/hello/alice"), &[])
                .await
                .body,
            b"param:alice".to_vec()
        );
        assert_eq!(
            router.dispatch(&head("GET", "/other"), &[]).await.body,
            b"fallback".to_vec()
        );
    }

    #[tokio::test]
    async fn fallback_receives_head_and_body() {
        let router = Router::new().fallback(|head, body| {
            Response::new(
                200,
                format!("{}:{}", head.method(), String::from_utf8_lossy(body)).into_bytes(),
            )
        });
        let res = router.dispatch(&head("PUT", "/anything"), b"payload").await;
        assert_eq!(res.body, b"PUT:payload".to_vec());
    }

    #[tokio::test]
    async fn fallback_re_registering_overwrites_previous_handler() {
        let router = Router::new()
            .fallback(|_h, _b| Response::new(404, b"first".to_vec()))
            .fallback(|_h, _b| Response::new(404, b"second".to_vec()));
        let res = router.dispatch(&head("GET", "/missing"), &[]).await;
        assert_eq!(res.body, b"second".to_vec());
    }

    #[tokio::test]
    async fn fallback_on_empty_router_handles_all_requests() {
        // SPA ユースケース: 空 Router + fallback で全リクエストが fallback へ。
        let router =
            Router::new().fallback(|_h, _b| Response::new(200, b"<html>spa</html>".to_vec()));
        let res = router.dispatch(&head("GET", "/any/path"), &[]).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"<html>spa</html>".to_vec());
    }

    #[tokio::test]
    async fn fallback_include_method_not_allowed_intercepts_even_when_allow_build_fails() {
        // 対象パスに登録済みの method が全て不正 token（tchar 外）で `build_allow` が
        // `None` を返す場合でも、
        // `IncludeMethodNotAllowed` の「405 も委譲する」契約は破られない。
        // `route()` は method 文字列をトークン検証せず登録するため、利用者が
        // 空白を含む不正な method 文字列で自己登録した場合に限り到達する分岐
        // （通常の正当な method 運用では発生しない）。
        let router = Router::new()
            .route("BAD METHOD", "/x", |_h, _b| Response::empty(200))
            .fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_h, _b| {
                Response::new(404, b"fallback".to_vec())
            });

        let res = router.dispatch(&head("GET", "/x"), &[]).await;
        assert_eq!(res.status, 404);
        assert_eq!(res.body, b"fallback".to_vec());
    }

    #[tokio::test]
    async fn fallback_default_policy_still_405_when_allow_build_fails() {
        // 上記と対をなす対照実験: 既定ポリシー（NotFoundOnly）では `Allow`
        // 構築失敗時も従来どおり `Allow` なしの 405 を返す（安全側デフォルト維持）。
        //
        // 「NotFoundOnly では 405 が fallback へ委譲されない」契約を検証するため、fallback を
        // 明示登録し、その handler が呼ばれていないこと（body が handler 由来でないこと）まで
        // 確認する（fallback 未登録でも 405 は素通りするため、委譲するリグレッションを検知できない）。
        let router = Router::new()
            .route("BAD METHOD", "/x", |_h, _b| Response::empty(200))
            .fallback_with(FallbackPolicy::NotFoundOnly, |_h, _b| {
                Response::new(404, b"fallback".to_vec())
            });
        let res = router.dispatch(&head("GET", "/x"), &[]).await;
        assert_eq!(res.status, 405);
        assert_ne!(res.body, b"fallback".to_vec());
    }

    // --- ワイルドカードパスパラメータ `{*name}`（イシュー #317） ---

    #[tokio::test]
    async fn wildcard_route_binds_multi_segment_tail_with_slashes() {
        let router = Router::new()
            .route_param("GET", "/static/{*path}", |_h, params, _b| {
                let path = params.get("path").unwrap_or("");
                Response::new(200, path.as_bytes().to_vec())
            })
            .unwrap();

        let res = router
            .dispatch(&head("GET", "/static/css/app.css"), &[])
            .await;
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"css/app.css".to_vec());
    }

    #[tokio::test]
    async fn wildcard_route_does_not_match_zero_segments() {
        // 受け入れ条件: `{*path}` は 1 個以上のセグメントを要求し、0 セグメント
        // （`/static` 単体）には一致しない（末尾スラッシュなしは 404）。
        let router = Router::new()
            .route_param("GET", "/static/{*path}", |_h, _params, _b| {
                Response::empty(200)
            })
            .unwrap();

        let res = router.dispatch(&head("GET", "/static"), &[]).await;
        assert_eq!(res.status, 404);
    }

    #[tokio::test]
    async fn wildcard_route_static_exact_route_takes_priority() {
        // 受け入れ条件 3: 静的ルート（完全一致）がワイルドカードパラメータルート
        // より常に優先される。
        let router = Router::new()
            .route("GET", "/static/exact", |_h, _b| {
                Response::new(200, b"static-exact".to_vec())
            })
            .route_param("GET", "/static/{*path}", |_h, params, _b| {
                let path = params.get("path").unwrap_or("");
                Response::new(200, format!("wildcard:{path}").into_bytes())
            })
            .unwrap();

        assert_eq!(
            router
                .dispatch(&head("GET", "/static/exact"), &[])
                .await
                .body,
            b"static-exact".to_vec()
        );
        assert_eq!(
            router
                .dispatch(&head("GET", "/static/other"), &[])
                .await
                .body,
            b"wildcard:other".to_vec()
        );
    }

    #[tokio::test]
    async fn wildcard_route_falls_through_from_earlier_registered_single_segment_param() {
        // 受け入れ条件 3: 登録順意味論の固定化。先に登録した 1 セグメント
        // パラメータルートが 1 セグメントリクエストでは勝ち、複数セグメントの
        // リクエストはそのパラメータルートに一致しないため後続のワイルドカード
        // ルートへフォールスルーする。
        let router = Router::new()
            .route_param("GET", "/static/{file}", |_h, params, _b| {
                let file = params.get("file").unwrap_or("");
                Response::new(200, format!("single:{file}").into_bytes())
            })
            .unwrap()
            .route_param("GET", "/static/{*path}", |_h, params, _b| {
                let path = params.get("path").unwrap_or("");
                Response::new(200, format!("wildcard:{path}").into_bytes())
            })
            .unwrap();

        assert_eq!(
            router
                .dispatch(&head("GET", "/static/app.css"), &[])
                .await
                .body,
            b"single:app.css".to_vec()
        );
        assert_eq!(
            router
                .dispatch(&head("GET", "/static/css/app.css"), &[])
                .await
                .body,
            b"wildcard:css/app.css".to_vec()
        );
    }

    #[tokio::test]
    async fn wildcard_route_method_mismatch_returns_405_with_allow() {
        let router = Router::new()
            .route_param("GET", "/static/{*path}", |_h, _params, _b| {
                Response::empty(200)
            })
            .unwrap();

        let res = router
            .dispatch(&head("POST", "/static/css/app.css"), &[])
            .await;
        assert_eq!(res.status, 405);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD\r\n"));
    }

    #[tokio::test]
    async fn wildcard_route_non_origin_form_target_does_not_match() {
        // `*`（asterisk-form）はセグメント分割対象外のため一致しない
        // （origin-form でなく `pattern::matches` が偽、モジュール doc参照）。
        let router = Router::new()
            .route("OPTIONS", "*", |_h, _b| Response::empty(200))
            .route_param("GET", "/static/{*path}", |_h, _params, _b| {
                Response::empty(200)
            })
            .unwrap();

        let res = router.dispatch(&head("OPTIONS", "*"), &[]).await;
        assert_eq!(res.status, 200);
    }

    #[tokio::test]
    async fn wildcard_route_unmatched_zero_segment_falls_through_to_fallback() {
        // fallback（イシュー #316）とのマージ地点回帰: 0 セグメント不一致は
        // 404 として fallback へ委譲される。
        let router = Router::new()
            .route_param("GET", "/static/{*path}", |_h, _params, _b| {
                Response::empty(200)
            })
            .unwrap()
            .fallback(|_h, _b| Response::new(404, b"fallback".to_vec()));

        let res = router.dispatch(&head("GET", "/static"), &[]).await;
        assert_eq!(res.status, 404);
        assert_eq!(res.body, b"fallback".to_vec());
    }

    // --- Router::merge（イシュー #722） ---

    #[tokio::test]
    async fn merge_combines_disjoint_static_routes() {
        let a = Router::new().route("GET", "/a", |_h, _b| Response::new(200, b"a".to_vec()));
        let b = Router::new().route("GET", "/b", |_h, _b| Response::new(200, b"b".to_vec()));
        let router = a.merge(b).unwrap();

        assert_response(&router.dispatch(&head("GET", "/a"), &[]).await, 200, b"a");
        assert_response(&router.dispatch(&head("GET", "/b"), &[]).await, 200, b"b");
    }

    #[tokio::test]
    async fn merge_is_identity_with_empty_router_either_side() {
        let r = Router::new().route("GET", "/x", |_h, _b| Response::new(200, b"x".to_vec()));

        let left_empty = Router::new().merge(r).unwrap();
        assert_response(
            &left_empty.dispatch(&head("GET", "/x"), &[]).await,
            200,
            b"x",
        );

        let r2 = Router::new().route("GET", "/x", |_h, _b| Response::new(200, b"x".to_vec()));
        let right_empty = r2.merge(Router::new()).unwrap();
        assert_response(
            &right_empty.dispatch(&head("GET", "/x"), &[]).await,
            200,
            b"x",
        );
    }

    #[tokio::test]
    async fn merge_aggregates_methods_for_same_path_into_allow() {
        let a = Router::new().route("GET", "/todos", |_h, _b| {
            Response::new(200, b"reads".to_vec())
        });
        let b = Router::new().route("POST", "/todos", |_h, _b| {
            Response::new(201, b"writes".to_vec())
        });
        let router = a.merge(b).unwrap();

        assert_response(
            &router.dispatch(&head("GET", "/todos"), &[]).await,
            200,
            b"reads",
        );
        assert_response(
            &router.dispatch(&head("POST", "/todos"), &[]).await,
            201,
            b"writes",
        );
        let res = router.dispatch(&head("DELETE", "/todos"), &[]).await;
        assert_response(&res, 405, b"");
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD, POST\r\n"));
    }

    #[tokio::test]
    async fn merge_duplicate_static_route_returns_err_with_fields() {
        let a = Router::new().route("GET", "/x", |_h, _b| Response::empty(200));
        let b = Router::new().route("GET", "/x", |_h, _b| Response::empty(201));

        let err = expect_merge_err(a.merge(b));
        assert_eq!(
            err,
            RouterMergeError::DuplicateRoute {
                method: "GET".to_string(),
                path: "/x".to_string(),
            }
        );
        assert!(!err.to_string().is_empty());
        let boxed: Box<dyn std::error::Error> = Box::new(err);
        assert!(boxed.to_string().contains("GET"));
    }

    #[tokio::test]
    async fn merge_different_method_case_is_not_a_duplicate() {
        // method は大文字小文字を区別する既存意味論（本モジュール doc）を merge にも固定化。
        let a = Router::new().route("get", "/x", |_h, _b| Response::new(200, b"lower".to_vec()));
        let b = Router::new().route("GET", "/x", |_h, _b| Response::new(200, b"upper".to_vec()));
        let router = a.merge(b).unwrap();

        assert_response(
            &router.dispatch(&head("get", "/x"), &[]).await,
            200,
            b"lower",
        );
        assert_response(
            &router.dispatch(&head("GET", "/x"), &[]).await,
            200,
            b"upper",
        );
    }

    #[tokio::test]
    async fn merge_detects_param_route_conflict_with_different_names() {
        let a = Router::new()
            .route_param("GET", "/a/{id}", |_h, _p, _b| Response::empty(200))
            .unwrap();
        let b = Router::new()
            .route_param("GET", "/a/{name}", |_h, _p, _b| Response::empty(200))
            .unwrap();

        let err = expect_merge_err(a.merge(b));
        assert!(matches!(
            err,
            RouterMergeError::DuplicateParamRoute { ref method, ref pattern }
                if method == "GET" && pattern == "/a/{id}"
        ));
    }

    #[tokio::test]
    async fn merge_param_and_wildcard_partial_overlap_succeeds_with_self_first_order() {
        let single = Router::new()
            .route_param("GET", "/static/{x}", |_h, _p, _b| {
                Response::new(200, b"single".to_vec())
            })
            .unwrap();
        let wildcard = Router::new()
            .route_param("GET", "/static/{*rest}", |_h, params, _b| {
                let rest = params.get("rest").unwrap_or("");
                Response::new(200, format!("wildcard:{rest}").into_bytes())
            })
            .unwrap();
        let router = single.merge(wildcard).unwrap();

        assert_response(
            &router.dispatch(&head("GET", "/static/a"), &[]).await,
            200,
            b"single",
        );
        assert_response(
            &router.dispatch(&head("GET", "/static/a/b"), &[]).await,
            200,
            b"wildcard:a/b",
        );
    }

    #[tokio::test]
    async fn merge_static_and_param_partial_overlap_prefers_static() {
        let param = Router::new()
            .route_param("GET", "/a/{x}", |_h, _p, _b| {
                Response::new(200, b"param".to_vec())
            })
            .unwrap();
        let static_router = Router::new().route("GET", "/a/b", |_h, _b| {
            Response::new(200, b"static".to_vec())
        });
        let router = param.merge(static_router).unwrap();

        assert_response(
            &router.dispatch(&head("GET", "/a/b"), &[]).await,
            200,
            b"static",
        );
    }

    #[tokio::test]
    async fn merge_router_merge_error_display_is_not_empty_for_all_variants() {
        let variants = [
            RouterMergeError::DuplicateRoute {
                method: "GET".to_string(),
                path: "/x".to_string(),
            },
            RouterMergeError::DuplicateParamRoute {
                method: "GET".to_string(),
                pattern: "/a/{id}".to_string(),
            },
            RouterMergeError::ConflictingFallback,
            RouterMergeError::ConflictingOptionsFallback,
        ];
        for variant in variants {
            assert!(!variant.to_string().is_empty());
        }
    }

    #[tokio::test]
    async fn merge_fallback_only_on_self_is_kept() {
        let a = Router::new()
            .route("GET", "/a", |_h, _b| Response::empty(200))
            .fallback(|_h, _b| Response::new(404, b"from-a".to_vec()));
        let b = Router::new().route("GET", "/b", |_h, _b| Response::empty(200));
        let router = a.merge(b).unwrap();

        let res = router.dispatch(&head("GET", "/missing"), &[]).await;
        assert_response(&res, 404, b"from-a");
    }

    #[tokio::test]
    async fn merge_fallback_only_on_other_is_kept_and_applies_to_whole_router() {
        let a = Router::new().route("GET", "/a", |_h, _b| Response::empty(200));
        let b = Router::new()
            .route("GET", "/b", |_h, _b| Response::empty(200))
            .fallback(|_h, _b| Response::new(404, b"from-b".to_vec()));
        let router = a.merge(b).unwrap();

        // fallback は接頭辞に限定されず、合成後のルータ全体（a 由来の未マッチにも）適用される。
        let res = router.dispatch(&head("GET", "/missing"), &[]).await;
        assert_response(&res, 404, b"from-b");
    }

    #[tokio::test]
    async fn merge_fallback_include_method_not_allowed_policy_is_preserved() {
        let a = Router::new().route("GET", "/x", |_h, _b| Response::empty(200));
        let b = Router::new().fallback_with(FallbackPolicy::IncludeMethodNotAllowed, |_h, _b| {
            Response::new(404, b"catch-all".to_vec())
        });
        let router = a.merge(b).unwrap();

        let res = router.dispatch(&head("POST", "/x"), &[]).await;
        assert_response(&res, 404, b"catch-all");
    }

    #[tokio::test]
    async fn merge_both_fallback_registered_returns_conflicting_fallback_err() {
        let a = Router::new().fallback(|_h, _b| Response::new(404, b"a".to_vec()));
        let b = Router::new().fallback(|_h, _b| Response::new(404, b"b".to_vec()));

        let err = expect_merge_err(a.merge(b));
        assert_eq!(err, RouterMergeError::ConflictingFallback);
    }

    #[tokio::test]
    async fn merge_options_fallback_only_on_self_is_kept() {
        let a = Router::new()
            .route("GET", "/todos", |_h, _b| Response::empty(200))
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));
        let b = Router::new().route("POST", "/todos", |_h, _b| Response::empty(201));
        let router = a.merge(b).unwrap();

        let res = router.dispatch(&head("OPTIONS", "/todos"), &[]).await;
        assert_response(&res, 204, b"");
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Allow: GET, HEAD, POST\r\n"));
    }

    #[tokio::test]
    async fn merge_both_options_fallback_registered_returns_conflicting_options_fallback_err() {
        let a = Router::new()
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));
        let b = Router::new()
            .options_fallback(|_head, allow, _body| Response::empty(204).with_allow(allow.clone()));

        let err = expect_merge_err(a.merge(b));
        assert_eq!(err, RouterMergeError::ConflictingOptionsFallback);
    }

    #[tokio::test]
    async fn merge_neither_fallback_registered_keeps_default_404_405() {
        let a = Router::new().route("GET", "/a", |_h, _b| Response::empty(200));
        let b = Router::new().route("GET", "/b", |_h, _b| Response::empty(200));
        let router = a.merge(b).unwrap();

        assert_response(
            &router.dispatch(&head("GET", "/missing"), &[]).await,
            404,
            b"",
        );
        assert_response(&router.dispatch(&head("POST", "/a"), &[]).await, 405, b"");
    }

    #[tokio::test]
    async fn merge_async_handlers_work_after_merge() {
        let a = Router::new().route_async("GET", "/slow", |_h, _b| async {
            Response::new(200, b"slow-ok".to_vec())
        });
        let b = Router::new()
            .route_param_async("GET", "/hello/{name}", |_h, params, _b| {
                let name = params.get("name").unwrap_or("world").to_string();
                async move { Response::new(200, format!("hello, {name}").into_bytes()) }
            })
            .unwrap();
        let router = a.merge(b).unwrap();

        assert_response(
            &router.dispatch(&head("GET", "/slow"), &[]).await,
            200,
            b"slow-ok",
        );
        assert_response(
            &router.dispatch(&head("GET", "/hello/alice"), &[]).await,
            200,
            b"hello, alice",
        );
    }
}

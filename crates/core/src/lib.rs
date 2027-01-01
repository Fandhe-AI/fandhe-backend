//! fandhe-backend の最小コア。
//!
//! # このクレートの役割
//!
//! HTTP/1.1 パーサ・keep-alive・3 種拡張点（`Middleware` / `UpgradeHandler` / `RequestGate`、
//! [`extension`]）とコアループ（接続受理・リクエストループ、[`server`]）を実装する最小コア。
//! 3 拡張点で表現できないリダイレクト・レスポンス改変（[`interceptor::Interceptor`]）は
//! feature ゲート不要の追加拡張点として置く（詳細は [`interceptor`]）。要求を通すかを `await` して
//! 決める検査点（[`request_check::AsyncRequestCheck`]）も同じ扱いにする。
//!
//! # workspace 内での依存方向
//!
//! `docs/spec/archive/04-requirements.pre-behavior.md` REQ-1 に従い、workspace 全体の依存方向は次の一方向を維持する:
//!
//! ```text
//! server → routes → http::*
//! ```
//!
//! `core`（本クレート）は依存グラフの末端で、`plugin-*` の固有シンボルには一切依存しない
//! （pay-for-what-you-use）。プラグインは feature 経由でコアの拡張点を実装する側である。
//! `fandhe-backend-http`（sans-IO な HTTP/1.1 パーサ）は下位層クレートで、外部 crates.io
//! 依存は増やさない。`fandhe_backend_routes::Router` は [`server::Handler`] を実装し、既定
//! ハンドラとしてそのまま登録できる（`crates/core/examples/minimal.rs`）。依存方向は
//! `scripts/dep-direction-check.sh` が `cargo metadata` の依存エッジ照合で機械検証する。
//!
//! # feature 一覧
//!
//! 各プラグイン feature は `optional = true` + `dep:` 構文で組み込む。無効時（既定）は依存・
//! コード・`unsafe` を一切含まない。設定型は `plugin_*` モジュールとして再エクスポートし、
//! 利用者はプラグイン crate へ直接依存せずに構築できる。後続プラグインも
//! `docs/design/plugin-boundary.md` の適用手順で同パターンを踏襲する。
//! 登録メソッドは feature 無効時に存在しないため、リンクにせずコード表記で示す。
//!
//! - `webrtc-proxy`: `crates/plugin-webrtc-proxy`。`server::Server::webrtc_proxy` で登録した
//!   `ProxyConfig` に基づき `POST /rtc/offer` をパスインターセプトする（クレート非公開の
//!   `plugin` モジュールの doc を参照）
//! - `webrtc`: `crates/plugin-webrtc`（in-process 型）。`server::Server::webrtc` で登録した
//!   `WebRtcConfig` に基づき `POST /rtc/offer` をパスインターセプトする。`webrtc-proxy` と
//!   同時有効時は `webrtc-proxy` が優先される（`plugin::try_intercept` の doc）
//! - `websocket`: `crates/plugin-websocket`。`server::Server::websocket` で登録した
//!   `WebSocketConfig` の指すパス（既定 `/ws`）への `GET` + `Upgrade: websocket` を
//!   `UpgradeHandler` 経由で検知し、`handle_upgrade_with_peer_addr` へ完全委譲する（RFC 6455 ハンドシェイク・
//!   フレーミングはプラグイン側の責務）
//! - `graphql`: `crates/plugin-graphql`。`GraphQlConfig` を `server::Server::graphql` へ渡す
//! - `cors`: `crates/plugin-cors`。`CorsConfig` を `server::Server::cors` へ渡す
//! - `tracing`: `crates/plugin-tracing`。`TracingConfig` を `server::Server::tracing` へ渡す
//! - `openapi`: `crates/plugin-openapi`。`OpenApiDoc` を `server::Server::openapi_with` へ渡す
//! - `static`: `crates/plugin-static`。`StaticFilesConfig` を `server::Server::static_files` へ渡す
//! - `compression`: `crates/plugin-compression`。`CompressionConfig` を
//!   `server::Server::compression` へ渡す
//! - `unstable-per-core`（実験・既定無効・Linux 先行・semver 対象外）: N ワーカ起動。入口は
//!   `per_core` モジュール
//!
//! # クイックスタート
//!
//! [`Server`] に [`fandhe_backend_routes::Router`] を 1 件登録するだけで最小サーバが
//! 組み立てられる。`bind` → `run` の流れは `crates/core/examples/minimal.rs`
//! （`cargo run --example minimal -p fandhe-backend-core`）と同一。本 doc test は `no_run`
//! （listen はしない）で、`cargo test --doc` でコンパイル可能性を検証する。
//!
//! ```no_run
//! use fandhe_backend_core::Server;
//! use fandhe_backend_http::response::Response;
//! use fandhe_backend_routes::Router;
//!
//! # async fn quickstart() -> std::io::Result<()> {
//! let router = Router::new().route("GET", "/", |_head, _body| {
//!     Response::new(200, b"hello\n".to_vec())
//! });
//!
//! let server = Server::new().handler(router);
//! // 外部公開する場合は呼び出し側の責任でバインドアドレスを明示する
//! // （.claude/rules/security.md の攻撃表面最小化）。ここではループバック限定。
//! let bound = server.bind("127.0.0.1:3000").await?;
//! bound.run().await
//! # }
//! ```
//!
//! プロセス終了を `run()` の kill に頼らず、accept 停止 → in-flight 完了待ち（上限時間・
//! 超過時強制クローズ）を伴って安全に停止したい場合は [`server::BoundServer::run_until`] を
//! 使う（`run()` はその薄い委譲）。利用例は `crates/core/examples/graceful_shutdown.rs`、
//! 設計判断は `docs/design/graceful-shutdown.md`。

mod body_read;
mod bounded_write;
#[cfg(any(test, fuzzing))]
pub(crate) mod conn_diff;
#[cfg(any(test, fuzzing))]
pub(crate) mod conn_diff_allow;
pub(crate) mod date;
pub mod diagnostics;
pub mod extension;
pub mod interceptor;
mod linger;
#[cfg(feature = "unstable-per-core")]
pub mod per_core;
pub(crate) mod plugin;
pub mod request_check;
pub(crate) mod send_buffer;
pub mod server;
pub mod streaming;
pub(crate) mod workers;

// 3 拡張点はクレート直下からも参照できるよう re-export する。プラグイン側
// （`crates/plugin-*`）はこの再エクスポート経由で `fandhe_backend_core::Middleware`
// のように参照でき、`extension` モジュールの存在を意識せずに実装できる。
pub use extension::{
    GateContext, GateOutcome, Middleware, RequestExtensions, RequestGate, UpgradeHandler,
};

// 要求を通すかを await して決める検査点。詳細契約は `request_check` モジュール doc を参照。
pub use request_check::{AsyncRequestCheck, RequestCheckContext, RequestCheckFuture};

// ユーザー向けインターセプト・レスポンス改変拡張点。詳細契約は `interceptor` モジュール doc を参照。
pub use interceptor::Interceptor;

// ライブラリ内部の実行時診断（accept 失敗・grace 超過強制クローズ等）を
// 利用側で差し替え可能にする診断シンク。`Server::diagnostics`
// で登録する。詳細契約は `diagnostics` モジュール doc を参照。
pub use diagnostics::{DiagnosticEvent, Diagnostics, StderrDiagnostics};

// コアループの主要 API もクレート直下から参照できるよう re-export する。
// `handle_connection_with_peer_addr` は `RequestGate::check` へ実 peer address
// を伝搬させたいカスタム accept ループ向けの公開 API。
// `RebindHandle` は稼働中の `BoundServer::run_until` へ listener 差し替えを指示する
// ハンドル（`BoundServer::rebind_handle` で取得）。
pub use server::{
    BoundServer, Handler, HandlerResponse, RebindHandle, RouterStreamingExt, Server, ServerLimits,
    handle_connection, handle_connection_with_peer_addr,
};

// レスポンス側 chunked ストリーミング送信の opt-in API。
pub use streaming::{BodyWriter, StreamClosed, StreamingResponse};

/// 静的ファイル配信プラグイン（`crates/plugin-static`）の再エクスポート
/// （`static` feature 限定）。
///
/// [`server::Server::static_files`] へ渡す [`StaticFilesConfig`]（および付随型）を、
/// `fandhe-backend-plugin-static` への直接依存なしに構築できるようにする薄い whole-crate
/// 再エクスポート。ハンドラ本体はコア内部の `crate::plugin` シームから呼ばれる実装詳細で、
/// 本モジュール経由での利用は想定しない。
///
/// [`StaticFilesConfig`]: fandhe_backend_plugin_static::StaticFilesConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_static::StaticFilesConfig;
///
/// let config = StaticFilesConfig::builder("/static", std::env::temp_dir()).build();
/// assert!(config.is_ok());
/// ```
#[cfg(feature = "static")]
pub use fandhe_backend_plugin_static as plugin_static;

/// レスポンス圧縮プラグイン（`crates/plugin-compression`）の再エクスポート
/// （`compression` feature 限定）。
///
/// [`server::Server::compression`] へ渡す [`CompressionConfig`]（および付随型）を、
/// `fandhe-backend-plugin-compression` への直接依存なしに構築できるようにする薄い
/// 再エクスポート（`plugin_static` と同じ whole-crate パターン）。圧縮適用本体は
/// コア内部の `crate::plugin::finalize_response`（ストリーミング応答では
/// `crate::plugin::prepare_streaming_compression`）シームから呼ばれる実装詳細で、
/// 本モジュール経由での利用は想定しない。
///
/// [`CompressionConfig`]: fandhe_backend_plugin_compression::CompressionConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_compression::CompressionConfig;
///
/// let config = CompressionConfig::builder().build();
/// let _ = config;
/// ```
#[cfg(feature = "compression")]
pub use fandhe_backend_plugin_compression as plugin_compression;

/// WebSocket プラグイン（`crates/plugin-websocket`）の再エクスポート
/// （`websocket` feature 限定）。
///
/// [`server::Server::websocket`] へ渡す [`WebSocketConfig`]（および付随型）を、
/// `fandhe-backend-plugin-websocket` への直接依存なしに構築できるようにする薄い
/// 再エクスポート（`plugin_static` と同じ whole-crate パターン）。アップグレード
/// ハンドラ本体はコア内部の `crate::server` の `UpgradeHandler` アダプタから呼ばれる
/// 実装詳細で、本モジュール経由での利用は想定しない。
///
/// [`WebSocketConfig`]: fandhe_backend_plugin_websocket::WebSocketConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_websocket::WebSocketConfig;
///
/// let config = WebSocketConfig::default();
/// assert_eq!(config.path, "/ws");
/// ```
#[cfg(feature = "websocket")]
pub use fandhe_backend_plugin_websocket as plugin_websocket;

/// GraphQL プラグイン（`crates/plugin-graphql`）の再エクスポート
/// （`graphql` feature 限定）。
///
/// [`server::Server::graphql`] へ渡す [`GraphQlConfig`] を、`fandhe-backend-plugin-graphql`
/// への直接依存なしに構築できるようにする薄い再エクスポート（`plugin_static` と同じ
/// whole-crate パターン）。クエリ実行本体はコア内部の `crate::plugin::try_intercept`
/// シームから呼ばれる実装詳細で、本モジュール経由での利用は想定しない。クエリ深さ・
/// 複雑度制限は [`GraphQlConfig::new`] の doc のとおりスキーマ登録者（呼び出し元）の責務。
///
/// [`GraphQlConfig`]: fandhe_backend_plugin_graphql::GraphQlConfig
/// [`GraphQlConfig::new`]: fandhe_backend_plugin_graphql::GraphQlConfig::new
///
/// # Examples
///
/// ```
/// use async_graphql::Value;
/// use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
/// use fandhe_backend_core::plugin_graphql::GraphQlConfig;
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
#[cfg(feature = "graphql")]
pub use fandhe_backend_plugin_graphql as plugin_graphql;

/// CORS プラグイン（`crates/plugin-cors`）の再エクスポート（`cors` feature 限定）。
///
/// [`server::Server::cors`] へ渡す [`CorsConfig`]（および付随型）を、
/// `fandhe-backend-plugin-cors` への直接依存なしに構築できるようにする薄い再エクスポート
/// （`plugin_static` と同じ whole-crate パターン）。ヘッダ付与本体はコア内部の
/// `crate::plugin::finalize_response`（ストリーミング応答では `crate::plugin::finalize_streaming_head`）
/// シームから呼ばれる実装詳細で、本モジュール経由での利用は想定しない。プリフライト用 `preflight_response` は利用者が
/// `Router::options_fallback` へ直接配線する（`plugin-cors` crate doc 参照）。
///
/// [`CorsConfig`]: fandhe_backend_plugin_cors::CorsConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_cors::CorsConfig;
///
/// let config = CorsConfig::builder()
///     .allow_origin("https://app.example.com")
///     .build();
/// assert!(config.is_ok());
/// ```
#[cfg(feature = "cors")]
pub use fandhe_backend_plugin_cors as plugin_cors;

/// 可観測性（トレーシング）プラグイン（`crates/plugin-tracing`）の再エクスポート
/// （`tracing` feature 限定）。
///
/// [`server::Server::tracing`] へ渡す [`TracingConfig`] を、`fandhe-backend-plugin-tracing`
/// への直接依存なしに構築できるようにする薄い再エクスポート（`plugin_static` と同じ
/// whole-crate パターン）。記録本体（`TracingLayer` 等）はコア内部の `Middleware`
/// アダプタから呼ばれる実装詳細で、本モジュール経由での利用は想定しない。グローバル
/// サブスクライバの初期化は行わず、設定構築のみを提供する。
///
/// [`TracingConfig`]: fandhe_backend_plugin_tracing::TracingConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_tracing::TracingConfig;
/// use std::num::NonZeroU64;
///
/// let config = TracingConfig::default();
/// assert_eq!(config.sample_interval, NonZeroU64::new(100).unwrap());
/// ```
#[cfg(feature = "tracing")]
pub use fandhe_backend_plugin_tracing as plugin_tracing;

/// OpenAPI ドキュメント配信プラグイン（`crates/plugin-openapi`）の再エクスポート
/// （`openapi` feature 限定）。
///
/// [`server::Server::openapi_with`] へ渡す [`OpenApiDoc`] を、`fandhe-backend-plugin-openapi`
/// への直接依存なしに構築できるようにする薄い再エクスポート（`plugin_static` と同じ
/// whole-crate パターン）。`GET` / `HEAD` の `/openapi.json` / `/openapi.yaml` の配信本体はコア内部の
/// `crate::plugin::try_intercept` シームから呼ばれる実装詳細で、本モジュール経由での
/// 利用は想定しない。
///
/// [`OpenApiDoc`]: fandhe_backend_plugin_openapi::OpenApiDoc
/// [`server::Server::openapi_with`]: server::Server::openapi_with
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_openapi::OpenApiDoc;
///
/// let doc = OpenApiDoc::from_json(r#"{"openapi":"3.0.0"}"#);
/// assert!(doc.is_ok());
/// ```
#[cfg(feature = "openapi")]
pub use fandhe_backend_plugin_openapi as plugin_openapi;

/// in-process WebRTC プラグイン（`crates/plugin-webrtc`）の再エクスポート
/// （`webrtc` feature 限定）。
///
/// [`server::Server::webrtc`] へ渡す [`WebRtcConfig`] を、`fandhe-backend-plugin-webrtc`
/// への直接依存なしに構築できるようにする薄い再エクスポート（`plugin_static` と同じ
/// whole-crate パターン）。シグナリング処理本体はコア内部の `crate::plugin::try_intercept`
/// シームから呼ばれる実装詳細で、本モジュール経由での利用は想定しない。`webrtc-proxy` も
/// 同時有効な場合は `webrtc-proxy` が優先される（`plugin::try_intercept` の doc）。
///
/// [`WebRtcConfig`]: fandhe_backend_plugin_webrtc::WebRtcConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_webrtc::WebRtcConfig;
///
/// let config = WebRtcConfig::new();
/// assert_eq!(config.max_offer_bytes(), 64 * 1024);
/// ```
#[cfg(feature = "webrtc")]
pub use fandhe_backend_plugin_webrtc as plugin_webrtc;

/// WebRTC シグナリングプロキシプラグイン（`crates/plugin-webrtc-proxy`）の再エクスポート
/// （`webrtc-proxy` feature 限定）。
///
/// [`server::Server::webrtc_proxy`] へ渡す [`ProxyConfig`] を、
/// `fandhe-backend-plugin-webrtc-proxy` への直接依存なしに構築できるようにする薄い
/// 再エクスポート（`plugin_static` と同じ whole-crate パターン）。転送処理本体はコア内部の
/// `crate::plugin::try_intercept` シームから呼ばれる実装詳細で、本モジュール経由での
/// 利用は想定しない。上流アドレスをリクエスト由来の値で決めない SSRF 対策
/// （`ProxyConfig` の doc）も維持される。
///
/// [`ProxyConfig`]: fandhe_backend_plugin_webrtc_proxy::ProxyConfig
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::plugin_webrtc_proxy::ProxyConfig;
///
/// let config = ProxyConfig::new("127.0.0.1:9000");
/// assert_eq!(config.upstream_addr(), "127.0.0.1:9000");
/// ```
#[cfg(feature = "webrtc-proxy")]
pub use fandhe_backend_plugin_webrtc_proxy as plugin_webrtc_proxy;

/// このクレートのバージョン文字列を返す。
///
/// workspace のビルド・doc test を検証し続けるための最小公開 API。
///
/// # Examples
///
/// ```
/// let version = fandhe_backend_core::version();
/// assert!(!version.is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// fuzz クレート向けの公開面（cargo-fuzz の `cfg(fuzzing)` のみ。feature では公開されない）。
#[cfg(fuzzing)]
#[doc(hidden)]
pub mod __fuzz {
    pub use crate::conn_diff::{
        ConnCase, Observation, ScriptedStream, StreamProbe, assert_split_invariant, observe,
    };
    pub use crate::conn_diff_allow::{
        Heads, Kind, Verdict, first_request_ids, heads, hyper_verdict,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }
}

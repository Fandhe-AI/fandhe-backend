//! fandhe-backend の OpenAPI ドキュメント生成プラグイン（REQ-3【Must】）。
//!
//! 拡張点対応: 非該当（理由の参照: docs/design/dependency-graph-contract.md）
//!
//! # 役割・責務境界
//! 実装本体（`crates/routes` 等）から独立した OpenAPI ドキュメント定義のみを持つ。`Router` は
//! 属性マクロで飾れるハンドラ単位を持たないため、ドキュメント専用の薄い関数に
//! `#[utoipa::path(...)]` を付与して [`ApiDoc`] に集約する
//! （`docs/spec/03-poc/openapi-generation/README.md`）。`utoipa` 系依存は本クレートの外に
//! 現れない（`.claude/rules/pay-for-what-you-use.md`）。
//!
//! `crates/core` の `openapi` feature 有効時、`Server::openapi()` の明示登録後に限り
//! `crate::plugin::try_intercept` が `GET` / `HEAD` の `/openapi.json` に [`OPENAPI_JSON`]、`/openapi.yaml` に
//! [`OPENAPI_YAML`] を返す（`gen-openapi` が [`ApiDoc`] から生成した成果物。鮮度保証は `embed.rs`）。
//! 実行時は定数参照のみでコストはゼロ。利用者アプリ独自のドキュメントは [`OpenApiDoc`] を
//! `Server::openapi_with` に登録して配信する。
//!
//! # 依存方向
//! workspace 全体の依存方向は一方向を維持する（依存方向: server → routes → http::*）。本クレートは
//! プラグイン層に位置し core / http / routes / 他プラグインに依存せず、逆依存も発生しない。

mod custom;
mod docs;
mod embed;
mod schemas;

pub use custom::{OpenApiDoc, OpenApiDocError};
pub use docs::ApiDoc;
pub use embed::{OPENAPI_JSON, OPENAPI_YAML};
pub use schemas::{EchoBody, ErrorBody, SearchResponse, UserResponse};

// doc test 内で `utoipa::OpenApi` トレイトの `openapi()` を呼べるようにするため、
// 公開 API 利用側の便宜として re-export しておく（利用側で `utoipa` を直接
// 依存に加えなくても `ApiDoc::openapi()` を呼べるようにする意図）。
pub use utoipa::OpenApi;

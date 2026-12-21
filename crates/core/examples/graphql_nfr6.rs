//! NFR 計測専用サーバ（`graphql` feature の性能影響の計測）。
//!
//! `graphql` feature 有効時に `Server::graphql` へ [`GraphQlConfig`] を登録した構成で、
//! `examples/minimal.rs` と同一の `GET /`（`fandhe_backend_routes::Router`）を提供する。
//! `docs/acceptance/req5-graphql.md`（受け入れ基準 2）が、本 example と `examples/minimal.rs`
//! （feature 無効のベースライン）の無関係パス `/` への RPS・p95 の比を誤差範囲として検証する。
//! `plugin::try_intercept` は `POST /graphql` だけをパス完全一致で捕捉し、`GET /` は 1 回のパス比較で
//! `Handler::handle` へフォールスルーする（`crates/core/src/plugin.rs`）。
//!
//! デモスキーマは `crates/core/tests/plugin_graphql_boundary.rs` の `demo_schema()` と同一構成
//! （`{ hello }` のみ）で、`async_graphql::dynamic` の `Schema::build` で組み立てる。`#[Object]` 派生
//! マクロは生成コードの `#[allow(clippy::all)]` が workspace の forbid lint と衝突するため使わない。
//!
//! 動作確認手順:
//! ```text
//! $ cargo run --release --example graphql_nfr6 -p fandhe-backend-core --features graphql
//! $ curl -v http://127.0.0.1:3003/                                   # 200 応答（無関係パス）
//! $ curl -v -X POST http://127.0.0.1:3003/graphql -H 'Content-Type: application/json' -d '{"query":"{ hello }"}'  # クエリ実行
//! ```

use async_graphql::Value;
use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_graphql::GraphQlConfig;
use fandhe_backend_routes::Router;

/// `POST /graphql` の実行対象とする最小デモスキーマ（`{ hello }` を返すのみ）。
///
/// `crates/core/tests/plugin_graphql_boundary.rs` の `demo_schema()` と同一構成
/// （計測対象の疎通確認・NFR 計測いずれも同じスキーマで揃え、計測結果の解釈を
/// 単純にするため）。
fn demo_schema() -> GraphQlConfig {
    let query = Object::new("Query").field(Field::new(
        "hello",
        TypeRef::named_nn(TypeRef::STRING),
        |_ctx| FieldFuture::new(async move { Ok(Some(Value::from("world"))) }),
    ));

    let schema = Schema::build(query.type_name(), None, None)
        .register(query)
        .finish()
        .expect("デモスキーマの構築は静的に妥当なので必ず成功する");
    GraphQlConfig::new(schema)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let router = Router::new().route("GET", "/", |_head, _body| {
        Response::new(200, b"fandhe-backend: graphql nfr6 example\n".to_vec())
    });

    let server = Server::new().handler(router).graphql(demo_schema());
    let bound = server.bind("127.0.0.1:3003").await?;
    println!("listening on http://{}", bound.local_addr()?);
    bound.run().await
}

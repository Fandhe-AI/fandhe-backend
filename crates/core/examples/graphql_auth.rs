//! 認証ゲートの結果を GraphQL の resolver で読む例（`graphql` feature）。
//!
//! ゲートが要求を認証して `RequestExtensions` に主体を入れ、`GraphQlConfig::with_request_data` が
//! それだけを resolver へ渡す。ここでは固定のデモ用トークンを照合する最小のゲートを使う。
//! 本番では `JwtGate`（`GateVerified`）や `TenantGate`（`TenantVerified`）を登録し、`Principal` を
//! それらの型に置き換える。
//!
//! ```text
//! $ cargo run --example graphql_auth -p fandhe-backend-core --features graphql
//! $ curl -s localhost:3006/graphql -H 'Content-Type: application/json' -H 'Authorization: Bearer demo-alice' -d '{"query":"{ me }"}'
//! {"data":{"me":"alice"}}
//! $ curl -si localhost:3006/graphql -H 'Content-Type: application/json' -d '{"query":"{ me }"}'   # 401
//! ```

use std::sync::Arc;

use async_graphql::Value;
use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
use fandhe_backend_core::Server;
use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_core::plugin_graphql::GraphQlConfig;
use fandhe_backend_http::request::RequestHead;

/// ゲートが入れる認証済みの主体。
struct Principal(&'static str);

/// 固定のデモ用トークンを照合するゲート（例示専用）。
struct DemoGate;

impl RequestGate for DemoGate {
    fn name(&self) -> &'static str {
        "demo"
    }

    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        let user = match head.header("authorization") {
            Some("Bearer demo-alice") => "alice",
            Some("Bearer demo-bob") => "bob",
            _ => return GateOutcome::reject(401, Vec::new()),
        };
        match extensions.insert(Principal(user)) {
            Ok(()) => GateOutcome::Allow,
            Err(_) => GateOutcome::reject(500, Vec::new()),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let query = Object::new("Query").field(Field::new(
        "me",
        TypeRef::named_nn(TypeRef::STRING),
        |ctx| {
            FieldFuture::new(async move {
                // 値の不在は必ずエラーにする。`ctx.data` のエラーは型名を応答に出すため使わない。
                let principal = ctx.data_opt::<Arc<Principal>>().ok_or("unauthenticated")?;
                Ok(Some(Value::from(principal.0)))
            })
        },
    ));
    let schema = Schema::build(query.type_name(), None, None)
        .register(query)
        .finish()?;
    let graphql = GraphQlConfig::with_request_data(schema, |extensions, request| match extensions
        .get_shared::<Principal>(
    ) {
        Some(principal) => request.data(principal),
        None => request,
    });

    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3006".to_string());
    let bound = Server::new()
        .gate(DemoGate)
        .graphql(graphql)
        .bind(addr.as_str())
        .await?;
    println!("listening on http://{}", bound.local_addr()?);
    bound.run().await?;
    Ok(())
}

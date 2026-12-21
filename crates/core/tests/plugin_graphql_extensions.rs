//! `Server::graphql` の配線が、ゲートの入れた `RequestExtensions` を
//! `GraphQlConfig::with_request_data` のフックへ渡すことの統合テスト（feature 有効側）。
//!
//! 実際の認証ゲートを使う e2e は `crates/plugin-hub-wiring/tests/graphql_auth.rs`。

#![cfg(feature = "graphql")]

use std::sync::Arc;

use async_graphql::Value;
use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_core::plugin_graphql::GraphQlConfig;
use fandhe_backend_core::{Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Principal(String);

/// `X-User` の値を主体として入れるだけのゲート。ない要求は値を入れずに通す。
struct UserGate;

impl RequestGate for UserGate {
    fn name(&self) -> &'static str {
        "user"
    }
    fn check(
        &self,
        head: &RequestHead,
        _ctx: &GateContext,
        extensions: &mut RequestExtensions,
    ) -> GateOutcome {
        match head.header("x-user") {
            Some(u) if extensions.insert(Principal(u.to_owned())).is_err() => {
                GateOutcome::reject(500, Vec::new())
            }
            _ => GateOutcome::Allow,
        }
    }
}

fn server() -> Server {
    let query =
        Object::new("Query").field(Field::new("me", TypeRef::named(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let p = ctx.data_opt::<Arc<Principal>>();
                Ok(p.map(|p| Value::from(p.0.as_str())))
            })
        }));
    let schema = Schema::build(query.type_name(), None, None)
        .register(query)
        .finish()
        .unwrap();
    Server::new()
        .gate(UserGate)
        .graphql(GraphQlConfig::with_request_data(
            schema,
            |extensions, request| match extensions.get_shared::<Principal>() {
                Some(p) => request.data(p),
                None => request,
            },
        ))
}

#[tokio::test]
async fn gate_values_reach_resolvers_per_request() {
    let body = r#"{"query":"{ me }"}"#;
    let request = |user: Option<&str>| {
        let user = user.map_or(String::new(), |u| format!("X-User: {u}\r\n"));
        format!(
            "POST /graphql HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{user}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    // 1 本の keep-alive 接続で、主体あり・なし・別の主体を続けて送る。
    let raw = [request(Some("alice")), request(None), request(Some("bob"))].concat();
    let (mut client, stream) = tokio::io::duplex(32 * 1024);
    client.write_all(raw.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(&server(), stream).await;
    let mut out = String::new();
    client.read_to_string(&mut out).await.unwrap();
    let out: String = out
        .split_inclusive("\r\n")
        .filter(|l| !l.starts_with("Date: "))
        .collect();

    let ok = |body: &str| {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    let want = [
        ok(r#"{"data":{"me":"alice"}}"#),
        ok(r#"{"data":{"me":null}}"#),
        ok(r#"{"data":{"me":"bob"}}"#),
    ]
    .concat();
    assert_eq!(out, want);
}

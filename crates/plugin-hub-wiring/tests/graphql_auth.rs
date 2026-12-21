//! `JwtGate`・`TenantGate` の検証結果が GraphQL の resolver へ届く経路の e2e テスト。
//!
//! 実際のゲートと署名済みトークンを使い、`Server::gate` → `RequestExtensions` →
//! `GraphQlConfig::with_request_data` → resolver を接続ループ経由で確かめる。要求間で値が
//! 混ざらないことは、同じ keep-alive 接続の連続した要求と、並行する接続の両方で見る。
//!
//! コアの `graphql` feature を使わない（理由は `Cargo.toml`）ため、`try_handle_graphql` は
//! `Handler` から呼ぶ。`Server::graphql` の配線は `crates/core/tests/plugin_graphql_extensions.rs`
//! が確かめる。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_graphql::Value;
use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B;
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_graphql::{GraphQlConfig, try_handle_graphql};
use fandhe_backend_plugin_hub_wiring::jwt::{
    Algorithm, AllowedAlgorithms, Audiences, GateVerified, Issuer, JwtAuthenticator, JwtGate,
    JwtPolicy, NoExtraClaims, SharedKeySet, TokenType,
};
use fandhe_backend_plugin_hub_wiring::{TenantGate, TenantGateConfig, TenantVerified};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ISS: &str = "https://issuer.example";
type Verified = GateVerified<NoExtraClaims>;

/// テストの実行ごとに作る ES256 の署名鍵。
struct Key(EcdsaKeyPair);

impl Key {
    fn new() -> Self {
        let rng = SystemRandom::new();
        let pk8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        Self(
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pk8.as_ref(), &rng).unwrap(),
        )
    }

    fn keys(&self) -> SharedKeySet {
        let pt = self.0.public_key().as_ref();
        SharedKeySet::from_json(&format!(
            r#"{{"keys":[{{"kty":"EC","kid":"k","alg":"ES256","crv":"P-256","x":"{}","y":"{}"}}]}}"#,
            B.encode(&pt[1..33]),
            B.encode(&pt[33..65])
        ))
        .unwrap()
    }

    fn token(&self, sub: &str, org: &str) -> String {
        let exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 300;
        let msg = format!(
            "{}.{}",
            B.encode(r#"{"alg":"ES256","kid":"k","typ":"at+jwt"}"#),
            B.encode(format!(
                r#"{{"iss":"{ISS}","aud":"api","exp":{exp},"sub":"{sub}","org_id":"{org}"}}"#
            ))
        );
        let sig = self.0.sign(&SystemRandom::new(), msg.as_bytes()).unwrap();
        format!("{msg}.{}", B.encode(sig))
    }
}

fn policy() -> JwtPolicy {
    JwtPolicy::new(
        Issuer::new(ISS).unwrap(),
        Audiences::single("api").unwrap(),
        AllowedAlgorithms::only(Algorithm::Es256),
        TokenType::AccessToken,
    )
}

/// `{ who }` は JwtGate の `sub` と TenantGate の `org_id` を並べて返す。どちらかの値がなければ
/// 固定の文言でエラーにする。読む前に他のタスクへ譲り、並行時の混入を起こしやすくする。
fn graphql() -> GraphQlConfig {
    let query = Object::new("Query").field(Field::new(
        "who",
        TypeRef::named_nn(TypeRef::STRING),
        |ctx| {
            FieldFuture::new(async move {
                tokio::task::yield_now().await;
                let jwt = ctx.data_opt::<Arc<Verified>>().ok_or("unauthenticated")?;
                let tenant = ctx
                    .data_opt::<Arc<TenantVerified>>()
                    .ok_or("unauthenticated")?;
                let sub = jwt.claims().sub().ok_or("unauthenticated")?;
                let org = tenant.tenant().org_id();
                Ok(Some(Value::from(format!("{sub}@{org}"))))
            })
        },
    ));
    let schema = Schema::build(query.type_name(), None, None)
        .register(query)
        .finish()
        .unwrap();
    GraphQlConfig::with_request_data(schema, |extensions, mut request| {
        if let Some(v) = extensions.get_shared::<Verified>() {
            request = request.data(v);
        }
        if let Some(v) = extensions.get_shared::<TenantVerified>() {
            request = request.data(v);
        }
        request
    })
}

/// `POST /graphql` をプラグインへ渡す `Handler`。
struct GraphQl(GraphQlConfig);

impl Handler for GraphQl {
    fn handle(&self, head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        let (config, head, body) = (self.0.clone(), head.clone(), body.to_vec());
        Box::pin(async move {
            match try_handle_graphql(&head, &body, &config).await {
                Some(r) => Response::new(r.status, r.body).with_content_type(r.content_type),
                None => Response::empty(404),
            }
        })
    }
}

fn server(key: &Key) -> Server {
    let jwt = JwtAuthenticator::builder(key.keys(), policy()).build();
    Server::new()
        .gate(JwtGate::<NoExtraClaims>::new(jwt))
        .gate(TenantGate::new(TenantGateConfig::new(key.keys(), policy())))
        .handler(GraphQl(graphql()))
}

fn request(query: &str, token: Option<&str>) -> String {
    let body = format!(r#"{{"query":"{query}"}}"#);
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    format!(
        "POST /graphql HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// 要求をまとめて送り、`Date` 行を除いた応答の全バイトを返す。
async fn roundtrip(server: &Server, raw: &str) -> String {
    let (mut client, stream) = tokio::io::duplex(64 * 1024);
    client.write_all(raw.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = String::new();
    client.read_to_string(&mut out).await.unwrap();
    out.split_inclusive("\r\n")
        .filter(|l| !l.starts_with("Date: "))
        .collect()
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn resolver_reads_jwt_and_tenant_results() {
    let key = Key::new();
    let token = key.token("alice", "org-1");
    let r = roundtrip(&server(&key), &request("{ who }", Some(&token))).await;
    assert_eq!(r, ok(r#"{"data":{"who":"alice@org-1"}}"#));
}

/// 同じ接続で主体を変えて続けて送っても、前の要求の値は残らない。
#[tokio::test]
async fn values_do_not_leak_across_keep_alive_requests() {
    let key = Key::new();
    let a = request("{ who }", Some(&key.token("alice", "org-1")));
    let b = request("{ who }", Some(&key.token("bob", "org-2")));
    let anonymous = request("{ who }", None);
    let r = roundtrip(&server(&key), &format!("{a}{b}{anonymous}{a}")).await;
    let alice = ok(r#"{"data":{"who":"alice@org-1"}}"#);
    let bob = ok(r#"{"data":{"who":"bob@org-2"}}"#);
    let denied = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\n\
                  WWW-Authenticate: Bearer\r\nContent-Length: 25\r\n\r\n{\"error\":\"invalid_token\"}";
    assert_eq!(r, format!("{alice}{bob}{denied}{alice}"));
}

/// 同じ `Server` を共有する並行した接続の間でも混ざらない。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn values_do_not_leak_across_concurrent_connections() {
    let key = Key::new();
    let server = Arc::new(server(&key));
    let tasks: Vec<_> = (0..32)
        .map(|i| {
            let server = server.clone();
            let token = key.token(&format!("user-{i}"), &format!("org-{i}"));
            tokio::spawn(async move {
                let raw = request("{ who }", Some(&token)).repeat(10);
                let want = ok(&format!(r#"{{"data":{{"who":"user-{i}@org-{i}"}}}}"#));
                assert_eq!(roundtrip(&server, &raw).await, want.repeat(10));
            })
        })
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
}

/// ゲートのない構成では、`Authorization` を送っても値は載らない（なりすませない）。
#[tokio::test]
async fn without_gates_resolver_sees_no_identity() {
    let key = Key::new();
    let server = Server::new().handler(GraphQl(graphql()));
    let token = key.token("alice", "org-1");
    let r = roundtrip(&server, &request("{ who }", Some(&token))).await;
    assert_eq!(
        r,
        ok(
            r#"{"data":null,"errors":[{"message":"unauthenticated","locations":[{"line":1,"column":3}]}]}"#
        )
    );
}

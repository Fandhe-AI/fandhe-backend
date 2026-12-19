//! 認証ゲートの検証結果を GraphQL の resolver で読む例（`graphql` feature）。
//!
//! `JwtGate` が `Authorization: Bearer` を検証し、`GraphQlConfig::with_request_data` が検証結果だけを
//! resolver へ渡す。署名鍵は起動のたびに作り、5 分間有効なデモ用トークンを含む curl を表示する
//! （実際のサービスではトークンを表示・記録しないこと）。
//!
//! ```text
//! $ cargo run --example graphql_auth -p fandhe-backend-core --features graphql
//! # 表示された curl を実行すると {"data":{"me":"alice"}} が返る。Authorization を外すと 401。
//! ```

use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use async_graphql::Value;
use async_graphql::dynamic::{Field, FieldFuture, Object, Schema, TypeRef};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B;
use fandhe_backend_core::Server;
use fandhe_backend_core::plugin_graphql::GraphQlConfig;
use fandhe_backend_plugin_jwt::{
    Algorithm, AllowedAlgorithms, Audiences, GateVerified, Issuer, JwtAuthenticator, JwtGate,
    JwtPolicy, NoExtraClaims, SharedKeySet, TokenType,
};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

const ISS: &str = "https://issuer.example";

/// デモ用の JWKS と、`sub` が `alice` のトークンを作る。
fn demo_credentials() -> Result<(String, String), Box<dyn Error>> {
    let rng = SystemRandom::new();
    let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let pk8 = EcdsaKeyPair::generate_pkcs8(alg, &rng).map_err(|_| "鍵の生成に失敗")?;
    let key = EcdsaKeyPair::from_pkcs8(alg, pk8.as_ref(), &rng).map_err(|_| "鍵の読込に失敗")?;
    let point = key.public_key().as_ref();
    let jwks = format!(
        r#"{{"keys":[{{"kty":"EC","kid":"demo","alg":"ES256","crv":"P-256","x":"{}","y":"{}"}}]}}"#,
        B.encode(&point[1..33]),
        B.encode(&point[33..65])
    );
    let exp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 300;
    let msg = format!(
        "{}.{}",
        B.encode(r#"{"alg":"ES256","kid":"demo","typ":"at+jwt"}"#),
        B.encode(format!(
            r#"{{"iss":"{ISS}","aud":"api","exp":{exp},"sub":"alice"}}"#
        ))
    );
    let sig = key.sign(&rng, msg.as_bytes()).map_err(|_| "署名に失敗")?;
    Ok((jwks, format!("{msg}.{}", B.encode(sig))))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let (jwks, token) = demo_credentials()?;
    let policy = JwtPolicy::new(
        Issuer::new(ISS)?,
        Audiences::single("api")?,
        AllowedAlgorithms::only(Algorithm::Es256),
        TokenType::AccessToken,
    );
    let auth =
        JwtAuthenticator::<NoExtraClaims>::builder(SharedKeySet::from_json(&jwks)?, policy).build();

    let query =
        Object::new("Query").field(Field::new("me", TypeRef::named(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                // 値の不在は必ずエラーにする。`ctx.data` のエラーは型名を応答に出すため使わない。
                let verified = ctx
                    .data_opt::<std::sync::Arc<GateVerified>>()
                    .ok_or("unauthenticated")?;
                Ok(verified.claims().sub().map(Value::from))
            })
        }));
    let schema = Schema::build(query.type_name(), None, None)
        .register(query)
        .finish()?;
    let graphql = GraphQlConfig::with_request_data(schema, |extensions, request| match extensions
        .get_shared::<GateVerified>(
    ) {
        Some(verified) => request.data(verified),
        None => request,
    });

    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3006".to_string());
    let bound = Server::new()
        .gate(JwtGate::new(auth))
        .graphql(graphql)
        .bind(addr.as_str())
        .await?;
    println!(
        "curl -s http://{}/graphql -H 'Authorization: Bearer {token}' -d '{{\"query\":\"{{ me }}\"}}'",
        bound.local_addr()?
    );
    bound.run().await?;
    Ok(())
}

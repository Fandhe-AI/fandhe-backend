//! `TenantGate::exempt_cors_preflight` と CORS の併用テスト（実 HTTP 経路）。
//! 判定そのものの網羅は `fandhe_backend_http::preflight` と `plugin-jwt` のテストが担う。

use fandhe_backend_core::{Server, handle_connection};
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_cors::{CorsConfig, preflight_response};
use fandhe_backend_plugin_hub_wiring::jwt::{
    Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtPolicy, TokenType,
};
use fandhe_backend_plugin_hub_wiring::{TenantGate, TenantGateConfig};
use fandhe_backend_routes::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn gate() -> TenantGate {
    let policy = JwtPolicy::new(
        Issuer::new("https://issuer.example").unwrap(),
        Audiences::single("hub-api").unwrap(),
        AllowedAlgorithms::only(Algorithm::Rs256),
        TokenType::AccessToken,
    );
    TenantGate::new(TenantGateConfig::from_jwks_json(r#"{"keys":[]}"#, policy).unwrap())
}

fn server(gate: TenantGate) -> Server {
    let config = CorsConfig::builder()
        .allow_origin("https://app.example")
        .build()
        .unwrap();
    let router = Router::new()
        .route("PUT", "/todos", |_h, _b| {
            Response::new(200, b"REACHED".to_vec())
        })
        .route("OPTIONS", "/todos", |_h, _b| {
            Response::new(200, b"REACHED".to_vec())
        })
        .options_fallback(move |h, allow, _b| preflight_response(h, allow, &config));
    Server::new().gate(gate).handler(router)
}

async fn send(server: &Server, line: &str, headers: &[&str]) -> String {
    let raw = format!(
        "{line} HTTP/1.1\r\nHost: x\r\n{}\r\nConnection: close\r\n\r\n",
        headers.join("\r\n")
    );
    let (mut client, stream) = tokio::io::duplex(32 * 1024);
    client.write_all(raw.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    handle_connection(server, stream).await;
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

#[tokio::test]
async fn preflight_exemption_is_opt_in_and_strict() {
    const APP: &str = "Origin: https://app.example";
    const EVIL: &str = "Origin: https://evil.example";
    const PUT: &str = "Access-Control-Request-Method: PUT";
    let default = server(gate());
    let exempt = server(gate().exempt_cors_preflight());
    // (要求行, ヘッダ, 既定の応答, 免除を有効にしたときの応答)
    let cases: &[(&str, &[&str], u16, u16)] = &[
        ("OPTIONS /todos", &[APP, PUT], 401, 204),
        ("OPTIONS /todos", &[EVIL, PUT], 401, 403),
        ("OPTIONS /todos", &[APP], 401, 401),
        ("OPTIONS /todos", &[APP, APP, PUT], 401, 401),
        ("OPTIONS /todos", &["Origin:", PUT], 401, 401),
        (
            "OPTIONS /todos",
            &[APP, PUT, "Upgrade: websocket"],
            401,
            401,
        ),
        (
            "OPTIONS /todos",
            &[APP, PUT, "Authorization: Bearer x"],
            401,
            401,
        ),
        ("PUT /todos", &[APP, PUT], 401, 401),
    ];
    for (line, headers, before, after) in cases {
        for (s, want) in [(&default, before), (&exempt, after)] {
            let r = send(s, line, headers).await;
            assert!(
                r.starts_with(&format!("HTTP/1.1 {want} ")),
                "{line} {headers:?}: {r}"
            );
            assert!(!r.contains("REACHED"), "{line} {headers:?}: {r}");
        }
    }
}

//! NFR-6「リンクコストのみ」計測専用の最小サーバ。
//!
//! `hub_service_demo.rs` は `/items` 系ハンドラ・JWKS 注入・RSA 鍵・シードストアを持つため、
//! その `GET /` を計測するとアプリケーション層のオーバーヘッドが混入し得る。
//! 本 example は `minimal.rs`（ベースライン）と同一の `GET /`（200・同一 body）のみを持ち、
//! `FANDHE_BACKEND_HUB_GATE=off` 未設定時のみ空 JWKS（`{"keys":[]}`）と固定ポリシーで構成した
//! `TenantGate` を登録する。配線は `hub_service_demo.rs` の
//! `// --- wiring:begin --- 〜 // --- wiring:end ---` 区間と同型。
//!
//! `benches/hub-nfr6-bench.sh` の主計測（`FANDHE_BACKEND_HUB_GATE=off` によるリンクコスト
//! 分離計測）は本 example をベースラインと比較する。ゲート有効 + 有効トークン時の
//! opt-in コスト参考値（PASS/FAIL 判定には使わない）は実トークンを要するため
//! `hub_service_demo.rs` を手動計測で使う（`docs/acceptance/req9-hub-wiring.md` 参照）。
//!
//! ```bash
//! cargo build --release -p fandhe-backend-plugin-hub-wiring --example hub_link_only
//! FANDHE_BACKEND_HUB_GATE=off ./target/release/examples/hub_link_only &
//! curl -v http://127.0.0.1:3101/   # 200 応答（無関係パス、minimal と同一 body）
//! ```

use std::env;

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_hub_wiring::jwt::{
    Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtPolicy, TokenType,
};
use fandhe_backend_plugin_hub_wiring::{TenantGate, TenantGateConfig};
use fandhe_backend_routes::Router;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    // `examples/minimal.rs` の `GET /` と完全に同一の応答形状にする
    // （ベースラインとの差分がリンクコストのみになるようにするための前提、
    // `hub_service_demo.rs` の同種コメントと同じ理由）。
    let router = Router::new().route("GET", "/", |_head, _body| {
        Response::new(200, b"fandhe-backend: minimal example\n".to_vec())
    });

    // --- wiring:begin ---
    // 実データ・実トークンを持たないため空 JWKS で構成する（鍵ローテーション・
    // 認証成否は本 example の計測範囲外。`TenantGateConfig::from_jwks_json` の
    // doctest と同一の `{"keys":[]}`）。
    let policy = JwtPolicy::new(
        Issuer::new("https://link-only.example").expect("valid issuer"),
        Audiences::single("link-only").expect("valid audience"),
        AllowedAlgorithms::only(Algorithm::Rs256),
        TokenType::AccessToken,
    );
    let config = TenantGateConfig::from_jwks_json(r#"{"keys":[]}"#, policy)
        .expect("空 JWKS の構築は静的に妥当なので必ず成功する");
    let mut server = Server::new();
    if env::var("FANDHE_BACKEND_HUB_GATE").as_deref() != Ok("off") {
        server = server.gate(TenantGate::new(config));
    }
    // --- wiring:end ---

    let server = server.handler(router);

    // hub_service_demo（3100）と衝突しないポートを使う（同時起動の可能性は
    // 低いが、benches/hub-nfr6-bench.sh 以外からの手動起動も考慮する）。
    let bound = server.bind("127.0.0.1:3101").await?;
    println!("hub_link_only: listening on http://{}", bound.local_addr()?);
    bound.run().await
}

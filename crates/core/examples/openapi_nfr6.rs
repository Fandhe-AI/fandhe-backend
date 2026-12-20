//! `openapi` feature の NFR-6 計測専用サーバ（production 配線には触れない）。
//!
//! `Server::openapi` を登録し、`examples/minimal.rs` と同じルート（`GET /`・`GET /health`）を提供する。
//! `benches/openapi-nfr6-bench.sh` が、feature 無効の `examples/minimal.rs` と `/health` の RPS・p95 を比べる。
//! スレッド数の差を測らないよう、ランタイムは `minimal.rs` と同じ `current_thread` に固定する。
//!
//! 動作確認手順:
//! ```text
//! $ cargo run --release --example openapi_nfr6 -p fandhe-backend-core --features openapi
//! $ curl -v http://127.0.0.1:3012/health        # 200 応答（無関係パス）
//! $ curl -v http://127.0.0.1:3012/openapi.json  # 200 応答（プラグインが返す）
//! ```

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let router = Router::new()
        .route("GET", "/", |_head, _body| {
            Response::new(200, b"fandhe-backend: openapi nfr6 example\n".to_vec())
        })
        .route("GET", "/health", |_head, _body| {
            Response::new(200, b"ok\n".to_vec())
        });

    let server = Server::new().handler(router).openapi();
    let bound = server.bind("127.0.0.1:3012").await?;
    println!("listening on http://{}", bound.local_addr()?);
    bound.run().await
}

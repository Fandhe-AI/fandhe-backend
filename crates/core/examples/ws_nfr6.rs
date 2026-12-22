//! `websocket` feature の NFR-6 計測専用サーバ（production 配線には触れない）。
//!
//! `Server::websocket` へ [`WebSocketConfig`] を登録した構成で `examples/minimal.rs` と同一の
//! `GET /health`（`fandhe_backend_routes::Router`）を提供する。`docs/acceptance/req4-websocket.md`
//! （REQ-4 受け入れ基準: 無関係パスへの RPS・レイテンシ影響が誤差範囲内）が、本 example と
//! `examples/minimal.rs`（feature 無効のベースライン）の `/health` への RPS・p95 の比を検証する。
//!
//! `current_thread` に固定する理由: ベースライン `examples/minimal.rs` が `current_thread` で動くため、
//! スレッド数が違うと RPS 差が feature の実処理コストでなくランタイム構成の差に支配される
//! （マルチスレッドの `ws_echo.rs` を流用すると実際に起きた。`benches/reports/task-4.4-ws-latency.md`）。
//!
//! `UpgradeHandler::matches` がパス（既定 `/ws`）・`GET`・`Upgrade: websocket` を調べ、すべて一致した要求だけを
//! `plugin::try_handle_upgrade` が引き受ける。`/health` はパスの不一致で外れ、`Handler` へ進む
//! （`crates/plugin-websocket/src/handshake.rs` の `matches`）。
//!
//! 動作確認手順:
//! ```text
//! $ cargo run --release --example ws_nfr6 -p fandhe-backend-core --features websocket
//! $ curl -v http://127.0.0.1:3009/health   # 200 応答（無関係パス）
//! ```

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::WebSocketConfig;
use fandhe_backend_routes::Router;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let router = Router::new().route("GET", "/health", |_head, _body| {
        Response::new(200, b"ok\n".to_vec())
    });

    let server = Server::new()
        .handler(router)
        .websocket(WebSocketConfig::default());
    let bound = server.bind("127.0.0.1:3009").await?;
    println!("listening on http://{}", bound.local_addr()?);
    bound.run().await
}

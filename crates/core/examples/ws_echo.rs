//! 10,000 同時 WebSocket 接続の負荷試験・RSS 再計測用サーバ（計測専用 example）。
//!
//! `benches/bench-ws-load.sh` が `crates/axum-ref`（`ws` feature 有効）と対で起動し、同一の負荷
//! （`crates/ws-load-client`）を掛けて接続あたり RSS 増分を比較する。production 配線には触れない。
//!
//! `GET /health` は `benches/lib/common.sh` の `wait_for_health` が起動検知に使う。`GET /ws`（既定パス）は
//! `crates/plugin-websocket/src/session.rs` の `run_session`（既定ハンドラ `EchoHandler`）が処理する。
//!
//! 環境変数（既定は 10,000 同時接続 + 監視用ヘルスチェック接続の余裕を見込んだ値）:
//! - `BIND_ADDR`: 待受アドレス（既定 `127.0.0.1:3007`）。外部公開は呼び出し側の責任で明示指定する
//!   （ループバック限定が既定。`.claude/rules/security.md` の攻撃表面最小化）
//! - `MAX_CONNECTIONS`: 同時接続数上限（既定 10,100）。`DEFAULT_MAX_CONNECTIONS`（`crates/core/src/server.rs`、
//!   10,000）は WS ちょうど 10,000 本でヘルスチェック接続の余裕がないため、計測専用に引き上げる
//!
//! 動作確認手順:
//! ```text
//! $ cargo run --release --example ws_echo -p fandhe-backend-core --features websocket
//! $ curl -v http://127.0.0.1:3007/health   # 200 応答
//! ```

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_websocket::WebSocketConfig;
use fandhe_backend_routes::Router;

/// `MAX_CONNECTIONS` env を読み、不正値（非数値・`0`）は既定 10,100
/// （10,000 WS 接続 + 監視用ヘルスチェック接続の余裕）へフォールバックする。
/// 計測シナリオ切替のためだけの最小パースであり、production の設定入力
/// 経路ではない（`examples/tracing_nfr.rs` の `sample_interval_from_env` と
/// 同一方針）。
fn max_connections_from_env() -> usize {
    const DEFAULT: usize = 10_100;
    std::env::var("MAX_CONNECTIONS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> std::io::Result<()> {
    let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3007".to_string());

    let router = Router::new().route("GET", "/health", |_head, _body| {
        Response::new(200, b"ok\n".to_vec())
    });

    let server = Server::new()
        .handler(router)
        .max_connections(max_connections_from_env())
        .websocket(WebSocketConfig::default());
    let bound = server.bind(&bind_addr).await?;
    println!("listening on http://{}", bound.local_addr()?);
    bound.run().await
}

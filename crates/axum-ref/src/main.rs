//! axum を性能・フットプリント・攻撃表面の継続比較用参照実装として運用するバイナリ。
//!
//! # このクレートの役割
//!
//! REQ-1 の axum 比基準（RPS・p95/p99・アイドル RSS・バイナリサイズ・起動時間）の
//! 比較対象として `benches/*.sh` から起動される。エンドポイント集合・レスポンス形式・
//! エラー応答は `docs/spec/03-poc/fullscratch-performance/axum-ref`（PoC-2）と等価に
//! 保ち、axum だけ現行安定版（0.8 系、`/{name}` 構文。PoC は 0.7・`/:name`）へ追随する。
//!
//! # workspace 内での位置づけ
//!
//! `crates/core` と独立し、依存はここで完結する（.claude/rules/pay-for-what-you-use.md）。
//! `cargo tree -p fandhe-backend-core` に axum/tokio 等が現れないことが前提。
//! workspace の依存方向規約（依存方向: server → routes → http::*）の**外側**にあり、
//! workspace 内 path 依存を持ってはならない（検証は `scripts/dep-direction-check.sh`）。
//!
//! # セキュリティ考慮
//!
//! 既定バインドは `127.0.0.1:3001`（ループバック限定）。環境変数 `BIND_ADDR`（`host:port`）
//! で上書きできるが、外部公開は呼び出し側の責任で明示的に指定すること。

use axum::{
    Router,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Json},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

#[cfg(feature = "ws")]
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};

/// `POST /echo` のリクエスト/レスポンス body。
///
/// PoC-2 と同一スキーマを維持し、フルスクラッチコアとの比較時に
/// レスポンス形式差を計測ノイズとして持ち込まないようにする。
#[derive(Debug, Serialize, Deserialize)]
struct EchoBody {
    message: String,
}

/// `GET /users/{id}` の正常応答 body。
#[derive(Debug, Serialize)]
struct UserResponse {
    id: u64,
    name: String,
}

/// 異常系（400 Bad Request）の共通エラー body。
#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

/// 大応答軸（#1091）の固定 JSON 本文（約 3 KB）。全比較実装で同じ生成手順・同じバイト列にする。
fn large_body() -> String {
    let mut s = String::from("[");
    for i in 0..24u32 {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            r#"{{"id":{i},"name":"item-{i:03}","description":"fixed payload for the large response axis","tags":["alpha","beta","gamma"],"active":true,"score":{}.5}}"#,
            i * 7
        ));
    }
    s.push(']');
    s
}

/// 大応答軸（#1091）の追加レスポンスヘッダ 10 本。全比較実装で同一。
const LARGE_HEADERS: [(&str, &str); 10] = [
    ("cache-control", "public, max-age=300"),
    ("etag", "\"bench-large-v1\""),
    ("vary", "Accept-Encoding"),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("strict-transport-security", "max-age=31536000"),
    ("content-security-policy", "default-src 'none'"),
    ("permissions-policy", "geolocation=()"),
    ("x-request-id", "0123456789abcdef0123456789abcdef"),
];

/// 大応答の本文キャッシュ。起動後 1 回だけ生成する。
static LARGE_BODY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// `GET /bench/large`: 約 3 KB の JSON + 追加ヘッダ 10 本（#1091 の大応答軸）。
async fn large() -> impl IntoResponse {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    );
    for (name, value) in LARGE_HEADERS {
        headers.insert(
            axum::http::HeaderName::from_static(name),
            axum::http::HeaderValue::from_static(value),
        );
    }
    (headers, LARGE_BODY.get_or_init(large_body).as_str())
}

/// ヘルスチェック用エンドポイント。
///
/// `benches/*.sh` がサーバ起動完了を検知するためにポーリングする対象でもある
/// （起動時間計測・ウォームアップ完了判定の両方で使用）。
async fn health() -> &'static str {
    "OK"
}

/// 挨拶文字列を返すだけの軽量エンドポイント（RPS 計測のベースライン用）。
async fn hello(Path(name): Path<String>) -> String {
    format!("Hello, {name}!")
}

/// パスパラメータの数値パースを経る JSON 応答エンドポイント。
///
/// `id` のパース失敗は 400 で拒否する（入力検証、.claude/rules/security.md）。
async fn get_user(Path(id_str): Path<String>) -> impl IntoResponse {
    match id_str.parse::<u64>() {
        Ok(id) => (
            StatusCode::OK,
            Json(UserResponse {
                id,
                name: format!("User {id}"),
            }),
        )
            .into_response(),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: "invalid id".to_string(),
            }),
        )
            .into_response(),
    }
}

/// JSON body の受信・再エコーエンドポイント（POST 経路・body 抽出の計測用）。
///
/// 不正 JSON は 400 で拒否する。受信した body はそのまま文字列連結せず
/// serde_json 経由で再シリアライズするのみで、生エコーによるインジェクションを避ける。
async fn echo(
    body: Result<Json<EchoBody>, axum::extract::rejection::JsonRejection>,
) -> impl IntoResponse {
    match body {
        Ok(Json(payload)) => (StatusCode::OK, Json(payload)).into_response(),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: "invalid json body".to_string(),
            }),
        )
            .into_response(),
    }
}

/// `GET /ws`（`ws` feature 限定、TASK-4.3 / #24）の WebSocket アップグレード入口。
///
/// `fandhe-backend-plugin-websocket::session::run_echo_session`（`crates/plugin-websocket`）と
/// 等価な意味論（Text/Binary はそのままエコー、Close 受信でループを終える）に
/// 保つことで、`benches/bench-ws-load.sh` の fullscratch/axum 比較を機能差ではなく
/// 実装差（RSS・CPU）のみに帰属させる。Ping/Pong は axum の内部実装
/// （tokio-tungstenite 由来）が自動応答するため、ここでは明示処理しない
/// （`run_echo_session` の Ping/Pong 無視と同一の建て付け）。
#[cfg(feature = "ws")]
async fn ws_echo(ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(ws_echo_session)
}

/// アップグレード成立後のエコーループ本体（`ws_echo` から呼ばれる）。
///
/// 呼び出し元は 1 接続につき 1 タスク（axum が upgrade 済みソケットごとに
/// spawn する）。I/O エラー・Close フレームでループを抜け、接続を閉じる。
#[cfg(feature = "ws")]
async fn ws_echo_session(mut socket: WebSocket) {
    use axum::extract::ws::Message;

    while let Some(Ok(message)) = socket.recv().await {
        match message {
            WsMessage::Text(_) | WsMessage::Binary(_) => {
                if socket.send(message).await.is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            // Ping/Pong は axum 内部（tokio-tungstenite）が自動応答するため無視する
            // （`run_echo_session` と同一方針）。
            Message::Ping(_) | Message::Pong(_) => {}
        }
    }
}

/// axum ルーターを構築する。
///
/// 本体（`main`）とテスト（`tests::routes_*`）の両方から呼ばれる共通の組み立て口。
/// axum 0.8 のパス構文は `{name}` 形式（0.7 以前の `:name` から変更）。
/// `ws` feature 有効時のみ `/ws` route を追加する（既定ビルドは従来どおり）。
fn app() -> Router {
    let router = Router::new()
        .route("/health", get(health))
        .route("/bench/large", get(large))
        .route("/hello/{name}", get(hello))
        .route("/users/{id}", get(get_user))
        .route("/echo", post(echo));
    #[cfg(feature = "ws")]
    let router = router.route("/ws", get(ws_echo));
    router
}

/// 計測用の listen backlog。`BENCH_LISTEN_BACKLOG` で上書きでき、既定は core-bench・actix-ref と同じ 1024。
/// `TcpListener::bind` は 128 固定のため使わない（ADR-1 の比較条件をそろえる、`docs/design/listen-backlog-default.md`）。
fn listen_backlog() -> u32 {
    parse_backlog(std::env::var("BENCH_LISTEN_BACKLOG").ok().as_deref())
}

/// 環境変数の値から backlog を決める。未設定・不正値は 1024。
fn parse_backlog(value: Option<&str>) -> u32 {
    value.and_then(|v| v.parse::<u32>().ok()).unwrap_or(1024)
}

/// `addr` を解決し、候補を順に試して最初に listen できたリスナーを返す（全滅時は最後のエラー）。
/// `SO_REUSEADDR` は `TcpListener::bind` と同じく Unix で有効にする。
async fn bind_listener(addr: &str, backlog: u32) -> std::io::Result<tokio::net::TcpListener> {
    let mut last_err = None;
    for addr in tokio::net::lookup_host(addr).await? {
        match listen_on(addr, backlog) {
            Ok(listener) => return Ok(listener),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "アドレスを解決できない")
    }))
}

fn listen_on(addr: std::net::SocketAddr, backlog: u32) -> std::io::Result<tokio::net::TcpListener> {
    let socket = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    socket.listen(backlog)
}

#[tokio::main]
async fn main() {
    // 既定でループバックのみにバインドし、計測専用バイナリを外部公開しない
    // （攻撃表面最小化、.claude/rules/security.md）。
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3001".to_string());
    let backlog = listen_backlog();
    let listener = bind_listener(&addr, backlog)
        .await
        .unwrap_or_else(|e| panic!("axum-ref: failed to bind {addr}: {e}"));
    println!("axum-ref listening on {addr} (backlog {backlog})");
    axum::serve(listener, app())
        .await
        .unwrap_or_else(|e| panic!("axum-ref: server error: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn bind_listener_listens_with_given_backlog() {
        // backlog を渡せる経路で listen でき、接続を受理できること（実効値は kernel 依存のため値は検証しない）。
        let listener = bind_listener("127.0.0.1:0", 1024).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _client = tokio::net::TcpStream::connect(addr).await.unwrap();
        listener.accept().await.unwrap();
    }

    #[tokio::test]
    async fn bind_listener_rejects_invalid_addr() {
        assert!(bind_listener("not-an-addr", 1024).await.is_err());
    }

    #[test]
    fn parse_backlog_default_override_and_invalid() {
        assert_eq!(parse_backlog(None), 1024);
        assert_eq!(parse_backlog(Some("128")), 128);
        assert_eq!(parse_backlog(Some("abc")), 1024);
        assert_eq!(parse_backlog(Some("")), 1024);
    }

    #[tokio::test]
    async fn routes_health() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn routes_large_has_json_body_and_extra_headers() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/bench/large")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        for (name, value) in LARGE_HEADERS {
            assert_eq!(response.headers().get(name).unwrap(), value, "{name}");
        }
        let expected_len = large_body().len();
        assert_eq!(
            response.headers().get("content-length").unwrap(),
            &expected_len.to_string(),
            "content-length"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), large_body().as_bytes());
        assert_eq!(body.len(), expected_len);
    }

    #[tokio::test]
    async fn routes_hello() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/hello/world")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn routes_users_valid_id() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/users/42")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn routes_users_invalid_id() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/users/abc")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn routes_echo_valid_json() {
        let response = app()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/echo")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"message":"hi"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn routes_echo_invalid_json() {
        let response = app()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/echo")
                    .header("content-type", "application/json")
                    .body(Body::from("not json"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    // `ws` feature 有効時のみコンパイルする回帰テスト（feature-flow-check.sh の
    // 「src 変更にはテスト追加必須」要件を満たす。実接続は
    // `benches/bench-ws-load.sh` 側の統合的な確認に委ね、ここでは非 Upgrade
    // リクエストが 400 系で拒否されることのみを検証する軽量なユニットテストに
    // 留める）。
    #[cfg(feature = "ws")]
    #[tokio::test]
    async fn routes_ws_without_upgrade_headers_is_rejected() {
        let response = app()
            .oneshot(Request::builder().uri("/ws").body(Body::empty()).unwrap())
            .await
            .unwrap();
        // axum の WebSocketUpgrade extractor は Upgrade ヘッダ欠落を 400 として拒否する。
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn routes_unknown_path() {
        let response = app()
            .oneshot(Request::builder().uri("/nope").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

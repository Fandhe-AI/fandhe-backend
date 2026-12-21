//! `crates/core` の性能受け入れ計測用サーバ（`benches/bench-accept.sh` の `CORE_BIN`）。
//!
//! axum-ref（`crates/axum-ref/src/main.rs`）と機能等価な 4 エンドポイント（`GET /health` /
//! `GET /hello/{name}` / `GET /users/{id}` / `POST /echo`）を `fandhe_backend_core::Handler` の
//! 直接実装で提供する。`fandhe_backend_routes::Router` を介さず、プレフィックスマッチの手書き
//! ディスパッチを使う。
//!
//! - ハーネス契約: `benches/lib/common.sh` が `BIND_ADDR=host:port` で起動し、`GET /health` が 200 を
//!   返した時点で起動完了とみなす（axum-ref と同一）。既定はループバック `127.0.0.1:3002`
//!   （axum-ref の 3001 と衝突回避。計測専用のため外部公開しない。`.claude/rules/security.md`）
//! - 依存: JSON 処理の serde/serde_json は `[dev-dependencies]` のみで、lib の依存グラフへ波及しない
//! - 機能差: axum の `Path` と違いパーセントデコードしない。計測対象 URL では差が出ない
//!
//! 動作確認:
//! ```text
//! $ cargo run --example core-bench -p fandhe-backend-core
//! $ curl -v http://127.0.0.1:3002/health
//! $ curl -v http://127.0.0.1:3002/hello/world
//! $ curl -v http://127.0.0.1:3002/users/42
//! $ curl -v http://127.0.0.1:3002/users/abc     # 400
//! $ curl -v -X POST http://127.0.0.1:3002/echo -d '{"message":"hi"}'
//! $ curl -v -X POST http://127.0.0.1:3002/health # 405
//! $ curl -v http://127.0.0.1:3002/missing        # 404
//! ```

use fandhe_backend_core::{Handler, Server};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use serde::{Deserialize, Serialize};

/// `POST /echo` のリクエスト/レスポンス body。`crates/axum-ref/src/main.rs` の
/// `EchoBody` と同一スキーマを維持し、比較対象間でレスポンス形式差を計測ノイズ
/// として持ち込まないようにする。
#[derive(Debug, Serialize, Deserialize)]
struct EchoBody {
    message: String,
}

/// `GET /users/{id}` の正常応答 body（axum-ref `UserResponse` と同一スキーマ）。
#[derive(Debug, Serialize)]
struct UserResponse {
    id: u64,
    name: String,
}

/// 異常系（400 Bad Request）の共通エラー body（axum-ref `ErrorBody` と同一スキーマ）。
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

/// 大応答（#1091）の本文キャッシュ。起動後 1 回だけ生成する。
static LARGE_BODY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// axum-ref と機能等価な 4 エンドポイントをプレフィックスマッチで振り分ける
/// `Handler`（`fandhe_backend_core::server::Handler` 拡張点の実装。
/// モジュール冒頭の doc「このバイナリの役割」を参照）。
struct BenchHandler;

impl BenchHandler {
    /// `prefix` を除いた残りが「空でない・`/` を含まない」単一セグメントで
    /// あることを検証して返す（`/hello/{name}` `/users/{id}` 共通の抽出処理）。
    /// axum の `Path` と異なりパーセントデコードは行わない（モジュール冒頭の
    /// doc「axum-ref との既知の機能差」を参照）。
    fn single_segment_after<'a>(target: &'a str, prefix: &str) -> Option<&'a str> {
        let rest = target.strip_prefix(prefix)?;
        if rest.is_empty() || rest.contains('/') {
            None
        } else {
            Some(rest)
        }
    }

    fn health() -> Response {
        Response::new(200, b"OK".to_vec())
    }

    /// `GET /bench/large`: 約 3 KB の JSON + 追加ヘッダ 10 本（#1091 の大応答軸）。
    fn large() -> Response {
        let body = LARGE_BODY.get_or_init(large_body).as_bytes().to_vec();
        let mut res = Response::new(200, body).with_content_type("application/json");
        for (name, value) in LARGE_HEADERS {
            res = match res.with_header(name, value) {
                Ok(r) => r,
                Err(_) => return Response::empty(500),
            };
        }
        res
    }

    fn hello(name: &str) -> Response {
        Response::new(200, format!("Hello, {name}!").into_bytes())
    }

    fn users(id_str: &str) -> Response {
        match id_str.parse::<u64>() {
            Ok(id) => {
                let payload = UserResponse {
                    id,
                    name: format!("User {id}"),
                };
                // SAFETY 不要（`unsafe` なし）: serde_json::to_vec は構造体
                // シリアライズのみで失敗しうるのは writer エラー時のみ
                // （`Vec<u8>` writer は失敗しない）。`unwrap_or_else` で
                // ライブラリ境界を越えて panic させない（.claude/rules/coding-rust.md）。
                let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
                Response::new(200, body).with_content_type("application/json")
            }
            Err(_) => {
                let payload = ErrorBody {
                    error: "invalid id".to_string(),
                };
                let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
                Response::new(400, body).with_content_type("application/json")
            }
        }
    }

    fn echo(body: &[u8]) -> Response {
        match serde_json::from_slice::<EchoBody>(body) {
            Ok(payload) => {
                // 受信 body を生転写せず serde_json 経由で再シリアライズする
                // （レスポンス分割・生エコーによるインジェクション回避、
                // axum-ref `echo` と同一方針。.claude/rules/security.md）。
                let out = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
                Response::new(200, out).with_content_type("application/json")
            }
            Err(_) => {
                let payload = ErrorBody {
                    error: "invalid json body".to_string(),
                };
                let out = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
                Response::new(400, out).with_content_type("application/json")
            }
        }
    }
}

impl Handler for BenchHandler {
    // イシュー #315: `Handler::handle` は boxed-future 契約。本ハンドラの本体は
    // 純粋な同期処理（ルーティング分岐 + JSON 直列化のみ）のため、`Response` を
    // 同期的に組み立ててから `std::future::ready` で包む（ベンチ対象のロジック・
    // 計測条件は変更しない、`docs/design/async-handler.md` 6 節の移行方針）。
    // `return` を含む既存のルーティング分岐をそのまま保つため、即時呼び出し
    // クロージャ（IIFE）で `Response` を組み立ててから包む。
    fn handle(&self, head: &RequestHead, body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        let response = (|| {
            let method = head.method();
            let target = head.target();

            if target == "/health" {
                return if method == "GET" {
                    Self::health()
                } else {
                    Response::empty(405)
                };
            }

            if target == "/bench/large" {
                return if method == "GET" {
                    Self::large()
                } else {
                    Response::empty(405)
                };
            }

            if let Some(name) = Self::single_segment_after(target, "/hello/") {
                return if method == "GET" {
                    Self::hello(name)
                } else {
                    Response::empty(405)
                };
            }

            if let Some(id_str) = Self::single_segment_after(target, "/users/") {
                return if method == "GET" {
                    Self::users(id_str)
                } else {
                    Response::empty(405)
                };
            }

            if target == "/echo" {
                return if method == "POST" {
                    Self::echo(body)
                } else {
                    Response::empty(405)
                };
            }

            Response::empty(404)
        })();
        Box::pin(std::future::ready(response))
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    // axum-ref（マルチスレッドランタイム、`#[tokio::main]`）と同条件に揃え、
    // ランタイム構成差を計測ノイズにしない（`docs/spec/03-poc` の教訓、
    // `crates/core/Cargo.toml` の `ws_nfr6` example doc も同種の注意を参照）。
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3002".to_string());
    // listen backlog（イシュー #1260）。ライブラリの既定は 1024（#1283）で、この example は比較対象
    // （actix-ref・axum-ref）と条件をそろえるため明示する。128 では、
    // 接続を毎回張り直す負荷で同時接続数が 128 を超えると accept キューがあふれ、SYN の再送待ち
    // （約 1 秒）の尾部遅延と接続エラーが出る。`BENCH_LISTEN_BACKLOG` で上書きできる（例: 128 で再現）。
    let backlog = std::env::var("BENCH_LISTEN_BACKLOG")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1024);
    let server = Server::new().handler(BenchHandler).listen_backlog(backlog);
    let bound = server.bind(&addr).await?;
    println!("core-bench listening on {}", bound.local_addr()?);
    // SIGTERM / SIGINT で `run_until` を抜けて正常終了する。計装ビルド（PGO の `-Cprofile-generate`・
    // BOLT の `-instrument`）はプロセスの正常終了時にだけプロファイルを書き出すため、シグナルで
    // 即死すると採取が空になる（イシュー #1139）。計測対象の処理経路（受理・ハンドラ）は変えない。
    bound.run_until(shutdown_signal()).await
}

/// SIGTERM か SIGINT（Ctrl-C）のどちらかを受けるまで待つ。シグナルの登録に失敗したら即座に抜けず
/// 待ち続ける（登録失敗で意図せず停止すると計測が崩れるため。プロセスは従来どおり強制終了で止められる）。
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut term), Ok(mut int)) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                }
            }
            _ => std::future::pending::<()>().await,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    /// テスト専用: 生の HTTP リクエストヘッドをパースして `RequestHead` を得る。
    /// `fandhe_backend_http::request::parse_request_head`（sans-IO パーサ）に委譲するだけの
    /// 薄いヘルパーで、`BenchHandler::handle` をソケットなしで直接検証できる
    /// ようにする（TASK-1.6-3 / #168 の等価性テストの共通基盤）。
    fn head_of(raw: &str) -> RequestHead {
        match parse_request_head(raw.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("incomplete request head in test fixture"),
        }
    }

    fn status_of(response: &Response) -> u16 {
        response.status
    }

    fn body_str(response: &Response) -> String {
        String::from_utf8(response.body.clone()).unwrap()
    }

    #[tokio::test]
    async fn health_returns_200_ok() {
        let head = head_of("GET /health HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 200);
        assert_eq!(body_str(&response), "OK");
    }

    #[tokio::test]
    async fn large_returns_json_body_and_extra_headers() {
        let head = head_of("GET /bench/large HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 200);
        assert_eq!(body_str(&response), large_body());
        let wire = String::from_utf8(response.serialize(true)).unwrap();
        assert!(wire.contains("Content-Type: application/json\r\n"));
        // Content-Length は実際の本文のバイト数と一致する（ワイヤ上の値で検証する）
        assert!(wire.contains(&format!("Content-Length: {}\r\n", large_body().len())));
        for (name, value) in LARGE_HEADERS {
            assert!(
                wire.to_ascii_lowercase()
                    .contains(&format!("{name}: {}\r\n", value.to_ascii_lowercase())),
                "{name} が応答に無い"
            );
        }
        let head = head_of("POST /bench/large HTTP/1.1\r\nHost: h\r\n\r\n");
        let r405 = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&r405), 405);
        assert!(r405.body.is_empty());
        let wire = String::from_utf8(r405.serialize(true))
            .unwrap()
            .to_ascii_lowercase();
        assert!(wire.contains("content-length: 0\r\n"), "{wire}");
        assert!(!wire.contains("content-type:"), "{wire}");
    }

    #[tokio::test]
    async fn health_wrong_method_returns_405() {
        let head = head_of("POST /health HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 405);
    }

    #[tokio::test]
    async fn hello_returns_greeting() {
        let head = head_of("GET /hello/world HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 200);
        assert_eq!(body_str(&response), "Hello, world!");
    }

    #[tokio::test]
    async fn users_valid_id_returns_200_json() {
        let head = head_of("GET /users/42 HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 200);
        let parsed: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(parsed["id"], 42);
        assert_eq!(parsed["name"], "User 42");
    }

    #[tokio::test]
    async fn users_invalid_id_returns_400_json() {
        let head = head_of("GET /users/abc HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 400);
        let parsed: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(parsed["error"], "invalid id");
    }

    #[tokio::test]
    async fn echo_valid_json_roundtrips() {
        let head = head_of("POST /echo HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, br#"{"message":"hi"}"#).await;
        assert_eq!(status_of(&response), 200);
        let parsed: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(parsed["message"], "hi");
    }

    #[tokio::test]
    async fn echo_invalid_json_returns_400() {
        let head = head_of("POST /echo HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"not json").await;
        assert_eq!(status_of(&response), 400);
        let parsed: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(parsed["error"], "invalid json body");
    }

    #[tokio::test]
    async fn unknown_path_returns_404() {
        let head = head_of("GET /nope HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = BenchHandler.handle(&head, b"").await;
        assert_eq!(status_of(&response), 404);
    }
}

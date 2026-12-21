//! fandhe-backend の実運用形サンプル ToDo API テンプレート。
//!
//! `crates/core/examples/todo_async.rs`（CRUD 本体）を土台に、複数 feature の配線を 1 つに
//! まとめた雛形。複製・改変して出発点にする（root workspace から独立した standalone crate、
//! `templates/app/Cargo.toml` の doc 参照）。
//! 個々の feature の単独サンプルは各 crate の example（`cors_demo.rs`・`compression_demo.rs`・
//! `static_demo.rs`・`openapi_custom_doc.rs`）を参照する。
//!
//! # 使い方
//!
//! ```text
//! $ cd templates/app
//! $ cargo run
//! ```
//!
//! 起動後 <http://127.0.0.1:3000/index.html> で ToDo UI（`static/index.html`、起動時に読み込んで `GET /index.html` で配信）を開ける。
//!
//! # 環境変数
//!
//! - `PORT`: 待ち受けポート（既定 3000、`0` で空きポート。実アドレスは起動時の stdout に出る）
//! - `STATIC_DIR`: 静的ファイルのディレクトリ（既定は `<クレート>/static`）。空文字は未設定と同じ。
//!   バイナリを別の場所へ移すときはこれで配信元を指す。`index.html` が読めなければ起動を拒否する。`openapi.json` はバイナリに埋め込み済み
//!
//! # 停止
//!
//! unix は SIGTERM と SIGINT、それ以外は Ctrl-C で新しい接続の受け付けを止め、処理中の要求を
//! `shutdown_grace_period`（10 秒）まで待って終了する。超えた接続は閉じる。
//!
//! # 組み込んだ feature
//!
//! - CRUD 本体: `route_async` / `route_param_async`（`Arc<RwLock<...>>` 共有状態）
//! - `cors`: `Router::options_fallback` + `Server::cors` の 2 層構成。`compression`: `Server::compression`（gzip）
//! - UI: `static/index.html` を起動時に読み、完全一致の `GET /index.html` だけで配信（`STATIC_DIR` 配下の他ファイルは配信しない）。`openapi`: `Server::openapi_with`（手書き `openapi.json`）
//! - `Router::fallback`（404 の JSON ボディ）。graceful shutdown: `BoundServer::run_until` + `Server::shutdown_grace_period`
//!
//! # 動作確認手順
//!
//! ```text
//! $ curl -s -X POST http://127.0.0.1:3000/todos -d '{"title":"buy milk"}'
//! $ curl -s http://127.0.0.1:3000/todos
//! $ curl -s http://127.0.0.1:3000/openapi.json
//! $ curl -si http://127.0.0.1:3000/nope   # 404 + JSON エラーボディ
//! $ curl -si -X OPTIONS http://127.0.0.1:3000/todos \
//!     -H 'Origin: http://localhost:5173' \
//!     -H 'Access-Control-Request-Method: POST'
//! ```

use fandhe_backend_core::Server;
use fandhe_backend_core::plugin_cors::{CorsConfig, preflight_response};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Todo {
    id: u64,
    title: String,
    done: bool,
}

/// 共有状態。CRUD ハンドラは `Arc<RwLock<Store>>` を `.clone()` して
/// キャプチャし、ロック保持区間を 1 回の読み取り／書き込み操作のみに
/// 区切る（`todo_async.rs` と同一方針、`.claude/rules/coding-rust.md`
/// の「ロック保持中の `.await` を避ける」規約）。
#[derive(Default)]
struct Store {
    todos: BTreeMap<u64, Todo>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ErrorBody {
    error: String,
}

fn error_response(status: u16, message: &str) -> Response {
    let body = serde_json::to_vec(&ErrorBody {
        error: message.to_string(),
    })
    .unwrap_or_else(|_| b"{}".to_vec());
    Response::new(status, body).with_content_type("application/json")
}

fn json_response(status: u16, payload: &impl Serialize) -> Response {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    Response::new(status, body).with_content_type("application/json")
}

fn parse_id(id_str: &str) -> Option<u64> {
    id_str.parse::<u64>().ok()
}

#[derive(Debug, Deserialize)]
struct CreateTodoBody {
    title: String,
}

#[derive(Debug, Default, Deserialize)]
struct UpdateTodoBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    done: Option<bool>,
}

/// テンプレート開発向けの CORS 許可設定（開発サーバの典型ポート）。
///
/// 実運用では利用者アプリが自身のフロントエンド配信元へ差し替える想定
/// （`CorsConfig::builder` の doc・`crates/core/examples/cors_demo.rs` を参照）。
fn cors_config() -> CorsConfig {
    CorsConfig::builder()
        .allow_origin("http://localhost:5173")
        .allow_methods(["GET", "POST", "PATCH", "DELETE"])
        .allow_headers(["Content-Type"])
        .max_age(600)
        .build()
        .expect("固定の許可オリジン設定は allow_any_origin + credentials 併用を含まないため必ず成功する")
}

/// `store` / `next_id` をキャプチャした [`Router`] を組み立てる（`main` と
/// テストの両方から共有するため関数として切り出す、`todo_async.rs` と
/// 同一パターン）。CORS プリフライト委譲（`options_fallback`）・404
/// fallback もここで配線する（`Server::cors` 自体の登録・
/// `index.html` 配信・`compression`・`openapi` は `main` 側、`Router` の責務範囲外のため）。
fn build_router(store: Arc<RwLock<Store>>, next_id: Arc<AtomicU64>, cors: CorsConfig) -> Router {
    Router::new()
        .route_async("GET", "/todos", {
            let store = store.clone();
            move |_head, _body| {
                let store = store.clone();
                async move {
                    let store = store.read().await;
                    let todos: Vec<&Todo> = store.todos.values().collect();
                    json_response(200, &todos)
                }
            }
        })
        .route_async("POST", "/todos", {
            let store = store.clone();
            let next_id = next_id.clone();
            move |_head, body| {
                let store = store.clone();
                let next_id = next_id.clone();
                let body = body.to_vec();
                async move {
                    let parsed: Result<CreateTodoBody, _> = serde_json::from_slice(&body);
                    let Ok(parsed) = parsed else {
                        return error_response(400, "invalid json body");
                    };
                    let title = parsed.title.trim();
                    if title.is_empty() {
                        return error_response(400, "title must not be blank");
                    }
                    let id = next_id.fetch_add(1, Ordering::SeqCst);
                    let todo = Todo {
                        id,
                        title: title.to_string(),
                        done: false,
                    };
                    {
                        let mut store = store.write().await;
                        store.todos.insert(id, todo.clone());
                    }
                    json_response(201, &todo)
                }
            }
        })
        .route_param_async("GET", "/todos/{id}", {
            let store = store.clone();
            move |_head, params, _body| {
                let store = store.clone();
                let id_str = params.get("id").unwrap_or("").to_string();
                async move {
                    let Some(id) = parse_id(&id_str) else {
                        return error_response(404, "todo not found");
                    };
                    let store = store.read().await;
                    match store.todos.get(&id) {
                        Some(todo) => json_response(200, todo),
                        None => error_response(404, "todo not found"),
                    }
                }
            }
        })
        .unwrap()
        .route_param_async("PATCH", "/todos/{id}", {
            let store = store.clone();
            move |_head, params, body| {
                let store = store.clone();
                let id_str = params.get("id").unwrap_or("").to_string();
                let body = body.to_vec();
                async move {
                    let Some(id) = parse_id(&id_str) else {
                        return error_response(404, "todo not found");
                    };
                    let parsed: Result<UpdateTodoBody, _> = if body.is_empty() {
                        Ok(UpdateTodoBody::default())
                    } else {
                        serde_json::from_slice(&body)
                    };
                    let Ok(parsed) = parsed else {
                        return error_response(400, "invalid json body");
                    };
                    if let Some(title) = &parsed.title
                        && title.trim().is_empty()
                    {
                        return error_response(400, "title must not be blank");
                    }

                    let mut store = store.write().await;
                    let Some(todo) = store.todos.get_mut(&id) else {
                        return error_response(404, "todo not found");
                    };
                    if let Some(title) = parsed.title {
                        todo.title = title.trim().to_string();
                    }
                    if let Some(done) = parsed.done {
                        todo.done = done;
                    }
                    let updated = todo.clone();
                    drop(store);
                    json_response(200, &updated)
                }
            }
        })
        .unwrap()
        .route_param_async("DELETE", "/todos/{id}", {
            let store = store.clone();
            move |_head, params, _body| {
                let store = store.clone();
                let id_str = params.get("id").unwrap_or("").to_string();
                async move {
                    let Some(id) = parse_id(&id_str) else {
                        return error_response(404, "todo not found");
                    };
                    let mut store = store.write().await;
                    match store.todos.remove(&id) {
                        Some(_) => Response::empty(204),
                        None => error_response(404, "todo not found"),
                    }
                }
            }
        })
        .unwrap()
        // CORS プリフライト側の配線（1/2）。`Server::cors(config)`（2/2、`main`
        // 側）と対になる 2 層構成（`crates/plugin-cors/src/lib.rs` の crate doc・
        // `crates/core/examples/cors_demo.rs` を参照）。
        .options_fallback(move |head, allow, _body| preflight_response(head, allow, &cors))
        // どのルートにも一致しなかったリクエストの共通 404（イシュー #316）。
        .fallback(|_head, _body| error_response(404, "not found"))
}

/// 静的ファイルのディレクトリを指す環境変数名。
const STATIC_DIR_ENV: &str = "STATIC_DIR";

/// `STATIC_DIR` の値から静的ファイルのディレクトリを決める。
///
/// 未設定・空文字は既定の `<CARGO_MANIFEST_DIR>/static`、それ以外は値をそのまま使う。
fn static_root_from(value: Option<OsString>) -> PathBuf {
    match value {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("static"),
    }
}

/// UI を配信するパス。
const INDEX_PATH: &str = "/index.html";

/// `<root>/index.html` を読む。読めないときは `STATIC_DIR` と対象パスを含むエラーを返す。
fn load_index_html(root: &Path) -> io::Result<Vec<u8>> {
    let path = root.join("index.html");
    std::fs::read(&path).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "{STATIC_DIR_ENV}（{}）の {} を読めない: {e}",
                root.display(),
                path.display()
            ),
        )
    })
}

/// SIGTERM または SIGINT（unix）で完了する Future を返す。
///
/// 登録は `bind` より前に済ませ、登録前の SIGTERM でプロセスが即終了する競合を避ける。
/// Future 内では stdout 詰まりで drain 開始が遅れないよう同期ログを出さない。
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {},
            _ = int.recv() => {},
        }
    })
}

/// 非 unix には SIGTERM がないため Ctrl-C のみを待つ。
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> io::Result<()> {
    let shutdown = shutdown_signal()?;
    let store: Arc<RwLock<Store>> = Arc::new(RwLock::new(Store::default()));
    let next_id = Arc::new(AtomicU64::new(1));
    let cors = cors_config();

    let router = build_router(store, next_id, cors.clone());

    // `index.html` だけを起動時に読み込み、完全一致の `GET /index.html` で返す。
    // `Server::static_files` の mount はプレフィックス照合のため、`/index.html/<相対パス>` で
    // `STATIC_DIR` 配下の他のファイルまで配信してしまう。広いディレクトリを `STATIC_DIR` に
    // 指しても漏れないよう使わない。読めなければ起動を拒否する。
    let static_root = static_root_from(std::env::var_os(STATIC_DIR_ENV));
    let index_html = load_index_html(&static_root)?;
    let router = router.route("GET", INDEX_PATH, move |_head, _body| {
        Response::new(200, index_html.clone()).with_content_type("text/html; charset=utf-8")
    });

    let openapi_doc =
        fandhe_backend_core::plugin_openapi::OpenApiDoc::from_json(include_str!("../openapi.json"))
            .expect("templates/app/openapi.json は手書き検証済みの妥当な JSON オブジェクト");

    let server = Server::new()
        .handler(router)
        // 実リクエスト側の CORS 配線（2/2）。未登録時は feature 有効でも
        // フォールスルーする（`Server::cors` の doc を参照）。
        .cors(cors)
        // CORS の後、body を確定させる最後の後処理として圧縮を適用する
        // （`Server::compression` の doc・`crates/plugin-compression` の
        // crate doc「圧縮は必ず最後」を参照）。既定しきい値のまま使う。
        .compression(fandhe_backend_core::plugin_compression::CompressionConfig::builder().build())
        .openapi_with(openapi_doc)
        // graceful shutdown の待機上限（既定 30 秒から本テンプレートでは
        // 明示的に 10 秒へ短縮し、開発時の Ctrl-C 応答性を優先する）。
        .shutdown_grace_period(std::time::Duration::from_secs(10));

    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let addr = format!("127.0.0.1:{port}");
    let bound = server.bind(&addr).await?;
    println!(
        "fandhe-backend-template-app listening on {}",
        bound.local_addr()?
    );
    bound.run_until(shutdown).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};

    fn head_of(raw: &str) -> RequestHead {
        match parse_request_head(raw.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("incomplete request head in test fixture"),
        }
    }

    fn new_router() -> Router {
        build_router(
            Arc::new(RwLock::new(Store::default())),
            Arc::new(AtomicU64::new(1)),
            cors_config(),
        )
    }

    #[test]
    fn static_root_defaults_when_unset_or_empty() {
        let default = Path::new(env!("CARGO_MANIFEST_DIR")).join("static");
        assert_eq!(static_root_from(None), default);
        assert_eq!(static_root_from(Some(OsString::new())), default);
    }

    #[test]
    fn static_root_uses_given_value_as_is() {
        assert_eq!(
            static_root_from(Some(OsString::from("/srv/app/static"))),
            PathBuf::from("/srv/app/static")
        );
        assert_eq!(
            static_root_from(Some(OsString::from("rel/static"))),
            PathBuf::from("rel/static")
        );
    }

    #[test]
    fn bundled_index_html_loads() {
        let bytes = load_index_html(&static_root_from(None)).unwrap();
        assert!(!bytes.is_empty());
    }

    #[test]
    fn missing_index_html_error_names_dir_and_path() {
        let root = Path::new("/nonexistent-static-dir-1442");
        let err = load_index_html(root).unwrap_err().to_string();
        assert!(err.contains(STATIC_DIR_ENV), "{err}");
        assert!(err.contains("/nonexistent-static-dir-1442"), "{err}");
        assert!(err.contains("index.html"), "{err}");
    }

    #[test]
    fn bundled_openapi_doc_is_valid_json() {
        // openapi.json の手書きミスは main() の実行時 panic ではなく
        // `cargo test` の失敗として検出したいための最小ガード
        // （`OpenApiDoc::from_json` は構文検証 + トップレベルオブジェクト
        // 検証のみ行う、`crates/plugin-openapi/src/custom.rs` の doc を参照）。
        let doc = fandhe_backend_core::plugin_openapi::OpenApiDoc::from_json(include_str!(
            "../openapi.json"
        ));
        assert!(doc.is_ok());
    }

    #[tokio::test]
    async fn crud_roundtrip_via_async_handlers() {
        let router = new_router();

        let res = router
            .dispatch(
                &head_of("POST /todos HTTP/1.1\r\nHost: h\r\n\r\n"),
                br#"{"title":"buy milk"}"#,
            )
            .await;
        assert_eq!(res.status, 201);
        let created: Todo = serde_json::from_slice(&res.body).unwrap();
        assert_eq!(created.title, "buy milk");
        assert!(!created.done);

        let res = router
            .dispatch(&head_of("GET /todos HTTP/1.1\r\nHost: h\r\n\r\n"), b"")
            .await;
        assert_eq!(res.status, 200);
        let list: Vec<Todo> = serde_json::from_slice(&res.body).unwrap();
        assert_eq!(list.len(), 1);

        let path = format!("GET /todos/{} HTTP/1.1\r\nHost: h\r\n\r\n", created.id);
        let res = router.dispatch(&head_of(&path), b"").await;
        assert_eq!(res.status, 200);

        let path = format!("PATCH /todos/{} HTTP/1.1\r\nHost: h\r\n\r\n", created.id);
        let res = router.dispatch(&head_of(&path), br#"{"done":true}"#).await;
        assert_eq!(res.status, 200);
        let updated: Todo = serde_json::from_slice(&res.body).unwrap();
        assert!(updated.done);

        let path = format!("DELETE /todos/{} HTTP/1.1\r\nHost: h\r\n\r\n", created.id);
        let res = router.dispatch(&head_of(&path), b"").await;
        assert_eq!(res.status, 204);

        let path = format!("GET /todos/{} HTTP/1.1\r\nHost: h\r\n\r\n", created.id);
        let res = router.dispatch(&head_of(&path), b"").await;
        assert_eq!(res.status, 404);
    }

    #[tokio::test]
    async fn cors_preflight_allowed_origin_returns_204_with_allow_origin_header() {
        let router = new_router();
        let head = head_of(
            "OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: http://localhost:5173\r\nAccess-Control-Request-Method: POST\r\n\r\n",
        );
        let res = router.dispatch(&head, b"").await;
        assert_eq!(res.status, 204);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(text.contains("Access-Control-Allow-Origin: http://localhost:5173\r\n"));
    }

    #[tokio::test]
    async fn cors_preflight_disallowed_origin_returns_403_without_allow_origin_header() {
        let router = new_router();
        let head = head_of(
            "OPTIONS /todos HTTP/1.1\r\nHost: h\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: POST\r\n\r\n",
        );
        let res = router.dispatch(&head, b"").await;
        assert_eq!(res.status, 403);
        let text = String::from_utf8(res.serialize(false)).unwrap();
        assert!(!text.contains("Access-Control-Allow-Origin"));
    }

    #[tokio::test]
    async fn unknown_path_returns_json_404_fallback() {
        let router = new_router();
        let res = router
            .dispatch(&head_of("GET /nope HTTP/1.1\r\nHost: h\r\n\r\n"), b"")
            .await;
        assert_eq!(res.status, 404);
        let body: ErrorBody = serde_json::from_slice(&res.body).unwrap();
        assert_eq!(body.error, "not found");
    }
}

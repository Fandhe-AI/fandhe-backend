//! `openapi` feature（TASK-2.1 / #256）配線の統合テスト（feature 有効側）。
//!
//! `crates/core/src/plugin.rs` の非公開 `try_intercept` シームが `Server::openapi()`
//! で明示登録済みの場合のみ `GET /openapi.json` へ
//! `fandhe_backend_plugin_openapi::OPENAPI_JSON`（コンパイル時埋め込みの静的
//! JSON）を `Content-Type: application/json` で、`GET /openapi.yaml`（#279）へ
//! `OPENAPI_YAML` を `Content-Type: application/yaml` で返し、既定 `Handler` より
//! 先にインターセプトされることを、`tokio::io::duplex` で駆動する
//! `handle_connection` を通して検証する。`webrtc-proxy`・`graphql` と同じ
//! 「設定登録型」パターンのため、**未登録時は feature が有効でもフォール
//! スルー（404）する**ことも併せて確認する（`Server::openapi` の doc・
//! `crates/plugin-openapi/src/embed.rs` の接続契約、
//! `crates/core/tests/plugin_graphql_boundary.rs` と同型のパターン）。
//!
//! feature 無効時の陰性対照は `plugin_openapi_boundary_disabled.rs` を参照。
//!
//! イシュー #1418 で `HEAD` が `GET` と同じヘッダ（本文なし）で応答することも検証する。
//!
//! イシュー #320 で `Server::openapi_with(doc)`（利用者アプリ独自スキーマ、
//! `OpenApiRegistration::Custom`）を追加し、`Server::openapi()`
//! （`Embedded`）との後勝ちルールも本ファイル末尾で検証する。

#![cfg(feature = "openapi")]

use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_openapi::{OPENAPI_JSON, OPENAPI_YAML};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `Handler::handle` が呼ばれたら panic するトイハンドラ。
///
/// `plugin::try_intercept` が `Some` を返した場合は既定 `Handler` を呼ばない
/// 契約（`crates/core/src/server.rs` の `handle_connection` を参照）の証跡に使う。
struct NotCalledHandler;
impl Handler for NotCalledHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        panic!("plugin::try_intercept が Some を返したのに既定 Handler が呼ばれた");
    }
}

/// 固定 200 応答を返すだけのトイハンドラ（フォールスルー確認用）。
struct FixedOkHandler;
impl Handler for FixedOkHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, b"ok".to_vec())))
    }
}

async fn roundtrip(server: &Server, request: &[u8]) -> Vec<u8> {
    let (mut client, server_stream) = tokio::io::duplex(1 << 20);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();

    handle_connection(server, server_stream).await;

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn registered_openapi_serves_embedded_json_and_bypasses_default_handler() {
    let server = Server::new().handler(NotCalledHandler).openapi();

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    // ステータス・Content-Type・Content-Length・body の全件を検証する（PoC-9
    // 教訓: ステータスのみの検証は reason/Content-Type/body の劣化を見逃す。
    // AGENTS.md「アサーション網羅性」節が HTTP レスポンステストで少なくとも
    // Content-Type / Content-Length の検証を必須としているため、
    // `Response::new` が `body.len()` から算出する Content-Length も検証する）。
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: application/json\r\n"));
    assert!(response.contains(&format!("Content-Length: {}\r\n", OPENAPI_JSON.len())));
    assert!(response.ends_with(OPENAPI_JSON));
}

#[tokio::test]
async fn registered_openapi_serves_embedded_yaml_and_bypasses_default_handler() {
    // JSON 側と同じ opt-in トグル（`Server::openapi()`）を共有する（#279、
    // `Server::openapi` の doc を参照）。
    let server = Server::new().handler(NotCalledHandler).openapi();

    let request = b"GET /openapi.yaml HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: application/yaml\r\n"));
    assert!(response.contains(&format!("Content-Length: {}\r\n", OPENAPI_YAML.len())));
    assert!(response.ends_with(OPENAPI_YAML));
}

#[tokio::test]
async fn unregistered_openapi_yaml_falls_through_to_404() {
    // json 側と同じ設定登録型パターン: `Server::openapi` 未登録時は feature が
    // 有効でも既定 `Handler`（未登録時 404）へフォールスルーする。
    let server = Server::new();

    let request = b"GET /openapi.yaml HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[tokio::test]
async fn wrong_method_openapi_yaml_falls_through_to_404() {
    let server = Server::new().openapi();

    let request =
        b"POST /openapi.yaml HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[tokio::test]
async fn unregistered_openapi_falls_through_to_404() {
    // `openapi` feature は有効だが `Server::openapi` を呼んでいない構成。
    // `webrtc-proxy`・`graphql` と同じ設定登録型パターンにより、未登録時は
    // 既定 `Handler`（未登録時 404）へフォールスルーする
    // （`crates/core/src/plugin.rs` の doc を参照）。
    let server = Server::new();

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[tokio::test]
async fn wrong_method_falls_through_to_404() {
    // メソッド不一致（POST）はパスが一致していてもインターセプトしない
    // （`GET` / `HEAD` のみが対象、`crates/core/src/plugin.rs`
    // の該当分岐を参照）。
    let server = Server::new().openapi();

    let request =
        b"POST /openapi.json HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[tokio::test]
async fn unrelated_path_falls_through_to_default_handler() {
    let server = Server::new().handler(FixedOkHandler).openapi();

    let response = roundtrip(
        &server,
        b"GET / HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    )
    .await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with("ok"));
}

// イシュー #320: 利用者アプリ独自スキーマ登録（`Server::openapi_with`）の統合テスト。
// `Server::openapi()`（Embedded、上記）と同一のインターセプト経路
// （`crate::plugin::try_intercept` の `OpenApiRegistration::Custom` 分岐）を通す。

const CUSTOM_JSON: &str = r#"{"openapi":"3.0.0","info":{"title":"custom","version":"1"}}"#;
const CUSTOM_YAML: &str = "openapi: 3.0.0\ninfo:\n  title: custom\n";

#[tokio::test]
async fn openapi_with_serves_registered_json_and_bypasses_default_handler() {
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON).expect("妥当な JSON");
    let server = Server::new().handler(NotCalledHandler).openapi_with(doc);

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: application/json\r\n"));
    assert!(response.contains(&format!("Content-Length: {}\r\n", CUSTOM_JSON.len())));
    assert!(response.ends_with(CUSTOM_JSON));
}

#[tokio::test]
async fn openapi_with_serves_registered_yaml_when_provided() {
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON)
        .expect("妥当な JSON")
        .with_yaml(CUSTOM_YAML)
        .expect("妥当な yaml バイト列");
    let server = Server::new().openapi_with(doc);

    let request = b"GET /openapi.yaml HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: application/yaml\r\n"));
    assert!(response.contains(&format!("Content-Length: {}\r\n", CUSTOM_YAML.len())));
    assert!(response.ends_with(CUSTOM_YAML));
}

#[tokio::test]
async fn openapi_with_yaml_falls_through_to_404_when_not_registered() {
    // `with_yaml` 未呼び出し（`OpenApiDoc::yaml()` が `None`）の場合、`GET
    // /openapi.yaml` は既定 `Handler`（未登録時 404）へフォールスルーする
    // （`OpenApiDoc::with_yaml` の doc を参照）。
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON).expect("妥当な JSON");
    let server = Server::new().openapi_with(doc);

    let request = b"GET /openapi.yaml HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[tokio::test]
async fn openapi_with_takes_precedence_over_earlier_openapi_call() {
    // `Server::openapi()`（Embedded）→ `Server::openapi_with(doc)`（Custom）の
    // 順で呼んだ場合、後勝ちで Custom が配信される（`OpenApiRegistration` の
    // doc「後勝ち」ルールを参照）。
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON).expect("妥当な JSON");
    let server = Server::new().openapi().openapi_with(doc);

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with(CUSTOM_JSON));
    assert!(!response.contains(OPENAPI_JSON));
}

#[tokio::test]
async fn openapi_takes_precedence_over_earlier_openapi_with_call() {
    // 逆順（`openapi_with` → `openapi()`）でも後勝ちルールが対称に成立する
    // ことを確認する（builder の直感に一致、`Server::openapi` の doc を参照）。
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON).expect("妥当な JSON");
    let server = Server::new().openapi_with(doc).openapi();

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with(OPENAPI_JSON));
}

#[tokio::test]
async fn config_built_via_core_reexport_serves_custom_json() {
    // イシュー #435: `fandhe_backend_core::plugin_openapi::OpenApiDoc`
    // （プラグインクレートへの直接依存を追加しない再エクスポート経路）
    // 経由で構築した設定でも、直接依存経路（上のテスト）と同一の配線・
    // 応答になることを確認する（`plugin_static_boundary.rs` の
    // `config_built_via_core_reexport_serves_file` と同型パターン、
    // イシュー #421）。
    let doc = fandhe_backend_core::plugin_openapi::OpenApiDoc::from_json(CUSTOM_JSON)
        .expect("妥当な JSON");
    let server = Server::new().handler(NotCalledHandler).openapi_with(doc);

    let request = b"GET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let response = String::from_utf8_lossy(&response);

    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with(CUSTOM_JSON));
}

// イシュー #1418: `HEAD` は `GET` と同じ status・ヘッダを本文なしで返す。

/// 応答をヘッダ部と本文に分け、`Date` 行を除いたヘッダ行の列と本文を返す。
fn split_response(raw: &[u8]) -> (Vec<String>, Vec<u8>) {
    let pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("ヘッダ終端がある");
    let head = String::from_utf8_lossy(&raw[..pos]).into_owned();
    let lines = head
        .split("\r\n")
        .filter(|l| !l.to_ascii_lowercase().starts_with("date:"))
        .map(str::to_owned)
        .collect();
    (lines, raw[pos + 4..].to_vec())
}

/// 404 の `HEAD` 応答がステータス行・`Content-Length: 0`・空ボディであることを検証する。
fn assert_head_404(raw: &[u8]) {
    let (lines, body) = split_response(raw);
    assert_eq!(lines[0], "HTTP/1.1 404 Not Found");
    assert!(lines.contains(&"Content-Length: 0".to_owned()));
    assert!(body.is_empty());
}

async fn assert_head_matches_get(server: &Server, path: &str, ctype: &str, len: usize) {
    let get = roundtrip(
        server,
        format!("GET {path} HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await;
    let head = roundtrip(
        server,
        format!("HEAD {path} HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await;
    let (get_lines, get_body) = split_response(&get);
    let (head_lines, head_body) = split_response(&head);
    assert_eq!(head_lines, get_lines);
    assert_eq!(head_lines[0], "HTTP/1.1 200 OK");
    assert!(head_lines.contains(&format!("Content-Type: {ctype}")));
    assert!(head_lines.contains(&format!("Content-Length: {len}")));
    assert_eq!(get_body.len(), len);
    assert!(head_body.is_empty());
}

#[tokio::test]
async fn head_embedded_json_matches_get_without_body() {
    let server = Server::new().handler(NotCalledHandler).openapi();
    assert_head_matches_get(
        &server,
        "/openapi.json",
        "application/json",
        OPENAPI_JSON.len(),
    )
    .await;
}

#[tokio::test]
async fn head_embedded_yaml_matches_get_without_body() {
    let server = Server::new().handler(NotCalledHandler).openapi();
    assert_head_matches_get(
        &server,
        "/openapi.yaml",
        "application/yaml",
        OPENAPI_YAML.len(),
    )
    .await;
}

#[tokio::test]
async fn head_custom_json_and_yaml_match_get_without_body() {
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON)
        .expect("妥当な JSON")
        .with_yaml(CUSTOM_YAML)
        .expect("妥当な yaml バイト列");
    let server = Server::new().handler(NotCalledHandler).openapi_with(doc);
    assert_head_matches_get(
        &server,
        "/openapi.json",
        "application/json",
        CUSTOM_JSON.len(),
    )
    .await;
    assert_head_matches_get(
        &server,
        "/openapi.yaml",
        "application/yaml",
        CUSTOM_YAML.len(),
    )
    .await;
}

#[tokio::test]
async fn head_custom_yaml_falls_through_to_404_when_not_registered() {
    use fandhe_backend_plugin_openapi::OpenApiDoc;

    let doc = OpenApiDoc::from_json(CUSTOM_JSON).expect("妥当な JSON");
    let server = Server::new().openapi_with(doc);
    let response = roundtrip(
        &server,
        b"HEAD /openapi.yaml HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_head_404(&response);
}

#[tokio::test]
async fn head_unregistered_openapi_falls_through_to_404() {
    let server = Server::new();
    let response = roundtrip(
        &server,
        b"HEAD /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_head_404(&response);
}

#[tokio::test]
async fn head_is_answered_before_user_handler() {
    // 利用者 `Handler` が別の応答を返す構成でも、登録済みなら OpenAPI が先に応答する。
    let server = Server::new().handler(FixedOkHandler).openapi();
    let response = roundtrip(
        &server,
        b"HEAD /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    )
    .await;
    let (lines, body) = split_response(&response);
    assert_eq!(lines[0], "HTTP/1.1 200 OK");
    assert!(lines.contains(&"Content-Type: application/json".to_owned()));
    assert!(lines.contains(&format!("Content-Length: {}", OPENAPI_JSON.len())));
    assert!(body.is_empty());
}

/// パスはクエリを含む要求対象の全体と完全一致で比べるため、クエリ付きの要求は既定 `Handler` が処理する。
#[tokio::test]
async fn query_string_falls_through_to_default_handler() {
    let server = Server::new().handler(FixedOkHandler).openapi();
    for target in ["/openapi.json?x=1", "/openapi.yaml?x=1"] {
        let request = format!("GET {target} HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
        let (lines, body) = split_response(&roundtrip(&server, request.as_bytes()).await);
        assert_eq!(lines[0], "HTTP/1.1 200 OK", "{target}");
        assert!(lines.contains(&"Content-Length: 2".to_owned()), "{target}");
        assert!(lines.contains(&"Connection: close".to_owned()), "{target}");
        // `FixedOkHandler` は `Content-Type` を付けない。OpenAPI の応答なら必ず付く。
        assert!(
            !lines
                .iter()
                .any(|l| l.to_ascii_lowercase().starts_with("content-type:")),
            "{target}"
        );
        assert_eq!(body, b"ok", "{target}");
    }
}

#[tokio::test]
async fn head_body_does_not_leak_into_next_keep_alive_response() {
    let server = Server::new().handler(NotCalledHandler).openapi();
    let request = b"HEAD /openapi.json HTTP/1.1\r\nHost: h\r\n\r\nGET /openapi.json HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;
    let sep = b"\r\n\r\n";
    // 先頭の HEAD 応答はヘッダのみ（本文なし）で終わり、直後から GET 応答が始まる。
    let head_end = response.windows(4).position(|w| w == sep).unwrap() + 4;
    let (head_lines, head_body) = split_response(&response[..head_end]);
    assert_eq!(head_lines[0], "HTTP/1.1 200 OK");
    assert!(head_lines.contains(&"Content-Type: application/json".to_owned()));
    assert!(head_lines.contains(&format!("Content-Length: {}", OPENAPI_JSON.len())));
    assert!(head_body.is_empty());
    let (get_lines, get_body) = split_response(&response[head_end..]);
    assert_eq!(get_lines[0], "HTTP/1.1 200 OK");
    assert!(get_lines.contains(&"Content-Type: application/json".to_owned()));
    assert!(get_lines.contains(&format!("Content-Length: {}", OPENAPI_JSON.len())));
    assert_eq!(get_body, OPENAPI_JSON.as_bytes());
}

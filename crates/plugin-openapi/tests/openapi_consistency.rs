//! REQ-3【Must】: OpenAPI 自動生成受け入れテストのうち、機械検証可能な範囲を担う。
//!
//! # 検証範囲
//! [`fandhe_backend_plugin_openapi::OPENAPI_JSON`] の構造（path/method/パラメータ名・型・必須有無・
//! レスポンススキーマ）が [`fandhe_backend_plugin_openapi::ApiDoc`]（`src/docs.rs` の
//! `#[utoipa::path]` 宣言）と一致し続けることを、実体側のピン留めテストとして固定する。
//!
//! # 検証対象外
//! 実装側（`crates/routes`・`crates/core/examples/openapi_endpoints.rs`）の実ルーティングとの
//! 突合は本ファイルの対象外で、`docs/acceptance/req3-openapi-generation.md` の手動突合表と
//! `scripts/accept/openapi-accept.sh` が担う。
//!
//! # 呼び出し元
//! `cargo test -p fandhe-backend-plugin-openapi`（CI `test` ジョブ、`--all-features`）。
//! `scripts/accept/openapi-accept.sh` が結果を受け入れ判定の一部として参照する。
//!
//! # `OPENAPI_YAML` との関係
//! YAML は同一 [`ApiDoc`] から生成されるため、構造のピン留めは JSON 側の検証が YAML にも及ぶ。
//! YAML 固有の乖離検知は `embed.rs` の `embedded_yaml_matches_current_api_doc` が担う。

use fandhe_backend_plugin_openapi::{ApiDoc, OPENAPI_JSON};
use serde_json::Value;
use utoipa::OpenApi;

/// `OPENAPI_JSON` を JSON としてパースする。パース不能はこのファイルの全アサートの前提が
/// 崩れるためテストとして即座に失敗させる（フェイルクローズ）。
fn parsed() -> Value {
    serde_json::from_str(OPENAPI_JSON).expect("OPENAPI_JSON の JSON パースに失敗した")
}

/// 対象 path + method のオペレーションオブジェクトを取得するヘルパ。
fn operation<'a>(doc: &'a Value, path: &str, method: &str) -> &'a Value {
    doc["paths"][path][method]
        .as_object()
        .map(|_| &doc["paths"][path][method])
        .unwrap_or_else(|| panic!("{method} {path} が openapi.json に存在しない"))
}

/// `parameters` 配列から `name` 一致の 1 件を取得するヘルパ。
fn find_param<'a>(op: &'a Value, name: &str) -> &'a Value {
    op["parameters"]
        .as_array()
        .unwrap_or_else(|| panic!("parameters 配列が存在しない: {op}"))
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("パラメータ {name} が見つからない"))
}

/// OpenAPI バージョンが 3.x であることを確認する（受け入れ基準 1 の前提。
/// 構文妥当性そのもの（スキーマ準拠）は `openapi-spec-validator` に委ねる、
/// `scripts/accept/openapi-accept.sh` 参照）。
#[test]
fn openapi_version_is_3x() {
    let doc = parsed();
    let version = doc["openapi"].as_str().expect("openapi バージョン欠落");
    assert!(
        version.starts_with("3."),
        "openapi バージョンが 3.x でない: {version}"
    );
}

/// パラメータなし形態（`GET /health`）: パラメータを持たず、200 応答のみを宣言する。
#[test]
fn health_has_no_parameters() {
    let doc = parsed();
    let op = operation(&doc, "/health", "get");
    assert!(
        op.get("parameters").is_none() || op["parameters"].as_array().unwrap().is_empty(),
        "GET /health はパラメータなしの契約のはずだが宣言されている"
    );
    assert!(op["responses"]["200"].is_object());
}

/// パスパラメータ 1 件形態（`GET /hello/{name}`）: `name` が `path` 必須の string 型であることを確認する。
#[test]
fn hello_path_param_matches_declared_contract() {
    let doc = parsed();
    let op = operation(&doc, "/hello/{name}", "get");
    let name_param = find_param(op, "name");
    assert_eq!(name_param["in"], "path");
    assert_eq!(name_param["required"], true);
    assert_eq!(name_param["schema"]["type"], "string");
}

/// パスパラメータ + 400 応答形態（`GET /users/{id}`）: `id` が非負整数（`u64` 相当）であることを確認する。
#[test]
fn users_path_param_matches_declared_contract() {
    let doc = parsed();
    let op = operation(&doc, "/users/{id}", "get");
    let id_param = find_param(op, "id");
    assert_eq!(id_param["in"], "path");
    assert_eq!(id_param["required"], true);
    assert_eq!(id_param["schema"]["type"], "integer");
    // `u64`（docs.rs の宣言）は utoipa 既定で format: int64・minimum: 0 を生成する。
    assert_eq!(id_param["schema"]["format"], "int64");
    assert_eq!(id_param["schema"]["minimum"], 0);
    assert!(op["responses"]["400"].is_object());
}

/// クエリパラメータ 2 件形態（`GET /search`）: `q`（必須）・`limit`（任意）の型・必須有無を確認する。
#[test]
fn search_query_params_match_declared_contract() {
    let doc = parsed();
    let op = operation(&doc, "/search", "get");

    let q_param = find_param(op, "q");
    assert_eq!(q_param["in"], "query");
    assert_eq!(q_param["required"], true);
    assert_eq!(q_param["schema"]["type"], "string");

    let limit_param = find_param(op, "limit");
    assert_eq!(limit_param["in"], "query");
    assert_eq!(limit_param["required"], false);
    assert_eq!(limit_param["schema"]["type"], "integer");
    assert!(op["responses"]["400"].is_object());
}

/// リクエスト/レスポンス body 形態（`POST /echo`）: request/response とも `EchoBody` を参照する。
#[test]
fn echo_request_response_body_matches_declared_contract() {
    let doc = parsed();
    let op = operation(&doc, "/echo", "post");
    assert_eq!(
        op["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/EchoBody"
    );
    assert_eq!(
        op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/EchoBody"
    );
    assert!(op["responses"]["400"].is_object());
}

/// スキーマ側（`schemas.rs`）のフィールド構成が openapi.json の `components.schemas` に
/// 正確に反映されていることを確認する（型不一致検出）。
#[test]
fn component_schema_field_types_match_rust_struct_fields() {
    let doc = parsed();
    let schemas = &doc["components"]["schemas"];

    let user = &schemas["UserResponse"]["properties"];
    assert_eq!(user["id"]["type"], "integer");
    assert_eq!(user["id"]["format"], "int64");
    assert_eq!(user["name"]["type"], "string");

    let search = &schemas["SearchResponse"]["properties"];
    assert_eq!(search["query"]["type"], "string");
    assert_eq!(search["limit"]["type"], "integer");
    assert_eq!(search["results"]["type"], "array");
    assert_eq!(search["results"]["items"]["type"], "string");
}

/// `ApiDoc::openapi()`（宣言側）を都度シリアライズし直しても `OPENAPI_JSON`（埋め込み実体）と
/// 一致すること。`embed.rs` の鮮度保証テストと同一目的だが、本ファイルは齟齬照合スイート
/// 単体で完結させるために独立して持つ（`cargo test -p fandhe-backend-plugin-openapi
/// openapi_consistency` のようなテスト名指定実行でも鮮度崩れを検知できるようにする）。
#[test]
fn embedded_json_still_matches_api_doc_declaration() {
    let mut expected = ApiDoc::openapi()
        .to_pretty_json()
        .expect("ApiDoc の JSON シリアライズに失敗した");
    if !expected.ends_with('\n') {
        expected.push('\n');
    }
    assert_eq!(OPENAPI_JSON, expected);
}

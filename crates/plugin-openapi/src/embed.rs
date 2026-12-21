//! `GET` / `HEAD` の `/openapi.json` / `/openapi.yaml` の実サービング向け静的埋め込み実体。
//!
//! [`OPENAPI_JSON`] / [`OPENAPI_YAML`] は、`gen-openapi` CLI が単一のスキーマ源 [`crate::ApiDoc`] から
//! 生成してコミットする `openapi.json` / `openapi.yaml` を `include_str!` で埋め込んだ文字列定数。
//! リクエスト処理経路は実行時に `ApiDoc::openapi()` を呼ばずこの定数を返すだけで済む
//! （PoC-4 成功基準 3、実行時コストゼロ）。
//!
//! # 接続契約
//! 本クレートはハンドラを持たない。`crates/core/src/plugin.rs` の `try_intercept` が
//! `Server::openapi()` の明示登録後に限り、両定数を `Content-Type: application/json` /
//! `application/yaml` で返す薄いハンドラとして配線している（`HEAD` は同じヘッダを本文なしで返す）（`openapi` feature、opt-in）。
//!
//! # 鮮度保証（fail-closed）
//! 生成物のコミットは [`ApiDoc`] 変更後の再生成漏れで陳腐化しうる（OWASP A08）。次の 2 段で
//! json/yaml 両方を検知する。
//! 1. `embedded_json_matches_current_api_doc` / `embedded_yaml_matches_current_api_doc` テスト
//!    （後者は `to_yaml()` を要するため `gen-cli` feature 限定。CI は `--all-features`）
//! 2. CI の `scripts/openapi-two-stage.sh` stage 1（`gen-openapi --check`）
//!
//! [`ApiDoc`]: crate::ApiDoc

/// コンパイル時に埋め込まれた OpenAPI 定義（JSON、pretty 形式・末尾改行付き）。
///
/// `crates/plugin-openapi/openapi.json` の内容そのもの。`gen-openapi` CLI
/// （`gen-cli` feature、TASK-3.2、#31）が生成した成果物を `include_str!` するのみで、
/// 本クレートの通常ビルド（`gen-cli` 無効）に含まれないのは CLI だけで、`serde_json` は
/// `OpenApiDoc::from_json` の検証のため通常依存（`Cargo.toml` を参照）
/// （pay-for-what-you-use、`.claude/rules/pay-for-what-you-use.md`）。
///
/// # Examples
/// ```
/// use fandhe_backend_plugin_openapi::OPENAPI_JSON;
///
/// assert!(OPENAPI_JSON.starts_with('{'));
/// assert!(OPENAPI_JSON.contains("\"/health\""));
/// ```
pub const OPENAPI_JSON: &str = include_str!("../openapi.json");

/// コンパイル時に埋め込まれた OpenAPI 定義（YAML、末尾改行付き）。
///
/// `crates/plugin-openapi/openapi.yaml` の内容そのもの。仕様
/// （`docs/spec/archive/04-requirements.pre-behavior.md`）が「GET /openapi.json（GET /openapi.yaml も
/// 同等に提供）」と明記することを受け、[`OPENAPI_JSON`] と同一の [`crate::ApiDoc`] を
/// スキーマ源として `gen-openapi` CLI（`gen-cli` feature、TASK-3.2、#31。YAML 対応は
/// #279）が生成する。本クレートの通常ビルド（`gen-cli` 無効）には YAML 変換依存
/// （`utoipa/yaml` 経由の serde_norway）を一切含まない
/// （pay-for-what-you-use、`.claude/rules/pay-for-what-you-use.md`）。
///
/// # Examples
/// ```
/// use fandhe_backend_plugin_openapi::OPENAPI_YAML;
///
/// assert!(OPENAPI_YAML.starts_with("openapi:"));
/// assert!(OPENAPI_YAML.contains("/health"));
/// ```
pub const OPENAPI_YAML: &str = include_str!("../openapi.yaml");

#[cfg(test)]
mod tests {
    use super::{OPENAPI_JSON, OPENAPI_YAML};
    use crate::ApiDoc;
    use utoipa::OpenApi;

    /// 鮮度保証の一次ゲート: 埋め込み済み `OPENAPI_JSON` が `ApiDoc::openapi()` の
    /// 現在の定義から生成した内容と一致することを検証する。`ApiDoc`（docs.rs）を
    /// 変更したのに `gen-openapi` の再生成を忘れた場合、このテストが失敗して検知する
    /// （CI の `test` ジョブで常設実行、fail-closed）。
    #[test]
    fn embedded_json_matches_current_api_doc() {
        let mut expected = ApiDoc::openapi()
            .to_pretty_json()
            .expect("ApiDoc の JSON シリアライズに失敗した");
        if !expected.ends_with('\n') {
            expected.push('\n');
        }
        assert_eq!(
            OPENAPI_JSON, expected,
            "openapi.json が ApiDoc の最新定義と乖離している。`cargo run -p fandhe-backend-plugin-openapi \
             --features gen-cli --bin gen-openapi -- --update` で再生成すること"
        );
    }

    /// 埋め込み内容が JSON として再パース可能であることを確認する（構文検証の最小限。
    /// OpenAPI 3.x スキーマ準拠の検証は TASK-3.3、#32 のスコープ）。
    #[test]
    fn embedded_json_is_reparsable() {
        let parsed: serde_json::Value =
            serde_json::from_str(OPENAPI_JSON).expect("OPENAPI_JSON の再パースに失敗した");
        assert_eq!(parsed["paths"].as_object().unwrap().len(), 5);
    }

    /// 鮮度保証の一次ゲート（YAML 版）: 埋め込み済み `OPENAPI_YAML` が
    /// `ApiDoc::openapi()` の現在の定義から生成した内容と一致することを検証する。
    /// `to_yaml()` は `utoipa/yaml` feature を要するため `gen-cli` feature 限定
    /// （CI の `test` ジョブは `--all-features` 実行のため常設実行される、
    /// `.claude/rules/ci.md`）。
    #[test]
    #[cfg(feature = "gen-cli")]
    fn embedded_yaml_matches_current_api_doc() {
        let mut expected = ApiDoc::openapi()
            .to_yaml()
            .expect("ApiDoc の YAML シリアライズに失敗した");
        if !expected.ends_with('\n') {
            expected.push('\n');
        }
        assert_eq!(
            OPENAPI_YAML, expected,
            "openapi.yaml が ApiDoc の最新定義と乖離している。`cargo run -p fandhe-backend-plugin-openapi \
             --features gen-cli --bin gen-openapi -- --update` で再生成すること"
        );
    }

    /// 埋め込み内容が YAML として構文的に妥当であることを最小限確認する
    /// （`gen-cli` 無効時は YAML パーサ（serde_norway）が無いため、
    /// フルパースではなく先頭トークン・`paths:` エントリ数で検証する）。
    #[test]
    fn embedded_yaml_has_expected_paths_count() {
        assert!(OPENAPI_YAML.starts_with("openapi:"));
        let paths_entry_count = OPENAPI_YAML
            .lines()
            .filter(|line| line.starts_with("  /"))
            .count();
        assert_eq!(paths_entry_count, 5);
    }
}

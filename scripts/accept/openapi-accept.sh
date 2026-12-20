#!/usr/bin/env bash
# REQ-3（OpenAPI 自動生成）の受け入れ検証オーケストレータ。
# `docs/spec/archive/04-requirements.pre-behavior.md` REQ-3 の受け入れ基準（1〜5）と NFR-6（6）を次の 6 節で検証する:
#   1. `openapi.json` が OpenAPI 3.x バリデータで構文妥当性エラー 0 件（スキーマ妥当性のみ。
#      API 設計ベストプラクティス系ルールを含まない `openapi-spec-validator` を採用）
#   2. 生成定義とエンドポイント実装の齟齬 0 件
#      2a: `cargo test -p fandhe-backend-plugin-openapi`。うち `openapi_consistency.rs` が
#          path/method/パラメータ名・型/レスポンススキーマを網羅アサートする
#      2b: `crates/core/examples/openapi_endpoints.rs`（5 エンドポイントを実サービング）の
#          テストで実装側の method/パラメータ/応答/Content-Type を検証する
#      手動突合表は docs/acceptance/req3-openapi-generation.md に記録
#   3. `openapi` feature 無効時の依存完全除外（scripts/pay-for-what-you-use-check.sh で検証）
#   4. OpenAPI 生成有無での `GET /health` 相当の性能有意差なし（±5% 以内）。A/B 計測は
#      実行時間・専有計測枠（benches/lib/exclusive.sh）を要するため再実行せず、
#      benches/reports/task-3.3-openapi-performance.md の確定判定を参照する
#      （判定行が見つからなければフェイルクローズで FAIL）
#   5. CI の 2 段階ビルド順序の存在確認
#   6. NFR-6: `openapi` だけを有効にしたときの無関係パス（`GET /health`）への影響。ビルド済みの
#      `release/examples/minimal`・`openapi_nfr6`（実効 target ディレクトリの下）と `oha` が揃っていれば
#      `benches/openapi-nfr6-bench.sh` で計測する。揃っていなければ SKIP + 実行手順を案内する
#
# 実行: `bash scripts/accept/openapi-accept.sh`。
# セルフテスト: `scripts/tests/run-openapi-accept-tests.sh`（判定ロジックのみを fixture で検証）。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"
# shellcheck source=lib/openapi-accept-checks.sh
source "${SCRIPT_DIR}/lib/openapi-accept-checks.sh"
# shellcheck source=lib/nfr6-ratio.sh
source "${SCRIPT_DIR}/lib/nfr6-ratio.sh"
cd "${WORKSPACE_ROOT}"

# ---------------------------------------------------------------------------
# 1: openapi.json の構文妥当性（OpenAPI 3.x バリデータ）
# ---------------------------------------------------------------------------
# `pip install --user` は CLI 実行ファイルを PATH に配置しない環境がある一方、
# モジュールとしては `python3 -m openapi_spec_validator` で確実に呼び出せる
# （.github/workflows/ci.yml の openapi.json 構文妥当性検証ステップと同一の
# 呼び出し方式に揃える）。CLI 実行ファイルが PATH にある環境ではそちらを優先し、
# 無ければ python3 -m 実行形式にフォールバックする。両方見つからない場合のみ
# 判定不能としてフェイルクローズする。
check_json_syntax() {
    local openapi_json="${WORKSPACE_ROOT}/crates/plugin-openapi/openapi.json"
    local validator_cmd
    ensure_log_dir openapi-accept
    if check_tool openapi-spec-validator 'pip install --user --break-system-packages "openapi-spec-validator==0.7.1"'; then
        validator_cmd=(openapi-spec-validator)
    elif command -v python3 >/dev/null 2>&1 && python3 -c 'import openapi_spec_validator' >/dev/null 2>&1; then
        # `python3 -m openapi_spec_validator --version` はこのモジュールの CLI が
        # `--version` フラグ自体を持たず常にエラー終了するため疎通確認に使えない
        # （ローカル検証で確認済み）。モジュールの import 可否で存在確認する。
        validator_cmd=(python3 -m openapi_spec_validator)
    else
        validator_cmd=()
    fi

    if [ "${#validator_cmd[@]}" -eq 0 ]; then
        record_fail "1: openapi.json 構文妥当性" "openapi-spec-validator（CLI・python3 -m openapi_spec_validator のいずれも）が見つかりません（判定不能、フェイルクローズ）"
    elif [ ! -f "${openapi_json}" ]; then
        record_fail "1: openapi.json 構文妥当性" "${openapi_json} が見つかりません"
    elif "${validator_cmd[@]}" "${openapi_json}" >"${RUN_LOG_DIR}/validator.log" 2>&1; then
        record_pass "1: openapi.json 構文妥当性" "${validator_cmd[*]} でエラー 0 件"
    else
        record_fail "1: openapi.json 構文妥当性" "${validator_cmd[*]} がエラーを検出（詳細: ${RUN_LOG_DIR}/validator.log）"
    fi
}

# ---------------------------------------------------------------------------
# 2: 生成定義とエンドポイント実装の齟齬（機械検証分）
# ---------------------------------------------------------------------------
check_implementation() {
    ensure_log_dir openapi-accept
    if cargo test -p fandhe-backend-plugin-openapi >"${RUN_LOG_DIR}/consistency.log" 2>&1; then
        record_pass "2a: ApiDoc/openapi.json 内部整合（機械検証）" "cargo test -p fandhe-backend-plugin-openapi が PASS"
    else
        record_fail "2a: ApiDoc/openapi.json 内部整合（機械検証）" "cargo test -p fandhe-backend-plugin-openapi が FAIL（詳細: ${RUN_LOG_DIR}/consistency.log）"
    fi
    # 2b: 実装側（crates/core/examples/openapi_endpoints.rs、#257）のテストで
    # 5 エンドポイントの method・パラメータ・応答・Content-Type を機械検証する。
    # 宣言と実装の対応関係そのものの手動突合表は docs/acceptance/
    # req3-openapi-generation.md に記録済み（#259 で PASS へ更新）。
    if cargo test -p fandhe-backend-core --example openapi_endpoints >"${RUN_LOG_DIR}/endpoints.log" 2>&1; then
        record_pass "2b: 実装（openapi_endpoints example）との突合" "cargo test -p fandhe-backend-core --example openapi_endpoints が PASS（5 エンドポイントの実サービング検証、手動突合表: docs/acceptance/req3-openapi-generation.md）"
    else
        record_fail "2b: 実装（openapi_endpoints example）との突合" "cargo test -p fandhe-backend-core --example openapi_endpoints が FAIL（詳細: ${RUN_LOG_DIR}/endpoints.log）"
    fi
}

# ---------------------------------------------------------------------------
# 3: openapi feature 無効時の依存完全除外
# ---------------------------------------------------------------------------
check_dep_exclusion() {
    local metadata core_features
    ensure_log_dir openapi-accept
    if metadata="$(cargo metadata --format-version 1 --no-deps 2>"${RUN_LOG_DIR}/metadata.log")" && command -v jq >/dev/null 2>&1; then
        core_features="$(printf '%s' "${metadata}" | jq -r '
            .packages[] | select(.name == "fandhe-backend-core") | .features | keys[]
        ' 2>/dev/null || true)"
        if printf '%s\n' "${core_features}" | grep -qx "openapi"; then
            # feature の存在だけでは依存除外の検証にならないため、実際に
            # scripts/pay-for-what-you-use-check.sh（feature を動的列挙する）を実行して
            # 依存除外を検証する。
            if bash "${WORKSPACE_ROOT}/scripts/pay-for-what-you-use-check.sh" >"${RUN_LOG_DIR}/pfwu.log" 2>&1; then
                record_pass "3: openapi feature 存在・依存除外検証" "openapi feature が存在し、scripts/pay-for-what-you-use-check.sh の実行で依存除外を検証済み"
            else
                record_fail "3: openapi feature 存在・依存除外検証" "openapi feature は存在するが scripts/pay-for-what-you-use-check.sh が FAIL（詳細: ${RUN_LOG_DIR}/pfwu.log）"
            fi
        else
            record_skip "3: openapi feature 存在・依存除外検証" "fandhe-backend-core に openapi feature が存在しない（TASK-2.1、#18 のスコープとして接続契約に明記されたが未配線・後継 Issue 未起票）。配線後は scripts/pay-for-what-you-use-check.sh が動的列挙により自動的に検証対象へ含める（本スクリプトの変更不要）"
        fi
    else
        record_fail "3: openapi feature 存在・依存除外検証" "cargo metadata または jq の実行に失敗（判定不能、フェイルクローズ）"
    fi
}

# ---------------------------------------------------------------------------
# 4: OpenAPI 生成有無での GET /health 性能有意差（±5% 以内）
# ---------------------------------------------------------------------------
# A/B 性能計測は数分の専有実行枠（benches/lib/exclusive.sh の flock・静穏確認）を
# 要するため本スクリプト内では再実行せず、確定済みレポートの判定行を参照する。
# PASS/BLOCKED とも見出し行アンカーの厳密一致で判定する（レポート本文・履歴注記に
# 含まれる恒久的な "BLOCKED" 文字列への誤ヒットで、判定行の欠落・変質を SKIP に
# 丸め込まないため）。判定行がいずれにも一致しない・レポート不在の場合は
# フェイルクローズで FAIL。
check_performance() {
    local perf_report="${WORKSPACE_ROOT}/benches/reports/task-3.3-openapi-performance.md"
    case "$(openapi_perf_verdict "${perf_report}")" in
    MISSING)
        record_fail "4: GET /health 性能有意差（±5% 以内）" "${perf_report} が見つかりません（判定不能、フェイルクローズ）"
        ;;
    PASS)
        record_pass "4: GET /health 性能有意差（±5% 以内）" "benches/reports/task-3.3-openapi-performance.md の再計測（#259、RUNS=5 中央値・専有計測枠）で PASS 確定。再計測はレポート記載の手順で行う"
        ;;
    BLOCKED)
        record_skip "4: GET /health 性能有意差（±5% 以内）" "benches/reports/task-3.3-openapi-performance.md の再計測判定行が BLOCKED（判定不能を PASS へ丸めない）。レポート記載の再計測手順で確定させること"
        ;;
    *)
        record_fail "4: GET /health 性能有意差（±5% 以内）" "benches/reports/task-3.3-openapi-performance.md に確定判定行（^### 判定結果（再計測、#259）: PASS|BLOCKED）が見つかりません（判定不能、フェイルクローズ）"
        ;;
    esac
}

# ---------------------------------------------------------------------------
# 5: CI 2 段階ビルド順序の存在確認（TASK-3.2 実装済み、記録用）
# ---------------------------------------------------------------------------
check_ci_order() {
    local ci_file="${WORKSPACE_ROOT}/.github/workflows/ci.yml"
    if [ ! -f "${ci_file}" ]; then
        record_fail "5: CI 2 段階ビルド順序" "${ci_file} が見つかりません"
    elif ci_has_openapi_two_stage "${ci_file}"; then
        record_pass "5: CI 2 段階ビルド順序" "openapi-two-stage ジョブが ci.yml に存在し scripts/openapi-two-stage.sh（gen-openapi --check → cargo build）を呼び出す（TASK-3.2、#31 実装済み）"
    else
        record_fail "5: CI 2 段階ビルド順序" "openapi-two-stage ジョブまたは scripts/openapi-two-stage.sh 呼び出しが ci.yml に見つかりません"
    fi
}

# ---------------------------------------------------------------------------
# 6: NFR-6（無関係パスへの RPS・レイテンシ影響）
# ---------------------------------------------------------------------------
# 判定は lib/nfr6-ratio.sh の evaluate_nfr6_ratio（websocket-accept.sh 基準 D 等と共通）。
check_nfr() {
    # ベンチ本体と同じ場所を見る（`CARGO_TARGET_DIR` などで変わる）。
    local target_dir
    # shellcheck source=../../benches/lib/common.sh
    if ! target_dir="$(source "${WORKSPACE_ROOT}/benches/lib/common.sh" && printf '%s' "${BENCH_TARGET_DIR}")"; then
        record_fail "6: NFR-6 無関係パス影響" "target ディレクトリを解決できません（benches/lib/common.sh）"
        return
    fi
    local baseline_bin="${target_dir}/release/examples/minimal"
    local openapi_bin="${target_dir}/release/examples/openapi_nfr6"

    if ! command -v oha >/dev/null 2>&1; then
        record_skip "6: NFR-6 無関係パス影響" "oha 未導入（導入: cargo install oha）。導入後 benches/openapi-nfr6-bench.sh を実行して再判定すること"
        return
    fi
    if [ ! -x "${baseline_bin}" ] || [ ! -x "${openapi_bin}" ]; then
        record_skip "6: NFR-6 無関係パス影響" "計測用バイナリ未ビルド。'cargo build --release -p fandhe-backend-core --example minimal --no-default-features' と '... --example openapi_nfr6 --no-default-features --features openapi' を実行後、benches/openapi-nfr6-bench.sh を実行して再判定すること"
        return
    fi

    ensure_log_dir openapi-accept
    local out rps_ratio_pct p95_ratio_pct
    # shellcheck disable=SC2031 # 上の source はサブシェルの中だけで、ここの WORKSPACE_ROOT は変わらない
    out="$(bash "${WORKSPACE_ROOT}/benches/openapi-nfr6-bench.sh" 2>"${RUN_LOG_DIR}/nfr6.log")" || {
        record_fail "6: NFR-6 無関係パス影響" "benches/openapi-nfr6-bench.sh が失敗: $(tail -10 "${RUN_LOG_DIR}/nfr6.log" | tr '\n' ' ')"
        return
    }
    rps_ratio_pct="$(sed -n 's/^rps_ratio_pct=//p' <<<"${out}")"
    p95_ratio_pct="$(sed -n 's/^p95_ratio_pct=//p' <<<"${out}")"
    if [ -z "${rps_ratio_pct}" ] || [ -z "${p95_ratio_pct}" ]; then
        record_fail "6: NFR-6 無関係パス影響" "benches/openapi-nfr6-bench.sh の出力に比の行がありません（判定不能）"
        return
    fi

    local detail="RPS 比 ${rps_ratio_pct}% / p95 比 ${p95_ratio_pct}%（openapi 有効 / ベースライン、GET /health への負荷計測）"
    case "$(evaluate_nfr6_ratio "${rps_ratio_pct}" "${p95_ratio_pct}")" in
    PASS)
        record_pass "6: NFR-6 無関係パス影響" "${detail}"
        ;;
    WARN)
        record_warn "6: NFR-6 無関係パス影響（実務許容帯内・狭義帯外）" "${detail}"
        ;;
    *)
        record_fail "6: NFR-6 無関係パス影響" "${detail}"
        ;;
    esac
}

# セルフテストは source して check_* を個別に呼ぶ。直接実行したときだけ全基準を検証する。
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    init_log_dir openapi-accept
    check_json_syntax
    check_implementation
    check_dep_exclusion
    check_performance
    check_ci_order
    check_nfr
    print_summary "REQ-3、TASK-3.3 / #32"
    exit "$(summary_exit_code)"
fi

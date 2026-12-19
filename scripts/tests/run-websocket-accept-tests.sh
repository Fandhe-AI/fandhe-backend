#!/usr/bin/env bash
# scripts/accept/websocket-accept.sh の判定ロジックのオフライン・セルフテスト
# （TASK-4.4 / #25）。
#
# - 判定関数（scripts/accept/lib/）は、本体が使うものをそのまま source して検証する
# - 本体は source すると関数定義だけを読み込むので、cargo などを差し替えて check_* の配線も検証する
#
# 呼び出し元: ci.yml の unsafe-triage ジョブ、または手元で
# `bash scripts/tests/run-websocket-accept-tests.sh`。cargo・ネットワーク非依存（jq が必要）。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
FIXTURES_DIR="${SCRIPT_DIR}/fixtures/websocket-accept"
ACCEPT_SCRIPT="${SCRIPTS_DIR}/accept/websocket-accept.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

# shellcheck source=../accept/lib/plugin-accept-checks.sh
source "${SCRIPTS_DIR}/accept/lib/plugin-accept-checks.sh"

PASS_COUNT=0
FAIL_COUNT=0

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

assert_eq() {
    local desc="$1" expected="$2" actual="$3"
    if [ "${expected}" = "${actual}" ]; then
        pass "${desc}"
    else
        fail "${desc}（期待: '${expected}'、実際: '${actual}'）"
    fi
}

assert_contains() {
    local desc="$1" needle="$2" haystack="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        pass "${desc}"
    else
        fail "${desc}（'${needle}' を含まない: ${haystack}）"
    fi
}

# 本体を source し、cargo を差し替えて基準 A（check_dep_exclusion）の出力を得る。
# 引数: $1 feature 無効時の cargo tree の出力、$2 その終了コード、$3 feature 有効時の出力
run_body_dep_exclusion() {
    (
        # shellcheck source=../accept/websocket-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        cargo() {
            case "$*" in
            *"--features websocket"*) printf '%s\n' "${enabled_tree}" ;;
            *)
                printf '%s\n' "${disabled_tree}"
                return "${disabled_status}"
                ;;
            esac
        }
        disabled_tree="$1" disabled_status="$2" enabled_tree="$3"
        check_dep_exclusion
    ) 2>&1
}

# 本体を source し、フィクスチャ（$1）を自コードに見立てて check_unsafe の出力を得る。
run_body_unsafe() {
    (
        # shellcheck source=../accept/websocket-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        mkdir -p "${TMP}/$1/crates/plugin-websocket"
        cp -R "${FIXTURES_DIR}/$1" "${TMP}/$1/crates/plugin-websocket/src"
        cd "${TMP}/$1"
        check_unsafe
    ) 2>&1
}

echo "===== 基準A: 依存の件数（count_matching_lines・WEBSOCKET_DEP_PATTERN） ====="
count_ws_deps() {
    printf '%s\n' "$1" | count_matching_lines "${WEBSOCKET_DEP_PATTERN}"
}

no_deps_tree="fandhe-backend-core v0.1.0
fandhe-backend-http v0.1.0
fandhe-backend-routes v0.1.0
tokio v1.53.0"
assert_eq "websocket 無効相当ツリーは 0 件" "0" "$(count_ws_deps "${no_deps_tree}")"

with_deps_tree="fandhe-backend-core v0.1.0
fandhe-backend-plugin-websocket v0.1.0
tokio-tungstenite v0.24.0
tungstenite v0.24.0"
assert_eq "websocket 有効相当ツリーは 3 件（陽性対照）" "3" "$(count_ws_deps "${with_deps_tree}")"

echo "===== 基準A: 依存除外の判定（evaluate_dep_exclusion と本体の check_dep_exclusion） ====="
assert_eq "cargo tree の失敗は、0 件でも UNMEASURABLE" "UNMEASURABLE" "$(evaluate_dep_exclusion 101 0)"
assert_eq "0 件は PASS" "PASS" "$(evaluate_dep_exclusion 0 0)"
assert_eq "残留は FAIL" "FAIL" "$(evaluate_dep_exclusion 0 1)"
assert_eq "件数が取れないときは FAIL" "FAIL" "$(evaluate_dep_exclusion 0 "")"
assert_contains "本体: 依存 0 件は PASS" "[PASS] A:" "$(run_body_dep_exclusion "${no_deps_tree}" 0 "${with_deps_tree}")"
assert_contains "本体: 依存残留は FAIL" "[FAIL] A:" "$(run_body_dep_exclusion "${with_deps_tree}" 0 "${with_deps_tree}")"
assert_contains "本体: cargo tree の失敗（出力なし）は FAIL" "測定不能" "$(run_body_dep_exclusion "" 101 "${with_deps_tree}")"
assert_contains "本体: 有効時の依存 0 件（配線切れ）は FAIL" "[FAIL] A補足:" "$(run_body_dep_exclusion "${no_deps_tree}" 0 "${no_deps_tree}")"

echo "===== 基準A': unsafe の検出（find_unsafe_usages と本体の check_unsafe） ====="
assert_eq "clean フィクスチャは unsafe 0 件" "" "$(find_unsafe_usages "${FIXTURES_DIR}/clean")"
assert_eq "comment-only フィクスチャ（行コメントのみ）は誤検出なし" "" "$(find_unsafe_usages "${FIXTURES_DIR}/comment-only")"
assert_contains "with-unsafe フィクスチャは unsafe を検出" "lib.rs:" "$(find_unsafe_usages "${FIXTURES_DIR}/with-unsafe")"
assert_contains "本体: clean は PASS" "[PASS] A':" "$(run_body_unsafe clean)"
assert_contains "本体: comment-only は PASS" "[PASS] A':" "$(run_body_unsafe comment-only)"
assert_contains "本体: with-unsafe は FAIL" "[FAIL] A':" "$(run_body_unsafe with-unsafe)"

echo "===== 基準C: RESULT_JSON の検証（evaluate_ws_latency_json と本体の check_latency） ====="
# jq が無いと検証できないので、スキップせず失敗にする。
command -v jq >/dev/null 2>&1 || fail "jq が見つからない（基準 C の検証に必要）"

# 引数: $1 説明、$2 判定関数の期待値、$3 本体の期待値（PASS / FAIL）、$4 RESULT_JSON の内容
check_latency_json() {
    local json="${TMP}/result.json"
    printf '%s\n' "$4" >"${json}"
    assert_eq "$1" "$2" "$(evaluate_ws_latency_json "${json}")"
    assert_contains "本体: $1" "[$3] C:" "$(
        (
            # shellcheck source=../accept/websocket-accept.sh
            source "${ACCEPT_SCRIPT}" >/dev/null
            WEBSOCKET_ACCEPT_RESULT_JSON="${json}" check_latency
        ) 2>&1
    )"
}
check_latency_json "matrix・劣化率を含む JSON は PASS" PASS PASS '{
  "matrix": [{"impl": "fullscratch", "connections": 1000, "heartbeat_rtt_us": {"p95": 1200}}],
  "heartbeat_rtt_p95_degradation": {
    "min_connections": 1000,
    "max_connections": 10000,
    "heartbeat_rtt_p95_degradation_pct": {"fullscratch": 105.2, "axum": 108.1}
  }
}'
check_latency_json "matrix が空なら FAIL" EMPTY FAIL '{"matrix": []}'
check_latency_json "劣化率があっても matrix が空なら FAIL" EMPTY FAIL '{
  "matrix": [],
  "heartbeat_rtt_p95_degradation": {"heartbeat_rtt_p95_degradation_pct": {"fullscratch": 105.2}}
}'
# jq の `null | length` は 0 なので、欠落は空と同じ扱いになる。
check_latency_json "matrix が無ければ FAIL" EMPTY FAIL '{"runs": 3}'
check_latency_json "matrix があっても劣化率が無ければ FAIL" EMPTY FAIL '{"matrix": [{}]}'
check_latency_json "JSON でなければ FAIL" NO_MATRIX FAIL 'not json'
check_latency_json "空ファイルなら FAIL" NO_MATRIX FAIL ''
check_latency_json "劣化率が空文字なら FAIL" EMPTY FAIL '{
  "matrix": [{}],
  "heartbeat_rtt_p95_degradation": {"heartbeat_rtt_p95_degradation_pct": {"fullscratch": ""}}
}'

echo ""
echo "===== 本体を source して検査関数だけを呼んでも、ログの置き場がある ====="
# 計測の代わりに終了コード $1 を返す偽のベンチで check_nfr の出力を得る。
run_body_nfr() {
    (
        # shellcheck source=../accept/websocket-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        # shellcheck disable=SC2329 # 本体が command -v で探す
        oha() { :; }
        WORKSPACE_ROOT="${TMP}/nfr" TMPDIR="${TMP}"
        mkdir -p "${WORKSPACE_ROOT}/benches" "${WORKSPACE_ROOT}/target/release/examples"
        for bin in minimal ws_nfr6; do
            : >"${WORKSPACE_ROOT}/target/release/examples/${bin}"
            chmod +x "${WORKSPACE_ROOT}/target/release/examples/${bin}"
        done
        printf 'echo "偽のベンチのエラー" >&2\necho rps_ratio_pct=100.5\necho p95_ratio_pct=100.5\nexit %s\n' "$1" \
            >"${WORKSPACE_ROOT}/benches/ws-nfr6-bench.sh"
        check_nfr
    ) 2>&1
}
assert_contains "本体: 計測の失敗は、理由つきの FAIL" "失敗: 偽のベンチのエラー" "$(run_body_nfr 1)"
assert_contains "本体: 計測の成功は判定まで進む" "] D: " "$(run_body_nfr 0)"

echo ""
echo "===== 結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT} ====="
if [ "${FAIL_COUNT}" -gt 0 ]; then
    exit 1
fi
exit 0

#!/usr/bin/env bash
# scripts/accept/webrtc-accept.sh の判定ロジックのオフライン・セルフテスト
# （TASK-8.4 / #29）。
#
# - 判定関数（scripts/accept/lib/）は、本体が使うものをそのまま source して検証する
# - 本体は source すると関数定義だけを読み込むので、cargo などを差し替えて check_* の配線も検証する
#
# 呼び出し元: ci.yml の unsafe-triage ジョブ、または手元で
# `bash scripts/tests/run-webrtc-accept-tests.sh`。cargo・ネットワーク非依存（標準コマンドだけ）。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
FIXTURES_DIR="${SCRIPT_DIR}/fixtures/webrtc-accept"
ACCEPT_SCRIPT="${SCRIPTS_DIR}/accept/webrtc-accept.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

# shellcheck source=../accept/lib/plugin-accept-checks.sh
source "${SCRIPTS_DIR}/accept/lib/plugin-accept-checks.sh"

# shellcheck source=../accept/lib/nfr6-ratio.sh
source "${SCRIPTS_DIR}/accept/lib/nfr6-ratio.sh"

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
        # shellcheck source=../accept/webrtc-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        cargo() {
            case "$*" in
            *"--features webrtc"*) printf '%s\n' "${enabled_tree}" ;;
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
        # shellcheck source=../accept/webrtc-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        mkdir -p "${TMP}/$1/crates/plugin-webrtc"
        cp -R "${FIXTURES_DIR}/$1" "${TMP}/$1/crates/plugin-webrtc/src"
        cd "${TMP}/$1"
        cargo() { return 1; }
        check_unsafe
    ) 2>&1
}

echo "===== evaluate_nfr6_ratio: 狭義 NFR-6 帯（100.3〜100.8%）は PASS ====="
assert_eq "帯の下端 100.3 は PASS" "PASS" "$(evaluate_nfr6_ratio "100.3")"
assert_eq "帯の上端 100.8 は PASS" "PASS" "$(evaluate_nfr6_ratio "100.8")"
assert_eq "帯中央 100.5 は PASS" "PASS" "$(evaluate_nfr6_ratio "100.5")"

echo "===== evaluate_nfr6_ratio: 実務許容帯内・狭義帯外は WARN ====="
# 本タスクの実測値（TASK-8.4、baseline 比 95.23%）が該当する境界ケース。
assert_eq "実測相当 95.23 は WARN" "WARN" "$(evaluate_nfr6_ratio "95.23")"
assert_eq "実務下端 95 は WARN" "WARN" "$(evaluate_nfr6_ratio "95")"
assert_eq "実務上端 105 は WARN" "WARN" "$(evaluate_nfr6_ratio "105")"
assert_eq "99.9（狭義帯直下）は WARN" "WARN" "$(evaluate_nfr6_ratio "99.9")"

echo "===== evaluate_nfr6_ratio: 実務許容帯外は FAIL（フェイルクローズ） ====="
assert_eq "94.99 は FAIL" "FAIL" "$(evaluate_nfr6_ratio "94.99")"
assert_eq "105.01 は FAIL" "FAIL" "$(evaluate_nfr6_ratio "105.01")"
assert_eq "大幅劣化 60 は FAIL" "FAIL" "$(evaluate_nfr6_ratio "60")"
assert_eq "異常値 200 は FAIL" "FAIL" "$(evaluate_nfr6_ratio "200")"

echo "===== evaluate_nfr6_ratio: p95 比が判定に寄与すること（レビュー指摘 #29 是正） ====="
# RPS 比が帯内でも p95 比が実務許容帯（105%）を超えれば総合判定は FAIL とする。
assert_eq "RPS 100.5（狭義帯内）・p95 106.57（実務帯外）は FAIL" "FAIL" "$(evaluate_nfr6_ratio "100.5" "106.57")"
# RPS・p95 とも狭義帯内なら PASS。
assert_eq "RPS 100.5・p95 100.5（双方狭義帯内）は PASS" "PASS" "$(evaluate_nfr6_ratio "100.5" "100.5")"
# RPS は狭義帯内でも p95 が実務帯内・狭義帯外なら WARN に格上げされる。
assert_eq "RPS 100.5・p95 101.0（実務帯内・狭義帯外）は WARN" "WARN" "$(evaluate_nfr6_ratio "100.5" "101.0")"
# 本タスクの実測値（TASK-8.4、1 回目: RPS 95.23% / p95 106.57%）は RPS 単独では WARN
# 相当だが、p95 が実務帯を超えるため総合判定は FAIL となる。
assert_eq "実測相当（RPS 95.23・p95 106.57）は FAIL" "FAIL" "$(evaluate_nfr6_ratio "95.23" "106.57")"
# p95 が低い（レイテンシが改善している）方向への乖離は問題にしない（下限なし）。
assert_eq "RPS 100.5・p95 50（低レイテンシ方向）は PASS" "PASS" "$(evaluate_nfr6_ratio "100.5" "50")"
# 第 2 引数省略時は従来どおり RPS 比のみで判定する（後方互換）。
assert_eq "p95 省略時は RPS 比のみで判定" "PASS" "$(evaluate_nfr6_ratio "100.5")"

echo "===== 基準B: unsafe の検出（find_unsafe_usages と本体の check_unsafe） ====="
assert_eq "clean フィクスチャは unsafe 0 件" "" "$(find_unsafe_usages "${FIXTURES_DIR}/clean")"
assert_eq "comment-only フィクスチャ（行コメントのみ）は誤検出なし" "" "$(find_unsafe_usages "${FIXTURES_DIR}/comment-only")"
assert_contains "with-unsafe フィクスチャは unsafe を検出" "lib.rs:" "$(find_unsafe_usages "${FIXTURES_DIR}/with-unsafe")"
assert_contains "本体: clean は PASS" "[PASS] B:" "$(run_body_unsafe clean)"
assert_contains "本体: comment-only は PASS" "[PASS] B:" "$(run_body_unsafe comment-only)"
assert_contains "本体: with-unsafe は FAIL" "[FAIL] B:" "$(run_body_unsafe with-unsafe)"

echo "===== 基準A: 依存除外の判定（evaluate_dep_exclusion と本体の check_dep_exclusion） ====="
assert_eq "cargo tree の失敗は、0 件でも UNMEASURABLE" "UNMEASURABLE" "$(evaluate_dep_exclusion 101 0)"
assert_eq "0 件は PASS" "PASS" "$(evaluate_dep_exclusion 0 0)"
assert_eq "残留は FAIL" "FAIL" "$(evaluate_dep_exclusion 0 1)"
assert_eq "件数が取れないときは FAIL" "FAIL" "$(evaluate_dep_exclusion 0 "")"

# 本体と同じ順に、クレート名の列を取り出してから照合する。
count_webrtc_deps() {
    printf '%s\n' "$1" | crate_name_column | count_matching_lines "${WEBRTC_FAMILY_PATTERN}"
}
no_deps_tree="fandhe-backend-core v0.1.0
tokio v1.40.0"
with_deps_tree="fandhe-backend-core v0.1.0
webrtc v0.11.0"
rtc_only_tree="fandhe-backend-core v0.1.0
rtc-ice v0.21.1"
path_tree="fandhe-backend-core v0.5.0 (/work/wt-webrtc021/crates/core)
fandhe-backend-http v0.5.0 (/work/wt-webrtc021/crates/http)"
assert_eq "webrtc 依存なしは 0 件" "0" "$(count_webrtc_deps "${no_deps_tree}")"
assert_eq "webrtc の残留は 1 件" "1" "$(count_webrtc_deps "${with_deps_tree}")"
# webrtc 0.21 系は `webrtc` を含まない名前の依存が大半を占める。
assert_eq "rtc-* だけの残留も数える" "1" "$(count_webrtc_deps "${rtc_only_tree}")"
assert_eq "rtc 単独の残留も数える" "1" "$(count_webrtc_deps "rtc v0.21.1")"
assert_eq "rtcp（別クレート）は数えない" "0" "$(count_webrtc_deps "rtcp v0.1.0")"
assert_eq "workspace のパスに webrtc を含むだけの行は数えない" "0" "$(count_webrtc_deps "${path_tree}")"
assert_contains "本体: 依存 0 件は PASS" "[PASS] A:" "$(run_body_dep_exclusion "${no_deps_tree}" 0 "${with_deps_tree}")"
assert_contains "本体: 依存残留は FAIL" "[FAIL] A:" "$(run_body_dep_exclusion "${with_deps_tree}" 0 "${with_deps_tree}")"
assert_contains "本体: cargo tree の失敗（出力なし）は FAIL" "測定不能" "$(run_body_dep_exclusion "" 101 "${with_deps_tree}")"
assert_contains "本体: rtc-* だけの残留も FAIL" "[FAIL] A:" "$(run_body_dep_exclusion "${rtc_only_tree}" 0 "${with_deps_tree}")"
assert_contains "本体: パスに webrtc を含むだけなら PASS" "[PASS] A:" "$(run_body_dep_exclusion "${path_tree}" 0 "${with_deps_tree}")"

echo ""
echo "===== 本体を source して検査関数だけを呼んでも、ログの置き場がある ====="
# 計測の代わりに終了コード $1 を返す偽のベンチで check_nfr6 の出力を得る。
run_body_nfr() {
    (
        # shellcheck source=../accept/webrtc-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        # shellcheck disable=SC2329 # 本体が command -v で探す
        oha() { :; }
        # shellcheck disable=SC2030 # 差し替えはこのサブシェルの中だけ
        WORKSPACE_ROOT="${TMP}/nfr" TMPDIR="${TMP}"
        mkdir -p "${WORKSPACE_ROOT}/benches" "${WORKSPACE_ROOT}/target/release/examples"
        for bin in minimal webrtc_nfr6; do
            : >"${WORKSPACE_ROOT}/target/release/examples/${bin}"
            chmod +x "${WORKSPACE_ROOT}/target/release/examples/${bin}"
        done
        printf 'echo "偽のベンチのエラー" >&2\necho rps_ratio_pct=100.5\necho p95_ratio_pct=100.5\nexit %s\n' "$1" \
            >"${WORKSPACE_ROOT}/benches/webrtc-nfr6-bench.sh"
        check_nfr6
    ) 2>&1
}
assert_contains "本体: 計測の失敗は、理由つきの FAIL" "失敗: 偽のベンチのエラー" "$(run_body_nfr 1)"
assert_contains "本体: 計測の成功は判定まで進む" "] E: " "$(run_body_nfr 0)"

run_body_features() {
    (
        # shellcheck source=../accept/webrtc-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        cargo() {
            echo "偽の cargo のエラー" >&2
            return 101
        }
        TMPDIR="${TMP}"
        check_features_present
    ) 2>&1
}
assert_contains "本体: cargo metadata の失敗は、理由つきの FAIL" "失敗: 偽の cargo のエラー" "$(run_body_features)"

echo ""
echo "===== 結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT} ====="
if [ "${FAIL_COUNT}" -gt 0 ]; then
    exit 1
fi
exit 0

#!/usr/bin/env bash
# openapi-accept.sh のセルフテスト（TASK-3.3、#32）。
#
# `scripts/accept/openapi-accept.sh` はネットワーク・cargo ビルド・`openapi-spec-validator`
# の有無に依存するため、本スクリプトは判定（`lib/openapi-accept-checks.sh`）と本体の配線、
# `lib/common.sh` の PASS/FAIL/SKIP 集計と終了コードの対応、一時ログの置き場を検証する。
# 本体は source し、cargo を差し替えて check_* を個別に呼ぶ。`run-pay-for-what-you-use-tests.sh` 等と同じくネットワーク・cargo
# ビルドに依存せず完結させる。
#
# 検証範囲外（本スクリプトが担わないもの）:
#   - openapi-accept.sh 全体の実行結果そのもの（cargo test 実行・validator 呼び出しを
#     含むため、CI・人間によるローカル実行で確認する）
#   - openapi-spec-validator 自体の判定精度（ツール側の責務）
#
# 呼び出し元: `.github/workflows/ci.yml` の unsafe-triage ジョブ。

# run_body はサブシェルの中だけで WORKSPACE_ROOT を差し替え、cargo を間接的に呼ぶ。
# shellcheck disable=SC2030,SC2031,SC2317,SC2329
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FIXTURES_DIR="${SCRIPT_DIR}/fixtures/openapi-accept"
WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

PASS_COUNT=0
FAIL_COUNT=0

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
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

ACCEPT_SCRIPT="${WORKSPACE_ROOT}/scripts/accept/openapi-accept.sh"
# shellcheck source=../accept/lib/openapi-accept-checks.sh
source "${WORKSPACE_ROOT}/scripts/accept/lib/openapi-accept-checks.sh"

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

# 本体を source し、$1 を workspace ルートに見立てて検査関数 $2 の出力を得る。
# cargo は実行せず、引数を出力して CARGO_STATUS（既定 0）を返すものに差し替える。
run_body() {
    (
        # shellcheck source=../accept/openapi-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        cargo() {
            echo "cargo $*" >>"${TMP}/cargo-calls"
            return "${CARGO_STATUS:-0}"
        }
        WORKSPACE_ROOT="$1" TMPDIR="${TMP}"
        "$2"
    ) 2>&1
}

# フィクスチャ（$2）を性能レポートに見立て、判定（$3）と本体の記録（$4）を確かめる。空の $2 はレポート不在。
check_perf() {
    local root="${TMP}/perf-root"
    local report="${root}/benches/reports/task-3.3-openapi-performance.md"
    rm -rf "${root}"
    mkdir -p "${report%/*}"
    [ -z "$2" ] || cp "${FIXTURES_DIR}/$2" "${report}"
    assert_eq "$1" "$3" "$(openapi_perf_verdict "${report}")"
    assert_contains "本体: $1" "[$4] 4:" "$(run_body "${root}" check_performance)"
}

# フィクスチャ（$2）を ci.yml に見立て、判定（$3、yes / no）と本体の記録（$4）を確かめる。
check_ci() {
    local root="${TMP}/ci-root"
    local ci="${root}/.github/workflows/ci.yml"
    local actual=no
    rm -rf "${root}"
    mkdir -p "${ci%/*}"
    cp "$2" "${ci}"
    if ci_has_openapi_two_stage "${ci}"; then actual=yes; fi
    assert_eq "$1" "$3" "${actual}"
    assert_contains "本体: $1" "[$4] 5:" "$(run_body "${root}" check_ci_order)"
}

echo "===== CI 2 段階ビルドジョブの存在確認（節 5） ====="
check_ci "ジョブとスクリプト呼び出しの両方があれば PASS" "${FIXTURES_DIR}/ci-with-job.yml" yes PASS
check_ci "ジョブが無ければ FAIL" "${FIXTURES_DIR}/ci-without-job.yml" no FAIL
printf 'jobs:\n  openapi-two-stage:\n    steps: []\n' >"${TMP}/job-only.yml"
check_ci "ジョブだけでスクリプト呼び出しが無ければ FAIL" "${TMP}/job-only.yml" no FAIL
printf 'run: bash scripts/openapi-two-stage.sh\n' >"${TMP}/script-only.yml"
check_ci "スクリプト呼び出しだけでジョブが無ければ FAIL" "${TMP}/script-only.yml" no FAIL
check_ci "実リポジトリの ci.yml は PASS" "${WORKSPACE_ROOT}/.github/workflows/ci.yml" yes PASS
assert_contains "本体: ci.yml が無ければ FAIL" "[FAIL] 5:" "$(run_body "${TMP}/none" check_ci_order)"

echo ""
echo "===== 性能レポートの判定行（節 4、#259） ====="
check_perf "本文に BLOCKED の注記があっても判定行が PASS なら PASS" perf-pass-with-blocked-note.md PASS PASS
check_perf "判定行が BLOCKED なら SKIP" perf-blocked-line.md BLOCKED SKIP
check_perf "判定行が無ければ FAIL（本文の BLOCKED では SKIP にしない）" perf-no-verdict.md UNKNOWN FAIL
check_perf "レポートが無ければ FAIL" "" MISSING FAIL
assert_contains "実リポジトリの性能レポートは PASS" "[PASS] 4:" "$(run_body "${WORKSPACE_ROOT}" check_performance)"

echo ""
echo "===== openapi.json の構文妥当性（節 1） ====="
# $1 を openapi.json の中身（空ならファイルなし）、$2 を見つかる検証器（cli / module / none）として本体の記録を得る。
# 検証器は、JSON として読めて openapi フィールドを持つかだけを見る偽物。
run_json_syntax() {
    local root="${TMP}/json-root"
    rm -rf "${root}"
    mkdir -p "${root}/crates/plugin-openapi"
    [ -z "$1" ] || printf '%s' "$1" >"${root}/crates/plugin-openapi/openapi.json"
    (
        # shellcheck source=../accept/openapi-accept.sh
        source "${ACCEPT_SCRIPT}" >/dev/null
        validator="$2"
        check_tool() { [ "${validator}" = cli ]; }
        openapi-spec-validator() { jq -e 'has("openapi")' "$1"; }
        python3() {
            [ "${validator}" = module ] || return 1
            [ "$1" = -c ] || openapi-spec-validator "$3"
        }
        WORKSPACE_ROOT="${root}" TMPDIR="${TMP}"
        check_json_syntax
    ) 2>&1
}
good_json='{"openapi": "3.1.0", "info": {}, "paths": {}}'
for validator in cli module; do
    assert_contains "正しい JSON は PASS（${validator}）" "[PASS] 1:" "$(run_json_syntax "${good_json}" "${validator}")"
    assert_contains "壊れた JSON は FAIL（${validator}）" "がエラーを検出" "$(run_json_syntax '{"openapi": ' "${validator}")"
    assert_contains "ファイルが無ければ FAIL（${validator}）" "openapi.json が見つかりません" "$(run_json_syntax "" "${validator}")"
done
assert_contains "検証器が無ければ、正しい JSON でも FAIL" "判定不能" "$(run_json_syntax "${good_json}" none)"

echo ""
echo "===== 実装との突合（節 2）が呼ぶコマンド ====="
out="$(run_body "${WORKSPACE_ROOT}" check_implementation)"
assert_contains "2a: 成功なら PASS" "[PASS] 2a:" "${out}"
assert_contains "2b: 成功なら PASS" "[PASS] 2b:" "${out}"
assert_eq "2a・2b のテストを 1 回ずつ実行する" "cargo test -p fandhe-backend-plugin-openapi
cargo test -p fandhe-backend-core --example openapi_endpoints" "$(cat "${TMP}/cargo-calls")"
out="$(CARGO_STATUS=101 run_body "${WORKSPACE_ROOT}" check_implementation)"
assert_contains "2a: 失敗なら FAIL" "[FAIL] 2a:" "${out}"
assert_contains "2b: 失敗なら FAIL" "[FAIL] 2b:" "${out}"

echo ""
echo "===== NFR-6（節 6） ====="
# 偽のベンチ（$1 終了コード、$2 RPS 比、$3 p95 比。空なら行を出さない）で check_nfr の記録を得る。$4 が no-bin なら計測用バイナリを置かない。
run_nfr() {
    local root="${TMP}/nfr-root" bin
    rm -rf "${root}"
    # 実効 target ディレクトリが既定の target/ ではない場合を再現する。
    mkdir -p "${root}/benches/lib" "${root}/other-target/release/examples"
    printf 'BENCH_TARGET_DIR=%q\n' "${root}/other-target" >"${root}/benches/lib/common.sh"
    if [ "${4:-}" != no-bin ]; then
        for bin in minimal openapi_nfr6; do
            : >"${root}/other-target/release/examples/${bin}"
            chmod +x "${root}/other-target/release/examples/${bin}"
        done
    fi
    {
        echo 'echo "偽のベンチのエラー" >&2'
        [ -z "$2" ] || echo "echo rps_ratio_pct=$2"
        [ -z "$3" ] || echo "echo p95_ratio_pct=$3"
        echo "exit $1"
    } >"${root}/benches/openapi-nfr6-bench.sh"
    (
        oha() { :; } # 本体が command -v で探す
        run_body "${root}" check_nfr
    )
}
assert_contains "狭義帯の内側なら PASS" "[PASS] 6:" "$(run_nfr 0 100.5 100.5)"
assert_contains "狭義帯の外でも実務許容帯の内側なら WARN" "[WARN] 6:" "$(run_nfr 0 98 101)"
assert_contains "RPS 比が実務許容帯の外なら FAIL" "[FAIL] 6:" "$(run_nfr 0 90 100.5)"
assert_contains "p95 比が実務許容帯の外なら FAIL" "[FAIL] 6:" "$(run_nfr 0 100.5 110)"
assert_contains "計測の失敗は、理由つきの FAIL" "失敗: 偽のベンチのエラー" "$(run_nfr 1 100.5 100.5)"
assert_contains "RPS 比の行が無ければ FAIL" "[FAIL] 6:" "$(run_nfr 0 "" 100.5)"
assert_contains "p95 比の行が無ければ FAIL" "[FAIL] 6:" "$(run_nfr 0 100.5 "")"
assert_contains "計測用バイナリが無ければ SKIP" "[SKIP] 6:" "$(run_nfr 0 100.5 100.5 no-bin)"

echo ""
echo "===== 一時ログの置き場（scripts/lib/log-dir.sh） ====="
# 引数: $1 終了コード、$2 ログの中身（空なら空ファイル）。標準エラーの出力を返す。
run_log_dir() {
    mkdir -p "${TMP}/a b"
    rm -rf "${TMP}/a b"/*
    TMPDIR="${TMP}/a b" bash -c '
        set -euo pipefail
        source "$1"
        init_log_dir demo
        printf "%s" "$3" >"${RUN_LOG_DIR}/x.log"
        exit "$2"' _ "${WORKSPACE_ROOT}/scripts/lib/log-dir.sh" "$1" "$2" 2>&1 || echo "rc=$?"
}
assert_eq "成功なら何も表示しない" "" "$(run_log_dir 0 detail)"
assert_eq "成功なら消す" "" "$(ls "${TMP}/a b")"
out="$(run_log_dir 3 detail)"
assert_contains "失敗なら場所を表示する" "詳細ログ: ${TMP}/a b/demo." "${out}"
assert_contains "失敗の終了コードを変えない" "rc=3" "${out}"
assert_eq "失敗ならログを残す" "detail" "$(cat "${TMP}/a b"/demo.*/x.log)"
assert_eq "失敗でもログが空なら残さない" "rc=3" "$(run_log_dir 3 "")"
assert_eq "失敗でもログが空なら消す" "" "$(ls "${TMP}/a b")"
assert_contains "失敗ならログの末尾を、名前を付けて表示する" "[x.log] detail" "${out}"
out="$(run_log_dir 3 "$(seq 1 50)")"
assert_eq "1 つのログは末尾 20 行まで" "$(seq 31 50)" "$(sed -n 's/^\[x\.log\] //p' <<<"${out}")"
out="$(run_log_dir 3 "$(printf '%05000d' 0)END")"
assert_contains "長い行も末尾を残す" "0END" "${out}"
assert_eq "1 つのログは 4000 バイトまで" 4000 "$(sed -n 's/^\[x\.log\] //p' <<<"${out}" | tr -d '\n' | wc -c | tr -d ' ')"
out="$(run_log_dir 3 "$(printf '::error::x\r\n\033[31mred')")"
assert_eq "行頭の命令と制御文字をそのまま出さない" "[x.log] ::error::x
[x.log] [31mred" "$(grep '^\[x' <<<"${out}")"
# 引数: $1 本文（init_log_dir の前後の処理）。log-dir.sh を source した bash で実行する。
run_log_script() {
    TMPDIR="${TMP}" bash -c 'set -euo pipefail; source "$1"; eval "$2"' _ "${WORKSPACE_ROOT}/scripts/lib/log-dir.sh" "$1" 2>&1 || echo "rc=$?"
}
# shellcheck disable=SC2016 # 本文は呼び出し先の bash で展開する
out="$(run_log_script 'init_log_dir many; for i in $(seq 10 34); do echo "n$i" >"${RUN_LOG_DIR}/$i.log"; done; echo "error: boom" >"${RUN_LOG_DIR}/z.log"; exit 4')"
assert_contains "エラーを含むログを、件数の上限で省かない" "[z.log] error: boom" "${out}"
assert_eq "表示するログは 20 件まで" 20 "$(grep -c '^\[' <<<"${out}")"
assert_contains "省略した件数を表示する" "ほか 6 件のログは省略" "${out}"
assert_contains "末尾の表示で終了コードを変えない" "rc=4" "${out}"
assert_eq "余分な引数は拒む" "エラー: init_log_dir の引数は接頭辞 1 つだけです
rc=1" "$(run_log_script 'init_log_dir demo extra')"
out="$(run_log_script 'trap "echo 元の後始末" EXIT; init_log_dir demo')"
assert_contains "既存の EXIT trap があれば拒む" "EXIT trap が設定済み" "${out}"
assert_contains "既存の EXIT trap は残る" "元の後始末" "${out}"

echo ""
echo "===== lib/common.sh の PASS/FAIL/SKIP 集計と終了コードの対応検証 ====="

# サブシェルで lib/common.sh を source し、record_* の組み合わせごとに
# summary_exit_code() が正しい終了コードを返すことを検証する（openapi-accept.sh の
# 「SKIP は判定不能の安全側記録であり非 0 終了させない」という設計方針そのものを固定化する）。
check_exit_code() {
    local desc="$1"
    local expected="$2"
    shift 2
    local actual
    actual="$(
        # shellcheck source=../accept/lib/common.sh
        source "${WORKSPACE_ROOT}/scripts/accept/lib/common.sh" >/dev/null
        for entry in "$@"; do
            "record_${entry%%:*}" "criterion" "${entry#*:}" >/dev/null
        done
        summary_exit_code
    )"
    if [ "${actual}" -eq "${expected}" ]; then
        pass "${desc}（exit code: ${actual}）"
    else
        fail "${desc}（期待 exit code: ${expected}, 実際: ${actual}）"
    fi
}

check_exit_code "PASS のみ → exit 0" 0 "pass:ok"
check_exit_code "SKIP のみ → exit 0（判定不能を非 0 にしない）" 0 "skip:blocked"
check_exit_code "PASS + SKIP 混在 → exit 0" 0 "pass:ok" "skip:blocked"
check_exit_code "FAIL を含む → exit 1" 1 "pass:ok" "skip:blocked" "fail:ng"

echo ""
echo "===== 結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT} ====="
if [ "${FAIL_COUNT}" -gt 0 ]; then
    exit 1
fi

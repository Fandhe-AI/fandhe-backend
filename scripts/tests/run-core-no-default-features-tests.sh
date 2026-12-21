#!/usr/bin/env bash
# core-no-default-features-test.sh（#1437）の突き合わせ・件数検査のセルフテスト。
# `--tests-dir` と `--list-file` を注入するので cargo は不要。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TARGET="${SCRIPT_DIR}/../core-no-default-features-test.sh"
NAMES=(
    plugin_boundary_disabled plugin_compression_boundary_disabled plugin_cors_boundary_disabled
    plugin_graphql_boundary_disabled plugin_openapi_boundary_disabled plugin_static_boundary_disabled
    plugin_tracing_boundary_disabled websocket_upgrade_disabled
)

PASS_COUNT=0
FAIL_COUNT=0
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# 期待する終了コードで終わるかを確かめる。
expect_exit() {
    local desc="$1" want="$2"
    shift 2
    "$@" >/dev/null 2>&1
    local got=$?
    if [ "$got" -eq "$want" ]; then
        echo "PASS: ${desc}"
        PASS_COUNT=$((PASS_COUNT + 1))
    else
        echo "FAIL: ${desc}（期待 ${want}、実際 ${got}）" >&2
        FAIL_COUNT=$((FAIL_COUNT + 1))
    fi
}

make_tests_dir() {
    local dir="$1" n
    mkdir -p "$dir"
    for n in "${NAMES[@]}"; do
        printf '#![cfg(not(feature = "x"))]\n' >"${dir}/${n}.rs"
    done
    printf '#![cfg(feature = "x")]\n' >"${dir}/other.rs"
}

make_list() {
    local file="$1" skip="${2:-}" n
    : >"$file"
    for n in "${NAMES[@]}"; do
        [ "$n" = "$skip" ] && continue
        echo "fandhe-backend-core::${n} some_test" >>"$file"
    done
}

make_tests_dir "${work}/ok"
make_list "${work}/ok.list"
expect_exit "全件そろう" 0 bash "$TARGET" --tests-dir "${work}/ok" --list-file "${work}/ok.list"

make_tests_dir "${work}/renamed"
mv "${work}/renamed/websocket_upgrade_disabled.rs" "${work}/renamed/websocket_upgrade_off.rs"
expect_exit "期待にあるファイルが無い（改名）" 1 bash "$TARGET" --tests-dir "${work}/renamed" --list-file "${work}/ok.list"

make_tests_dir "${work}/extra"
printf '#![cfg(not(feature = "y"))]\n' >"${work}/extra/new_disabled.rs"
expect_exit "期待に無い無効テストが増えた" 1 bash "$TARGET" --tests-dir "${work}/extra" --list-file "${work}/ok.list"

# 色付き（CARGO_TERM_COLOR=always 相当）の list 出力でも数えられる
sed $'s/^\\(fandhe-backend-core::[a-z_]*\\)/\x1b[35;1m\\1\x1b[0m/' "${work}/ok.list" >"${work}/color.list"
expect_exit "色付きの list 出力" 0 bash "$TARGET" --tests-dir "${work}/ok" --list-file "${work}/color.list"

make_list "${work}/zero.list" plugin_cors_boundary_disabled
expect_exit "1 本のバイナリが 0 件" 1 bash "$TARGET" --tests-dir "${work}/ok" --list-file "${work}/zero.list"

mkdir -p "${work}/empty"
expect_exit "発見 0 件" 1 bash "$TARGET" --tests-dir "${work}/empty" --list-file "${work}/ok.list"

expect_exit "不明な引数" 2 bash "$TARGET" --bogus

echo "合計: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT}"
[ "$FAIL_COUNT" -eq 0 ]

#!/usr/bin/env bash
# unstable-feature-check.sh のセルフテスト。外部依存ゼロの一時 workspace で実 `cargo tree` を通し、
# 漏れの陽性・陰性と判定不能時の fail-closed を確認する。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="$(cd "${SCRIPT_DIR}/.." && pwd)/unstable-feature-check.sh"
export CARGO_NET_OFFLINE=true

PASS_COUNT=0
FAIL_COUNT=0
pass() { echo "PASS: $1"; PASS_COUNT=$((PASS_COUNT + 1)); }
fail() { echo "FAIL: $1" >&2; FAIL_COUNT=$((FAIL_COUNT + 1)); }

BASE="$(mktemp -d)"
trap 'rm -rf "${BASE}"' EXIT

# 引数: ケース名、a の [features] 本文、a の [dependencies]/[dev-dependencies] 追記、b の Cargo 追記、期待 exit
run_case() {
    local name="$1" a_features="$2" a_deps="$3" b_extra="$4" expect="$5" needle="${6:-}"
    local ws="${BASE}/${name// /_}"
    mkdir -p "${ws}/a/src" "${ws}/b/src"
    printf '[workspace]\nmembers = ["a", "b"]\nresolver = "3"\n' > "${ws}/Cargo.toml"
    printf '[package]\nname = "a"\nversion = "0.1.0"\nedition = "2021"\n[features]\n%s\n%s\n' \
        "${a_features}" "${a_deps}" > "${ws}/a/Cargo.toml"
    printf '[package]\nname = "b"\nversion = "0.1.0"\nedition = "2021"\n%s\n' \
        "${b_extra}" > "${ws}/b/Cargo.toml"
    : > "${ws}/a/src/lib.rs"; : > "${ws}/b/src/lib.rs"
    local out code
    set +e
    out="$(FANDHE_BACKEND_UNSTABLE_CHECK_REPO_ROOT="${ws}" bash "${CHECK}" 2>&1)"
    code=$?
    set -e
    local ok=1
    if [ "${expect}" = "pass" ]; then [ "${code}" -eq 0 ] || ok=0; else [ "${code}" -ne 0 ] || ok=0; fi
    if [ -n "${needle}" ] && [[ "${out}" != *"${needle}"* ]]; then ok=0; fi
    if [ "${ok}" -eq 1 ]; then pass "${name}"; else fail "${name}（exit=${code}）: ${out}"; fi
}

run_case "実験 feature なしは PASS（0 件と表示）" 'default = []' '' '' pass "0 件"
run_case "default 外の実験 feature は PASS" $'default = []\nunstable-x = []' '' '' pass "1 件"
run_case "default に直接入ると FAIL" $'default = ["unstable-x"]\nunstable-x = []' '' '' fail "unstable-x"
run_case "別 feature 経由は FAIL" $'default = ["fast"]\nfast = ["unstable-x"]\nunstable-x = []' '' '' fail "unstable-x"
run_case "下線表記も検出する" $'default = ["unstable_x"]\nunstable_x = []' '' '' fail "unstable_x"
run_case "他 member の依存宣言での有効化は FAIL" $'default = []\nunstable-x = []' '' $'[dependencies]\na = { path = "../a", features = ["unstable-x"] }' fail "unstable-x"
run_case "ホスト以外の target 専用依存での有効化は FAIL" $'default = []\nunstable-x = []' '' $'[target.\'cfg(windows)\'.dependencies]\na = { path = "../a", features = ["unstable-x"] }' fail "unstable-x"
run_case "dev-dependency での有効化は FAIL" $'default = []\nunstable-x = []' '' $'[dev-dependencies]\na = { path = "../a", features = ["unstable-x"] }' fail "unstable-x"
run_case "他 member の feature 転送は FAIL" $'default = []\nunstable-x = []' '' $'[dependencies]\na = { path = "../a" }\n[features]\ndefault = ["a/unstable-x"]' fail "unstable-x"
run_case "default と通常 feature の組み合わせでのみ有効になる実験 feature は FAIL" \
    $'default = []\nunstable-x = []' '' \
    $'[dependencies]\na = { path = "../a", optional = true }\n[features]\ndefault = ["dep:a"]\nfast = ["a?/unstable-x"]' fail "unstable-x"

# 判定不能: 壊れた manifest は PASS にしない。
ws="${BASE}/broken"; mkdir -p "${ws}/a/src"
printf '[workspace]\nmembers = ["a"]\n' > "${ws}/Cargo.toml"; printf 'not toml [[[' > "${ws}/a/Cargo.toml"; : > "${ws}/a/src/lib.rs"
set +e
FANDHE_BACKEND_UNSTABLE_CHECK_REPO_ROOT="${ws}" bash "${CHECK}" >/dev/null 2>&1
code=$?
set -e
if [ "${code}" -ne 0 ]; then pass "壊れた manifest は非 0（判定不能で PASS しない）"; else fail "壊れた manifest が PASS"; fi

echo "===== 結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT} ====="
[ "${FAIL_COUNT}" -eq 0 ]

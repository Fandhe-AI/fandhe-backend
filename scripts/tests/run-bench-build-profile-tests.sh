#!/usr/bin/env bash
# benches/lib/build-profile.sh（比較実装のビルド設定一致検査）のセルフテスト（イシュー #1080）。
# オフライン・cargo ビルド不要。fixture に実 manifest を複製し REPO_ROOT を差し替えて検証する。
# 使い方: bash scripts/tests/run-bench-build-profile-tests.sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
# shellcheck source=../../benches/lib/build-profile.sh
source "${ROOT}/benches/lib/build-profile.sh"

PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }
# expect <期待 rc> <名前> <コマンド...>
expect() {
    local want="$1" name="$2" rc=0
    shift 2
    "$@" >/dev/null 2>&1 || rc=$?
    if [ "${rc}" = "${want}" ]; then ok "${name}"; else ng "${name}（期待 ${want}、実際 ${rc}）"; fi
}

mkfix() {
    local d="${TMP}/$1"
    rm -rf "${d}"
    mkdir -p "${d}/benches/refs" "${d}/benches/microbench" "${d}/home"
    cp "${ROOT}/Cargo.toml" "${d}/Cargo.toml"
    cp "${ROOT}/benches/refs/Cargo.toml" "${d}/benches/refs/Cargo.toml"
    printf '[workspace]\n' >"${d}/benches/microbench/Cargo.toml"
    echo "${d}"
}
check_in() { ( unset RUSTC CARGO_BUILD_RUSTC CARGO_BUILD_INCREMENTAL RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_BENCH_COMPARE_LTO CARGO_PROFILE_RELEASE_LTO; export CARGO_HOME="$1/home"; REPO_ROOT="$1" bp_check ); }

f="$(mkfix ok)"
expect 0 "実 manifest と同一構成は一致" check_in "${f}"

f="$(mkfix lto)"
sed -i.bak 's/^lto = "fat"/lto = "thin"/' "${f}/benches/refs/Cargo.toml"
expect 1 "lto 不一致は拒否" check_in "${f}"

f="$(mkfix lto-true)"
sed -i.bak 's/^lto = "fat"/lto = true/' "${f}/benches/refs/Cargo.toml"
expect 0 "lto = true は fat と同義として一致" check_in "${f}"

f="$(mkfix cgu)"
sed -i.bak 's/^codegen-units = 1/codegen-units = 16/' "${f}/Cargo.toml"
expect 1 "codegen-units 不一致は拒否" check_in "${f}"

f="$(mkfix missing)"
sed -i.bak '/^panic = "unwind"/d' "${f}/Cargo.toml"
expect 1 "必須キー欠落は拒否" check_in "${f}"

f="$(mkfix pkg)"
printf '\n[profile.bench-compare.package.foo]\nopt-level = 1\n' >>"${f}/Cargo.toml"
expect 1 "package 下位テーブルは拒否" check_in "${f}"

f="$(mkfix unreg)"
mkdir -p "${f}/benches/newref"
printf '[workspace]\n' >"${f}/benches/newref/Cargo.toml"
expect 1 "未登録 workspace は拒否" check_in "${f}"

f="$(mkfix env)"
expect 1 "CARGO_PROFILE_* 環境変数は拒否" env CARGO_PROFILE_BENCH_COMPARE_LTO=off bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 1 "RUSTFLAGS は拒否" env RUSTFLAGS="-C opt-level=1" bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 1 "RUSTC は拒否（記録する rustc と食い違うため）" env RUSTC=/bin/false bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 1 "CARGO_BUILD_RUSTC は拒否" env CARGO_BUILD_RUSTC=/bin/false bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 1 "CARGO_BUILD_INCREMENTAL=true は拒否" env CARGO_BUILD_INCREMENTAL=true bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 0 "CARGO_BUILD_INCREMENTAL=false は許容" env CARGO_BUILD_INCREMENTAL=false bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"

f="$(mkfix cfg)"
mkdir -p "${f}/.cargo"
printf '[profile.release]\nlto = "off"\n' >"${f}/.cargo/config.toml"
expect 1 ".cargo/config の [profile] は拒否" check_in "${f}"

f="$(mkfix cfg2)"
printf '[build]\nrustflags = ["-C", "opt-level=1"]\n' >"${f}/home/config.toml"
expect 1 "CARGO_HOME の build.rustflags は拒否" check_in "${f}"

f="$(mkfix cfg3)"
printf '[build]\nrustc = "/bin/false"\n' >"${f}/home/config.toml"
expect 1 "CARGO_HOME の build.rustc は拒否" check_in "${f}"

# bench-compare に効かない dev 系の env（CI の workflow env 相当）は許容する
f="$(mkfix devenv)"
expect 0 "CARGO_PROFILE_DEV_DEBUG は許容" env CARGO_PROFILE_DEV_DEBUG=line-tables-only bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"
expect 1 "CARGO_PROFILE_RELEASE_LTO は拒否" env CARGO_PROFILE_RELEASE_LTO=off bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}"

# エラー出力に env の値を出さない
out="$(env CARGO_PROFILE_BENCH_COMPARE_X=SECRETVALUE bash -c 'source "$1"; export REPO_ROOT="$2" CARGO_HOME="$2/home"; bp_check' _ "${ROOT}/benches/lib/build-profile.sh" "${f}" 2>&1 || true)"
case "${out}" in *SECRETVALUE*) ng "env の値がエラー出力に漏れた" ;; *) ok "env の値はエラー出力に出ない" ;; esac

# ダンプ・照合
f="$(mkfix dump)"
printf 'binary-a' >"${TMP}/bin-a"
printf 'binary-b' >"${TMP}/bin-b"
( export CARGO_HOME="${f}/home"; REPO_ROOT="${f}" bp_dump "${TMP}/dump.json" "${TMP}/bin-a" ) && ok "ダンプ生成" || ng "ダンプ生成"
expect 0 "ダンプ照合: 一致" bp_verify_bin "${TMP}/dump.json" "${TMP}/bin-a"
expect 1 "ダンプ照合: 不一致" bp_verify_bin "${TMP}/dump.json" "${TMP}/bin-b"
expect 0 "ダンプの lto は fat" jq -e '.settings.lto == "fat" and .settings["codegen-units"] == 1' "${TMP}/dump.json"
if grep -q -e "${HOME}" -e "${TMP}" "${TMP}/dump.json"; then ng "ダンプに絶対パスが含まれる"; else ok "ダンプに絶対パス・ホームが含まれない"; fi

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" = 0 ]

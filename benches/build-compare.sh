#!/usr/bin/env bash
# 全比較実装を `bench-compare` プロファイル（LTO fat・codegen-units=1・panic=unwind）でビルドし、
# 設定ダンプ（build-profile.json）を出力する（イシュー #1080）。
#
# 使い方: ./benches/build-compare.sh [--check-only] [--out <path>]
#   --check-only  プロファイル一致検査だけを行う（ビルドしない）
#   --out <path>  ダンプの出力先（既定: <target>/bench-compare/build-profile.json）
# 比較表への反映: BUILD_PROFILE_JSON=<ダンプ> ./benches/bench-compare.sh NAME=BIN ...
# 終了コード: 0 成功 / 1 不一致・上書き検知・ビルド失敗 / 2 前提エラー・引数エラー

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
export REPO_ROOT
# shellcheck source=lib/build-profile.sh
source "${SCRIPT_DIR}/lib/build-profile.sh"

usage() { echo "使い方: $0 [--check-only] [--out <path>]" >&2; }

CHECK_ONLY=0
OUT=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --check-only) CHECK_ONLY=1; shift ;;
        --out) [ "$#" -ge 2 ] || { usage; exit 2; }; OUT="$2"; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) usage; exit 2 ;;
    esac
done

bp_check >/dev/null
echo "ビルド設定の一致検査: OK（profile ${BP_PROFILE_NAME}）"
[ "${CHECK_ONLY}" = 1 ] && exit 0

for tool in cargo jq rustc; do
    command -v "${tool}" >/dev/null 2>&1 || { echo "エラー: ${tool} が必要です" >&2; exit 2; }
done

cd "${REPO_ROOT}"
cargo build --profile "${BP_PROFILE_NAME}" --locked -p axum-ref --bin axum-ref
cargo build --profile "${BP_PROFILE_NAME}" --locked -p fandhe-backend-core --example core-bench
cargo build --profile "${BP_PROFILE_NAME}" --locked --manifest-path benches/refs/Cargo.toml

root_target="$(cargo metadata --format-version 1 --no-deps | jq -r '.target_directory')"
refs_meta="$(cargo metadata --format-version 1 --no-deps --manifest-path benches/refs/Cargo.toml)"
refs_target="$(jq -r '.target_directory' <<<"${refs_meta}")"
BINS=("${root_target}/${BP_PROFILE_NAME}/axum-ref" "${root_target}/${BP_PROFILE_NAME}/examples/core-bench")
while IFS= read -r name; do
    BINS+=("${refs_target}/${BP_PROFILE_NAME}/${name}")
done < <(jq -r '.packages[].targets[] | select(.kind | index("bin")) | .name' <<<"${refs_meta}")

[ -n "${OUT}" ] || OUT="${root_target}/${BP_PROFILE_NAME}/build-profile.json"
bp_dump "${OUT}" "${BINS[@]}"
echo "ビルド設定ダンプ: ${OUT}"
for b in "${BINS[@]}"; do echo "  ${b}"; done

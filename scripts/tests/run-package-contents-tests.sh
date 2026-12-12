#!/usr/bin/env bash
# scripts/package-contents-check.sh のセルフテスト（`--listing-dir` の擬似一覧で終了コードを検証）。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="${SCRIPT_DIR}/../package-contents-check.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT
FAILS=0
T=$'\t'

# run <name> <expected-exit> <listing-of-crate-a> [allowlist] [crates.txt]
run() {
    local name="$1" want="$2" listing="$3" allow="${4-}" crates="${5-a}"
    local d="${WORK}/${name}"
    mkdir -p "${d}"
    printf '%s\n' "${crates}" > "${d}/crates.txt"
    printf '%s\n' "${listing}" > "${d}/a.list"
    printf '%s\n' "${allow}" > "${d}/allow.tsv"
    bash "${CHECK}" --listing-dir "${d}" --allowlist "${d}/allow.tsv" >/dev/null 2>&1
    local got=$?
    if [ "${got}" -eq "${want}" ]; then echo "[PASS] ${name}"; else echo "[FAIL] ${name}: want ${want} got ${got}"; FAILS=$((FAILS + 1)); fi
}

CLEAN=$'Cargo.toml\nsrc/lib.rs'
run clean 0 "${CLEAN}"
run benches_dir 1 $'src/lib.rs\nbenches/x.rs'
run bench_named_unallowed 1 $'src/lib.rs\nexamples/foo_bench.rs'
run bench_named_allowed 0 $'src/lib.rs\nexamples/foo_bench.rs' "a${T}examples/foo_bench.rs${T}計測用"
run spikes_dir 1 $'src/lib.rs\nspikes/p.rs'
run allow_no_reason 2 "${CLEAN}" "a${T}examples/foo_bench.rs${T}"
run stale_allow 1 "${CLEAN}" "a${T}examples/foo_bench.rs${T}理由"
run empty_crates 2 "${CLEAN}" "" ""

[ "${FAILS}" -eq 0 ]

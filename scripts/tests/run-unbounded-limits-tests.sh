#!/usr/bin/env bash
# scripts/unbounded-limits-check.sh のセルフテスト（擬似リポジトリで終了コードを検証）。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="${SCRIPT_DIR}/../unbounded-limits-check.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT
FAILS=0

# run <name> <expected-exit> <rs-content> [allowlist-content] [cargo-toml-extra]
run() {
    local name="$1" want="$2" rs="$3" allow="${4-}" extra="${5-}"
    local root="${WORK}/${name}"
    mkdir -p "${root}/crates/x/src"
    printf '[package]\nname = "x"\n%s\n' "${extra}" > "${root}/crates/x/Cargo.toml"
    printf '%s\n' "${rs}" > "${root}/crates/x/src/lib.rs"
    # 全クレートが除外されると exit 2 になるため、常に清浄な公開クレートを 1 つ置く
    mkdir -p "${root}/crates/y/src"
    printf '[package]\nname = "y"\n' > "${root}/crates/y/Cargo.toml"
    printf 'pub fn y() {}\n' > "${root}/crates/y/src/lib.rs"
    printf '%s\n' "${allow}" > "${root}/allow.tsv"
    FANDHE_BACKEND_UNBOUNDED_LIMITS_REPO_ROOT="${root}" bash "${CHECK}" --allowlist "${root}/allow.tsv" >/dev/null 2>&1
    local got=$?
    if [ "${got}" -eq "${want}" ]; then echo "[PASS] ${name}"; else echo "[FAIL] ${name}: want ${want} got ${got}"; FAILS=$((FAILS + 1)); fi
}

T=$'\t'
run usize_max 1 'pub fn f() -> usize { usize::MAX }'
run duration_max 1 'pub const D: std::time::Duration = std::time::Duration::MAX;'
run comment_only 0 $'/// usize::MAX は使わない\n// u64::MAX\n/* Duration::MAX */\npub fn f() {}'
run cfg_test_mod 0 $'pub fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = usize::MAX; }\n}'
run after_test_mod 1 $'#[cfg(test)]\nmod tests {\n    fn t() { let _ = 1; }\n}\npub fn g() -> u64 { u64::MAX }'
run cfg_any_test_scanned 1 $'#[cfg(any(test, feature = "websocket"))]\nfn f() -> usize { usize::MAX }'
run cfg_feature_latest_scanned 1 $'#[cfg(feature = "latest")]\nfn f() -> usize { usize::MAX }'
run str_block_open_then_code 1 $'pub const S: &str = "/*";\npub fn f() -> usize { usize::MAX }'
run str_line_comment_then_code 1 $'pub const S: &str = "//"; pub fn f() -> usize { usize::MAX }'
run str_multiline_block_hides 1 $'pub const S: &str = "a /* b";\n\npub fn f() -> u64 { u64::MAX }'
run raw_str_block_open 1 $'pub const S: &str = r#"/* "x" "#;\npub fn f() -> u64 { u64::MAX }'
run byte_raw_str_block_open 1 $'pub const S: &[u8] = br#" " /* "#;\npub fn f() -> usize { usize::MAX }'
run c_raw_str_block_open 1 $'pub const S: &core::ffi::CStr = cr#" /* "#;\npub fn f() -> usize { usize::MAX }'
run char_quote_then_code 1 $'pub const Q: char = \'"\';\npub fn f() -> u64 { u64::MAX }'
run line_comment_block_open 1 $'// see /* here\npub fn f() -> u64 { u64::MAX }'
run nested_block_comment 0 $'/* a /* b */ u64::MAX */\npub fn f() {}'
run max_in_string_ignored 0 $'pub const S: &str = "usize::MAX";'
run allowlisted 0 'pub fn f() -> u64 { u64::MAX }' "crates/x/src/lib.rs${T}pub fn f() -> u64 { u64::MAX }${T}番兵"
run allow_no_reason 2 'pub fn f() {}' "crates/x/src/lib.rs${T}pub fn f() {}${T}"
run stale_allow 1 'pub fn f() {}' "crates/x/src/lib.rs${T}pub fn g() -> u64 { u64::MAX }${T}理由"
run publish_false 0 'pub fn f() -> usize { usize::MAX }' '' 'publish = false'

if FANDHE_BACKEND_UNBOUNDED_LIMITS_REPO_ROOT="" bash "${CHECK}" >/dev/null 2>&1; then echo "[PASS] real_repo"; else echo "[FAIL] real_repo"; FAILS=$((FAILS + 1)); fi

[ "${FAILS}" -eq 0 ]

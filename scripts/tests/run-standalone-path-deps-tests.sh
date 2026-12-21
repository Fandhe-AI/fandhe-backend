#!/usr/bin/env bash
# run-standalone-path-deps-tests.sh: standalone-path-deps-check.sh のセルフテスト。
# 関係するパスの判定・path 依存の検査・対象 0 件の検知・examples/README.md との同期を、
# 偽の cargo とフィクスチャで確かめる（ビルド・ネットワーク不要）。
# 終了コード: 0 全件成功 / 1 失敗
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
CHECK="${SCRIPT_DIR}/../standalone-path-deps-check.sh"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/standalone-path-deps.XXXXXX")"
trap 'rm -rf -- "${tmp}"' EXIT

fail=0
ok() { echo "PASS: $1"; }
ng() { echo "FAIL: $1" >&2; fail=1; }

# expect <説明> <期待 exit> <期待 stdout（空なら不問）> -- コマンド...
expect() {
    local desc="$1" want_rc="$2" want_out="$3"
    shift 4
    local out rc=0
    out="$("$@" 2>/dev/null)" || rc=$?
    if [ "${rc}" -ne "${want_rc}" ]; then
        ng "${desc}（exit ${rc}、期待 ${want_rc}）"
    elif [ -n "${want_out}" ] && [ "${out}" != "${want_out}" ]; then
        ng "${desc}（出力 '${out}'、期待 '${want_out}'）"
    else
        ok "${desc}"
    fi
}

relevant() { # 行を並べたファイルを作って判定する
    printf '%s\n' "$@" >"${tmp}/list"
    bash "${CHECK}" --relevant-from "${tmp}/list"
}
check_relevant() { # <説明> <期待> パス...
    local desc="$1" want="$2" got
    shift 2
    got="$(relevant "$@")"
    if [ "${got}" = "${want}" ]; then ok "${desc}"; else ng "${desc}（'${got}'、期待 '${want}'）"; fi
}

check_relevant "crates の変更は true" true crates/core/src/lib.rs
check_relevant "docs と benches だけは false" false docs/x.md benches/y
check_relevant "ルートの Cargo.toml は true" true Cargo.toml
check_relevant "ルート以外の Cargo.toml は false" false foo/Cargo.toml
check_relevant "ルートの Cargo.lock は false" false Cargo.lock
check_relevant "examples の README は true" true examples/with-cors/README.md
check_relevant "混在は true" true docs/x.md templates/app/src/main.rs
check_relevant "ci-cache-slim-target.sh は true" true scripts/ci-cache-slim-target.sh
: >"${tmp}/empty"
expect "空のファイルは true" 0 true -- bash "${CHECK}" --relevant-from "${tmp}/empty"
expect "存在しないファイルは true" 0 true -- bash "${CHECK}" --relevant-from "${tmp}/none"
printf 'docs/\x27evil::error::x\n' >"${tmp}/list"
if [ -n "$(bash "${CHECK}" --relevant-from "${tmp}/list" | grep -F evil || true)" ]; then ng "出力にファイル名が出ない"; else ok "出力にファイル名が出ない"; fi

expect "未知の引数は exit 2" 2 "" -- bash "${CHECK}" --bogus
expect "--relevant-from に引数が無いと exit 2" 2 "" -- bash "${CHECK}" --relevant-from
expect "対象 0 件は exit 1" 1 "" -- env STANDALONE_PATH_DEPS_ROOT="${tmp}/emptyroot" bash "${CHECK}"

# 偽の cargo: metadata は FAKE_META を返し、test は FAKE_TEST_RC で終わる。
mkdir -p "${tmp}/bin" "${tmp}/root/examples/with-a"
cat >"${tmp}/bin/cargo" <<'SH'
#!/usr/bin/env bash
case "$1" in
    metadata) cat "${FAKE_META}" ;;
    test) exit "${FAKE_TEST_RC:-0}" ;;
esac
SH
chmod +x "${tmp}/bin/cargo"
root="${tmp}/root"
printf '[package]\nname = "with-a"\n' >"${root}/examples/with-a/Cargo.toml"
self="${root}/examples/with-a/Cargo.toml"
meta() { # <source JSON> <manifest_path>
    printf '{"packages":[{"name":"with-a","source":null,"manifest_path":"%s"},{"name":"fandhe-backend-core","source":%s,"manifest_path":"%s"}]}' \
        "${self}" "$1" "$2" >"${tmp}/meta.json"
}
run() { env PATH="${tmp}/bin:${PATH}" FAKE_META="${tmp}/meta.json" FAKE_TEST_RC="${1:-0}" \
    STANDALONE_PATH_DEPS_ROOT="${root}" CARGO_TARGET_DIR="${tmp}/target" bash "${CHECK}"; }

meta null "${root}/crates/core/Cargo.toml"
expect "すべて path 依存なら PASS" 0 "" -- run 0
expect "cargo test の失敗は exit 1" 1 "" -- run 1
meta '"registry+https://github.com/rust-lang/crates.io-index"' "/home/x/.cargo/registry/core/Cargo.toml"
expect "crates.io 参照は exit 1" 1 "" -- run 0
meta null "/elsewhere/crates/core/Cargo.toml"
expect "crates/ の外の path は exit 1" 1 "" -- run 0
printf '{"packages":[{"name":"with-a","source":null,"manifest_path":"%s"}]}' "${self}" >"${tmp}/meta.json"
expect "fandhe-backend-* が 0 件は exit 1" 1 "" -- run 0

# README との同期（受け入れ基準: 説明と実際の CI の一致）
readme="${REPO_ROOT}/examples/README.md"
section="$(sed -n '/^## CI での検証/,$p' "${readme}")"
while IFS= read -r p; do
    if grep -qF "\`${p}\`" <<<"${section}"; then ok "README に ${p}"; else ng "README の「CI での検証」に \`${p}\` が無い"; fi
done < <(bash "${CHECK}" --print-relevant-paths)
grep -qF 'standalone-path-deps' <<<"${section}" && ok "README にジョブ名" || ng "README にジョブ名が無い"
for d in "${REPO_ROOT}"/examples/with-* "${REPO_ROOT}"/templates/*; do
    n="${d#"${REPO_ROOT}"/}"
    if [ -f "${d}/Cargo.toml" ]; then
        if grep -qF "${n#examples/}" <<<"${section}"; then ok "README に ${n}"; else ng "README の「CI での検証」に ${n} が無い"; fi
    fi
done

[ "${fail}" -eq 0 ] && echo "全件成功" || { echo "失敗あり" >&2; exit 1; }

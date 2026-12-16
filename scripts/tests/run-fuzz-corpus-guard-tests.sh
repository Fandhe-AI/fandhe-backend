#!/usr/bin/env bash
# run-fuzz-corpus-guard-tests.sh: fuzz-corpus-guard.sh のセルフテスト。
# 一時 git リポジトリで 陽性（追加のみ）・陰性（削除 / 変更 / 必須の種の欠落）・base 不明を確かめる。
# 終了コード: 0 全件成功 / 1 失敗
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GUARD="${SCRIPT_DIR}/../fuzz-corpus-guard.sh"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/corpus-guard.XXXXXX")"
trap 'rm -rf -- "${tmp}"' EXIT

fail=0
run_guard() { # base -> exit code
    FUZZ_CORPUS_GUARD_ROOT="${tmp}" bash "${GUARD}" --base "$1" >/dev/null 2>&1 && echo 0 || echo $?
}
expect() { # name expected actual
    if [ "$2" != "$3" ]; then
        echo "失敗: $1（期待 $2 / 実際 $3）" >&2
        fail=1
    else
        echo "ok: $1"
    fi
}

git -C "${tmp}" init -q
git -C "${tmp}" config user.email t@example.invalid
git -C "${tmp}" config user.name t
git -C "${tmp}" config commit.gpgsign false
required="cl_te_conflict obs_fold bare_lf expect_100_continue handler_ignores_body http10_keep_alive"
for t in connection_diff_legacy connection_diff_independent; do
    mkdir -p "${tmp}/crates/http/fuzz/corpus/${t}"
    for s in ${required}; do echo x >"${tmp}/crates/http/fuzz/corpus/${t}/${s}"; done
done
git -C "${tmp}" add -A
git -C "${tmp}" commit -q -m base
base="$(git -C "${tmp}" rev-parse HEAD)"

expect "変更なし" 0 "$(run_guard "${base}")"

echo y >"${tmp}/crates/http/fuzz/corpus/connection_diff_legacy/extra"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m add
expect "追加のみ" 0 "$(run_guard "${base}")"

echo changed >>"${tmp}/crates/http/fuzz/corpus/connection_diff_legacy/obs_fold"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m modify
expect "変更は拒否" 1 "$(run_guard "${base}")"

git -C "${tmp}" reset -q --hard "${base}"
git -C "${tmp}" rm -q crates/http/fuzz/corpus/connection_diff_independent/bare_lf
git -C "${tmp}" commit -q -m delete
expect "削除は拒否" 1 "$(run_guard "${base}")"

# 必須の種が base の時点で欠けている場合（corpus の差分の外）も拒否する。
git -C "${tmp}" reset -q --hard "${base}"
git -C "${tmp}" rm -q crates/http/fuzz/corpus/connection_diff_legacy/obs_fold
git -C "${tmp}" commit -q -m missing-seed-base
base_missing="$(git -C "${tmp}" rev-parse HEAD)"
echo z >"${tmp}/crates/http/fuzz/corpus/connection_diff_legacy/extra2"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m add-only
expect "必須の種が base から欠落" 1 "$(run_guard "${base_missing}")"

expect "base 不明" 2 "$(run_guard no-such-rev)"

if [ "${fail}" -ne 0 ]; then
    exit 1
fi
echo "==> 全件成功"

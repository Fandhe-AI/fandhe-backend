#!/usr/bin/env bash
# run-fuzz-corpus-guard-tests.sh: fuzz-corpus-guard.sh のセルフテスト。
# 一時 git リポジトリで 陽性（追加のみ）・陰性（削除 / 変更 / 必須の種の欠落）・
# target の移行（全種の引き継ぎだけを許す）・base 不明を確かめる。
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
for t in connection_diff_split connection_diff_independent; do
    mkdir -p "${tmp}/crates/http/fuzz/corpus/${t}"
    for s in ${required}; do echo x >"${tmp}/crates/http/fuzz/corpus/${t}/${s}"; done
done
# 移行の検査に使う target。種の内容は互いに異なり、sibling は old と同じ種を持つ。
fuzz="${tmp}/crates/http/fuzz"
mkdir -p "${fuzz}/fuzz_targets" "${fuzz}/corpus/old" "${fuzz}/corpus/sibling"
for t in old sibling; do
    echo "// ${t}" >"${fuzz}/fuzz_targets/${t}.rs"
    for s in a b; do echo "seed ${s}" >"${fuzz}/corpus/${t}/${s}"; done
done
git -C "${tmp}" add -A
git -C "${tmp}" commit -q -m base
base="$(git -C "${tmp}" rev-parse HEAD)"

expect "変更なし" 0 "$(run_guard "${base}")"

echo y >"${tmp}/crates/http/fuzz/corpus/connection_diff_split/extra"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m add
expect "追加のみ" 0 "$(run_guard "${base}")"

echo changed >>"${tmp}/crates/http/fuzz/corpus/connection_diff_split/obs_fold"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m modify
expect "変更は拒否" 1 "$(run_guard "${base}")"

git -C "${tmp}" reset -q --hard "${base}"
git -C "${tmp}" rm -q crates/http/fuzz/corpus/connection_diff_independent/bare_lf
git -C "${tmp}" commit -q -m delete
expect "削除は拒否" 1 "$(run_guard "${base}")"

# 必須の種が base の時点で欠けている場合（corpus の差分の外）も拒否する。
git -C "${tmp}" reset -q --hard "${base}"
git -C "${tmp}" rm -q crates/http/fuzz/corpus/connection_diff_split/obs_fold
git -C "${tmp}" commit -q -m missing-seed-base
base_missing="$(git -C "${tmp}" rev-parse HEAD)"
echo z >"${tmp}/crates/http/fuzz/corpus/connection_diff_split/extra2"
git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m add-only
expect "必須の種が base から欠落" 1 "$(run_guard "${base_missing}")"

# target の移行。migrate は base から old を new へ改名した作業ツリーを作る（commit は expect_tree）。
migrate() {
    git -C "${tmp}" reset -q --hard "${base}"
    git -C "${tmp}" mv crates/http/fuzz/corpus/old crates/http/fuzz/corpus/new
    git -C "${tmp}" mv crates/http/fuzz/fuzz_targets/old.rs crates/http/fuzz/fuzz_targets/new.rs
}
expect_tree() { # name expected
    git -C "${tmp}" add -A && git -C "${tmp}" commit -q -m "case"
    expect "$1" "$2" "$(run_guard "${base}")"
}

migrate
echo "seed c" >"${fuzz}/corpus/new/c"
expect_tree "移行: 全種の引き継ぎ + 追加は許可" 0
migrated="$(git -C "${tmp}" rev-parse HEAD)"
echo x >"${fuzz}/corpus/sibling/later"
expect_tree "移行: 移行前の base と比べる後続の変更も許可" 0
expect "移行: 移行後の base と比べる後続の変更も許可" 0 "$(run_guard "${migrated}")"
git -C "${tmp}" rm -q crates/http/fuzz/corpus/new/a
git -C "${tmp}" commit -q -m drop
expect "移行: 移行後に引き継いだ種を消すのは拒否" 1 "$(run_guard "${migrated}")"

migrate
rm "${fuzz}/corpus/new/b"
expect_tree "移行: 種が 1 件欠けたら拒否" 1

migrate
echo changed >"${fuzz}/corpus/new/b"
expect_tree "移行: 種の内容が変わったら拒否" 1

migrate
mv "${fuzz}/corpus/new/b" "${fuzz}/corpus/new/renamed"
expect_tree "移行: 種の名前が変わったら拒否" 1

migrate
echo "// old" >"${fuzz}/fuzz_targets/old.rs"
expect_tree "移行: 旧 target の定義が残るなら拒否" 1

migrate
rm "${fuzz}/fuzz_targets/new.rs"
expect_tree "移行: 新 target の定義が無ければ拒否" 1

migrate
mv "${fuzz}/fuzz_targets/new.rs" "${fuzz}/fuzz_targets/new"
expect_tree "移行: 新 target の定義が .rs でなければ拒否" 1

migrate
rm "${fuzz}/fuzz_targets/new.rs"
mkdir "${fuzz}/fuzz_targets/new.rs"
echo x >"${fuzz}/fuzz_targets/new.rs/keep"
expect_tree "移行: 新 target の定義がディレクトリなら拒否" 1

migrate
rm "${fuzz}/fuzz_targets/new.rs"
ln -s sibling.rs "${fuzz}/fuzz_targets/new.rs"
expect_tree "移行: 新 target の定義が symlink なら拒否" 1

migrate
rm "${fuzz}/corpus/new/b"
ln -s ../sibling/b "${fuzz}/corpus/new/b"
expect_tree "移行: 種が symlink に変わったら拒否" 1

migrate
echo "// other" >"${fuzz}/fuzz_targets/other.rs"
mkdir -p "${fuzz}/corpus/other"
mv "${fuzz}/corpus/new/b" "${fuzz}/corpus/other/b"
expect_tree "移行: 種を 2 つの新 target に分けたら拒否" 1

git -C "${tmp}" reset -q --hard "${base}"
rm -r "${fuzz}/corpus/old"
rm "${fuzz}/fuzz_targets/old.rs"
expect_tree "移行: 既存の target に同じ種があるだけでは拒否" 1

git -C "${tmp}" reset -q --hard "${base}"
expect "base 不明" 2 "$(run_guard no-such-rev)"

if [ "${fail}" -ne 0 ]; then
    exit 1
fi
echo "==> 全件成功"

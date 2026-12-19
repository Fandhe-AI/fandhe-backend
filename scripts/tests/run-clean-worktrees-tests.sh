#!/usr/bin/env bash
# clean-worktrees.sh のセルフテスト（イシュー #221）:
# 一時 git リポジトリに登録済み worktree（clean/dirty）と孤児（orphan）ディレクトリを
# 再現し、dry-run / --apply それぞれの分類・削除判定を検証する。run-feature-flow-tests.sh
# と同じく、実 workspace（.claude/worktrees/）や実データには一切触れない。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

PASS_COUNT=0
FAIL_COUNT=0

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

# haystack に needle が固定文字列として含まれるかを判定する（#511/#514: パイプ経由の
# grep -q 判定は set -euo pipefail 下で SIGPIPE/EPIPE により誤 FAIL・誤 pass を招くため
# bash 組み込みパターンマッチを使う。needle は必ずダブルクォートで囲み glob メタ文字を
# 文字どおりに扱わせる）。
assert_contains() {
    local desc="$1"
    local haystack="$2"
    local needle="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        pass "${desc}"
    else
        fail "${desc}（'${needle}' が出力に含まれません）"
    fi
}

# haystack に needle が含まれないことを判定する（assert_contains の否定版。#511/#514:
# パイプ経由の grep -q 判定は EPIPE で誤って pass 側へ倒れる fail-open の潜在欠陥も
# 併せ持つため、bash 組み込み判定で構造的に排除する）。
assert_not_contains() {
    local desc="$1"
    local haystack="$2"
    local needle="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        fail "${desc}（'${needle}' が出力に含まれています）"
    else
        pass "${desc}"
    fi
}

# メインリポジトリ + .claude/worktrees/ 配下に登録済み worktree（clean/dirty）と
# 孤児ディレクトリを 1 件ずつ用意する。
setup_repo() {
    local dir
    dir="$(mktemp -d)"
    (
        cd "${dir}"
        git init -q
        git -c user.name=test -c user.email=test@example.invalid commit -q --allow-empty -m "init"
        mkdir -p .claude/worktrees

        # 登録済み・clean な worktree。
        git worktree add -q -b wt-clean-branch .claude/worktrees/wt-clean >/dev/null

        # 登録済み・dirty な worktree（未コミット変更あり）。
        git worktree add -q -b wt-dirty-branch .claude/worktrees/wt-dirty >/dev/null
        echo "uncommitted" > .claude/worktrees/wt-dirty/dirty.txt

        # 孤児を再現する: 一旦登録済み worktree を作った後、git のメタデータ
        # （.git/worktrees/<id>）だけを削除し、ディレクトリ実体は残す。
        # これはリポジトリ改名（#209〜#211）等で .git 参照が失われたケースの再現。
        git worktree add -q -b wt-orphan-branch .claude/worktrees/wt-orphan >/dev/null
        echo "orphan source file" > .claude/worktrees/wt-orphan/keep-me.txt
        mkdir -p .claude/worktrees/wt-orphan/target
        echo "build artifact" > .claude/worktrees/wt-orphan/target/dummy.bin
        # cargo workspace のネストしたビルド成果物（例: crates/*/fuzz/target）が
        # 退避 tar の --exclude で除外されることを検証するための再現。
        mkdir -p .claude/worktrees/wt-orphan/crates/foo/fuzz/target
        echo "nested build artifact" > .claude/worktrees/wt-orphan/crates/foo/fuzz/target/deep.bin
        echo "keep this source" > .claude/worktrees/wt-orphan/crates/foo/src.rs
        mkdir -p .claude/worktrees/wt-orphan/frontend/node_modules
        echo "dep" > .claude/worktrees/wt-orphan/frontend/node_modules/dep.js
        rm -rf .git/worktrees/wt-orphan
    )
    printf '%s' "${dir}"
}

run_clean_in() {
    local repo="$1"
    shift
    # 空だとスクリプトの既定値（実リポジトリ）に倒れるため、必ず拒否する。
    [ -n "${repo}" ] && [ -d "${repo}" ] || { echo "テストの不具合: リポジトリの指定が不正" >&2; exit 2; }
    FANDHE_BACKEND_CLEAN_WORKTREES_REPO_ROOT="${repo}" bash "${SCRIPTS_DIR}/clean-worktrees.sh" "$@"
}

echo "===== ケース1: dry-run（既定）では登録済み worktree は削除対象外、孤児は削除候補として報告される ====="
REPO1="$(setup_repo)"
out1="$(cd "${REPO1}" && run_clean_in "${REPO1}" 2>&1)"
assert_contains "clean な登録済み worktree が REGISTERED[clean] と報告される" "${out1}" "REGISTERED[clean]  wt-clean"
assert_contains "dirty な登録済み worktree が REGISTERED[dirty] と報告される" "${out1}" "REGISTERED[dirty]  wt-dirty"
assert_contains "孤児ディレクトリが ORPHAN と報告される" "${out1}" "ORPHAN  wt-orphan"
assert_contains "dry-run である旨のメッセージが出る" "${out1}" "dry-run のため削除は行いません"
if [ -d "${REPO1}/.claude/worktrees/wt-orphan" ]; then
    pass "dry-run では孤児ディレクトリが削除されない"
else
    fail "dry-run にもかかわらず孤児ディレクトリが削除された"
fi
rm -rf "${REPO1}"

echo "===== ケース2: --apply で孤児のみ退避・削除され、登録済み（clean/dirty）は残る ====="
REPO2="$(setup_repo)"
out2="$(cd "${REPO2}" && run_clean_in "${REPO2}" --apply 2>&1)"
assert_contains "削除件数が 1 件と報告される" "${out2}" "削除 1 件"
if [ -d "${REPO2}/.claude/worktrees/wt-clean" ]; then
    pass "--apply 後も登録済み clean worktree は残る"
else
    fail "--apply で登録済み clean worktree まで削除された"
fi
if [ -d "${REPO2}/.claude/worktrees/wt-dirty" ]; then
    pass "--apply 後も登録済み dirty worktree は残る"
else
    fail "--apply で登録済み dirty worktree まで削除された"
fi
if [ -d "${REPO2}/.claude/worktrees/wt-orphan" ]; then
    fail "--apply 後も孤児ディレクトリが残っている"
else
    pass "--apply で孤児ディレクトリが削除される"
fi
salvage_tar="${REPO2}/_/worktree-salvage/wt-orphan.tar.gz"
if [ -f "${salvage_tar}" ]; then
    pass "孤児の退避 tar が作成される"
    extract_dir="$(mktemp -d)"
    tar -xzf "${salvage_tar}" -C "${extract_dir}"
    if [ -f "${extract_dir}/wt-orphan/keep-me.txt" ]; then
        pass "退避 tar から source ファイルを復元できる"
    else
        fail "退避 tar に source ファイル（keep-me.txt）が含まれていない"
    fi
    if [ -f "${extract_dir}/wt-orphan/target/dummy.bin" ]; then
        fail "退避 tar に target/ の成果物が含まれている（除外されるべき）"
    else
        pass "退避 tar から target/ が除外されている"
    fi
    if [ -f "${extract_dir}/wt-orphan/crates/foo/fuzz/target/deep.bin" ]; then
        fail "退避 tar にネストした target/（crates/foo/fuzz/target）の成果物が含まれている（除外されるべき、イシュー #221）"
    else
        pass "退避 tar からネストした target/（crates/foo/fuzz/target）が除外されている"
    fi
    if [ -f "${extract_dir}/wt-orphan/frontend/node_modules/dep.js" ]; then
        fail "退避 tar にネストした node_modules/（frontend/node_modules）が含まれている（除外されるべき、イシュー #221）"
    else
        pass "退避 tar からネストした node_modules/（frontend/node_modules）が除外されている"
    fi
    if [ -f "${extract_dir}/wt-orphan/crates/foo/src.rs" ]; then
        pass "退避 tar は target/・node_modules/ 以外のネストしたソースを過剰除外していない"
    else
        fail "退避 tar からネストしたソース（crates/foo/src.rs）が誤って除外されている"
    fi
    rm -rf "${extract_dir}"
else
    fail "孤児の退避 tar（${salvage_tar}）が作成されていない"
fi
rm -rf "${REPO2}"

echo "===== ケース3: --apply --no-salvage では退避 tar を作らずに削除する ====="
REPO3="$(setup_repo)"
out3="$(cd "${REPO3}" && run_clean_in "${REPO3}" --apply --no-salvage 2>&1)"
assert_not_contains "--no-salvage 時は退避先メッセージを出さない" "${out3}" "退避先:"
if [ -d "${REPO3}/_/worktree-salvage" ]; then
    fail "--no-salvage にもかかわらず退避ディレクトリが作成された"
else
    pass "--no-salvage では退避ディレクトリを作成しない"
fi
if [ -d "${REPO3}/.claude/worktrees/wt-orphan" ]; then
    fail "--no-salvage でも孤児ディレクトリは削除されるべきだが残っている"
else
    pass "--no-salvage でも孤児ディレクトリは削除される"
fi
rm -rf "${REPO3}"

echo "===== ケース4: locked な登録済み worktree は --apply でも削除されない ====="
REPO4="$(setup_repo)"
(
    cd "${REPO4}"
    git worktree add -q -b wt-locked-branch .claude/worktrees/wt-locked >/dev/null
    git worktree lock .claude/worktrees/wt-locked
)
out4="$(cd "${REPO4}" && run_clean_in "${REPO4}" 2>&1)"
assert_contains "locked な登録済み worktree が REGISTERED[locked] と報告される" "${out4}" "REGISTERED[locked]  wt-locked"
out4_apply="$(cd "${REPO4}" && run_clean_in "${REPO4}" --apply 2>&1)"
assert_contains "--apply でも locked な登録済み worktree は REGISTERED[locked]（削除対象外）として報告される" "${out4_apply}" "REGISTERED[locked]  wt-locked"
if [ -d "${REPO4}/.claude/worktrees/wt-locked" ]; then
    pass "--apply 後も locked worktree は残る"
else
    fail "--apply で locked worktree まで削除された"
fi
rm -rf "${REPO4}"

echo "===== ケース5: 実行中の worktree（SELF_WORKTREE）は登録済みであっても REGISTERED ではなく SELF 判定され、常に削除対象外 ====="
REPO5="$(setup_repo)"
(
    cd "${REPO5}"
    git worktree add -q -b wt-self-branch .claude/worktrees/wt-self >/dev/null
)
# REPO_ROOT を wt-self 自身のパスに向ける（「このスクリプトが自セッションの worktree
# 内から実行されている」実運用のケースを再現する。REPO_ROOT からの cd 後に
# SELF_WORKTREE=$(pwd) が確定するため、REPO_ROOT=REPO5 のままでは自己判定を
# 再現できない。wt-self は登録済み worktree のまま（メタデータは壊さない）にする
# ことで、SELF 判定が REGISTERED 判定より優先されることも検証する）。
out5="$(run_clean_in "${REPO5}/.claude/worktrees/wt-self" --apply 2>&1)"
assert_contains "実行中の worktree が REGISTERED ではなく SELF と報告される" "${out5}" "SELF  wt-self"
assert_not_contains "実行中の worktree は REGISTERED としては報告されない" "${out5}" "REGISTERED[clean]  wt-self"
if [ -d "${REPO5}/.claude/worktrees/wt-self" ]; then
    pass "--apply 後も実行中の worktree（SELF）自身は削除されない"
else
    fail "--apply で実行中の worktree（SELF）自身が削除された"
fi
rm -rf "${REPO5}"

echo "===== ケース6: リポジトリ外を指す symlink が .claude/worktrees/ 直下にあっても、"
echo "         削除されるのは symlink 自体のみでリンク先の外部データは無傷（パストラバーサル対策） ====="
REPO6="$(setup_repo)"
OUTSIDE_DIR="$(mktemp -d)"
echo "must survive" > "${OUTSIDE_DIR}/important.txt"
(
    cd "${REPO6}"
    ln -s "${OUTSIDE_DIR}" .claude/worktrees/wt-evil-symlink
)
out6="$(cd "${REPO6}" && run_clean_in "${REPO6}" --apply --no-salvage 2>&1)"
assert_contains "symlink の孤児が削除対象として処理される" "${out6}" "削除: wt-evil-symlink"
if [ -e "${REPO6}/.claude/worktrees/wt-evil-symlink" ]; then
    fail "symlink 自体が削除されずに残っている"
else
    pass "symlink 自体は削除される（rm -rf はシンボリックリンクをリンクとして削除しリンク先を辿らない）"
fi
if [ -f "${OUTSIDE_DIR}/important.txt" ]; then
    pass "symlink 経由でもリンク先の外部データは無傷（パストラバーサル対策）"
else
    fail "symlink 経由でリンク先の外部データが破壊された"
fi
rm -rf "${REPO6}" "${OUTSIDE_DIR}"

# ディレクトリの有無を判定する。
assert_dir_kept() {
    if [ -d "$2" ]; then pass "$1"; else fail "$1（削除された）"; fi
}
assert_dir_gone() {
    if [ -e "$2" ]; then fail "$1（残っている）"; else pass "$1"; fi
}

echo "===== ケース7: リンク経由のパスで入っても、登録済み（clean/dirty/locked）と SELF は削除されない ====="
REPO7="$(setup_repo)"
LINK_DIR7="$(mktemp -d)"
ln -s "${REPO7}" "${LINK_DIR7}/repo"
(
    cd "${REPO7}"
    git worktree add -q -b wt-locked-branch .claude/worktrees/wt-locked >/dev/null
    git worktree lock .claude/worktrees/wt-locked
    git worktree add -q -b wt-self-branch .claude/worktrees/wt-self >/dev/null
)
WT7="${REPO7}/.claude/worktrees"
out7="$(run_clean_in "${LINK_DIR7}/repo" 2>&1)"
assert_contains "リンク経由でも clean は REGISTERED[clean]" "${out7}" "REGISTERED[clean]  wt-clean"
assert_contains "リンク経由でも dirty は REGISTERED[dirty]" "${out7}" "REGISTERED[dirty]  wt-dirty"
assert_contains "リンク経由でも locked は REGISTERED[locked]" "${out7}" "REGISTERED[locked]  wt-locked"
assert_contains "リンク経由でも孤児は 1 件だけ" "${out7}" "孤児（削除候補）: 1 件"
out7_self="$(run_clean_in "${LINK_DIR7}/repo/.claude/worktrees/wt-self" 2>&1)"
assert_contains "リンク経由でも実行中の worktree は SELF" "${out7_self}" "SELF  wt-self"
run_clean_in "${LINK_DIR7}/repo/.claude/worktrees/wt-self" --apply --no-salvage >/dev/null 2>&1
run_clean_in "${LINK_DIR7}/repo" --apply --no-salvage >/dev/null 2>&1
for name in wt-clean wt-dirty wt-locked wt-self; do
    assert_dir_kept "リンク経由の --apply 後も ${name} は残る" "${WT7}/${name}"
done
if [ -f "${WT7}/wt-dirty/dirty.txt" ]; then
    pass "リンク経由の --apply 後も未コミットの変更が残る"
else
    fail "リンク経由の --apply で未コミットの変更が失われた"
fi
assert_dir_gone "リンク経由の --apply でも孤児は削除される" "${WT7}/wt-orphan"
rm -rf "${REPO7}" "${LINK_DIR7}"

echo "===== ケース8: .claude/worktrees 自体がリンクなら、登録済みを見分け、リンク先の実体は何も消さない ====="
REPO8="$(setup_repo)"
OUTSIDE8="$(mktemp -d)"
(
    cd "${REPO8}"
    rm -rf .claude/worktrees
    git worktree prune
    ln -s "${OUTSIDE8}" .claude/worktrees
    git worktree add -q -b wt-linked-branch .claude/worktrees/wt-linked >/dev/null
    mkdir "${OUTSIDE8}/external-data"
    echo "must survive" > "${OUTSIDE8}/external-data/important.txt"
)
out8="$(run_clean_in "${REPO8}" --apply --no-salvage 2>&1)"
assert_contains "リンク先にある登録済み worktree は REGISTERED" "${out8}" "REGISTERED[clean]  wt-linked"
assert_contains "リンク先の未登録ディレクトリは削除をスキップする" "${out8}" "削除 0 件 / スキップ 1 件"
assert_dir_kept "リンク先の登録済み worktree は残る" "${OUTSIDE8}/wt-linked"
assert_dir_kept "リンク先の外部データは残る" "${OUTSIDE8}/external-data"
rm -rf "${REPO8}" "${OUTSIDE8}"

echo "===== ケース9: 登録済み worktree を指す直下のリンクは削除候補にならない ====="
REPO9="$(setup_repo)"
ln -s wt-dirty "${REPO9}/.claude/worktrees/wt-alias"
out9="$(run_clean_in "${REPO9}" --apply --no-salvage 2>&1)"
assert_contains "登録済み worktree へのリンクは REGISTERED" "${out9}" "REGISTERED[dirty]  wt-alias"
assert_dir_kept "登録済み worktree へのリンクは残る" "${REPO9}/.claude/worktrees/wt-alias"
assert_dir_kept "リンク先の登録済み worktree は残る" "${REPO9}/.claude/worktrees/wt-dirty"
rm -rf "${REPO9}"

echo "===== ケース10: 登録簿を読めないときは何も削除せず失敗する ====="
REAL_GIT="$(command -v git)"
for mode in fail empty; do
    REPO10="$(setup_repo)"
    SHIM10="$(mktemp -d)"
    # git worktree list だけを差し替える（fail: 非 0 で終了、empty: 何も出力せず成功）。
    cat >"${SHIM10}/git" <<EOF
#!/usr/bin/env bash
if [ "\$1 \$2" = "worktree list" ]; then
    [ "${mode}" = empty ]
    exit
fi
exec "${REAL_GIT}" "\$@"
EOF
    chmod +x "${SHIM10}/git"
    rc10=0
    PATH="${SHIM10}:${PATH}" run_clean_in "${REPO10}" --apply --no-salvage >/dev/null 2>&1 || rc10=$?
    if [ "${rc10}" -eq 1 ]; then
        pass "worktree list が ${mode} のとき終了コード 1"
    else
        fail "worktree list が ${mode} のとき終了コード 1 にならない（実際: ${rc10}）"
    fi
    for name in wt-clean wt-dirty wt-orphan; do
        assert_dir_kept "worktree list が ${mode} のとき ${name} は残る" "${REPO10}/.claude/worktrees/${name}"
    done
    rm -rf "${REPO10}" "${SHIM10}"
done

echo "===================================="
echo "PASS: ${PASS_COUNT} / FAIL: ${FAIL_COUNT}"
if [ "${FAIL_COUNT}" -ne 0 ]; then
    exit 1
fi
exit 0

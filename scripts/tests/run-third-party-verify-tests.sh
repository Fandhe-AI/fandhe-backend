#!/usr/bin/env bash
# `third-party-verify.sh`（TASK-12.4-1、#85）のセルフテスト。
#
# 引数検証・worktree 判定ロジック（PENDING 判定、独立性チェック。偽の cargo を使う）を
# 高速に確認する層と、実 cargo ビルドを伴う機械ゲート（fmt/clippy/test の
# PASS・FAIL 検出）を確認する層に分ける。後者は `git worktree add` で使い捨て
# fixture を作るため実行に時間がかかる（フル層、既定は無指定で実行）。
#
#   --offline: 引数検証・worktree 判定のみ（cargo ビルド不要、高速）
#   （無指定）: 上記に加えてフル層（cargo fmt/clippy/test を実際に実行する PASS/FAIL 検出）
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${SCRIPTS_DIR}/.." && pwd)"
HARNESS="${SCRIPTS_DIR}/third-party-verify.sh"

MODE="full"
if [ "${1:-}" = "--offline" ]; then
    MODE="offline"
fi

PASS_COUNT=0
FAIL_COUNT=0

# 固定名の一時ファイルは共有 /tmp 環境でシンボリックリンク攻撃・競合のリスクがある
# （本体の third-party-verify.sh の GATE_LOG と同様に mktemp を使う）。
TEST_OUTPUT_LOG="$(mktemp)"
trap 'rm -f "${TEST_OUTPUT_LOG}"' EXIT

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

assert_exit_code() {
    local desc="$1"
    local expected="$2"
    shift 2
    local actual
    "$@" >"${TEST_OUTPUT_LOG}" 2>&1
    actual=$?
    if [ "${actual}" -eq "${expected}" ]; then
        pass "${desc}（終了コード ${actual}）"
    else
        fail "${desc}（期待: ${expected}、実際: ${actual}）"
        cat "${TEST_OUTPUT_LOG}" >&2
    fi
}

assert_output_contains() {
    local desc="$1"
    local needle="$2"
    if grep -qF -- "${needle}" "${TEST_OUTPUT_LOG}"; then
        pass "${desc}"
    else
        fail "${desc}（'${needle}' が出力に含まれません）"
        cat "${TEST_OUTPUT_LOG}" >&2
    fi
}

echo "===== オフライン層: 引数検証・PENDING 判定 ====="

assert_exit_code "引数なしは exit 2" 2 bash "${HARNESS}"
assert_output_contains "引数なしのメッセージ" "PENDING"

assert_exit_code "存在しない worktree は exit 0（PENDING）" 0 bash "${HARNESS}" --worktree /nonexistent/path-xyz --task-id T-TEST
assert_output_contains "存在しない worktree のメッセージ" "worktree が見つかりません"

TMP_NON_GIT_DIR="$(mktemp -d)"
assert_exit_code "git worktree でないディレクトリは exit 0（PENDING）" 0 bash "${HARNESS}" --worktree "${TMP_NON_GIT_DIR}" --task-id T-TEST
assert_output_contains "非 git ディレクトリのメッセージ" "git worktree ではありません"
rmdir "${TMP_NON_GIT_DIR}"

echo "===== オフライン層: メイン working copy の拒否と worktree の受け入れ（偽 cargo） ====="

# 拒否も検証成立も終了コードは 0 なので、偽 cargo が残す記録の有無で見分ける。
# テスト自身のチェックアウトは linked worktree のこともあるため、メインは使い捨ての
# リポジトリで用意する。呼び出し元の GIT_DIR 等が混ざらないよう、先に外す。
while IFS= read -r git_var; do
    unset "${git_var}"
done < <(git rev-parse --local-env-vars)

GUARD_ROOT="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "${GUARD_ROOT}"; rm -f "${TEST_OUTPUT_LOG}"' EXIT
GUARD_MAIN="${GUARD_ROOT}/main"
GUARD_WT="${GUARD_ROOT}/wt"
GUARD_OTHER_WT="${GUARD_ROOT}/other-wt"
CARGO_CALLS="${GUARD_ROOT}/cargo-calls"
MAIN_REJECTED="worktree にメイン working copy 自体は指定できません"
OWN_TREE_REJECTED="このハーネス自身があるチェックアウトは指定できません"
NOT_WORKTREE="git worktree ではありません"
GIT_UNREADABLE="git 情報を確認できない"

fixture_git() {
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
        git -c user.name=fixture -c user.email=fixture@example.invalid "$@"
}

setup_guard_fixture() {
    mkdir -p "${GUARD_MAIN}/scripts" "${GUARD_ROOT}/bin" || return 1
    cp "${HARNESS}" "${GUARD_MAIN}/scripts/third-party-verify.sh" || return 1
    fixture_git init -q "${GUARD_MAIN}" || return 1
    fixture_git -C "${GUARD_MAIN}" add -A || return 1
    fixture_git -C "${GUARD_MAIN}" commit -qm init || return 1
    fixture_git -C "${GUARD_MAIN}" worktree add -q --detach "${GUARD_WT}" || return 1
    fixture_git -C "${GUARD_MAIN}" worktree add -q --detach "${GUARD_OTHER_WT}" || return 1
    fixture_git clone -q "${GUARD_MAIN}" "${GUARD_ROOT}/clone" || return 1
    ln -s "${GUARD_MAIN}" "${GUARD_ROOT}/main-link" || return 1
    ln -s "${GUARD_WT}" "${GUARD_ROOT}/wt-link" || return 1

    # .git が壊れた対象。中身の無い .git は git に無視され、探索が親（正規の worktree）へ抜ける。
    mkdir -p "${GUARD_ROOT}/broken" "${GUARD_OTHER_WT}/nested/.git" || return 1
    echo "gitdir: ${GUARD_ROOT}/missing" >"${GUARD_ROOT}/broken/.git" || return 1

    # 偽の cargo は実行場所（GIT_DIR が残っていればその旨も）を記録して成功する。
    # 偽の timeout は環境差を避けるため、先頭の秒数を捨てて残りをそのまま実行する。
    cat >"${GUARD_ROOT}/bin/cargo" <<FAKE || return 1
#!/bin/sh
echo "\$(pwd -P)\${GIT_DIR:+（GIT_DIR あり）}" >>"${CARGO_CALLS}"
FAKE
    printf '#!/bin/sh\nexit 0\n' >"${GUARD_ROOT}/bin/cargo-nextest" || return 1
    printf '#!/bin/sh\nshift\nexec "$@"\n' >"${GUARD_ROOT}/bin/timeout" || return 1
    chmod +x "${GUARD_ROOT}/bin/"* || return 1
}

# 使い方: assert_guard <説明> <verify|拒否メッセージ> <スクリプトの置き場所> <対象> [環境変数=値...]
# verify は「偽 cargo がすべて worktree（GUARD_WT）の中で、GIT_DIR 無しで動いた」ことを求める。
assert_guard() {
    local desc="$1" expected="$2" script="$3/scripts/third-party-verify.sh" target="$4"
    shift 4
    rm -f "${CARGO_CALLS}"
    assert_exit_code "${desc}" 0 \
        env "PATH=${GUARD_ROOT}/bin:${PATH}" "$@" bash "${script}" --worktree "${target}" --task-id T-GUARD
    if [ "${expected}" = "verify" ]; then
        if [ "$(sort -u "${CARGO_CALLS}" 2>/dev/null)" = "${GUARD_WT}" ]; then
            pass "${desc}: worktree 内で cargo を実行する"
        else
            fail "${desc}: worktree 内で cargo を実行していません"
            cat "${TEST_OUTPUT_LOG}" >&2
        fi
        assert_output_contains "${desc}: 機械ゲートが成立する" "機械ゲートは PASS した"
        return
    fi
    assert_output_contains "${desc}: [PENDING] を出す" "[PENDING]"
    assert_output_contains "${desc}: 理由を出す" "${expected}"
    if [ -e "${CARGO_CALLS}" ]; then
        fail "${desc}: cargo を実行しました"
    else
        pass "${desc}: cargo を実行しない"
    fi
}

if ! setup_guard_fixture >"${TEST_OUTPUT_LOG}" 2>&1; then
    fail "使い捨てリポジトリの作成に失敗しました"
    cat "${TEST_OUTPUT_LOG}" >&2
else
    assert_guard "メインを直接指定" "${MAIN_REJECTED}" "${GUARD_MAIN}" "${GUARD_MAIN}"
    assert_guard "メインをリンク経由で指定" "${MAIN_REJECTED}" "${GUARD_MAIN}" "${GUARD_ROOT}/main-link"
    assert_guard "worktree 内のスクリプトからメインを指定" "${MAIN_REJECTED}" "${GUARD_OTHER_WT}" "${GUARD_MAIN}"
    assert_guard "worktree 内のスクリプトからメインをリンク経由で指定" "${MAIN_REJECTED}" "${GUARD_OTHER_WT}" "${GUARD_ROOT}/main-link"
    assert_guard "GIT_DIR が worktree を指す状態でメインを指定" "${MAIN_REJECTED}" "${GUARD_OTHER_WT}" "${GUARD_MAIN}" \
        "GIT_DIR=${GUARD_MAIN}/.git/worktrees/wt" "GIT_WORK_TREE=${GUARD_MAIN}"
    assert_guard "独立した clone を指定" "${MAIN_REJECTED}" "${GUARD_MAIN}" "${GUARD_ROOT}/clone"

    assert_guard "worktree を直接指定" verify "${GUARD_MAIN}" "${GUARD_WT}"
    assert_guard "worktree をリンク経由で指定" verify "${GUARD_MAIN}" "${GUARD_ROOT}/wt-link"
    assert_guard "別の worktree 内のスクリプトから worktree を指定" verify "${GUARD_OTHER_WT}" "${GUARD_WT}"
    assert_guard "GIT_DIR がメインを指す状態で worktree を指定" verify "${GUARD_MAIN}" "${GUARD_WT}" \
        "GIT_DIR=${GUARD_MAIN}/.git" "GIT_WORK_TREE=${GUARD_WT}"

    assert_guard "スクリプト自身がある worktree を直接指定" "${OWN_TREE_REJECTED}" "${GUARD_WT}" "${GUARD_WT}"
    assert_guard "スクリプト自身がある worktree をリンク経由で指定" "${OWN_TREE_REJECTED}" "${GUARD_WT}" "${GUARD_ROOT}/wt-link"
    assert_guard "worktree のサブディレクトリを指定" "${NOT_WORKTREE}" "${GUARD_MAIN}" "${GUARD_WT}/scripts"
    assert_guard ".git の参照先が無い" "${GIT_UNREADABLE}" "${GUARD_MAIN}" "${GUARD_ROOT}/broken"
    assert_guard "worktree の中の、空の .git を持つディレクトリを指定" "${GIT_UNREADABLE}" "${GUARD_MAIN}" "${GUARD_OTHER_WT}/nested"
fi

if [ "${MODE}" = "offline" ]; then
    echo "===== --offline モードのためフル層はスキップ ====="
else
    echo "===== フル層: 機械ゲートの PASS/FAIL 検出（cargo ビルドを伴うため時間を要する） ====="

    FIXTURE_DIR="$(mktemp -d)/third-party-verify-fixture"
    FIXTURE_SETUP_LOG="$(mktemp)"
    BASELINE_LOG="$(mktemp)"
    cleanup_fixture() {
        (cd "${REPO_ROOT}" && git worktree remove "${FIXTURE_DIR}" --force) >/dev/null 2>&1 || true
        rm -rf "${FIXTURE_DIR}" "${GUARD_ROOT}"
        rm -f "${TEST_OUTPUT_LOG}" "${FIXTURE_SETUP_LOG}" "${BASELINE_LOG}"
    }
    trap cleanup_fixture EXIT

    if ! (cd "${REPO_ROOT}" && git worktree add "${FIXTURE_DIR}" HEAD) >"${FIXTURE_SETUP_LOG}" 2>&1; then
        fail "fixture worktree の作成に失敗しました（詳細: ${FIXTURE_SETUP_LOG}）"
    else
        assert_exit_code "健全な worktree（HEAD 相当）は exit 0（PASS）" 0 bash "${HARNESS}" --worktree "${FIXTURE_DIR}" --task-id T-TEST-GOOD
        assert_output_contains "PASS ケースのメッセージ" "機械ゲートは PASS した"

        # リグレッション突合: 起点コミットで既に失敗していたテストは新規リグレッションとして
        # 検出されないこと、起点コミットにないテストが新規に失敗した場合は検出されることを
        # 確認する（grep パターンは nextest の実出力の形式に合わせる）。
        cat >"${BASELINE_LOG}" <<'BASELOG'
        FAIL [   0.003s] (1/1) fandhe-backend-core third_party_verify_fixture_baseline::third_party_verify_fixture_pre_existing_failure
BASELOG
        printf '\n#[cfg(test)]\nmod third_party_verify_fixture_baseline {\n    #[test]\n    fn third_party_verify_fixture_pre_existing_failure() {\n        assert!(false);\n    }\n}\n' >>"${FIXTURE_DIR}/crates/core/src/lib.rs"
        assert_exit_code "起点コミット由来の既知の失敗のみは baseline 突合で exit 0（PASS、リグレッションなし）" 0 bash "${HARNESS}" --worktree "${FIXTURE_DIR}" --task-id T-TEST-BASELINE-KNOWN --baseline-tests "${BASELINE_LOG}"
        assert_output_contains "既知失敗のみのメッセージ" "リグレッションなし"

        printf '\n#[cfg(test)]\nmod third_party_verify_fixture_new_regression {\n    #[test]\n    fn third_party_verify_fixture_new_failure() {\n        assert!(false);\n    }\n}\n' >>"${FIXTURE_DIR}/crates/core/src/lib.rs"
        assert_exit_code "起点コミットにない新規失敗テストは baseline 突合で exit 1（FAIL、リグレッション検出）" 1 bash "${HARNESS}" --worktree "${FIXTURE_DIR}" --task-id T-TEST-BASELINE-NEW --baseline-tests "${BASELINE_LOG}"
        assert_output_contains "新規リグレッションのメッセージ" "リグレッション検出"

        # 意図的にフォーマット崩れを注入し FAIL 検出を確認する（PoC-9 型の退行注入パターン
        # を踏襲。scripts/tests/run-review-gate-tests.sh の deny lint 検出テストと同型）。
        printf '\nfn   badly_formatted_fixture_fn(  )   {}\n' >>"${FIXTURE_DIR}/crates/core/src/lib.rs"
        assert_exit_code "fmt 崩れを注入した worktree は exit 1（FAIL）" 1 bash "${HARNESS}" --worktree "${FIXTURE_DIR}" --task-id T-TEST-BAD
        assert_output_contains "FAIL ケースのメッセージ" "機械ゲート不通過"
    fi
fi

echo "==================================================="
echo "third-party-verify.sh セルフテスト結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT}"
echo "==================================================="

if [ "${FAIL_COUNT}" -gt 0 ]; then
    exit 1
fi
exit 0

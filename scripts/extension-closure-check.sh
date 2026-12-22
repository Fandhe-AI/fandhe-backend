#!/usr/bin/env bash
# 変更影響範囲閉包の機械判定（docs/spec/archive/04-requirements.pre-behavior.md REQ-13・docs/spec/05-tasks.md TASK-13.1）。
# 拡張点の trait（Middleware / UpgradeHandler / RequestGate。crates/core/src/server.rs が直接呼ぶ）と
# crates/core/src/plugin.rs の固定シーム（try_handle_upgrade・try_intercept など。
# docs/design/plugin-boundary.md 3〜5 節）への集約により、新規プロトコル追加時の変更ファイルが
# A〜D に閉じるかを判定する。E が 1 件でもあれば「閉包していない」として列挙する。
#
# 分類（先勝ち・上から順に評価）:
#   C. テスト:               crates/core/tests/**、crates/plugin-*/tests/**
#   A. プラグインクレート内: crates/plugin-*/**（C 以外）
#   B. コア側許容シーム:     crates/core/Cargo.toml・crates/core/src/{plugin,server,lib}.rs
#   D. ドキュメント・運用:   docs/**、scripts/**、CLAUDE.md、AGENTS.md、.github/**、deny.toml
#                             （deny.toml のライセンス許可追加はプラグイン追加に伴う運用上の副作用）
#   E. 上記以外（例: crates/http/**、crates/routes/**）→ 閉包違反
#
# 使い方: `--commit <sha>`（git diff-tree）/ `--files-from <file>`（セルフテスト用注入口、1 行 1 パス）。
# 判定不能（sha 形式不正・git 失敗・引数欠落・対象ファイル 0 件）はフェイルクローズで FAIL とし、
# 「検証していないのに PASS 扱い」を防ぐ（`.claude/rules/security.md`）。sha は
# `^[0-9a-fA-F]{7,40}$` で検証してから git へ渡し、`eval` は使わない（A03 対策）。
# 呼び出し元: 人手実行（docs/design/extension-closure-verification.md）・
# scripts/accept/req13-change-impact-accept.sh（CI は shallow clone による誤 FAIL を避け `fetch-depth: 0`）・
# scripts/extension-closure-gate.sh（docs/design/dependency-graph-contract.md 4 節）。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${WORKSPACE_ROOT}"
# shellcheck source=lib/log-dir.sh
source "${SCRIPT_DIR}/lib/log-dir.sh"
init_log_dir extension-closure-check

COMMIT_SHA=""
FILES_FROM=""
while [ $# -gt 0 ]; do
    case "$1" in
        --commit)
            COMMIT_SHA="$2"
            shift 2
            ;;
        --files-from)
            FILES_FROM="$2"
            shift 2
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

HAS_FAIL=0

fail() {
    echo "[FAIL] $1" >&2
    HAS_FAIL=1
}

pass() {
    echo "[PASS] $1"
}

# 入力チェック: --commit と --files-from はどちらか一方が必須（フェイルクローズ）
if [ -z "${COMMIT_SHA}" ] && [ -z "${FILES_FROM}" ]; then
    fail "入力 — --commit <sha> または --files-from <file> のいずれかが必須です"
    echo "[RESULT] FAIL"
    exit 1
fi
if [ -n "${COMMIT_SHA}" ] && [ -n "${FILES_FROM}" ]; then
    fail "入力 — --commit と --files-from は同時指定できません"
    echo "[RESULT] FAIL"
    exit 1
fi

changed_files=""

if [ -n "${COMMIT_SHA}" ]; then
    # sha 形式検証（インジェクション対策・誤入力の早期検出）。フェイルクローズ
    if ! printf '%s' "${COMMIT_SHA}" | grep -Eq '^[0-9a-fA-F]{7,40}$'; then
        fail "入力 — --commit の値 '${COMMIT_SHA}' が commit sha 形式（英数字 7〜40 文字）ではありません"
        echo "[RESULT] FAIL"
        exit 1
    fi
    if ! git cat-file -e "${COMMIT_SHA}^{commit}" 2>/dev/null; then
        fail "git — commit ${COMMIT_SHA} が解決できません（履歴が浅い clone か、sha が誤っている可能性）"
        echo "[RESULT] FAIL"
        exit 1
    fi
    changed_files="$(git diff-tree --no-commit-id --name-only -r "${COMMIT_SHA}" -- 2>"${RUN_LOG_DIR}/git.log" || true)"
    if [ -s "${RUN_LOG_DIR}/git.log" ]; then
        fail "git — diff-tree の実行に失敗しました（${RUN_LOG_DIR}/git.log 参照）"
        echo "[RESULT] FAIL"
        exit 1
    fi
else
    if [ ! -f "${FILES_FROM}" ]; then
        fail "入力 — --files-from が指す ${FILES_FROM} が存在しません"
        echo "[RESULT] FAIL"
        exit 1
    fi
    changed_files="$(cat "${FILES_FROM}")"
fi

# 対象ファイル 0 件の判定は、報告する「対象ファイル総数」と同じ `grep -c .`（空行を除いた
# 実ファイル数）を根拠にする。`$(...)` が末尾改行を剥がすため `-z` 単独でも空行のみの入力は
# 空文字列に潰れるが、呼び出し経路が変わっても空白行のみの入力を確実にフェイルクローズさせる
# ため、総数ベースの判定に統一する。
changed_files_count="$(printf '%s\n' "${changed_files}" | grep -c . || true)"
if [ "${changed_files_count}" -eq 0 ]; then
    fail "対象 — 変更ファイルが 0 件でした（測定不能）"
    echo "[RESULT] FAIL"
    exit 1
fi

declare -a cat_a=()
declare -a cat_b=()
declare -a cat_c=()
declare -a cat_d=()
declare -a cat_e=()

while IFS= read -r f; do
    [ -z "${f}" ] && continue
    case "${f}" in
        crates/core/tests/*|crates/plugin-*/tests/*)
            cat_c+=("${f}")
            ;;
        crates/plugin-*/*)
            cat_a+=("${f}")
            ;;
        crates/core/Cargo.toml|crates/core/src/plugin.rs|crates/core/src/server.rs|crates/core/src/lib.rs)
            cat_b+=("${f}")
            ;;
        docs/*|scripts/*|CLAUDE.md|AGENTS.md|.github/*|deny.toml)
            cat_d+=("${f}")
            ;;
        *)
            cat_e+=("${f}")
            ;;
    esac
done <<< "${changed_files}"

echo "対象ファイル総数: $(printf '%s\n' "${changed_files}" | grep -c . || true)"
echo "  A. プラグインクレート内: ${#cat_a[@]} 件"
echo "  B. コア側許容シーム:     ${#cat_b[@]} 件"
echo "  C. テスト:               ${#cat_c[@]} 件"
echo "  D. ドキュメント・運用:   ${#cat_d[@]} 件"
echo "  E. 閉包違反候補:         ${#cat_e[@]} 件"

if [ "${#cat_e[@]}" -gt 0 ]; then
    fail "閉包 — A〜D のいずれにも該当しないファイルが ${#cat_e[@]} 件あります（拡張点への閉包違反）"
    for f in "${cat_e[@]}"; do
        echo "  [E] ${f}" >&2
    done
else
    pass "閉包 — 全 $(printf '%s\n' "${changed_files}" | grep -c . || true) 件が A〜D に収まっています"
fi

if [ "${HAS_FAIL}" -eq 1 ]; then
    echo "[RESULT] FAIL"
    exit 1
else
    echo "[RESULT] PASS"
    exit 0
fi

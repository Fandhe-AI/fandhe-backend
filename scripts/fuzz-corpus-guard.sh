#!/usr/bin/env bash
# fuzz-corpus-guard.sh: fuzz コーパスの縮小を禁じ、必須の種の存在を確かめる。
# - 検査 1: base..HEAD で `crates/*/fuzz/corpus/**` に追加以外（削除・変更・改名）が無いこと
# - 検査 2: 接続差分 fuzz の必須の種 6 ファイルが両 target にあること
# - 使い方: bash scripts/fuzz-corpus-guard.sh --base <rev>
# - 終了コード: 0 成功 / 1 検査失敗 / 2 使い方の誤り・base を解決できない
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${FUZZ_CORPUS_GUARD_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"

BASE=""
while [ $# -gt 0 ]; do
    case "$1" in
        --base)
            if [ $# -lt 2 ]; then
                echo "エラー: --base には rev が必要です" >&2
                exit 2
            fi
            BASE="$2"
            shift 2
            ;;
        -h | --help)
            echo "使い方: bash scripts/fuzz-corpus-guard.sh --base <rev>"
            exit 0
            ;;
        *)
            echo "エラー: 不明な引数です: $1" >&2
            exit 2
            ;;
    esac
done

if [ -z "${BASE}" ]; then
    echo "エラー: --base <rev> は必須です" >&2
    exit 2
fi

cd "${REPO_ROOT}"
if ! git rev-parse --verify --quiet "${BASE}^{commit}" >/dev/null; then
    echo "エラー: base を解決できません: ${BASE}" >&2
    exit 2
fi

status=0

# 追加（A）以外の変更（C/D/M/R/T/U/X/B）を縮小・改変として拒否する。
bad="$(git diff --name-status --find-renames --diff-filter=CDMRTUXB "${BASE}" HEAD -- 'crates/*/fuzz/corpus/**')"
if [ -n "${bad}" ]; then
    echo "エラー: コーパスの削除・変更・改名は禁止です（追加のみ許可）:" >&2
    echo "${bad}" >&2
    status=1
fi

# 必須の種（接続差分 fuzz。イシュー #1124）。
required=(cl_te_conflict obs_fold bare_lf expect_100_continue handler_ignores_body http10_keep_alive)
for target in connection_diff_legacy connection_diff_independent; do
    for seed in "${required[@]}"; do
        path="crates/http/fuzz/corpus/${target}/${seed}"
        if [ ! -f "${path}" ]; then
            echo "エラー: 必須の種がありません: ${path}" >&2
            status=1
        fi
    done
done

if [ "${status}" -eq 0 ]; then
    echo "==> fuzz-corpus-guard: OK"
fi
exit "${status}"

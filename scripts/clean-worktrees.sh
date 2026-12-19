#!/usr/bin/env bash
# .claude/worktrees/ 残存ワークツリーの棚卸し・退避・削除（詳細: scripts/README.md）。
#
# 使い方: scripts/clean-worktrees.sh [--apply] [--no-salvage]
# 安全基準（fail-closed、.claude/rules/security.md）:
#   - 既定は dry-run。--apply 指定時のみ削除・prune を実行する。
#   - 削除するのは .claude/worktrees/ 直下の孤児（登録簿に無いディレクトリ）だけ。登録済み・
#     実行中の worktree と、それらを配下（任意の深さ）に含むディレクトリは消さない。
#   - 登録の照合は物理パスで行う。登録簿を読めない・メイン worktree が載っていないときは
#     何も消さず終了コード 1 で止まる。
#   - 孤児は未コミット変更を判定できないため、削除前に source を _/worktree-salvage/ へ退避する。
#   - 直下のリンクはリンク自体だけを消し、.claude/worktrees 自体がリンクなら何も消さない。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

# REPO_ROOT はスクリプト自身の所在（scripts/ の親）から解決するのが既定だが、
# scripts/tests/run-clean-worktrees-tests.sh のセルフテストが実 workspace を汚さずに
# 一時 git リポジトリで検証できるよう、環境変数で上書き可能にする
# （unsafe-triage.sh・feature-flow-check.sh と同一パターン）。
REPO_ROOT="${FANDHE_BACKEND_CLEAN_WORKTREES_REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd -P)}"
cd "${REPO_ROOT}"

APPLY=0
SALVAGE=1

usage() {
    cat <<'EOF'
使い方: clean-worktrees.sh [--apply] [--no-salvage]

  --apply       孤児ワークツリーを退避・削除する（省略時は棚卸しのみの dry-run）
  --no-salvage  --apply と併用時、退避 tar の作成をスキップする（既定は退避あり）
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --apply)
            APPLY=1
            shift
            ;;
        --no-salvage)
            SALVAGE=0
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "エラー: 未知の引数です: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

# ディレクトリの物理パスを返す。git worktree list は物理パスを返すため、比較する側も揃える。
physical_dir() {
    cd -- "$1" 2>/dev/null && pwd -P
}

# 2 つのパスが同じディレクトリを指すか。大文字・小文字を区別しないファイルシステムでは
# pwd -P が入力の表記を保つことがあるため、文字列が違うときは -ef（デバイス・inode）でも比べる。
same_dir() {
    [ "$1" = "$2" ] || [ "$1" -ef "$2" ]
}

# メイン working copy の .git ディレクトリ（worktree 内から実行された場合でも共有の
# 実体を指す）から worktrees ルートを解決する。
GIT_COMMON_DIR="$(git rev-parse --git-common-dir)"
MAIN_GIT_DIR="$(physical_dir "${GIT_COMMON_DIR}")"
MAIN_WORKTREE_ROOT="$(physical_dir "${MAIN_GIT_DIR}/..")"
WORKTREES_ROOT="${MAIN_WORKTREE_ROOT}/.claude/worktrees"

if [ ! -d "${WORKTREES_ROOT}" ]; then
    echo "==> clean-worktrees: ${WORKTREES_ROOT} が存在しません（対象なし、exit 0）"
    exit 0
fi

SALVAGE_DIR="${MAIN_WORKTREE_ROOT}/_/worktree-salvage"

# 現在の worktree 自身（このスクリプトを実行している worktree）は登録有無に関わらず
# 削除対象から常に除外する（自己破壊防止）。
SELF_WORKTREE="$(pwd -P)"

# --------------------------------------------------
# 登録済みワークツリーの分類（git worktree list --porcelain をパースする）。
# porcelain 出力は空行区切りのレコード列、各レコードは複数行の "key value" 形式。
# --------------------------------------------------
declare -A REGISTERED_PATH_STATUS=()  # 物理パス -> clean / dirty / locked

# 登録済みなら状態を出力して 0、登録簿に無ければ 1 を返す。
registered_status() {
    local registered
    for registered in "${!REGISTERED_PATH_STATUS[@]}"; do
        if same_dir "$1" "${registered}"; then
            printf '%s' "${REGISTERED_PATH_STATUS[${registered}]}"
            return 0
        fi
    done
    return 1
}

worktree_list=""
declare -a REGISTERED_PATHS=()

# 登録簿を読み、worktree_list と REGISTERED_PATHS（物理パス）を更新する。
# - エラー: git の失敗、またはメイン worktree が載っていない（照合が成り立たない）なら 1
load_registry() {
    local line path main_found=0
    if ! worktree_list="$(git worktree list --porcelain)"; then
        echo "エラー: git worktree list に失敗しました" >&2
        return 1
    fi
    REGISTERED_PATHS=()
    while IFS= read -r line; do
        case "${line}" in
            "worktree "*) path="${line#worktree }" ;;
            *) continue ;;
        esac
        path="$(physical_dir "${path}" || printf '%s' "${path}")"
        REGISTERED_PATHS+=("${path}")
        if same_dir "${path}" "${MAIN_WORKTREE_ROOT}"; then main_found=1; fi
    done <<<"${worktree_list}"
    if [ "${main_found}" -ne 1 ]; then
        echo "エラー: 登録簿にメイン worktree（${MAIN_WORKTREE_ROOT}）がありません" >&2
        return 1
    fi
}

# $1 自身またはその配下にある、登録済みか実行中の worktree を 1 件出力する。無ければ 1 を返す。
# 親を 1 段ずつ比べるので、feat と feature を混同せず、表記の違いも same_dir で吸収できる。
protected_worktree_in() {
    local worktree ancestor
    for worktree in "${SELF_WORKTREE}" "${REGISTERED_PATHS[@]}"; do
        ancestor="${worktree}"
        while [ -n "${ancestor}" ]; do
            if same_dir "$1" "${ancestor}"; then
                printf '%s' "${worktree}"
                return 0
            fi
            ancestor="${ancestor%/*}"
        done
    done
    return 1
}

current_path=""
current_locked=0
flush_record() {
    if [ -z "${current_path}" ]; then
        return
    fi
    local status="clean"
    if [ "${current_locked}" -eq 1 ]; then
        status="locked"
    elif ! git -C "${current_path}" status --porcelain >/dev/null 2>&1; then
        # worktree のメタデータはあるが実体が壊れている等、判定不能なものは安全側で
        # dirty 扱いにする（削除対象は孤児のみなので登録済みなら本来 skip 判定になる）。
        status="dirty"
    elif [ -n "$(git -C "${current_path}" status --porcelain 2>/dev/null)" ]; then
        status="dirty"
    fi
    REGISTERED_PATH_STATUS["${current_path}"]="${status}"
    current_path=""
    current_locked=0
}

if ! load_registry; then
    echo "==> 中止します（何も削除していません）" >&2
    exit 1
fi

while IFS= read -r line; do
    case "${line}" in
        "worktree "*)
            flush_record
            current_path="$(printf '%s' "${line}" | cut -d' ' -f2-)"
            current_path="$(physical_dir "${current_path}" || printf '%s' "${current_path}")"
            ;;
        "locked"*)
            current_locked=1
            ;;
        "")
            flush_record
            ;;
        *)
            : # bare / detached / HEAD / branch 行は分類に不要
            ;;
    esac
done <<<"${worktree_list}"
flush_record

# --------------------------------------------------
# .claude/worktrees/ 直下を走査し、登録済み / 孤児に分類する。
# --------------------------------------------------
declare -a ORPHAN_DIRS=()
declare -a REGISTERED_REPORT=()

for entry in "${WORKTREES_ROOT}"/*/; do
    [ -d "${entry}" ] || continue
    # abs_path は削除に使うためリンクを解決しない（解決するとリンク先の実体を消す）。
    # 照合にはリンクを解決した real_path を使う。
    abs_path="${entry%/}"
    dirname_only="${abs_path##*/}"
    real_path="$(physical_dir "${abs_path}" || printf '%s' "${abs_path}")"
    size="$(du -sh "${abs_path}" 2>/dev/null | cut -f1)"
    mtime="$(date -r "${abs_path}" '+%Y-%m-%d %H:%M:%S' 2>/dev/null || echo "unknown")"

    if same_dir "${real_path}" "${SELF_WORKTREE}"; then
        REGISTERED_REPORT+=("SELF  ${dirname_only}  size=${size}  mtime=${mtime}（実行中の worktree、対象外）")
        continue
    fi

    if status="$(registered_status "${real_path}")"; then
        REGISTERED_REPORT+=("REGISTERED[${status}]  ${dirname_only}  size=${size}  mtime=${mtime}（削除対象外）")
        continue
    fi

    if nested="$(protected_worktree_in "${real_path}")"; then
        REGISTERED_REPORT+=("CONTAINS-WORKTREE  ${dirname_only}  size=${size}  mtime=${mtime}（配下に登録済みまたは実行中の worktree ${nested} があるため削除対象外）")
        continue
    fi

    ORPHAN_DIRS+=("${abs_path}")
    REGISTERED_REPORT+=("ORPHAN  ${dirname_only}  size=${size}  mtime=${mtime}（削除候補）")
done

echo "==> clean-worktrees: 棚卸し結果（${WORKTREES_ROOT}）"
if [ "${#REGISTERED_REPORT[@]}" -eq 0 ]; then
    echo "  （対象ディレクトリなし）"
else
    for line in "${REGISTERED_REPORT[@]}"; do
        echo "  ${line}"
    done
fi
echo "==> 登録済み等（削除対象外）: $(( ${#REGISTERED_REPORT[@]} - ${#ORPHAN_DIRS[@]} )) 件 / 孤児（削除候補）: ${#ORPHAN_DIRS[@]} 件"

if [ "${APPLY}" -ne 1 ]; then
    echo "==> dry-run のため削除は行いません（実削除するには --apply を指定してください）"
    exit 0
fi

if [ "${#ORPHAN_DIRS[@]}" -eq 0 ]; then
    echo "==> 孤児ワークツリーがないため削除処理は行いません"
    git worktree prune
    exit 0
fi

if [ "${SALVAGE}" -eq 1 ]; then
    mkdir -p "${SALVAGE_DIR}"
fi

removed_count=0
skipped_count=0

for abs_path in "${ORPHAN_DIRS[@]}"; do
    dirname_only="$(basename "${abs_path}")"
    nested=""

    # 安全弁: 親の物理パスが .claude/worktrees/ と一致しない（途中がリンクで外部を指す）なら
    # 消さない（.claude/rules/security.md）。
    resolved_parent="$(physical_dir "${abs_path%/*}" || true)"
    if [ "${resolved_parent}" != "${WORKTREES_ROOT}" ]; then
        echo "==> 警告: '${dirname_only}' は想定外の場所（${resolved_parent}）のため削除をスキップします" >&2
        skipped_count=$((skipped_count + 1))
        continue
    fi

    if [ "${SALVAGE}" -eq 1 ]; then
        tar_path="${SALVAGE_DIR}/${dirname_only}.tar.gz"
        # --exclude を "*/target" の形にするのは、cargo workspace のネストしたビルド成果物
        # （例: crates/*/fuzz/target）も任意の深さで除外するため。
        if ! tar -C "${WORKTREES_ROOT}" \
            --exclude="*/target" \
            --exclude="*/node_modules" \
            --exclude="${dirname_only}/.git" \
            -czf "${tar_path}" -- "${dirname_only}"; then
            echo "==> 警告: '${dirname_only}' の退避（tar）に失敗したため削除をスキップします" >&2
            skipped_count=$((skipped_count + 1))
            continue
        fi
    fi

    # 棚卸しと退避の間に worktree が登録されうるため、登録簿を読み直して確かめてから消す。
    real_path="$(physical_dir "${abs_path}" || printf '%s' "${abs_path}")"
    if ! load_registry || nested="$(protected_worktree_in "${real_path}")"; then
        echo "==> 警告: '${dirname_only}' は登録済み worktree を含まないことを確認できないため削除をスキップします${nested:+（${nested}）}" >&2
        skipped_count=$((skipped_count + 1))
        continue
    fi

    if [ -L "${abs_path}" ]; then
        rm -f -- "${abs_path}"
    else
        rm -rf -- "${abs_path}"
    fi
    echo "==> 削除: ${dirname_only}"
    removed_count=$((removed_count + 1))
done

git worktree prune

echo "==> clean-worktrees: 削除 ${removed_count} 件 / スキップ ${skipped_count} 件"
if [ "${SALVAGE}" -eq 1 ]; then
    echo "==> 退避先: ${SALVAGE_DIR}"
fi

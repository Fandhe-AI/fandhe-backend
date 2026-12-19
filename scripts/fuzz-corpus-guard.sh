#!/usr/bin/env bash
# fuzz-corpus-guard.sh: fuzz コーパスの縮小を禁じ、必須の種の存在を確かめる。
# - 検査 1: base..HEAD で `crates/*/fuzz/corpus/**` に追加以外（削除・変更・改名）が無いこと。
#   例外は fuzz target ごとの移行だけ（条件は is_migrated を参照）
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

# rev の path の「mode 種別 hash」を返す（無ければ空）。
entry_at() { # rev path
    local line
    line="$(git ls-tree "$1" -- "$2")"
    printf '%s' "${line%%$'\t'*}"
}

# fuzz target の定義（fuzz_targets/<target>.rs）と同名のものが rev にあるか（種別は問わない）。
has_target() { # rev fuzz-dir target
    [ -n "$(entry_at "$1" "$2/fuzz_targets/$3.rs")" ]
}

# HEAD の定義が通常ファイルか（ディレクトリ・symlink・submodule を target とみなさない）。
has_regular_target() { # fuzz-dir target
    case "$(entry_at HEAD "$1/fuzz_targets/$2.rs")" in
        "100"*" blob "*) return 0 ;;
        *) return 1 ;;
    esac
}

# target の削除が「別の target への移行」かを判定する。次をすべて満たすときだけ 0 を返す。
# - 旧 target の定義が base にあり、HEAD に無い
# - HEAD に、base には無かった新しい target の定義が通常ファイルである（既存の target の同じ種では代えられない）
# - base にあった旧 target の種が 1 件残らず、同じ名前・同じ内容・同じ種別でその 1 つの新 target にある
is_migrated() { # fuzz-dir old-target
    local dir="$1" old="$2" def new seed complete seeds
    has_target "${BASE}" "${dir}" "${old}" || return 1
    if has_target HEAD "${dir}" "${old}"; then
        return 1
    fi
    while IFS= read -r -d '' def; do
        new="$(basename "${def}" .rs)"
        if ! has_regular_target "${dir}" "${new}" || has_target "${BASE}" "${dir}" "${new}"; then
            continue
        fi
        complete=1
        seeds=0
        while IFS= read -r -d '' seed; do
            seeds=$((seeds + 1))
            if [ "$(entry_at "${BASE}" "${seed}")" != "$(entry_at HEAD "${dir}/corpus/${new}/${seed#"${dir}/corpus/${old}/"}")" ]; then
                complete=0
                break
            fi
        done < <(git ls-tree -r -z --name-only "${BASE}" -- "${dir}/corpus/${old}/")
        if [ "${complete}" -eq 1 ] && [ "${seeds}" -gt 0 ]; then
            echo "==> コーパスの移行を確認: ${dir}/corpus/${old} -> ${new}"
            return 0
        fi
    done < <(git ls-tree -z --name-only HEAD -- "${dir}/fuzz_targets/")
    return 1
}

# 追加以外の変更を縮小・改変として拒否する。改名は削除と追加に分けて扱う。
changes="$(mktemp "${TMPDIR:-/tmp}/corpus-guard-diff.XXXXXX")"
trap 'rm -f -- "${changes}"' EXIT
git diff -z --name-status --no-renames --diff-filter=CDMRTUXB "${BASE}" HEAD -- 'crates/*/fuzz/corpus/**' >"${changes}"
bad=""
migrated="|"
while IFS= read -r -d '' kind && IFS= read -r -d '' path; do
    dir="${path%%/corpus/*}"
    rest="${path#*/corpus/}"
    old="${rest%%/*}"
    if [ "${kind}" = D ] && [ "${old}" != "${rest}" ]; then
        case "${migrated}" in
            *"|${dir}:${old}|"*) continue ;;
        esac
        if is_migrated "${dir}" "${old}"; then
            migrated="${migrated}${dir}:${old}|"
            continue
        fi
    fi
    bad="${bad}${kind} ${path}"$'\n'
done <"${changes}"
if [ -n "${bad}" ]; then
    echo "エラー: コーパスの削除・変更・改名は禁止です（追加と、全種を引き継ぐ target の移行のみ許可）:" >&2
    printf '%s' "${bad}" >&2
    status=1
fi

# 必須の種（接続差分 fuzz。イシュー #1124）。
required=(cl_te_conflict obs_fold bare_lf expect_100_continue handler_ignores_body http10_keep_alive)
for target in connection_diff_split connection_diff_independent; do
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

#!/usr/bin/env bash
# 実験 feature（`unstable-*` / `unstable_*`）の漏れ検査（イシュー #1088、
# docs/design/world-fastest-plan.md 4.5 節）。workspace member が宣言する実験 feature が
# default・他 feature・依存宣言・dev-dependency のいずれからも有効化されないことを
# `cargo tree --format {f}` で検査する。
#
# 判定:
#   - 実験 feature が有効化された解決が 1 つでもある → exit 1
#   - 解析・cargo tree の失敗、出力が空など判定不能 → exit 1（「0 件で PASS」にしない）
#   - 実験 feature が 0 件でも検査自体は実行し、解決が成功したときだけ PASS
#
# テスト専用の注入口: FANDHE_BACKEND_UNSTABLE_CHECK_REPO_ROOT（検査対象 workspace の差し替え）。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${FANDHE_BACKEND_UNSTABLE_CHECK_REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
cd "${REPO_ROOT}"

for cmd in jq cargo; do
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "エラー: ${cmd} が見つかりません" >&2
        exit 2
    fi
done

fail() {
    echo "==> エラー: $*" >&2
    exit 1
}

META="$(cargo metadata --no-deps --format-version 1 --locked 2>/dev/null)" \
    || META="$(cargo metadata --no-deps --format-version 1 2>/dev/null)" \
    || fail "cargo metadata に失敗しました（判定不能）"

# 「member<TAB>feature」の一覧（実験 feature のみ）。
UNSTABLE_LIST="$(printf '%s' "${META}" | jq -r '
    .packages[] | .name as $n
    | .features | keys[] | select(test("^unstable[-_]")) | "\($n)\t\(.)"')" \
    || fail "metadata の解析に失敗しました（判定不能）"
MEMBER_COUNT="$(printf '%s' "${META}" | jq '.packages | length')" \
    || fail "metadata の解析に失敗しました（判定不能）"
[ "${MEMBER_COUNT}" -ge 1 ] || fail "workspace member が 0 件です（判定不能）"

UNSTABLE_NAMES="$(printf '%s' "${UNSTABLE_LIST}" | awk -F'\t' 'NF{print $2}' | sort -u)"
if [ -z "${UNSTABLE_NAMES}" ]; then
    UNSTABLE_COUNT=0
else
    UNSTABLE_COUNT="$(printf '%s\n' "${UNSTABLE_NAMES}" | wc -l | tr -d ' ')"
fi
echo "==> 実験 feature（unstable-*）: ${UNSTABLE_COUNT} 件（検査は実行します）"

leaks=0

# tree 出力 1 回分を検査する。各行は「<name> v<ver> (<path>)|<有効 feature のカンマ列>」。
# 引数: ラベル、出力。
scan_tree() {
    local label="$1" out="$2"
    [ -n "${out}" ] || fail "cargo tree の出力が空です: ${label}（判定不能）"
    local line pkg feats feat
    while IFS= read -r line; do
        [[ "${line}" == *"|"* ]] || continue
        pkg="${line%% *}"
        feats="${line##*|}"
        IFS=, read -r -a flist <<< "${feats}"
        for feat in "${flist[@]:-}"; do
            [ -n "${feat}" ] || continue
            if printf '%s\n' "${UNSTABLE_LIST}" | awk -F'\t' -v p="${pkg}" -v f="${feat}" '$1==p && $2==f{found=1} END{exit !found}'; then
                echo "==> 漏れ: ${label} で ${pkg} の実験 feature \"${feat}\" が有効化されています" >&2
                leaks=1
            fi
        done
    done <<< "${out}"
}

# 1) 全 member の既定構成を統合した解決（normal・build・dev の辺をすべて含む）。
out="$(cargo tree --workspace --target all -e all --prefix none --format "{p}|{f}" --locked 2>&1)" \
    || out="$(cargo tree --workspace --target all -e all --prefix none --format "{p}|{f}" 2>&1)" \
    || fail "cargo tree --workspace が失敗しました（判定不能）: ${out}"
scan_tree "workspace 既定構成" "${out}"

# 2) member ごとに「実験以外の全 feature」を有効にした解決（feature は加法的）。
while IFS= read -r member; do
    [ -n "${member}" ] || continue
    feats="$(printf '%s' "${META}" | jq -r --arg m "${member}" '
        .packages[] | select(.name==$m) | .features | keys[]
        | select(test("^unstable[-_]")|not) | select(. != "default")' | paste -sd, -)"
    args=(-p "${member}" --target all -e all --prefix none --format "{p}|{f}" --no-default-features)
    [ -n "${feats}" ] && args+=(--features "${feats}")
    out="$(cargo tree "${args[@]}" --locked 2>&1)" \
        || out="$(cargo tree "${args[@]}" 2>&1)" \
        || fail "cargo tree -p ${member} が失敗しました（判定不能）: ${out}"
    scan_tree "${member}（実験以外の全 feature）" "${out}"

    # default も有効にした構成（default と通常 feature の組み合わせでのみ有効になる実験 feature 用）。
    args=(-p "${member}" --target all -e all --prefix none --format "{p}|{f}")
    [ -n "${feats}" ] && args+=(--features "${feats}")
    out="$(cargo tree "${args[@]}" --locked 2>&1)" \
        || out="$(cargo tree "${args[@]}" 2>&1)" \
        || fail "cargo tree -p ${member}（default 込み）が失敗しました（判定不能）: ${out}"
    scan_tree "${member}（default と実験以外の全 feature）" "${out}"
done < <(printf '%s' "${META}" | jq -r '.packages[].name')

if [ "${leaks}" -ne 0 ]; then
    echo "==> 対応: 実験 feature を default・他 feature・依存宣言から外し、利用側が --features で明示してください" >&2
    exit 1
fi
echo "==> unstable-feature-check.sh: 漏れなし（実験 feature ${UNSTABLE_COUNT} 件）"

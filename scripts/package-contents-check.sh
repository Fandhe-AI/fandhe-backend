#!/usr/bin/env bash
# 公開クレートの `cargo package --list` を検査し、benches・スパイク類が公開物に混入しないことを確かめる
# （イシュー #1087）。
#
# - 禁止（許可リスト不可）: パス成分が benches / spikes / fuzz / tests-e2e / target
# - 要許可: ファイル名に bench / spike / probe / nfr を含むもの（scripts/package-contents-allowlist.tsv）
# 許可リストは `crate<TAB>path<TAB>理由`。理由が空・列数不正は exit 2、一致しない許可行（stale）は exit 1。
#
# 引数: `--allowlist <file>` / `--listing-dir <dir>`（`crates.txt` と `<crate>.list` を読み cargo を呼ばない。テスト用）。
# 環境変数 PACKAGE_CONTENTS_ALLOW_DIRTY=1 でローカルの未コミット変更を許す（CI では使わない）。
# 終了コード: 0 = 問題なし / 1 = 混入または stale / 2 = 引数・前提エラー。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
ALLOWLIST="${SCRIPT_DIR}/package-contents-allowlist.tsv"
LISTING_DIR=""

while [ $# -gt 0 ]; do
    case "$1" in
        --allowlist | --listing-dir)
            [ $# -ge 2 ] || { echo "$1 requires a value" >&2; exit 2; }
            if [ "$1" = "--allowlist" ]; then ALLOWLIST="$2"; else LISTING_DIR="$2"; fi
            shift 2
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

[ -f "${ALLOWLIST}" ] || { echo "allowlist not found: ${ALLOWLIST}" >&2; exit 2; }
if ! awk -F'\t' '
    /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
    NF != 3 || $1 == "" || $2 == "" || $3 ~ /^[[:space:]]*$/ {
        printf "invalid allowlist line %d (crate<TAB>path<TAB>reason, reason required)\n", NR > "/dev/stderr"
        bad = 1
    }
    END { exit bad }
' "${ALLOWLIST}"; then
    exit 2
fi

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT
CRATES="${WORK}/crates.txt"
FINDINGS="${WORK}/findings.tsv"
: > "${FINDINGS}"

if [ -n "${LISTING_DIR}" ]; then
    [ -f "${LISTING_DIR}/crates.txt" ] || { echo "${LISTING_DIR}/crates.txt not found" >&2; exit 2; }
    cp "${LISTING_DIR}/crates.txt" "${CRATES}"
else
    command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }
    (cd "${ROOT}" && cargo metadata --no-deps --format-version 1) \
        | jq -r '.packages[] | select(.publish == null) | .name' | sort > "${CRATES}"
fi
grep -q . "${CRATES}" || { echo "no public crates found" >&2; exit 2; }
COUNT="$(wc -l < "${CRATES}" | tr -d ' ')"

DIRTY_FLAG=()
[ "${PACKAGE_CONTENTS_ALLOW_DIRTY:-0}" = "1" ] && DIRTY_FLAG=(--allow-dirty)

while IFS= read -r crate; do
    [ -n "${crate}" ] || continue
    listing="${WORK}/${crate}.list"
    if [ -n "${LISTING_DIR}" ]; then
        [ -f "${LISTING_DIR}/${crate}.list" ] || { echo "listing missing: ${crate}" >&2; exit 2; }
        cp "${LISTING_DIR}/${crate}.list" "${listing}"
    else
        (cd "${ROOT}" && cargo package --list -p "${crate}" ${DIRTY_FLAG[@]+"${DIRTY_FLAG[@]}"}) > "${listing}" \
            || { echo "cargo package --list failed: ${crate}" >&2; exit 2; }
    fi
    [ -s "${listing}" ] || { echo "empty listing: ${crate}" >&2; exit 2; }
    awk -v crate="${crate}" '
        {
            n = split($0, parts, "/")
            forbidden = 0
            for (i = 1; i <= n; i++)
                if (parts[i] ~ /^(benches|spikes|fuzz|tests-e2e|target)$/) forbidden = 1
            base = tolower(parts[n])
            kind = ""
            if (forbidden) kind = "forbidden"
            else if (base ~ /(bench|spike|probe|nfr)/) kind = "named"
            if (kind != "") printf "%s\t%s\t%s\n", crate, $0, kind
        }
    ' "${listing}" >> "${FINDINGS}"
done < "${CRATES}"

if awk -F'\t' '
    FNR == NR {
        if ($0 ~ /^[[:space:]]*#/ || $0 ~ /^[[:space:]]*$/) next
        allow[$1 "\t" $2] = 1; used[$1 "\t" $2] = 0; next
    }
    {
        key = $1 "\t" $2
        if ($3 == "forbidden") {
            printf "[FAIL] %s: 公開物に混入してはならないパス: %s\n", $1, $2 > "/dev/stderr"; bad = 1; next
        }
        if (key in allow) { used[key] = 1; next }
        printf "[FAIL] %s: 計測用の疑いがあるファイルが公開物に含まれる（許可リスト未登録）: %s\n", $1, $2 > "/dev/stderr"
        bad = 1
    }
    END {
        for (k in used) if (!used[k]) {
            split(k, a, "\t")
            printf "[FAIL] stale な許可エントリ: %s : %s\n", a[1], a[2] > "/dev/stderr"; bad = 1
        }
        exit bad
    }
' "${ALLOWLIST}" "${FINDINGS}"; then
    echo "[PASS] 公開物への benches・スパイク混入なし（${COUNT} クレート）"
else
    exit 1
fi

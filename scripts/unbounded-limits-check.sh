#!/usr/bin/env bash
# 公開クレートの非テストコードに「無制限値」（`usize::MAX`・`Duration::MAX` 等）が入っていないかを検査する
# （イシュー #1087。速度のために DoS 上限を外す変更を機械で止める）。
#
# 走査対象: `crates/*/src/**/*.rs`（`Cargo.toml` に `publish = false` を持つクレートは除く）。
# 除外: コメント（`//`・`/* */`）と、テスト専用と確実に言える `#[cfg(test)]`（完全一致）が
# 直後のアイテムに付いたブロック。`cfg(any(test, ...))`・`feature = "latest"` 等の判断できない cfg は走査対象に残す。許可リスト（既定 scripts/unbounded-limits-allowlist.tsv）は
# `path<TAB>行の内容（前後空白除去の完全一致）<TAB>理由` で、理由が空・列数不正は exit 2、
# どの検出にも一致しない許可行（stale）は exit 1。
#
# 既知の限界: テキストベースのため文字列リテラル中の `//`・波括弧で誤判定しうる。
# `saturating_*` 由来の暗黙の MAX、`0` = 無制限という API 上の意味づけ、`None` = 上限なしは検出しない。
#
# 終了コード: 0 = 検出なし / 1 = 未許可の検出または stale / 2 = 引数・前提エラー。
# テスト用の注入口: 環境変数 FANDHE_BACKEND_UNBOUNDED_LIMITS_REPO_ROOT、`--allowlist <file>`。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="${FANDHE_BACKEND_UNBOUNDED_LIMITS_REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
ALLOWLIST="${SCRIPT_DIR}/unbounded-limits-allowlist.tsv"

while [ $# -gt 0 ]; do
    case "$1" in
        --allowlist)
            [ $# -ge 2 ] || { echo "--allowlist requires a value" >&2; exit 2; }
            ALLOWLIST="$2"
            shift 2
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

[ -d "${ROOT}/crates" ] || { echo "crates/ not found under ${ROOT}" >&2; exit 2; }
[ -f "${ALLOWLIST}" ] || { echo "allowlist not found: ${ALLOWLIST}" >&2; exit 2; }

# 許可リストの形式検証（フェイルクローズ）
if ! awk -F'\t' '
    /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
    NF != 3 || $1 == "" || $2 == "" || $3 ~ /^[[:space:]]*$/ {
        printf "invalid allowlist line %d (path<TAB>content<TAB>reason, reason required)\n", NR > "/dev/stderr"
        bad = 1
    }
    END { exit bad }
' "${ALLOWLIST}"; then
    exit 2
fi

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT
FINDINGS="${WORK}/findings.tsv"
: > "${FINDINGS}"

SCANNED=0
for src in "${ROOT}"/crates/*/src; do
    [ -d "${src}" ] || continue
    crate_dir="$(dirname "${src}")"
    if grep -Eq '^[[:space:]]*publish[[:space:]]*=[[:space:]]*false' "${crate_dir}/Cargo.toml" 2>/dev/null; then
        continue
    fi
    SCANNED=$((SCANNED + 1))
    while IFS= read -r -d '' f; do
        rel="${f#"${ROOT}"/}"
        awk -v path="${rel}" '
            function trim(s) { gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); return s }
            function count(s, ch,   n, i) { n = 0; for (i = 1; i <= length(s); i++) if (substr(s, i, 1) == ch) n++; return n }
            {
                orig = $0
                line = $0
                # ブロックコメントの除去（複数行対応）
                out = ""
                while (length(line) > 0) {
                    if (inblock) {
                        p = index(line, "*/")
                        if (p == 0) { line = ""; break }
                        line = substr(line, p + 2); inblock = 0
                    } else {
                        p = index(line, "/*")
                        if (p == 0) { out = out line; line = ""; break }
                        out = out substr(line, 1, p - 1)
                        line = substr(line, p + 2); inblock = 1
                    }
                }
                line = out
                p = index(line, "//")
                if (p > 0) line = substr(line, 1, p - 1)

                if (skip > 0) {
                    skip += count(line, "{") - count(line, "}")
                    if (skip < 0) skip = 0
                    next
                }
                if (line ~ /^[[:space:]]*#\[cfg\([[:space:]]*test[[:space:]]*\)\][[:space:]]*$/) { pending = 1; next }
                if (pending) {
                    if (line ~ /^[[:space:]]*$/ || line ~ /^[[:space:]]*#\[/) next
                    o = count(line, "{"); c = count(line, "}")
                    if (o > c) { skip = o - c; pending = 0 }
                    else if (o > 0 || line ~ /;[[:space:]]*$/) { pending = 0 }
                    next
                }
                if (line ~ /(^|[^A-Za-z0-9_])(u8|u16|u32|u64|u128|usize|i8|i16|i32|i64|i128|isize)::MAX([^A-Za-z0-9_]|$)/ ||
                    line ~ /(^|[^A-Za-z0-9_])(Duration|Instant)::MAX([^A-Za-z0-9_]|$)/ ||
                    line ~ /::max_value\(\)/ ||
                    line ~ /(^|[^A-Za-z0-9_])f(32|64)::INFINITY([^A-Za-z0-9_]|$)/) {
                    printf "%s\t%d\t%s\n", path, NR, trim(orig)
                }
            }
        ' "${f}" >> "${FINDINGS}"
    done < <(find "${src}" -name '*.rs' -type f -print0 | sort -z)
done

[ "${SCANNED}" -gt 0 ] || { echo "no public crates scanned" >&2; exit 2; }

# 許可リストとの突き合わせ
if awk -F'\t' '
    FNR == NR {
        if ($0 ~ /^[[:space:]]*#/ || $0 ~ /^[[:space:]]*$/) next
        allow[$1 "\t" $2] = 1; used[$1 "\t" $2] = 0; next
    }
    {
        key = $1 "\t" $3
        if (key in allow) { used[key] = 1; next }
        printf "[FAIL] %s:%s: 無制限値の疑い: %s\n", $1, $2, $3 > "/dev/stderr"
        bad = 1
    }
    END {
        for (k in used) if (!used[k]) {
            split(k, a, "\t")
            printf "[FAIL] stale な許可エントリ: %s : %s\n", a[1], a[2] > "/dev/stderr"
            bad = 1
        }
        exit bad
    }
' "${ALLOWLIST}" "${FINDINGS}"; then
    echo "[PASS] 無制限値の混入なし（${SCANNED} クレート走査）"
else
    echo "未許可の検出は理由付きで ${ALLOWLIST} へ追加するか、上限を設けて修正すること" >&2
    exit 1
fi

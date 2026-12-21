#!/usr/bin/env bash
# unsafe 追加の検知トリアージ（TASK-12.1-1、docs/spec/05-tasks.md）:
# workspace（crates/*/ の src・tests・examples・benches・build.rs、target/ 除外）を走査し、
# クレート別の `unsafe` 使用箇所数・unsafe_code lint の許可指定数を、コミット済みの
# scripts/unsafe-baseline.json と比較する「ラチェット」方式で増加を検知する。許可指定は
# `allow(unsafe_code)` / `expect(unsafe_code)`（`#[..]`・`#![..]`、他 lint との列挙、空白の揺れ、
# 複数行、`cfg_attr` 内を含む）で、JSON キー `allow_unsafe_code_count` はこの件数。
# workspace lint `unsafe_code = "warn"` はこれらで迂回できるため、CI の unsafe-triage ジョブで拾う。
# あわせて、公開 member から normal・build 辺で到達する依存 crate（dev 辺・
# `publish = false` の member 起点は除く）のソースも同じパターンで数え、
# scripts/unsafe-deps-baseline.json（クレート名キー、複数版は合算）と比較する。
# cargo-geiger の used/unused 集計は scripts/dep-impact.sh の情報計測として別に残す。
#
# 判定:
#   - いずれかのクレートで unsafe 使用数・allow(unsafe_code) 数が baseline より増加
#     → 増加箇所（file:line）を報告して exit 1
#   - unsafe を含むファイルに `// SAFETY:` コメントが 1 件もない
#     → baseline 内の増減に関わらず exit 1（.claude/rules/coding-rust.md の SAFETY 根拠必須規約）
#   - 減少のみ → exit 0 で通過しつつベースライン縮小を提案（情報出力）／同数 → exit 0
#
# `--update-baseline`: 現状値から baseline を再生成する（初回・意図した unsafe 追加を承認のうえ取り込む）。
# SAFETY チェックが失敗する状態では更新を許可しない（SAFETY 根拠なき unsafe を
# ベースラインへ書き込ませない安全側の判断）。
#
# 依存の計数は `cargo metadata --all-features --locked`（全 target）の解決結果に対する
# テキスト走査で、Cargo.lock だけで値が決まりホストに依存しない。第三者コードのため
# SAFETY 検査は掛けない。依存ソースが無い（`cargo fetch --locked` 未実行）・metadata 失敗・
# 公開 member 0 件は fail-closed（「依存 0 件で PASS」にしない）。
# テスト注入口: FANDHE_BACKEND_UNSAFE_TRIAGE_METADATA_FILE（metadata JSON の差し替え）。
#
# 既知の限界（誤検知は許容し、人間のレビューで確認する安全側の方針）: bash/grep のテキスト
# ベース検査のためコメント・文字列リテラル中の `unsafe fn` 等も検知しうる。単なる `unsafe` という語
# は数えず、`unsafe fn` / `unsafe impl` / `unsafe trait` / `unsafe extern` / `unsafe {` のみ対象。
# 許可指定は属性の中だけを数え、複数行の属性は対応する `]` が閉じるまで行数に関わらず連結して判定する。
# ファイル末尾まで閉じない属性は、`allow(` / `expect(` に `unsafe_code` を含めば許可として数え、含まなければ
# 判定不能として exit 1 にする（fail-closed）。`allow(warnings)` など lint グループでの迂回と、
# Cargo.toml `[lints]` での上書きは扱わない。crates/*/fuzz・tests-e2e など別 workspace は対象外。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# REPO_ROOT は既定でスクリプト自身の所在（scripts/ の親）から解決するが、
# scripts/tests/run-triage-tests.sh のセルフテストが実 workspace（crates/・
# scripts/unsafe-baseline.json）を汚さずに擬似クレートで検証できるよう、
# 環境変数 FANDHE_BACKEND_UNSAFE_TRIAGE_REPO_ROOT で上書き可能にする（テスト専用の注入口）。
REPO_ROOT="${FANDHE_BACKEND_UNSAFE_TRIAGE_REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
cd "${REPO_ROOT}"

BASELINE_FILE="${REPO_ROOT}/scripts/unsafe-baseline.json"
DEPS_BASELINE_FILE="${REPO_ROOT}/scripts/unsafe-deps-baseline.json"
UPDATE_BASELINE=0

usage() {
    cat <<'EOF'
使い方: unsafe-triage.sh [--update-baseline]

  --update-baseline  現状の unsafe 使用数から scripts/unsafe-baseline.json と
                      scripts/unsafe-deps-baseline.json を再生成する（SAFETY チェックを通過した場合のみ実行される）。
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --update-baseline)
            UPDATE_BASELINE=1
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

check_command() {
    local cmd="$1"
    local install_hint="$2"
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "エラー: ${cmd} が見つかりません。次のコマンドで導入してください:" >&2
        echo "  ${install_hint}" >&2
        exit 2
    fi
}

check_command "jq" "OS のパッケージマネージャで jq を導入してください（例: apt install jq）"

if [ ! -d "${REPO_ROOT}/crates" ]; then
    echo "エラー: crates/ が見つかりません（${REPO_ROOT} 直下で実行してください）" >&2
    exit 2
fi

# 実利用パターンのみを対象にする（コメント中の \`unsafe\` 等の字面誤検知を避ける）。
UNSAFE_PATTERN='\bunsafe[[:space:]]+(fn|impl|trait|extern)\b|\bunsafe[[:space:]]*\{'

# unsafe_code の許可指定（allow / expect）を属性（`#[..]`・`#![..]`）の中に限って検出し、
# その属性の開始行番号を 1 件ずつ出力する。属性の外の `allow(unsafe_code)` のような関数呼び出しは数えない。
# 空白を除いた上で判定し、`]` が閉じない属性は閉じるまで行をまたいで連結する（rustfmt の折返し対応。行数の上限は置かない）。
# ファイル末尾まで閉じない属性は、許可指定を含めば開始行を出力し、含まなければ標準エラーへ理由を出して非 0 で終了する。
# POSIX awk のみ使用（mawk / BWK awk / gawk 共通）。LC_ALL=C でバイト単位にそろえる。
scan_lint_allows() {
    LC_ALL=C awk '
    function count(buf,   n) {
        n = 0
        while (match(buf, /(^|[^A-Za-z0-9_])(allow|expect)\(([^()]*,)?unsafe_code[,)]/)) {
            n++
            buf = substr(buf, RSTART + RLENGTH)
        }
        return n
    }
    function flush(   k) {
        for (k = count(buf); k > 0; k--) print start
        inattr = 0
    }
    # コメントと文字列・文字リテラルの中身を除く（文字列内の /* や // をコメント開始と誤認しない）。
    # 状態 inblk（ブロックコメントの入れ子の深さ。Rust は入れ子を許す）・instr（通常文字列）・inraw（生文字列 r / br / cr、hashes は # の列）は行をまたぐ。
    function strip(line,   out, i, n, c, d, j, h, p) {
        out = ""; n = length(line); i = 1
        while (i <= n) {
            c = substr(line, i, 1); d = substr(line, i, 2)
            if (inblk) {
                if (d == "*/") { inblk--; i += 2 }
                else if (d == "/*") { inblk++; i += 2 }
                else i++
                continue
            }
            if (instr) {
                if (c == "\\") i += 2
                else { if (c == "\"") instr = 0; i++ }
                continue
            }
            if (inraw) {
                if (c == "\"" && substr(line, i + 1, length(hashes)) == hashes) { inraw = 0; i += 1 + length(hashes); continue }
                i++
                continue
            }
            if (d == "//") break
            if (d == "/*") { inblk = 1; i += 2; continue }
            if (c == "\"") { instr = 1; i++; continue }
            # 生文字列の接頭辞 r / br / cr（生の C 文字列）。c"..." は通常文字列として次の " で扱う
            if (c == "r" || ((c == "b" || c == "c") && substr(line, i + 1, 1) == "r")) {
                p = (i > 1) ? substr(line, i - 1, 1) : " "
                if (p !~ /[A-Za-z0-9_]/) {
                    j = i + (c == "r" ? 1 : 2); h = ""
                    while (substr(line, j, 1) == "#") { h = h "#"; j++ }
                    if (substr(line, j, 1) == "\"") { inraw = 1; hashes = h; i = j + 1; continue }
                }
            }
            if (c == "\047") {
                # 文字リテラル（x / エスケープ付き）だけ飛ばす。ライフタイムはそのまま通す
                if (substr(line, i + 1, 1) != "\\" && substr(line, i + 2, 1) == "\047") { i += 3; continue }
                # 非 ASCII の 1 文字（バイト単位の awk では最大 4 バイト）を飛ばしてから閉じを確かめる
                j = i + 1
                while (j <= i + 4 && substr(line, j, 1) != "" && substr(line, j, 1) !~ /[\001-\177]/) j++
                if (j > i + 1 && substr(line, j, 1) == "\047") { i = j + 1; continue }
                if (substr(line, i + 1, 1) == "\\") {
                    j = index(substr(line, i + 3), "\047")
                    if (j > 0 && j <= 11) { i += 3 + j; continue }
                }
            }
            out = out c; i++
        }
        return out
    }
    # 属性の外では `#[` / `#![` を探し、属性の中では角括弧の深さを数えて閉じる `]` までを buf に集める。
    # 状態 inattr・depth・buf・start は行をまたぐ。
    {
        s = strip($0)
        gsub(/[ \t\r]/, "", s)
        n = length(s); pos = 1
        while (pos <= n) {
            if (!inattr) {
                if (!match(substr(s, pos), /#!?\[/)) break
                inattr = 1; depth = 1; buf = ""; start = NR
                pos += RSTART + RLENGTH - 1
                continue
            }
            c = substr(s, pos, 1); pos++
            if (c == "[") depth++
            else if (c == "]" && --depth == 0) { flush(); continue }
            buf = buf c
        }
    }
    # 末尾まで閉じない属性: 許可指定を含めば数え、含まなければ判定不能として非 0 で終了する
    END {
        if (!inattr) exit 0
        if (count(buf) > 0) { flush(); exit 0 }
        print "エラー: " start " 行目で始まる属性がファイル末尾まで閉じていません" | "cat 1>&2"
        close("cat 1>&2")
        exit 3
    }
    ' "$1"
}

WORKDIR="$(mktemp -d)"
trap 'rm -rf "${WORKDIR}"' EXIT

CURRENT_JSON="${WORKDIR}/current.json"
echo '{}' > "${CURRENT_JSON}"

VIOLATIONS_FILE="${WORKDIR}/violations.txt"
: > "${VIOLATIONS_FILE}"
MISSING_SAFETY_FILE="${WORKDIR}/missing-safety.txt"
: > "${MISSING_SAFETY_FILE}"

overall_status=0

for crate_dir in "${REPO_ROOT}"/crates/*/; do
    [ -d "${crate_dir}" ] || continue
    crate_name="$(basename "${crate_dir}")"

    # 走査対象は src/・tests/・examples/・benches/ と build.rs（target/ はビルド成果物のため走査しない）。
    # crates/*/fuzz・tests-e2e など別 workspace のソースは対象外。
    mapfile -t rs_files < <(
        {
            find "${crate_dir}src" "${crate_dir}tests" "${crate_dir}examples" "${crate_dir}benches" \
                -type f -name "*.rs" 2>/dev/null || true
            [ -f "${crate_dir}build.rs" ] && echo "${crate_dir}build.rs"
        } | sort -u
    )

    unsafe_count=0
    allow_count=0

    for f in "${rs_files[@]:-}"; do
        [ -z "${f}" ] && continue
        file_unsafe_lines="$(grep -nE "${UNSAFE_PATTERN}" "${f}" || true)"
        file_unsafe_count="$(printf '%s' "${file_unsafe_lines}" | grep -c . || true)"
        rel_path="${f#"${REPO_ROOT}"/}"
        file_allow_lines="$(scan_lint_allows "${f}")" \
            || { echo "エラー: ${rel_path} の許可指定の走査に失敗しました（判定不能）" >&2; exit 1; }
        file_allow_count="$(printf '%s' "${file_allow_lines}" | grep -c . || true)"

        unsafe_count=$((unsafe_count + file_unsafe_count))
        allow_count=$((allow_count + file_allow_count))

        if [ "${file_allow_count}" -gt 0 ]; then
            printf '%s\n' "${file_allow_lines}" | while IFS= read -r line_no; do
                printf '%s:%s\n' "${rel_path}" "${line_no}" >> "${VIOLATIONS_FILE}"
            done
        fi

        if [ "${file_unsafe_count}" -gt 0 ]; then
            printf '%s\n' "${file_unsafe_lines}" | while IFS=: read -r line_no _rest; do
                [ -z "${line_no}" ] && continue
                printf '%s:%s\n' "${rel_path}" "${line_no}" >> "${VIOLATIONS_FILE}"
            done

            # SAFETY 根拠の機械検査（.claude/rules/coding-rust.md）: unsafe を含む
            # ファイルには最低 1 件の `// SAFETY:` コメントを必須とする。
            if ! grep -qE '//\s*SAFETY:' "${f}"; then
                echo "${rel_path}" >> "${MISSING_SAFETY_FILE}"
            fi
        fi
    done

    jq --arg crate "${crate_name}" \
       --argjson unsafe_count "${unsafe_count}" \
       --argjson allow_count "${allow_count}" \
       '. + {($crate): {"unsafe_count": $unsafe_count, "allow_unsafe_code_count": $allow_count}}' \
       "${CURRENT_JSON}" > "${WORKDIR}/current.next.json"
    mv "${WORKDIR}/current.next.json" "${CURRENT_JSON}"
done

echo "==> 現状の unsafe 使用数"
jq . "${CURRENT_JSON}"

# --------------------------------------------------
# SAFETY コメント欠落チェック（baseline 比較より先に必須で実施する）
# --------------------------------------------------
if [ -s "${MISSING_SAFETY_FILE}" ]; then
    echo "==> エラー: unsafe を含むが // SAFETY: コメントが見つからないファイルがあります:" >&2
    sort -u "${MISSING_SAFETY_FILE}" | while IFS= read -r f; do
        echo "  - ${f}" >&2
    done
    echo "==> 対応: 各 unsafe ブロックの直前に不変条件・安全性根拠を記した // SAFETY: コメントを追加してください（.claude/rules/coding-rust.md）" >&2
    overall_status=1
fi

if [ "${overall_status}" -ne 0 ]; then
    if [ "${UPDATE_BASELINE}" -eq 1 ]; then
        echo "==> --update-baseline は SAFETY チェック失敗時には実行しません" >&2
    fi
    exit 1
fi

# --------------------------------------------------
# 依存 crate の unsafe 計数（公開 member から normal・build 辺で到達するもの）
# --------------------------------------------------
dep_fail() {
    echo "==> エラー: $*" >&2
    exit 1
}

if [ -n "${FANDHE_BACKEND_UNSAFE_TRIAGE_METADATA_FILE:-}" ]; then
    META_JSON="$(cat "${FANDHE_BACKEND_UNSAFE_TRIAGE_METADATA_FILE}")" \
        || dep_fail "metadata ファイルを読めません（判定不能）"
else
    check_command "cargo" "rustup で Rust toolchain を導入してください"
    META_JSON="$(cargo metadata --format-version 1 --all-features --locked)" \
        || dep_fail "cargo metadata に失敗しました（判定不能）"
fi

# 到達した非 member の「name<TAB>version<TAB>manifest ディレクトリ」を列挙する。
DEP_LIST="$(printf '%s' "${META_JSON}" | jq -r '
    . as $m
    | ($m.packages | map({(.id): .}) | add) as $P
    | ($m.resolve.nodes | map({(.id): [.deps[] | select(any(.dep_kinds[]; .kind == null or .kind == "build")) | .pkg]}) | add) as $E
    | [$m.workspace_members[] | select($P[.].publish != [])] as $roots
    | if ($roots | length) == 0 then error("公開 member が 0 件") else . end
    | def step: . as $s | (($s + ([$s[] | $E[.] // [] | .[]])) | unique);
      ($roots | until((step | length) == length; step)) as $reach
    | $reach[] | select(. as $id | ($m.workspace_members | index($id)) | not)
    | $P[.] | [.name, .version, (.manifest_path | sub("/Cargo.toml$"; ""))] | @tsv')" \
    || dep_fail "metadata の解析に失敗しました（公開 member 0 件または不正な JSON、判定不能）"
[ -n "${DEP_LIST}" ] || dep_fail "依存パッケージが 0 件です（判定不能）"

DEPS_JSON="${WORKDIR}/deps-current.json"
DEPS_LOC_FILE="${WORKDIR}/deps-locations.txt"
: > "${DEPS_LOC_FILE}"
DEPS_TSV="${WORKDIR}/deps.tsv"
: > "${DEPS_TSV}"
dep_scanned=0
while IFS=$'\t' read -r dname dver ddir; do
    [ -n "${dname}" ] || continue
    [ -d "${ddir}" ] || dep_fail "依存 ${dname} ${dver} のソースが見つかりません: ${ddir}（cargo fetch --locked を実行してください）"
    dep_scanned=$((dep_scanned + 1))
    # 該当なし（grep 終了コード 1）と走査失敗（find 非 0・grep 2 以上・xargs 失敗）を区別する。
    # grep 側で終了コード 1（該当なし）だけを 0 に読み替え、2 以上（読み取りエラー等）は xargs 経由で非 0 に残す。
    scan_rc=0
    hits="$(find "${ddir}" -type f -name '*.rs' \
        -not -path "${ddir}/tests/*" -not -path "${ddir}/benches/*" -not -path "${ddir}/examples/*" -print0 \
        | LC_ALL=C xargs -0 -r sh -c 'grep -HnE "$0" "$@"; rc=$?; [ "${rc}" -eq 1 ] && rc=0; exit "${rc}"' "${UNSAFE_PATTERN}"; \
        exit_codes=("${PIPESTATUS[@]}"); [ "${exit_codes[0]}" -eq 0 ] && [ "${exit_codes[1]}" -eq 0 ])" || scan_rc=$?
    [ "${scan_rc}" -eq 0 ] || dep_fail "依存 ${dname} ${dver} のソース走査に失敗しました（読み取りエラー等、判定不能）: ${ddir}"
    n="$(printf '%s' "${hits}" | grep -c . || true)"
    printf '%s\t%s\t%s\n' "${dname}" "${dver}" "${n}" >> "${DEPS_TSV}"
    if [ "${n}" -gt 0 ]; then
        printf '%s\n' "${hits}" | sed -e "s#^${ddir}/#${dname}-${dver}/#" -e 's/^\([^:]*:[0-9]*\):.*/\1/' \
            | sed "s#^#${dname}\t#" >> "${DEPS_LOC_FILE}"
    fi
done <<< "${DEP_LIST}"

# クレート名で合算（複数版は合算）。unsafe が 0 のクレートは載せない。
jq -Rn '[inputs | split("\t") | {name: .[0], v: .[1], n: (.[2] | tonumber)}]
    | group_by(.name)
    | map({key: .[0].name, value: {unsafe_count: (map(.n) | add)}})
    | map(select(.value.unsafe_count > 0)) | from_entries' < "${DEPS_TSV}" > "${DEPS_JSON}" \
    || dep_fail "依存の集計に失敗しました（判定不能）"
dep_total="$(jq '[.[].unsafe_count] | add // 0' "${DEPS_JSON}")"
echo "==> 依存 crate の unsafe 使用数: ${dep_scanned} パッケージを走査、unsafe を持つ crate $(jq 'length' "${DEPS_JSON}") 件、合計 ${dep_total} 箇所"

# --------------------------------------------------
# --update-baseline: SAFETY チェック通過後にのみベースラインを再生成する
# --------------------------------------------------
if [ "${UPDATE_BASELINE}" -eq 1 ]; then
    jq -S . "${CURRENT_JSON}" > "${BASELINE_FILE}"
    jq -S . "${DEPS_JSON}" > "${DEPS_BASELINE_FILE}"
    echo "==> unsafe-baseline.json を更新しました: ${BASELINE_FILE}"
    echo "==> unsafe-deps-baseline.json を更新しました: ${DEPS_BASELINE_FILE}"
    exit 0
fi

if [ ! -f "${BASELINE_FILE}" ]; then
    echo "エラー: ${BASELINE_FILE} が見つかりません。初回生成は --update-baseline を使ってください" >&2
    exit 2
fi
if [ ! -f "${DEPS_BASELINE_FILE}" ]; then
    echo "エラー: ${DEPS_BASELINE_FILE} が見つかりません。初回生成は --update-baseline を使ってください" >&2
    exit 2
fi

# --------------------------------------------------
# baseline との比較（ラチェット判定）
# --------------------------------------------------
increased=0
decreased=0

mapfile -t crate_names < <(jq -r 'keys[]' "${CURRENT_JSON}")

for crate_name in "${crate_names[@]}"; do
    cur_unsafe="$(jq -r --arg c "${crate_name}" '.[$c].unsafe_count' "${CURRENT_JSON}")"
    cur_allow="$(jq -r --arg c "${crate_name}" '.[$c].allow_unsafe_code_count' "${CURRENT_JSON}")"
    base_unsafe="$(jq -r --arg c "${crate_name}" '.[$c].unsafe_count // 0' "${BASELINE_FILE}")"
    base_allow="$(jq -r --arg c "${crate_name}" '.[$c].allow_unsafe_code_count // 0' "${BASELINE_FILE}")"

    if [ "${cur_unsafe}" -gt "${base_unsafe}" ] || [ "${cur_allow}" -gt "${base_allow}" ]; then
        increased=1
        echo "==> エラー: クレート '${crate_name}' で unsafe 使用が増加しています（unsafe: ${base_unsafe} -> ${cur_unsafe}, allow(unsafe_code): ${base_allow} -> ${cur_allow}）" >&2
        grep "^crates/${crate_name}/" "${VIOLATIONS_FILE}" 2>/dev/null | while IFS= read -r loc; do
            echo "  - ${loc}" >&2
        done
    elif [ "${cur_unsafe}" -lt "${base_unsafe}" ] || [ "${cur_allow}" -lt "${base_allow}" ]; then
        decreased=1
        echo "==> 情報: クレート '${crate_name}' で unsafe 使用が減少しました（unsafe: ${base_unsafe} -> ${cur_unsafe}, allow(unsafe_code): ${base_allow} -> ${cur_allow}）。scripts/unsafe-triage.sh --update-baseline でベースラインを縮小することを提案します"
    fi
done

# --------------------------------------------------
# 依存 crate の baseline 比較（ラチェット）
# --------------------------------------------------
deps_increased=0
deps_decreased=0
# プロセス置換内の jq 失敗は mapfile では検出できないため、変数に受けて終了ステータスを検査する
# （不正な JSON のベースラインで比較を丸ごと省略しない。fail-closed）。
dep_names_out="$(jq -r --slurpfile b "${DEPS_BASELINE_FILE}" -n \
    --slurpfile c "${DEPS_JSON}" '($c[0] + $b[0]) | keys[]')" \
    || dep_fail "依存ベースライン ${DEPS_BASELINE_FILE} の解析に失敗しました（不正な JSON、判定不能）"
# 比較前に両ベースラインの構造を検証する（各エントリの unsafe_count が非負整数のオブジェクト）。
# 文字列・null だと整数比較が if 条件内でエラーになり増加検出を黙ってスキップするため（fail-closed）。
for _f in "${DEPS_BASELINE_FILE}" "${DEPS_JSON}"; do
    jq -e 'type == "object" and all(.[]; type == "object" and (.unsafe_count | type == "number" and . >= 0 and . == floor))' \
        "${_f}" > /dev/null \
        || dep_fail "依存ベースライン/計数 ${_f} の形式が不正です（各 crate に非負整数の unsafe_count が必要。判定不能）"
done
dep_names=()
if [ -n "${dep_names_out}" ]; then
    mapfile -t dep_names <<< "${dep_names_out}"
fi
for dname in "${dep_names[@]}"; do
    cur="$(jq -r --arg c "${dname}" '.[$c].unsafe_count // 0' "${DEPS_JSON}")"
    base="$(jq -r --arg c "${dname}" '.[$c].unsafe_count // 0' "${DEPS_BASELINE_FILE}")"
    if [ "${cur}" -gt "${base}" ]; then
        deps_increased=1
        vers="$(awk -F'\t' -v n="${dname}" '$1==n{printf "%s ", $2}' "${DEPS_TSV}")"
        echo "==> エラー: 依存 '${dname}' (${vers%% }) で unsafe 使用が増加しています（${base} -> ${cur}）" >&2
        awk -F'\t' -v n="${dname}" '$1==n && c++ < 20 {print "  - " $2}' "${DEPS_LOC_FILE}" >&2
    elif [ "${cur}" -lt "${base}" ]; then
        deps_decreased=1
        echo "==> 情報: 依存 '${dname}' で unsafe 使用が減少しました（${base} -> ${cur}）。--update-baseline でベースライン縮小を提案します"
    fi
done
if [ "${deps_increased}" -eq 1 ]; then
    echo "==> 対応: Cargo.lock の変更に伴う増加なら、レビュー承認のうえ同一 PR で scripts/unsafe-triage.sh --update-baseline を実行し scripts/unsafe-deps-baseline.json の差分をコミットに含めてください" >&2
    increased=1
fi
if [ "${deps_decreased}" -eq 1 ]; then
    decreased=1
fi

if [ "${increased}" -eq 1 ] && [ "${deps_increased}" -eq 0 ]; then
    echo "==> 対応: SAFETY 根拠を記載のうえレビュー承認を得て、同一 PR で scripts/unsafe-triage.sh --update-baseline を実行しベースライン更新をコミットに含めてください" >&2
fi
if [ "${increased}" -eq 1 ]; then
    exit 1
fi

if [ "${decreased}" -eq 1 ]; then
    echo "==> unsafe-triage.sh: 増加なし（一部クレートで減少を検知、ベースライン縮小を提案）"
else
    echo "==> unsafe-triage.sh: baseline から変化なし"
fi

exit 0

#!/usr/bin/env bash
# ルートから exclude した独立 workspace（AUDIT_ROOTS）に cargo deny check と cargo audit をかける。
# dep-audit.sh と、ci.yml の起票ステップから呼ばれる。--refs-root <dir> は対象をその 1 件に置き換える。
#
# 各 root 以下の Cargo.toml（target/ と隠しディレクトリを除く）から workspace root を集める。
# fail-closed: どれか 1 つの root でも、members 未登録・root 外の workspace・Cargo.lock の欠落・
# 未登録の Cargo.lock・発見 0 件があれば失敗にする（不備の無い workspace の監査は続ける）。
# 監査対象に入らない Cargo.lock がリポジトリ内にあるときも失敗にする（--refs-root 指定時は見ない）。
# 設定は workspace 直下の deny.toml、無ければルートの deny.toml。ignore の正本は workspace 直下の
# deny.toml（`reason` 必須）で、cargo audit へは --ignore に導出して渡す。ルートの ignore は公開クレートへの
# 判断なので cargo audit には渡さない。
#
# モード: （既定）監査 / --list-targets / --print-advisory-ignores <deny.toml> / --check-audit-json <file>
# 監査モードの任意出力: --report-output <file>（audit-triage レポートの連結）/
#                       --vuln-ids-output <file>（vulnerability の advisory ID、重複なし）
# 終了コード: 0 = 正常、1 = 監査失敗・規約違反、2 = 引数・前提エラー
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"
# shellcheck source=lib/cargo-audit.sh
source "${SCRIPT_DIR}/lib/cargo-audit.sh"

# 監査対象の root。この下に足した workspace（members への追加か、自分の [workspace]）は自動で対象になる
AUDIT_ROOTS=("benches" "crates/http/fuzz")
CHECK_COVERAGE=1
MODE="audit"
DENY_ARG=""
REPORT_OUT=""
VULN_IDS_OUT=""

while [ $# -gt 0 ]; do
    case "$1" in
        --refs-root) AUDIT_ROOTS=("${2:-}"); CHECK_COVERAGE=0; shift 2 ;;
        --report-output) REPORT_OUT="${2:-}"; [ -n "${REPORT_OUT}" ] || { echo "エラー: --report-output には値が必要です" >&2; exit 2; }; shift 2 ;;
        --vuln-ids-output) VULN_IDS_OUT="${2:-}"; [ -n "${VULN_IDS_OUT}" ] || { echo "エラー: --vuln-ids-output には値が必要です" >&2; exit 2; }; shift 2 ;;
        --list-targets) MODE="list"; shift ;;
        --print-advisory-ignores) MODE="ignores"; DENY_ARG="${2:-}"; shift 2 ;;
        --check-audit-json) MODE="auditjson"; DENY_ARG="${2:-}"; shift 2 ;;
        *) echo "エラー: 未知の引数: $1" >&2; exit 2 ;;
    esac
done

check_command() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "エラー: $1 が見つかりません。導入してください: $2" >&2
        exit 2
    fi
}

# deny.toml の ignore ID を 1 行ずつ出す。reason 欠落・ID 形式違反・TOML 不正は exit 1。
print_advisory_ignores() {
    local deny_toml="$1"
    check_command python3 "python3 (3.11 以上)"
    if [ ! -f "${deny_toml}" ]; then
        echo "エラー: ${deny_toml} がありません" >&2
        return 1
    fi
    python3 -I - "${deny_toml}" <<'PY'
import re, sys
try:
    import tomllib
except ImportError:
    print("エラー: python3 3.11 以上が必要です（tomllib）", file=sys.stderr)
    sys.exit(1)
path = sys.argv[1]
try:
    with open(path, "rb") as f:
        data = tomllib.load(f)
except Exception as e:
    print(f"エラー: {path} を TOML として読めません: {e}", file=sys.stderr)
    sys.exit(1)
ignore = data.get("advisories", {}).get("ignore", [])
ok = True
ids = []
if not isinstance(ignore, list):
    print(f"エラー: {path} の advisories.ignore が配列ではありません", file=sys.stderr)
    sys.exit(1)
for i, ent in enumerate(ignore):
    if not isinstance(ent, dict):
        print(f"エラー: {path} の ignore[{i}] が reason 付きの表ではありません", file=sys.stderr)
        ok = False
        continue
    aid = ent.get("id")
    reason = ent.get("reason")
    if not isinstance(aid, str) or not re.fullmatch(r"RUSTSEC-[0-9]{4}-[0-9]{4}", aid):
        print(f"エラー: {path} の ignore[{i}] の id が RUSTSEC-YYYY-NNNN 形式ではありません", file=sys.stderr)
        ok = False
        continue
    if not isinstance(reason, str) or not reason.strip():
        print(f"エラー: {path} の {aid} に reason がありません（理由は必須）", file=sys.stderr)
        ok = False
        continue
    ids.append(aid)
if not ok:
    sys.exit(1)
for aid in ids:
    print(aid)
PY
}

# cargo audit --json の出力が検査結果として成立しているかを確認する（fail-closed）。
# advisory DB 取得失敗・lock 解析エラー等で空・不正な出力になった場合に「脆弱性なし」と
# 誤認しないよう、.vulnerabilities.count が数値で存在することを要求する。
audit_json_valid() {
    local f="$1"
    [ -s "${f}" ] && jq -e '(.vulnerabilities.count | type) == "number"' "${f}" >/dev/null 2>&1
}

# workspace の監査に使う deny.toml のパスを出す。専用の設定が無ければ、ignore を持たず禁止 crate の
# 一覧もあるルートの設定に倒す。
deny_config_for() {
    if [ -f "$1/deny.toml" ]; then printf '%s\n' "$1/deny.toml"; else printf '%s\n' "${REPO_ROOT}/deny.toml"; fi
}

# 標準入力の監査対象（1 行 1 パス）に含まれない Cargo.lock があれば stderr に出して 1 を返す。
# ルートは dep-audit.sh が監査する。.agents/ は配布スキルのサンプルで、ビルドも実行もしない。
check_lock_coverage() {
    local targets lock dir list violations=0
    targets="$(cat)"
    list="$(mktemp)"
    if ! git ls-files -z --cached --others --exclude-standard -- 'Cargo.lock' '*/Cargo.lock' > "${list}"; then
        echo "エラー: git ls-files に失敗し、Cargo.lock の監査漏れを確認できません" >&2
        rm -f "${list}"
        return 1
    fi
    while IFS= read -r -d '' lock; do
        case "${lock}" in Cargo.lock | .agents/*) continue ;; esac
        # 追跡中なのに実体が無い lock は、監査対象の発見側が欠落として扱う
        [ -e "${lock}" ] || continue
        # grep は改行を含むパターンを複数行として照合するため、そのパスは一致とみなさない
        case "${lock}" in
            *$'\n'*)
                echo "違反: 改行を含むパスの Cargo.lock があります: $(printf '%q' "${lock}")" >&2
                violations=1
                continue
                ;;
        esac
        dir="$(cd "$(dirname "${lock}")" && pwd -P)"
        if ! grep -qxF -- "${dir}" <<< "${targets}"; then
            echo "違反: ${lock} が依存監査の対象に入っていません（scripts/dep-audit-refs.sh の AUDIT_ROOTS に足してください）" >&2
            violations=1
        fi
    done < "${list}"
    rm -f "${list}"
    return "${violations}"
}

# <refs-root> 以下の workspace root を 1 行 1 パスで出す。違反は stderr に出して 1 を返す
# （そのときも、不備の無い workspace は出す）。
discover_workspaces() {
    local refs_root="$1"
    check_command cargo "cargo"
    check_command jq "jq"
    if [ ! -d "${refs_root}" ]; then
        echo "エラー: ${refs_root} がありません" >&2
        return 1
    fi
    local base violations=0 toml out root errf
    errf="$(mktemp)"
    base="$(cd "${refs_root}" && pwd -P)"
    local roots=()
    while IFS= read -r toml; do
        # stderr は別ファイルへ分離し、stdout を純粋な JSON に保つ（警告で jq が壊れないように）
        if ! out="$(cargo metadata --no-deps --offline --format-version 1 --manifest-path "${toml}" 2> "${errf}")"; then
            echo "違反: ${toml} を workspace として解決できません（members への登録漏れの疑い）: $(tail -n 1 "${errf}")" >&2
            violations=$((violations + 1))
            continue
        fi
        root="$(printf '%s' "${out}" | jq -r '.workspace_root')"
        case "${root}/" in
            "${base}"/*) ;;
            *)
                echo "違反: ${toml} の workspace root ${root} が ${refs_root} の外です" >&2
                violations=$((violations + 1))
                continue
                ;;
        esac
        roots+=("${root}")
    done < <(find "${base}" -mindepth 1 \( -name target -o -name '.*' \) -prune -o -name Cargo.toml -print | LC_ALL=C sort)

    rm -f "${errf}"
    local uniq=()
    if [ "${#roots[@]}" -gt 0 ]; then
        while IFS= read -r root; do uniq+=("${root}"); done < <(printf '%s\n' "${roots[@]}" | LC_ALL=C sort -u)
    fi
    if [ "${#uniq[@]}" -eq 0 ] && [ "${violations}" -eq 0 ]; then
        echo "違反: ${refs_root} に監査対象の workspace が見つかりません" >&2
        violations=1
    fi
    for root in ${uniq[@]+"${uniq[@]}"}; do
        if [ -f "${root}/Cargo.lock" ]; then
            printf '%s\n' "${root}"
        else
            echo "違反: ${root} に Cargo.lock がありません" >&2
            violations=$((violations + 1))
        fi
    done
    local lock dir known
    while IFS= read -r lock; do
        dir="$(dirname "${lock}")"
        known=0
        for root in ${uniq[@]+"${uniq[@]}"}; do [ "${root}" = "${dir}" ] && known=1; done
        if [ "${known}" -eq 0 ]; then
            echo "違反: ${lock} は発見した workspace root 以外にあります（未登録の workspace の疑い）" >&2
            violations=$((violations + 1))
        fi
    done < <(find "${base}" -mindepth 1 \( -name target -o -name '.*' \) -prune -o -name Cargo.lock -print | LC_ALL=C sort)

    [ "${violations}" -eq 0 ]
}

# 全 root の監査対象を出す。発見の不備か、監査対象に入らない Cargo.lock があれば 1 を返す。
list_targets() {
    local refs_root found="" out rc=0
    for refs_root in "${AUDIT_ROOTS[@]}"; do
        out="$(discover_workspaces "${refs_root}")" || rc=1
        if [ -n "${out}" ]; then found="${found}${out}"$'\n'; fi
    done
    printf '%s' "${found}" || rc=1
    if [ "${CHECK_COVERAGE}" -eq 1 ]; then
        check_lock_coverage <<< "${found}" || rc=1
    fi
    return "${rc}"
}

case "${MODE}" in
    ignores)
        print_advisory_ignores "${DENY_ARG}" || exit 1
        exit 0
        ;;
    list)
        list_targets || exit 1
        exit 0
        ;;
    auditjson)
        check_command jq "jq"
        audit_json_valid "${DENY_ARG}" || exit 1
        exit 0
        ;;
esac

check_command cargo-deny "cargo install --locked cargo-deny@0.19.8"
check_command cargo-audit "cargo install --locked cargo-audit@0.22.2"
check_command jq "OS のパッケージマネージャで jq を導入してください"

WORKDIR="$(mktemp -d)"
trap 'rm -rf "${WORKDIR}"' EXIT

report_all="${WORKDIR}/report-all.md"
ids_all="${WORKDIR}/ids-all.txt"
: > "${report_all}"
: > "${ids_all}"
targets_file="${WORKDIR}/targets.txt"

status=0
# 1 つの workspace の不備で他の検知とレポートを失わないよう、失敗を記録して続ける
list_targets > "${targets_file}" || status=1

n=0
while IFS= read -r root; do
    n=$((n + 1))
    label="${root#"${REPO_ROOT}"/}"
    deny_config="$(deny_config_for "${root}")"
    echo "==> [${label}] cargo metadata --locked（lock の鮮度確認）"
    if ! cargo metadata --locked --all-features --format-version 1 --manifest-path "${root}/Cargo.toml" > "${WORKDIR}/metadata-${n}.json"; then
        echo "エラー: [${label}] Cargo.lock を読めないか、Cargo.toml と一致しません。lock を確認・更新してコミットしてください" >&2
        status=1
        continue
    fi

    echo "==> [${label}] cargo deny check"
    cargo deny check -c "${deny_config}" --metadata-path "${WORKDIR}/metadata-${n}.json" || status=1

    echo "==> [${label}] cargo audit（ignore は deny.toml が正本）"
    ignores=""
    if [ "${deny_config}" = "${root}/deny.toml" ] && ! ignores="$(print_advisory_ignores "${deny_config}")"; then
        status=1
        continue
    fi
    audit_args=(--json --file "${root}/Cargo.lock")
    while IFS= read -r id; do
        [ -n "${id}" ] && audit_args+=(--ignore "${id}")
    done <<< "${ignores}"
    # cargo audit の終了コードは判定に使わず、JSON を audit-triage.sh に渡して判定する
    # 出力が空・.vulnerabilities 欠落（DB 取得失敗・audit.toml の拒否等）は「脆弱性なし」と誤認させず失敗にする
    run_cargo_audit "${audit_args[@]}" > "${WORKDIR}/audit-${n}.json" 2> "${WORKDIR}/audit-${n}.err" || true
    if ! audit_json_valid "${WORKDIR}/audit-${n}.json"; then
        echo "エラー: [${label}] cargo audit が有効な JSON 結果を出力しませんでした（advisory DB 取得失敗・audit.toml の拒否等）。検査を完了できないため失敗とします" >&2
        cat "${WORKDIR}/audit-${n}.err" >&2 || true
        status=1
        continue
    fi
    bash "${SCRIPT_DIR}/audit-triage.sh" --input "${WORKDIR}/audit-${n}.json" \
        --output "${WORKDIR}/report-${n}.md" --vuln-ids-output "${WORKDIR}/ids-${n}.txt" || status=1
    {
        echo "## ${label}"
        echo
        echo "対象: \`${label}/Cargo.lock\`。下の \`cargo update\` には \`--manifest-path ${label}/Cargo.toml\` を付ける。"
        if [ "${deny_config}" = "${root}/deny.toml" ]; then
            echo "下の \`deny.toml\` は \`${label}/deny.toml\` を指す（ルートの \`deny.toml\` に足しても、この監査には効かない）。"
        else
            echo "この workspace は専用の設定を持たず、ルートの \`deny.toml\` で監査した。受容するときはルートに足さず、ルートの \`deny.toml\` を複製した \`${label}/deny.toml\` に書く。"
        fi
        if [ "${label}" = "crates/http/fuzz" ]; then
            echo "更新と再確認の手順は \`docs/design/fuzzing.md\` の「Cargo.lock の扱い」に従う。"
        fi
        echo
        cat "${WORKDIR}/report-${n}.md" 2>/dev/null || true
    } >> "${report_all}"
    cat "${WORKDIR}/ids-${n}.txt" >> "${ids_all}" 2>/dev/null || true
done < "${targets_file}"

# 自動 Issue 起票用の集約出力（失敗時も書く。ids が空なら起票側がスキップする）
if [ -n "${REPORT_OUT}" ]; then cp "${report_all}" "${REPORT_OUT}"; fi
if [ -n "${VULN_IDS_OUT}" ]; then LC_ALL=C sort -u "${ids_all}" | sed '/^$/d' > "${VULN_IDS_OUT}"; fi

if [ "${status}" -ne 0 ]; then
    echo "==> dep-audit-refs.sh: 独立 workspace（${AUDIT_ROOTS[*]}）の監査が失敗しました" >&2
    exit 1
fi
echo "==> dep-audit-refs.sh: ${n} 件の workspace で cargo deny / cargo audit が正常終了しました"

#!/usr/bin/env bash
# publish-audit.sh: 計測の成果物を公開してよいかを調べる監査（イシュー #1142。手動実行専用）。
# - 使い方: publish-audit.sh --tracked | --dir <絶対パス> [--extra-pattern-file <file>]
#   --tracked: `git ls-files benches/` の全件。--dir: 生データの run ディレクトリ（symlink を含むと拒否）
# - 検出区分: secret / internal-ip / internal-host / home-path / email / mac-addr / pci-addr /
#   run-id（benches/infra の形式）/ billing-account / gcp-resource（projects/<id>）
# - GCP プロジェクト ID・自分のユーザー名・ホスト名・self-hosted runner の名前など形式で拾えない値は、
#   リポジトリ外のファイルに 1 行 1 個で書き --extra-pattern-file で渡す（ファイルはコミットしない）。
#   runner などの命名規則もリポジトリに置かないため、ここには持たない
# - 出力は `path:line:区分` のみ。一致した値は出さない（報告に秘密を再掲しない）
# - 既知の誤検知は benches/publish-audit-allowlist.tsv（パス・区分・理由。理由が空なら拒否）で個別に除外する
# - *.gz は展開して走査する。gzip の形式（先頭 1f 8b）なのに展開できないものと、読めないファイルは
#   `path:0:unreadable` で失敗。gzip の形式でない .gz は平文として走査する
# - ファイルの列挙（git ls-files・find）が一部でも失敗したら 2 で終わる（未走査をヒットなしにしない）
# - --tracked で追跡ファイルが symlink・欠落・通常ファイル以外なら `path:0:symlink` / `path:0:missing` で失敗
# - 環境変数 PUBLISH_AUDIT_ALLOWLIST で許可リストを差し替えられる（セルフテスト用）。差し替えたときは
#   標準エラーに出す。公開判断の監査では使わず、使った場合は監査記録に書く
# - 許可リストの粒度はパス×区分。許可済みファイルに後から同区分の値が入っても検出されない
# - 終了コード: 0 ヒットなし / 1 ヒットあり / 2 使い方・前提の誤り
# shellcheck disable=SC2034 # PAT_<区分> は間接参照で使う
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ALLOWLIST="${PUBLISH_AUDIT_ALLOWLIST:-${ROOT}/benches/publish-audit-allowlist.tsv}"
[ -z "${PUBLISH_AUDIT_ALLOWLIST:-}" ] || echo "注意: 許可リストを PUBLISH_AUDIT_ALLOWLIST で差し替えている" >&2
# shellcheck disable=SC1091
source "${ROOT}/benches/lib/safe-out.sh"

usage() {
    echo "使い方: $0 --tracked | --dir <絶対パス> [--extra-pattern-file <file>]" >&2
    exit 2
}

MODE="" DIR="" EXTRA=""
while [ $# -gt 0 ]; do
    case "$1" in
        --tracked) MODE=tracked; shift ;;
        --dir) [ $# -ge 2 ] || usage; MODE=dir; DIR="$2"; shift 2 ;;
        --extra-pattern-file) [ $# -ge 2 ] || usage; EXTRA="$2"; shift 2 ;;
        *) usage ;;
    esac
done
[ -n "${MODE}" ] || usage

# 区分 -> ERE。検出パターン自体が自分に一致しないよう、鍵系は断片をつなぐ
P_PRIV='-----BEGIN [A-Z ]*PRIV''ATE KEY-----'
CATS=(secret internal-ip internal-host home-path mac-addr pci-addr run-id billing-account gcp-resource)
PAT_secret="${P_PRIV}|\"private""_key\"|gh[ps]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|ya29\\.[A-Za-z0-9_-]{20,}|xox[bp]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{35}"
OCT='[0-9]{1,3}'
PAT_internal_ip="(^|[^0-9.])(10(\\.${OCT}){3}|192\\.168(\\.${OCT}){2}|172\\.(1[6-9]|2[0-9]|3[01])(\\.${OCT}){2}|100\\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])(\\.${OCT}){2}|169\\.254(\\.${OCT}){2})([^0-9]|$)|(^|[^0-9A-Za-z:])([Ff][Ee]80:|[Ff][Dd][0-9A-Fa-f]{2}:[0-9A-Fa-f]{0,4}:)"
PAT_internal_host='[A-Za-z0-9-]\.(internal|local|lan|home\.arpa)([^A-Za-z0-9_-]|$)|fandhe-bench-[a-z0-9-]+-(server|client)'
# ダッシュ区切り（-Users-<name>-）はツールがパスを 1 語に潰した形
PAT_home_path='/(home|Users)/[A-Za-z0-9._-]+|-(home|Users)-[A-Za-z0-9._]+-'
PAT_mac_addr='([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}'
PAT_pci_addr='(^|[^0-9A-Fa-f:])[0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]([^0-9]|$)'
PAT_run_id='(^|[^0-9A-Za-z])r20[0-9]{6}-[0-9]{6}-[0-9a-f]{4}([^0-9a-f]|$)'
PAT_billing_account='(^|[^0-9A-Fa-f-])[0-9A-F]{6}-[0-9A-F]{6}-[0-9A-F]{6}([^0-9A-Fa-f-]|$)'
PAT_gcp_resource='projects/[a-z][a-z0-9-]{4,28}[a-z0-9]'
PAT_email='[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}'

# allowlist: path<TAB>区分<TAB>理由。理由が空・列不足は拒否（黙った除外をしない）
declare -a AL_KEYS=()
if [ -f "${ALLOWLIST}" ]; then
    n=0
    while IFS=$'\t' read -r a_path a_cat a_reason || [ -n "${a_path}${a_cat}" ]; do
        n=$((n + 1))
        case "${a_path}" in "" | "#"*) continue ;; esac
        if [ -z "${a_cat}" ] || [ -z "${a_reason// /}" ]; then
            echo "許可リスト ${n} 行目: 区分または理由が空" >&2
            exit 2
        fi
        AL_KEYS+=("${a_path}"$'\t'"${a_cat}")
    done <"${ALLOWLIST}"
fi
allowed() {
    local k="$1"$'\t'"$2" e
    for e in ${AL_KEYS[@]+"${AL_KEYS[@]}"}; do [ "${e}" = "${k}" ] && return 0; done
    return 1
}

EXTRA_PAT=""
if [ -n "${EXTRA}" ]; then
    [ -f "${EXTRA}" ] || { echo "--extra-pattern-file が無い: ${EXTRA}" >&2; exit 2; }
    # 各行は固定文字列として扱い（メールの + や . を正規表現にしない）、大文字小文字を区別せず照合する。
    # 空行・# 行を除く（空の選択肢 a|| は grep を失敗させ extra 区分が黙って飛ぶため）
    EXTRA_PAT="$(grep -vE '^[[:space:]]*($|#)' "${EXTRA}" | sed 's/[][\\.*^$+?(){}|]/\\&/g' | paste -sd'|' -)"
    [ -n "${EXTRA_PAT}" ] || { echo "--extra-pattern-file に有効なパターンが無い" >&2; exit 2; }
    printf '' | grep -E -- "${EXTRA_PAT}" >/dev/null 2>&1
    [ $? -le 1 ] || { echo "--extra-pattern-file のパターンが grep -E で不正" >&2; exit 2; }
fi

HITS=0
# is_gzip <実パス>: 先頭 2 バイトが gzip のマジック（1f 8b）なら 0
is_gzip() {
    [ "$(LC_ALL=C od -An -N2 -tx1 -- "$1" 2>/dev/null | tr -d ' \n')" = 1f8b ]
}
# stream <実パス>: *.gz は展開して出す。展開・読み出しに失敗したら非 0
stream() {
    case "$1" in
        # gzip の形式なら展開の失敗を失敗として返す（破損を平文扱いにして素通りさせない）。
        # gzip の形式でない .gz は平文として走査する
        *.gz) if is_gzip "$1"; then gzip -dc -- "$1" 2>/dev/null; else cat -- "$1" 2>/dev/null; fi ;;
        *) cat -- "$1" 2>/dev/null ;;
    esac
}
# scan_file <実パス> <表示パス>
scan_file() {
    local real="$1" shown="$2" cat pat line icase
    # 読めない・展開できないファイルはヒットなし扱いにせず unreadable として失敗にする
    if ! stream "${real}" >/dev/null; then
        echo "${shown}:0:unreadable"; HITS=$((HITS + 1)); return
    fi
    for cat in "${CATS[@]}" email extra; do
        case "${cat}" in
            email) pat="${PAT_email}" ;;
            extra) pat="${EXTRA_PAT}"; [ -n "${pat}" ] || continue ;;
            *) local v="PAT_${cat//-/_}"; pat="${!v}" ;;
        esac
        icase=""; [ "${cat}" = extra ] && icase=i
        allowed "${shown}" "${cat}" && continue
        if [ "${cat}" = email ]; then
            # noreply と git の ssh URL は個人情報ではない
            while IFS= read -r line; do
                echo "${shown}:${line}:${cat}"; HITS=$((HITS + 1))
            done < <(stream "${real}" | grep -naoE -- "${pat}" | grep -vE ':(noreply@|git@github\.com)' | cut -d: -f1 | sort -un)
        else
            while IFS= read -r line; do
                echo "${shown}:${line}:${cat}"; HITS=$((HITS + 1))
            done < <(stream "${real}" | grep -na${icase}E -- "${pat}" | cut -d: -f1 | sort -un)
        fi
    done
}

LIST="$(mktemp)" || exit 2
trap 'rm -f "${LIST}"' EXIT
if [ "${MODE}" = tracked ]; then
    cd "${ROOT}" || exit 2
    # 列挙を先に済ませて終了状態を確かめる（プロセス置換では失敗が失われるため）
    git ls-files -z benches/ >"${LIST}" || { echo "git ls-files に失敗した" >&2; exit 2; }
    while IFS= read -r -d '' f; do
        # 追跡されているのに走査できないもの（symlink・欠落・通常ファイル以外。sparse checkout 等）は
        # 黙って飛ばさず失敗にする
        if [ -L "${f}" ]; then
            echo "${f}:0:symlink"; HITS=$((HITS + 1))
        elif [ ! -f "${f}" ]; then
            echo "${f}:0:missing"; HITS=$((HITS + 1))
        else
            scan_file "${f}" "${f}"
        fi
    done <"${LIST}"
else
    # 末尾スラッシュを落とす（表示パスを相対に保ち、許可リストと照合できるようにする）
    while [ "${DIR}" != / ] && [ "${DIR%/}" != "${DIR}" ]; do DIR="${DIR%/}"; done
    safe_out_path "${DIR}" "--dir" || exit 2
    [ -d "${DIR}" ] || { echo "--dir がディレクトリでない" >&2; exit 2; }
    safe_out_tree "${DIR}" "--dir" || exit 2
    # 読めないサブディレクトリがあると find は非 0 を返す。その場合は未走査があるので失敗にする
    find "${DIR}" -type f -print0 >"${LIST}" || { echo "--dir の列挙に失敗した（読めないディレクトリがある）" >&2; exit 2; }
    while IFS= read -r -d '' f; do
        scan_file "${f}" "${f#"${DIR}"/}"
    done < <(sort -z "${LIST}")
fi

if [ "${HITS}" -gt 0 ]; then
    echo "監査: ${HITS} 件のヒット（値は出力しない）" >&2
    exit 1
fi
echo "監査: ヒットなし" >&2
exit 0

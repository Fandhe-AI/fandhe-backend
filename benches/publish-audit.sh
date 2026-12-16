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
# - gzip は拡張子によらず先頭のマジック（1f 8b）で判定して展開し走査する。展開できない gzip・読めない
#   ファイル・展開に対応しない圧縮形式（bzip2・xz・zstd・zip のマジック）は `path:0:unreadable` で失敗。
#   gzip でないものは拡張子が .gz でも平文として走査する
# - internal-ip・internal-host・pci-addr・run-id・billing-account は大文字小文字を区別せず照合する
#   （--extra-pattern-file と同じ）。secret・gcp-resource・home-path は区別する（形式・誤検知の都合）
# - ファイルの列挙（git ls-files・find）が一部でも失敗、または 0 件なら 2 で終わる（未走査をヒットなしにしない）
# - 走査の各段（展開・grep・除外・整列・読み出し）は一時ファイル経由で終了状態を確かめる。grep の
#   一致なし（1）は正常、実行エラー（2 以上）と後続段の失敗は `path:0:unreadable` で失敗にする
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
# 走査の中間結果は一時ファイルに置き、段ごとに終了状態を確かめる（パイプ・プロセス置換では
# 途中の失敗が親へ伝わらず、未走査を「ヒットなし」にしてしまうため）
WORK="$(mktemp -d)" || { echo "一時ディレクトリを作れない" >&2; exit 2; }
trap 'rm -rf "${WORK}"' EXIT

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
    [ -r "${ALLOWLIST}" ] || { echo "許可リストを読めない" >&2; exit 2; }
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
    # 段ごとに終了状態を確かめる（grep -v は有効行が 0 件だと 1。2 以上は実行エラー）
    grep -vE '^[[:space:]]*($|#)' "${EXTRA}" >"${WORK}/x1"
    [ $? -le 1 ] || { echo "--extra-pattern-file を読めない" >&2; exit 2; }
    sed 's/[][\\.*^$+?(){}|]/\\&/g' "${WORK}/x1" >"${WORK}/x2" || { echo "--extra-pattern-file の加工に失敗" >&2; exit 2; }
    paste -sd'|' "${WORK}/x2" >"${WORK}/x3" || { echo "--extra-pattern-file の結合に失敗" >&2; exit 2; }
    EXTRA_PAT="$(cat "${WORK}/x3")" || { echo "--extra-pattern-file の読み出しに失敗" >&2; exit 2; }
    [ -n "${EXTRA_PAT}" ] || { echo "--extra-pattern-file に有効なパターンが無い" >&2; exit 2; }
    printf '' | grep -E -- "${EXTRA_PAT}" >/dev/null 2>&1
    [ $? -le 1 ] || { echo "--extra-pattern-file のパターンが grep -E で不正" >&2; exit 2; }
fi

HITS=0
# file_kind <実パス>: 先頭 10 バイトのマジックで種別を KIND へ入れる（拡張子は見ない）。
#   gzip / unsupported（bzip2・xz・zstd・zip。展開しないので走査できない）/ plain。読めなければ非 0
KIND=plain
file_kind() {
    local m
    m="$(LC_ALL=C od -An -N10 -tx1 -- "$1" 2>/dev/null)" || return 1
    m="${m//[[:space:]]/}"
    case "${m}" in
        1f8b*) KIND=gzip ;;
        fd377a585a00* | 28b52ffd* | 504b0304* | 504b0506* | 504b0708* | 425a683[1-9]314159265359*) KIND=unsupported ;;
        *) KIND=plain ;;
    esac
}
# stream <実パス>: gzip は拡張子によらず展開して出す。展開・読み出しに失敗したら、または展開できない
# 圧縮形式なら非 0。gzip の形式でない .gz は平文として走査する
stream() {
    file_kind "$1" || return 1
    case "${KIND}" in
        # 破損した gzip を平文扱いにして素通りさせない（展開の失敗は失敗として返す）
        gzip) gzip -dc -- "$1" 2>/dev/null ;;
        unsupported) return 1 ;;
        *) cat -- "$1" 2>/dev/null ;;
    esac
}
# match_lines <入力ファイル> <grep のオプション> <パターン> <email なら 1>: 一致した行番号を重複なしで
# ${WORK}/lines へ書く。一致なし（grep の 1）は成功で空、実行エラー（2 以上）と後続段の失敗は 1 を返す
match_lines() {
    local in="$1" opts="$2" pat="$3" is_email="$4" rc
    grep "${opts}" -- "${pat}" "${in}" >"${WORK}/g1" 2>/dev/null
    rc=$?
    [ "${rc}" -le 1 ] || return 1
    if [ "${is_email}" = 1 ]; then
        # noreply と git の ssh URL は個人情報ではない（grep -o の出力は 行番号:一致文字列）
        grep -vE ':(noreply@|git@github\.com)' "${WORK}/g1" >"${WORK}/g2" 2>/dev/null
        rc=$?
        [ "${rc}" -le 1 ] || return 1
        mv -f "${WORK}/g2" "${WORK}/g1" || return 1
    fi
    cut -d: -f1 "${WORK}/g1" >"${WORK}/g3" || return 1
    sort -un "${WORK}/g3" >"${WORK}/lines" || return 1
}
# scan_file <実パス> <表示パス>。走査のどの段が失敗しても unreadable として失敗にする（常に 0 を返す）
scan_file() {
    local real="$1" shown="$2" cat pat line opts is_email v
    # 読めない・展開できないファイルはヒットなし扱いにせず unreadable として失敗にする。
    # 展開結果は 1 度だけ作り、全区分で使い回す
    if ! stream "${real}" >"${WORK}/s"; then
        echo "${shown}:0:unreadable"; HITS=$((HITS + 1)); return 0
    fi
    for cat in "${CATS[@]}" email extra; do
        is_email=0
        case "${cat}" in
            email) pat="${PAT_email}"; is_email=1 ;;
            extra) pat="${EXTRA_PAT}"; [ -n "${pat}" ] || continue ;;
            *) v="PAT_${cat//-/_}"; pat="${!v}" ;;
        esac
        allowed "${shown}" "${cat}" && continue
        opts=-naE
        [ "${is_email}" = 1 ] && opts=-naoE
        # 大文字小文字を区別しない区分（DNS 名・16 進表記は大文字でも同じものを指す）。鍵・トークン系（secret）と
        # GCP の ID（gcp-resource）は小文字限定の形式、home-path は API パス（/users/42 等）の誤検知を避けるため区別する
        case "${cat}" in
            extra | internal-ip | internal-host | pci-addr | run-id | billing-account) opts=-naiE ;;
        esac
        if ! match_lines "${WORK}/s" "${opts}" "${pat}" "${is_email}"; then
            echo "${shown}:0:unreadable"; HITS=$((HITS + 1)); return 0
        fi
        # 行番号の読み出しに失敗したら（リダイレクトの失敗を含む）未走査として失敗にする
        if ! while IFS= read -r line; do
            echo "${shown}:${line}:${cat}"; HITS=$((HITS + 1))
        done <"${WORK}/lines"; then
            echo "${shown}:0:unreadable"; HITS=$((HITS + 1)); return 0
        fi
    done
    return 0
}

LIST="${WORK}/list"
if [ "${MODE}" = tracked ]; then
    cd "${ROOT}" || exit 2
    # 列挙を先に済ませて終了状態を確かめる（プロセス置換では失敗が失われるため）
    git ls-files -z benches/ >"${LIST}" || { echo "git ls-files に失敗した" >&2; exit 2; }
    [ -s "${LIST}" ] || { echo "走査対象が 0 件（追跡ファイルの列挙が空）" >&2; exit 2; }
    # 読み出しのリダイレクトが失敗すると while は非 0 になる（本体は常に 0）。未走査を通さない
    if ! while IFS= read -r -d '' f; do
        # 追跡されているのに走査できないもの（symlink・欠落・通常ファイル以外。sparse checkout 等）は
        # 黙って飛ばさず失敗にする
        if [ -L "${f}" ]; then
            echo "${f}:0:symlink"; HITS=$((HITS + 1))
        elif [ ! -f "${f}" ]; then
            echo "${f}:0:missing"; HITS=$((HITS + 1))
        else
            scan_file "${f}" "${f}"
        fi
    done <"${LIST}"; then
        echo "走査対象の一覧を読めない" >&2; exit 2
    fi
else
    # 末尾スラッシュを落とす（表示パスを相対に保ち、許可リストと照合できるようにする）
    while [ "${DIR}" != / ] && [ "${DIR%/}" != "${DIR}" ]; do DIR="${DIR%/}"; done
    safe_out_path "${DIR}" "--dir" || exit 2
    [ -d "${DIR}" ] || { echo "--dir がディレクトリでない" >&2; exit 2; }
    safe_out_tree "${DIR}" "--dir" || exit 2
    # 読めないサブディレクトリがあると find は非 0 を返す。その場合は未走査があるので失敗にする
    find "${DIR}" -type f -print0 >"${LIST}" || { echo "--dir の列挙に失敗した（読めないディレクトリがある）" >&2; exit 2; }
    [ -s "${LIST}" ] || { echo "走査対象が 0 件（--dir にファイルが無い）" >&2; exit 2; }
    # 並べ替えもプロセス置換にせず結果を確かめる
    sort -z "${LIST}" >"${WORK}/sorted" || { echo "--dir の一覧の並べ替えに失敗した" >&2; exit 2; }
    if ! while IFS= read -r -d '' f; do
        scan_file "${f}" "${f#"${DIR}"/}"
    done <"${WORK}/sorted"; then
        echo "走査対象の一覧を読めない" >&2; exit 2
    fi
fi

if [ "${HITS}" -gt 0 ]; then
    echo "監査: ${HITS} 件のヒット（値は出力しない）" >&2
    exit 1
fi
echo "監査: ヒットなし" >&2
exit 0

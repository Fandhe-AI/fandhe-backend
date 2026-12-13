#!/usr/bin/env bash
# s3-carry.sh: S3 の run-dir を次の VM へ持ち越す（梱包・照合・展開）。VM 上でも手元でも動く。
# - サブコマンド:
#   pack   --run-dir D --out-dir O          D を O/s3-run-<N>.tar と O/s3-run-<N>.manifest（記録）にする。N は meta.runs の最後の実行番号。
#                                           O に同じ梱包が既にあり現在の D と一致すれば、作り直さず要約だけ出す（回収の再試行用）。一致しなければ失敗
#                                           標準出力に要約 JSON（run / files / m13 / m5 / tar_sha256）を 1 行出す
#   verify --tar T --manifest M [--expect-tar-sha256 H]
#                                           T が記録 M と一致するか（tar の sha256・種別・一覧・件数）。展開しない
#   unpack --tar T --manifest M --run-dir D [--expect-tar-sha256 H]
#                                           verify の後に D（無いか空）へ展開し、全ファイルの sha256 を記録と照合する。
#                                           run-dir/bin は manifest.json の sha256 とも照合する。1 つでも不一致・欠落なら D を空に戻して非 0
# - 照合の基準は run-dir の外の記録（M と、あれば --expect-tar-sha256）。run-dir 内の manifest.json だけを基準にすると、
#   bin と manifest.json を揃えて差し替えられても検知できない
# - 記録の形式: 先頭に key=value の見出し（s3-carry/v1・run・files・m13・m5・tar_sha256）、`---` の後に `<sha256>  <相対パス>` を 1 行ずつ
# - 終了コード: 0 成功 / 1 検査失敗（欠落・不一致・余分・symlink 等） / 2 使い方・前提の誤り
# - 環境変数: S3_PY（テスト用。s3_measure.py の場所）
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BENCH_DIR="$(cd "${HERE}/../../.." && pwd)"
PY="${S3_PY:-${BENCH_DIR}/lib/s3_measure.py}"
# shellcheck source-path=SCRIPTDIR source=../../../lib/safe-out.sh
source "${BENCH_DIR}/lib/safe-out.sh"

die() { echo "s3-carry.sh: $1" >&2; exit "${2:-1}"; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }

CMD="${1:-}"
[ "$#" -gt 0 ] && shift
RUN_DIR="" OUT_DIR="" TAR="" MANI="" EXPECT=""
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] || die "$1 には値が必要" 2
    case "$1" in
        --run-dir) RUN_DIR="$2" ;;
        --out-dir) OUT_DIR="$2" ;;
        --tar) TAR="$2" ;;
        --manifest) MANI="$2" ;;
        --expect-tar-sha256) EXPECT="$2" ;;
        *) die "不明な引数 $1" 2 ;;
    esac
    shift 2
done
case "${CMD}" in
    -h | --help | help) usage; exit 0 ;;
    pack | verify | unpack) ;;
    *) usage >&2; exit 2 ;;
esac
[ -z "${EXPECT}" ] || [[ "${EXPECT}" =~ ^[0-9a-f]{64}$ ]] || die "--expect-tar-sha256 は 64 桁の 16 進" 2

abs_checked() { # <変数名> <名前>: 相対なら絶対化し、.. と symlink を拒否する
    local v
    v="$(safe_out_abs "${!1}" 2>/dev/null)" || die "$2 が不正（空または .. を含む）" 2
    safe_out_path "${v}" "$2" || die "$2 の経路に symlink がある" 2
    printf -v "$1" '%s' "${v}"
}

# バイナリの sha256 を run-dir 内の manifest.json と照合する（欠落・不一致は失敗）。
check_bins() { # <run-dir>
    local d="$1" arms arm b want
    [ -f "${d}/manifest.json" ] || return 1
    arms="$(jq -r '.arm_order | join(" ")' "${d}/manifest.json")" || return 1
    [ -n "${arms}" ] || return 1
    for arm in ${arms}; do
        for b in core-bench reject-server; do
            want="$(jq -r --arg a "${arm}" --arg k "${b//-/_}_sha256" '.arms[$a][$k] // empty' "${d}/manifest.json")"
            if [ -z "${want}" ] || [ ! -f "${d}/bin/${arm}/${b}" ] || [ "$(sha_of "${d}/bin/${arm}/${b}")" != "${want}" ]; then
                echo "bin/${arm}/${b} が無いか、manifest.json の sha256 と一致しない" >&2
                return 1
            fi
        done
    done
    want="$(jq -r '.reject_load_sha256 // empty' "${d}/manifest.json")"
    if [ -z "${want}" ] || [ ! -f "${d}/bin/reject-load" ] || [ "$(sha_of "${d}/bin/reject-load")" != "${want}" ]; then
        echo "bin/reject-load が無いか、manifest.json の sha256 と一致しない" >&2
        return 1
    fi
}

# 記録の見出し値を取り出す。
mani_get() { awk -F= -v k="$2" '$0 == "---" { exit } $1 == k { print substr($0, length(k) + 2); exit }' "$1"; }

# 記録から「sha256  パス」の本体行を出す。
mani_body() { awk 'f { print } $0 == "---" { f = 1 }' "$1"; }

safe_rel() { [[ "$1" =~ ^[A-Za-z0-9._][A-Za-z0-9._/-]*$ ]] && [[ "$1" != *..* ]] && [[ "$1" != */ ]]; }

# tar と記録の照合（展開しない）。
do_verify() { # <tar> <manifest> <expect>
    local t="$1" m="$2" want="$3" n files tsha line kind
    [ -f "${t}" ] && [ ! -L "${t}" ] || die "tar が無い（または symlink）: ${t##*/}"
    [ -f "${m}" ] && [ ! -L "${m}" ] || die "記録が無い（または symlink）: ${m##*/}"
    [ "$(sed -n 1p "${m}")" = "s3-carry/v1" ] || die "記録の形式が s3-carry/v1 でない"
    files="$(mani_get "${m}" files)"; tsha="$(mani_get "${m}" tar_sha256)"
    [[ "${files}" =~ ^[0-9]+$ ]] && [[ "${tsha}" =~ ^[0-9a-f]{64}$ ]] || die "記録の見出し（files / tar_sha256）が不正"
    [ "$(sha_of "${t}")" = "${tsha}" ] || die "tar の sha256 が記録と一致しない（持ち越し中の破損・差し替え）"
    [ -z "${want}" ] || [ "${want}" = "${tsha}" ] || die "記録の tar_sha256 が、別経路で受け取った値と一致しない"
    # 種別: 通常ファイルだけ（ディレクトリ・symlink・ハードリンク・デバイスを拒否）。
    while IFS= read -r line; do
        kind="${line:0:1}"
        [ "${kind}" = "-" ] || die "tar に通常ファイル以外の要素がある（種別 ${kind}）"
    done < <(tar -tvf "${t}")
    # 名前: 安全な相対パスだけ。一覧が記録と過不足なく一致すること。
    tar -tf "${t}" | LC_ALL=C sort >"${TMP}/tar.names"
    while IFS= read -r line; do safe_rel "${line}" || die "tar に不正なパスがある: ${line}"; done <"${TMP}/tar.names"
    mani_body "${m}" | awk '{ sub(/^[0-9a-f]+  /, ""); print }' | LC_ALL=C sort >"${TMP}/mani.names"
    n="$(grep -c . "${TMP}/mani.names" || true)"
    [ "${n}" = "${files}" ] || die "記録の件数（見出し ${files}、本体 ${n}）が一致しない"
    [ -z "$(LC_ALL=C sort "${TMP}/mani.names" | uniq -d)" ] || die "記録に重複したパスがある"
    if ! diff -q "${TMP}/tar.names" "${TMP}/mani.names" >/dev/null; then
        die "tar の一覧が記録と一致しない（余分: $(comm -23 "${TMP}/tar.names" "${TMP}/mani.names" | head -3 | tr '\n' ' ')欠落: $(comm -13 "${TMP}/tar.names" "${TMP}/mani.names" | head -3 | tr '\n' ' ')）"
    fi
}

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

case "${CMD}" in
    pack)
        [ -n "${RUN_DIR}" ] && [ -n "${OUT_DIR}" ] || die "--run-dir と --out-dir が必要" 2
        command -v jq >/dev/null 2>&1 || die "jq が必要" 2
        abs_checked RUN_DIR "--run-dir"; abs_checked OUT_DIR "--out-dir"
        [ -d "${RUN_DIR}" ] || die "run-dir が無い" 2
        for f in meta.json manifest.json schedule.json sessions.jsonl m5.jsonl; do [ -f "${RUN_DIR}/${f}" ] || die "run-dir に ${f} が無い（梱包しない）"; done
        [ ! -e "${RUN_DIR}/meta.json.tmp" ] && [ ! -e "${RUN_DIR}/meta.merged.json" ] || die "run-dir に書きかけのファイルがある（計測中の可能性。梱包しない）"
        safe_out_tree "${RUN_DIR}" "run-dir" || die "run-dir 配下に symlink がある"
        check_bins "${RUN_DIR}" || die "bin の照合に失敗（梱包しない）"
        python3 -E "${PY}" check-runs --meta "${RUN_DIR}/meta.json" --sessions "${RUN_DIR}/sessions.jsonl" --m5 "${RUN_DIR}/m5.jsonl" \
            --schedule "${RUN_DIR}/schedule.json" || die "実行番号の検査に失敗（梱包しない）"
        run_no="$(jq -r '.runs[-1].run' "${RUN_DIR}/meta.json")"
        [[ "${run_no}" =~ ^[0-9]+$ ]] || die "meta.runs が無い（実行番号に対応する前の形式）"
        (cd "${RUN_DIR}" && find . -type f | sed 's|^\./||' | LC_ALL=C sort) >"${TMP}/files"
        while IFS= read -r f; do safe_rel "${f}" || die "梱包できないパス（使える文字は英数字・._/-）: ${f}"; done <"${TMP}/files"
        safe_mkdir "${OUT_DIR}" "--out-dir" || die "出力先の作成・検査に失敗"
        tarf="${OUT_DIR}/s3-run-${run_no}.tar"; mani="${OUT_DIR}/s3-run-${run_no}.manifest"
        n_files="$(grep -c . "${TMP}/files")"
        m13="$(grep -c . "${RUN_DIR}/sessions.jsonl" || true)"; m5n="$(grep -c . "${RUN_DIR}/m5.jsonl" || true)"
        while IFS= read -r f; do printf '%s  %s\n' "$(sha_of "${RUN_DIR}/${f}")" "${f}"; done <"${TMP}/files" >"${TMP}/body"
        for f in "${tarf}" "${mani}"; do [ ! -L "${f}" ] || die "出力先の ${f##*/} が symlink（上書きしない）"; done
        if [ -e "${tarf}" ] || [ -e "${mani}" ]; then
            # 回収の再試行（scp の失敗・認証切れの後など）のため、既存の梱包が今の run-dir と一致するなら要約を出し直す。
            # 一致しない（古い・壊れている・片方だけ）なら上書きせず失敗する。
            [ -f "${tarf}" ] && [ -f "${mani}" ] || die "出力先に ${tarf##*/} と記録の片方だけがある（上書きしない。消してから再実行する）"
            do_verify "${tarf}" "${mani}" ""
            [ "$(mani_get "${mani}" run)" = "${run_no}" ] && [ "$(mani_get "${mani}" m13)" = "${m13}" ] && [ "$(mani_get "${mani}" m5)" = "${m5n}" ] \
                && [ "$(mani_body "${mani}")" = "$(cat "${TMP}/body")" ] \
                || die "出力先の既存の梱包が現在の run-dir と一致しない（上書きしない。古い梱包なら消してから再実行する）"
            tsha="$(mani_get "${mani}" tar_sha256)"
        else
            # 書きかけを最終名で残さないため、一時名で作ってから移す（tar を先、記録を最後に）
            rm -f "${tarf}.partial" "${mani}.partial"
            COPYFILE_DISABLE=1 tar -cf "${tarf}.partial" -C "${RUN_DIR}" -T "${TMP}/files" || { rm -f "${tarf}.partial"; die "tar の作成に失敗"; }
            tsha="$(sha_of "${tarf}.partial")"
            {
                printf 's3-carry/v1\nrun=%s\nfiles=%s\nm13=%s\nm5=%s\ntar_sha256=%s\n---\n' "${run_no}" "${n_files}" "${m13}" "${m5n}" "${tsha}"
                cat "${TMP}/body"
            } >"${mani}.partial"
            mv "${tarf}.partial" "${tarf}" && mv "${mani}.partial" "${mani}"
        fi
        jq -cn --argjson run "${run_no}" --argjson files "${n_files}" --argjson m13 "${m13}" --argjson m5 "${m5n}" --arg t "${tsha}" \
            '{run: $run, files: $files, m13: $m13, m5: $m5, tar_sha256: $t}'
        ;;
    verify)
        [ -n "${TAR}" ] && [ -n "${MANI}" ] || die "--tar と --manifest が必要" 2
        do_verify "${TAR}" "${MANI}" "${EXPECT}"
        echo "照合 OK: $(mani_get "${MANI}" files) ファイル、sha256 ${TAR##*/}" >&2
        ;;
    unpack)
        [ -n "${TAR}" ] && [ -n "${MANI}" ] && [ -n "${RUN_DIR}" ] || die "--tar と --manifest と --run-dir が必要" 2
        command -v jq >/dev/null 2>&1 || die "jq が必要" 2
        abs_checked RUN_DIR "--run-dir"
        if [ -e "${RUN_DIR}" ]; then
            [ -d "${RUN_DIR}" ] && [ -z "$(ls -A "${RUN_DIR}")" ] || die "run-dir は存在しないか空のディレクトリにしてください（既存の記録を上書きしない）" 2
        fi
        do_verify "${TAR}" "${MANI}" "${EXPECT}"
        safe_mkdir "${RUN_DIR}" "--run-dir" || die "run-dir の作成・検査に失敗"
        rollback() { find "${RUN_DIR}" -mindepth 1 -delete 2>/dev/null || true; }
        COPYFILE_DISABLE=1 tar -xf "${TAR}" -C "${RUN_DIR}" || { rollback; die "展開に失敗"; }
        bad=0
        while read -r sha rel; do
            [ -f "${RUN_DIR}/${rel}" ] && [ "$(sha_of "${RUN_DIR}/${rel}")" = "${sha}" ] || { echo "不一致・欠落: ${rel}" >&2; bad=1; }
        done < <(mani_body "${MANI}")
        [ "$(find "${RUN_DIR}" -type f | grep -c .)" = "$(mani_get "${MANI}" files)" ] || { echo "展開後のファイル数が記録と一致しない" >&2; bad=1; }
        [ -z "$(find "${RUN_DIR}" -type l -print -quit)" ] || { echo "展開後に symlink がある" >&2; bad=1; }
        check_bins "${RUN_DIR}" || bad=1
        python3 -E "${PY}" check-runs --meta "${RUN_DIR}/meta.json" --sessions "${RUN_DIR}/sessions.jsonl" --m5 "${RUN_DIR}/m5.jsonl" \
            --schedule "${RUN_DIR}/schedule.json" || bad=1
        [ "$(jq -r '.runs[-1].run' "${RUN_DIR}/meta.json" 2>/dev/null)" = "$(mani_get "${MANI}" run)" ] || { echo "meta.json の最後の実行番号が記録の run と一致しない" >&2; bad=1; }
        if [ "${bad}" != 0 ]; then rollback; die "展開後の照合に失敗（run-dir を空に戻した）。再開しない"; fi
        echo "展開 OK: ${RUN_DIR##*/}（run=$(mani_get "${MANI}" run)、$(mani_get "${MANI}" files) ファイル）" >&2
        ;;
esac

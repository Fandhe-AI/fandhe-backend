#!/usr/bin/env bash
# s3-handoff.sh: S3 の本番を複数の VM 実行に分けるときの、手元側の持ち越し・回収・照合（#1196）。
# - 手元で動かす。VM へは benches/infra/run.sh（detach / status / exec / put / get）経由で触る。gcloud の認証は利用者が済ませておく
# - サブコマンド:
#   push    <run-id> --tar T --manifest M --summary S
#       持ち越し。手元で tar を照合してから VM へ送り、VM でも照合する。--summary は collect が残した要約 JSON（別経路の tar_sha256）。
#       送り先は VM の ~/s3-carry/（作業ディレクトリ ~/fandhe-backend からは ../s3-carry/）。照合が 1 つでも失敗したら非 0
#   status  <run-id> [名前]
#       切り離したジョブの状態（run.sh status と同じ終了コード: 0=終了 rc 0 / 3=実行中 / 1=異常・rc 非 0・無し）と、run-dir の件数
#   collect <run-id> --out-dir D [名前]
#       ジョブの終了後に VM で梱包し、tar と記録を D へ回収して、件数と sha256 を VM の報告と照合する。D/s3-run-<N>.summary.json を残す。
#       実行中（running）・異常（lost）・ジョブ無しは回収せず非 0。回収・照合が 1 つでも失敗したら非 0（このとき VM を削除しない）
# - ジョブ名の既定は s3。計測は `run.sh detach <run-id> s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh ...` で起こす（README）
# - 終了コード: 0 成功 / 1 失敗 / 2 使い方の誤り / 3 実行中（status のみ）
# - 環境変数（テスト用）: S3_HANDOFF_RUN_SH（run.sh の場所）
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUN_SH="${S3_HANDOFF_RUN_SH:-${HERE}/../../../infra/run.sh}"
# shellcheck source-path=SCRIPTDIR source=../../../lib/safe-out.sh
source "${HERE}/../../../lib/safe-out.sh"
CARRY="${HERE}/s3-carry.sh"
VM_DIR="benches/spikes/zero-tax/s3"

die() { echo "s3-handoff.sh: $1" >&2; exit "${2:-1}"; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//' >&2; exit 2; }

CMD="${1:-}"
[ "$#" -gt 0 ] && shift
RUN_ID="${1:-}"
[ "$#" -gt 0 ] && shift
[[ "${RUN_ID}" =~ ^[a-z][a-z0-9-]{0,30}[a-z0-9]$ ]] || usage
TAR="" MANI="" SUMMARY="" OUT="" NAME=s3
while [ "$#" -gt 0 ]; do
    case "$1" in
        --tar | --manifest | --summary | --out-dir)
            [ "$#" -ge 2 ] || die "$1 には値が必要" 2
            case "$1" in --tar) TAR="$2" ;; --manifest) MANI="$2" ;; --summary) SUMMARY="$2" ;; --out-dir) OUT="$2" ;; esac
            shift 2 ;;
        -*) die "不明な引数 $1" 2 ;;
        *) NAME="$1"; shift ;;
    esac
done
[[ "${NAME}" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || die "ジョブ名が不正" 2

run() { bash "${RUN_SH}" "$@"; }

case "${CMD}" in
    push)
        [ -n "${TAR}" ] && [ -n "${MANI}" ] && [ -n "${SUMMARY}" ] || usage
        [ -f "${SUMMARY}" ] || die "--summary が無い: ${SUMMARY}"
        want="$(jq -r '.tar_sha256 // empty' "${SUMMARY}")"
        [[ "${want}" =~ ^[0-9a-f]{64}$ ]] || die "--summary に tar_sha256 が無い"
        bash "${CARRY}" verify --tar "${TAR}" --manifest "${MANI}" --expect-tar-sha256 "${want}" || die "手元での照合に失敗（送らない）"
        t="${TAR##*/}"; m="${MANI##*/}"
        [[ "${t}" =~ ^s3-run-[0-9]+\.tar$ ]] && [[ "${m}" =~ ^s3-run-[0-9]+\.manifest$ ]] || die "ファイル名が s3-run-<N>.tar / .manifest でない"
        run exec "${RUN_ID}" -- mkdir -p ../s3-carry
        run put "${RUN_ID}" "${TAR}" "s3-carry/${t}"
        run put "${RUN_ID}" "${MANI}" "s3-carry/${m}"
        # VM 上でも照合する（送信中の破損・欠落）。展開は next の起動時に行う
        run exec "${RUN_ID}" -- bash "${VM_DIR}/s3-carry.sh" verify --tar "../s3-carry/${t}" --manifest "../s3-carry/${m}" --expect-tar-sha256 "${want}" \
            || die "VM 上での照合に失敗"
        echo "持ち越し OK: ~/s3-carry/${t}（次は s3-vm.sh next --tar ../s3-carry/${t} --manifest ../s3-carry/${m} --expect-tar-sha256 ${want}。VM 上の作業ディレクトリは ~/fandhe-backend）" >&2
        ;;
    status)
        rc=0
        run status "${RUN_ID}" "${NAME}" || rc=$?
        [ "${rc}" != 2 ] || exit 2
        run exec "${RUN_ID}" -- bash "${VM_DIR}/s3-vm.sh" status || echo "run-dir の件数を取得できない" >&2
        exit "${rc}"
        ;;
    collect)
        [ -n "${OUT}" ] || usage
        command -v jq >/dev/null 2>&1 || die "jq が必要" 2
        rc=0
        out="$(run status "${RUN_ID}" "${NAME}")" || rc=$?
        state="$(sed -n 's/^state=//p' <<<"${out}" | head -1)"
        job_rc="$(sed -n 's/^rc=//p' <<<"${out}" | head -1)"
        [ "${state}" = exited ] || die "ジョブの状態が exited でない（state=${state:-不明}）。回収しない" 1
        [ "${job_rc}" = 0 ] || echo "警告: ジョブは rc=${job_rc} で終了した（BLOCKED は 2、timeout は 124）。ここまでの記録を回収する" >&2
        summary="$(run exec "${RUN_ID}" -- bash "${VM_DIR}/s3-vm.sh" pack | tail -n 1)" || die "VM での梱包に失敗"
        jq -e '(.run | type == "number" and . >= 1 and . == floor) and (.files | type == "number") and (.tar_sha256 | test("^[0-9a-f]{64}$"))' <<<"${summary}" >/dev/null \
            || die "VM の要約が不正: ${summary}"
        n="$(jq -r '.run' <<<"${summary}")"
        [[ "${n}" =~ ^[1-9][0-9]*$ ]] || die "VM の要約の run が正の整数でない: ${n}"
        # 回収先は .. ・symlink を拒否して作る（safe-out.sh）
        OUT="$(safe_out_abs "${OUT}")" || die "--out-dir が不正（空または .. を含む）" 2
        safe_mkdir "${OUT}" "--out-dir" || die "--out-dir の作成・検査に失敗" 2
        safe_out_tree "${OUT}" "--out-dir" || die "--out-dir 配下に symlink がある" 2
        t="${OUT}/s3-run-${n}.tar"; m="${OUT}/s3-run-${n}.manifest"; sm="${OUT}/s3-run-${n}.summary.json"
        for f in "${t}" "${m}" "${sm}"; do
            [ ! -e "${f}" ] && [ ! -L "${f}" ] || die "回収先に ${f##*/} が既にある（上書きしない）"
        done
        # 一時名で受け、照合に通ってから最終名へ移す（失敗した回収を最終名で残さない。同じコマンドをそのまま再実行できる）
        rm -f "${t}.partial" "${m}.partial" "${sm}.partial"
        fail() { rm -f "${t}.partial" "${m}.partial" "${sm}.partial"; die "$1"; }
        run get "${RUN_ID}" "s3-out/s3-run-${n}.tar" "${t}.partial" || fail "tar を回収できない（同じコマンドを再実行できる）"
        run get "${RUN_ID}" "s3-out/s3-run-${n}.manifest" "${m}.partial" || fail "記録を回収できない（同じコマンドを再実行できる）"
        want="$(jq -r '.tar_sha256' <<<"${summary}")"
        bash "${CARRY}" verify --tar "${t}.partial" --manifest "${m}.partial" --expect-tar-sha256 "${want}" || fail "回収物の照合に失敗（sha256・一覧）"
        # 件数: 記録の見出しと VM の報告（別経路の標準出力）が一致すること
        for k in files m13 m5 run; do
            [ "$(awk -F= -v k="${k}" '$0 == "---" { exit } $1 == k { print $2 }' "${m}.partial")" = "$(jq -r --arg k "${k}" '.[$k]' <<<"${summary}")" ] \
                || fail "件数が VM の報告と一致しない（${k}）"
        done
        [ "$(tar -tf "${t}.partial" | grep -c .)" = "$(jq -r '.files' <<<"${summary}")" ] || fail "tar のファイル数が VM の報告と一致しない"
        printf '%s\n' "${summary}" >"${sm}.partial"
        mv "${t}.partial" "${t}" && mv "${m}.partial" "${m}" && mv "${sm}.partial" "${sm}"
        echo "回収・照合 OK: 実行 ${n}（$(jq -r '"\(.files) ファイル、M1/M3 \(.m13) 件・M5 \(.m5) 件"' <<<"${summary}")）。VM を削除してよい" >&2
        ;;
    *) usage ;;
esac

#!/usr/bin/env bash
# M2（HTTP/1.1 pipelining、既定の深さ 16）の計測雛形（イシュー #1084）。
#
# oha は pipelining に対応しないため wrk + benches/lib/pipeline.lua を使う（選定根拠は
# docs/design/bench-load-tools.md、暫定）。計測のみで判定は持たない。
# wrk が無ければ導入方法を案内して終了コード 2（自動ダウンロードはしない）。
# 計測前に /dev/tcp で深さ D 本を 1 回で送り、応答が D 本返ることを検査する（BLOCKED は 2）。
#
# env: PIPELINE_DEPTH(16) / CONNECTIONS / THREADS(2) / DURATION / RUNS(>=3) / TARGET_BIN
#   / TARGET_HOST(ループバックのみ) / TARGET_PORT / ENDPOINT(/health) / RESULT_JSON
#   / PRECHECK_ONLY=1（事前検査だけ実行し wrk を要求しない）

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"
# shellcheck source=lib/open-loop.sh
source "${SCRIPT_DIR}/lib/open-loop.sh"

[ "$#" -eq 0 ] || {
    echo "使い方: [env...] $0   （env の一覧はファイル冒頭のコメントを参照）" >&2
    exit 2
}

PIPELINE_DEPTH="${PIPELINE_DEPTH:-16}"
THREADS="${THREADS:-2}"
ENDPOINT="${ENDPOINT:-/health}"
PRECHECK_ONLY="${PRECHECK_ONLY:-0}"

ol_require_loopback "${TARGET_HOST}" || exit 2
ol_validate_posint PIPELINE_DEPTH "${PIPELINE_DEPTH}" || exit 2
ol_validate_posint CONNECTIONS "${CONNECTIONS}" || exit 2
ol_validate_posint THREADS "${THREADS}" || exit 2
ol_validate_posint TARGET_PORT "${TARGET_PORT}" || exit 2
ol_validate_duration DURATION "${DURATION}" || exit 2
if ! [[ "${ENDPOINT}" =~ ^/[A-Za-z0-9._~/-]*$ ]]; then
    echo "エラー: ENDPOINT は / で始まる安全な文字のみ（現在: ${ENDPOINT}）" >&2
    exit 2
fi
# このスクリプトが使うツールだけを検査する（oha は不要）。欠落は前提エラー（2）。
need_tools=(curl)
if [ "${PRECHECK_ONLY}" != "1" ]; then need_tools+=(jq wrk); fi
for tool in "${need_tools[@]}"; do
    if ! command -v "${tool}" >/dev/null 2>&1; then
        echo "エラー: ${tool} が見つかりません。導入してください（例: brew install ${tool} / apt install ${tool}）。自動ダウンロードはしません" >&2
        exit 2
    fi
done
check_runs_minimum

# 別のサーバが既にポートを占有していると、そのサーバを測定してしまうため先に拒否する。
if (exec 3<>"/dev/tcp/${TARGET_HOST}/${TARGET_PORT}") 2>/dev/null; then
    echo "エラー: ポート ${TARGET_PORT} は既に使用中です（別のサーバを測定しないため中止します）" >&2
    exit 2
fi

trap stop_server EXIT
start_server
wait_for_health >/dev/null

# 深さ D 本を 1 回の書き込みで送り、`HTTP/1.1 <status>` の応答行が D 本返るかを数える。
pipeline_precheck() {
    local reqs="" i count
    for i in $(seq 1 "${PIPELINE_DEPTH}"); do
        reqs="${reqs}GET ${ENDPOINT} HTTP/1.1\r\nHost: ${TARGET_HOST}\r\n"
        if [ "${i}" -eq "${PIPELINE_DEPTH}" ]; then reqs="${reqs}Connection: close\r\n"; fi
        reqs="${reqs}\r\n"
    done
    if ! exec 3<>"/dev/tcp/${TARGET_HOST}/${TARGET_PORT}" 2>/dev/null; then
        echo "BLOCKED: ${TARGET_HOST}:${TARGET_PORT} へ接続できません" >&2
        return 2
    fi
    printf '%b' "${reqs}" >&3
    # 応答は本文の直後に次の応答行が続くため、行頭ではなく出現数で数える。
    # timeout コマンドに依存せず、バックグラウンドの監視で 5 秒後に読み取りを打ち切る。
    local out cpid wpid
    out="$(mktemp)"
    cat <&3 >"${out}" 2>/dev/null &
    cpid=$!
    (sleep 5; kill "${cpid}" 2>/dev/null) >/dev/null 2>&1 &
    wpid=$!
    wait "${cpid}" 2>/dev/null || true
    kill "${wpid}" 2>/dev/null || true
    count="$(grep -ao 'HTTP/1\.1 200' "${out}" | wc -l | tr -d ' ')"
    rm -f "${out}"
    exec 3<&- 3>&-
    echo "${count}"
}

got="$(pipeline_precheck)" || exit 2
if [ "${got}" != "${PIPELINE_DEPTH}" ]; then
    echo "BLOCKED: 深さ ${PIPELINE_DEPTH} で送ったが応答が ${got} 本（200 応答の本数。pipelining が機能していないか、ENDPOINT が成功を返していない）" >&2
    exit 2
fi
echo "事前検査 OK: 深さ ${PIPELINE_DEPTH} で ${got} 本の応答"
[ "${PRECHECK_ONLY}" != "1" ] || exit 0

WRK_VERSION="$(wrk --version 2>&1 | head -1 || true)"
rps_list=()
for i in $(seq 1 "${RUNS}"); do
    out="$(PIPELINE_DEPTH="${PIPELINE_DEPTH}" wrk -t"${THREADS}" -c"${CONNECTIONS}" -d"${DURATION}" \
        -s "${SCRIPT_DIR}/lib/pipeline.lua" "${TARGET_URL}${ENDPOINT}" </dev/null)"
    # 非成功応答（2xx/3xx 以外）・ソケットエラーが 1 件でもあるセッションは採用しない。
    if printf '%s\n' "${out}" | grep -Eq '^[[:space:]]*(Non-2xx or 3xx responses|Socket errors):'; then
        echo "エラー: run ${i} に非成功応答またはソケットエラーがあります（計測無効）: $(printf '%s\n' "${out}" | grep -E 'Non-2xx or 3xx responses|Socket errors' | tr '\n' ' ')" >&2
        exit 1
    fi
    rps="$(printf '%s\n' "${out}" | awk '/^Requests\/sec:/ { print $2 }')"
    [[ "${rps}" =~ ^[0-9]+([.][0-9]+)?$ ]] || {
        echo "エラー: wrk の出力から Requests/sec を取得できません" >&2
        exit 1
    }
    rps_list+=("${rps}")
    echo "run ${i}: ${rps} rps"
done
med_rps="$(printf '%s\n' "${rps_list[@]}" | median)"
echo "pipeline_depth=${PIPELINE_DEPTH} rps(median)=${med_rps}（${WRK_VERSION}）"
write_result_json "$(jq -n --argjson d "${PIPELINE_DEPTH}" --argjson r "${med_rps}" --arg t "${WRK_VERSION}" \
    --argjson runs "$(printf '%s\n' "${rps_list[@]}" | to_json_array)" \
    '{mode:"pipeline", tool:$t, pipeline_depth:$d, rps:$r, rps_runs:$runs}')"

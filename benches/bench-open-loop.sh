#!/usr/bin/env bash
# M1'（開ループ・到着率一定）の計測雛形（イシュー #1084）。
#
# oha の `-q <rate> --latency-correction`（coordinated omission を補正）で、
# 到着率を固定して p50 / p99 を測る。ツール選定の根拠は docs/design/bench-load-tools.md。
# 雛形であり PASS/FAIL 判定は持たない（achieved が目標に届かない場合のみ終了コード 3）。
#
# MODE:
#   open（既定） RATES または M1_RPS x LOAD_FRACTIONS の各到着率を RUNS 回測り中央値を出す
#   aa           同一バイナリを系統 A / B として AB・BA 交互に AA_PAIRS 組測り B/A 比を出す
#   co           計測中にサーバへ SIGSTOP（STOP_SECS 秒）を注入し、補正有無で p99 / max を比べる
#                （CO_CHECK=1 は MODE=co の別名）
#
# env の一覧は benches/README.md を参照。
# 終了コード: 0 正常 / 1 エラー / 2 引数・前提エラー / 3 到着率未達（生成機律速の疑い）

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"
# shellcheck source=lib/open-loop.sh
source "${SCRIPT_DIR}/lib/open-loop.sh"

usage() {
    echo "使い方: [env...] $0   （env の一覧はファイル冒頭のコメントを参照）" >&2
    exit 2
}
[ "$#" -eq 0 ] || usage

MODE="${MODE:-open}"
[ "${CO_CHECK:-0}" = "1" ] && MODE="co"
case "${MODE}" in open | aa | co) ;; *)
    echo "エラー: MODE は open / aa / co のいずれか（現在: ${MODE}）" >&2
    exit 2
    ;;
esac

# DURATION（既定 15s）・CONNECTIONS（既定 128）・RUNS は common.sh の値を使う。
# 到着率が高いときは CONNECTIONS を増やす（不足すると発行が詰まり achieved が未達になる）。
WARMUP="${WARMUP:-3s}"
ENDPOINT="${ENDPOINT:-/health}"
LOAD_FRACTIONS="${LOAD_FRACTIONS:-0.5,0.7,0.9}"
AA_PAIRS="${AA_PAIRS:-6}"
AA_FRACTION="${AA_FRACTION:-0.5}"
CO_CONNECTIONS="${CO_CONNECTIONS:-8}"
STOP_SECS="${STOP_SECS:-1}"
RATES="${RATES:-}"
M1_RPS="${M1_RPS:-}"

check_dependencies
check_runs_minimum
ol_require_loopback "${TARGET_HOST}" || exit 2
ol_validate_duration DURATION "${DURATION}" || exit 2
ol_validate_duration WARMUP "${WARMUP}" || exit 2
ol_validate_posint CONNECTIONS "${CONNECTIONS}" || exit 2
ol_validate_posint CO_CONNECTIONS "${CO_CONNECTIONS}" || exit 2
ol_validate_posint AA_PAIRS "${AA_PAIRS}" || exit 2
ol_validate_posint STOP_SECS "${STOP_SECS}" || exit 2
ol_validate_posint TARGET_PORT "${TARGET_PORT}" || exit 2
ol_validate_positive AA_FRACTION "${AA_FRACTION}" || exit 2
if ! [[ "${ENDPOINT}" =~ ^/[A-Za-z0-9._~/-]*$ ]]; then
    echo "エラー: ENDPOINT は / で始まる安全な文字のみ（現在: ${ENDPOINT}）" >&2
    exit 2
fi

OHA_VERSION="$(oha --version | head -1)"
PIDS=()
OWN_RAW_DIR=0
if [ -z "${RAW_DIR:-}" ]; then
    RAW_DIR="$(mktemp -d)"
    OWN_RAW_DIR=1
else
    mkdir -p "${RAW_DIR}"
fi

cleanup() {
    local pid
    for pid in ${PIDS[@]+"${PIDS[@]}"}; do
        # 停止中のプロセスは SIGTERM を処理できないため、必ず再開させてから止める。
        kill -CONT "${pid}" 2>/dev/null || true
        kill "${pid}" 2>/dev/null || true
        wait "${pid}" 2>/dev/null || true
    done
    PIDS=()
    if [ "${OWN_RAW_DIR}" = "1" ]; then rm -rf "${RAW_DIR}"; fi
}
trap cleanup EXIT

# $1 ポートでサーバを起動して /health を待つ。pid は LAST_PID と PIDS に入れる。
ol_start() {
    local port="$1" deadline=$((SECONDS + 5))
    if [ ! -x "${TARGET_BIN}" ]; then
        echo "エラー: ${TARGET_BIN} が見つかりません。先に 'cargo build --release --bin axum-ref' を実行してください" >&2
        exit 1
    fi
    # 既に別のサーバがそのポートを占有していると、そのサーバを測定してしまうため先に拒否する。
    if (exec 3<>"/dev/tcp/${TARGET_HOST}/${port}") 2>/dev/null; then
        echo "エラー: ポート ${port} は既に使用中です（別のサーバを測定しないため中止します）" >&2
        exit 1
    fi
    BIND_ADDR="${TARGET_HOST}:${port}" "${TARGET_BIN}" >/dev/null 2>&1 &
    LAST_PID="$!"
    PIDS+=("${LAST_PID}")
    until curl -s --max-time 1 -o /dev/null -w '%{http_code}' "http://${TARGET_HOST}:${port}/health" 2>/dev/null | grep -q '^200$'; do
        if ! kill -0 "${LAST_PID}" 2>/dev/null; then
            echo "エラー: ポート ${port} のサーバが起動直後に終了しました" >&2
            exit 1
        fi
        sleep 0.05
        if [ "${SECONDS}" -ge "${deadline}" ]; then
            echo "エラー: ポート ${port} のサーバが 5 秒以内に起動しませんでした" >&2
            exit 1
        fi
    done
}

ol_stop() {
    local pid="$1" keep=() p
    kill -CONT "${pid}" 2>/dev/null || true
    kill "${pid}" 2>/dev/null || true
    wait "${pid}" 2>/dev/null || true
    for p in ${PIDS[@]+"${PIDS[@]}"}; do
        [ "${p}" = "${pid}" ] || keep+=("${p}")
    done
    PIDS=(${keep[@]+"${keep[@]}"})
}

# oha を開ループで 1 回実行する。$1 rate $2 接続数 $3 補正(1/0) $4 出力 JSON $5 ポート $6 期間
ol_oha() {
    local rate="$1" conns="$2" corr="$3" out="$4" port="$5" dur="$6"
    local args=(-z "${dur}" -c "${conns}" -q "${rate}" --no-tui --output-format json)
    [ "${corr}" = "1" ] && args+=(--latency-correction)
    oha "${args[@]}" "http://${TARGET_HOST}:${port}${ENDPOINT}" </dev/null >"${out}" 2>/dev/null
}

# oha の JSON から「p50_us p99_us achieved_rps max_us bad」を出す。
# bad は 200 以外の応答数 + 通信エラー数。ステータス集計が無い場合も 1 とし、正常扱いにしない。
ol_parse() {
    local out
    out="$(jq -r 'if (.latencyPercentiles.p50 // null) == null or (.latencyPercentiles.p99 // null) == null then empty else
        [ (.latencyPercentiles.p50 * 1e6), (.latencyPercentiles.p99 * 1e6),
          .summary.requestsPerSec, (.summary.slowest * 1e6),
          (if ((.statusCodeDistribution // {}) | length) == 0 then 1 else
             ([(.statusCodeDistribution | to_entries[] | select(.key != "200") | .value)] | add // 0)
             + ([(.errorDistribution // {} | to_entries[] | .value)] | add // 0) end)
        ] | map(. * 100 | round / 100) | join(" ") end' "$1")" || out=""
    if [ -z "${out}" ]; then
        echo "エラー: $1 に有効なレイテンシ分位がありません（0 リクエストの可能性）" >&2
        return 1
    fi
    echo "${out}"
}

# ウォームアップ付きで 1 セッション計測し「p50 p99 achieved max bad」を出す。
# 200 以外の応答や通信エラーがあるセッションは無効として stderr に通知し return 1（採用しない）。
# $1 rate $2 port $3 label（生データのファイル名）
ol_session() {
    local rate="$1" port="$2" label="$3"
    ol_oha "${rate}" "${CONNECTIONS}" 1 "${RAW_DIR}/warm.json" "${port}" "${WARMUP}" || true
    ol_oha "${rate}" "${CONNECTIONS}" 1 "${RAW_DIR}/${label}.json" "${port}" "${DURATION}"
    local line bad
    line="$(ol_parse "${RAW_DIR}/${label}.json")" || return 1
    bad="${line##* }"
    if [ "${bad}" != "0" ]; then
        echo "エラー: セッション ${label} は無効（200 以外の応答・通信エラー・ステータス集計欠落が ${bad} 件。rate=${rate}）。生データ: ${RAW_DIR}/${label}.json" >&2
        return 1
    fi
    echo "${line}"
}

# 標準入力の数値列の中央値。
med() { median; }

emit_json() {
    local json="$1"
    write_result_json "${json}"
}

run_open() {
    local specs rate frac i line any_short=0 results=() sv
    if [ -n "${RATES}" ]; then
        specs=""
        local IFS=','
        for rate in ${RATES}; do
            ol_validate_posint RATES "${rate}" || exit 2
            specs="${specs}${rate}:null"$'\n'
        done
        unset IFS
    else
        [ -n "${M1_RPS}" ] || {
            echo "エラー: RATES か M1_RPS のどちらかを指定してください" >&2
            exit 2
        }
        ol_validate_positive M1_RPS "${M1_RPS}" || exit 2
        specs="$(ol_expand_rates "${M1_RPS}" "${LOAD_FRACTIONS}")" || exit 2
    fi
    ol_start "${TARGET_PORT}"
    echo "== 開ループ計測（${OHA_VERSION}、接続数 ${CONNECTIONS}、窓 ${DURATION}、補正あり、RUNS=${RUNS}）"
    while IFS=: read -r rate frac; do
        [ -n "${rate}" ] || continue
        local p50s=() p99s=() ach=() short_runs=0
        for i in $(seq 1 "${RUNS}"); do
            if ! line="$(ol_session "${rate}" "${TARGET_PORT}" "open-${rate}-${i}")"; then
                echo "判定不能: 無効セッションがあるため中止します（rate=${rate}、${i} 回目）" >&2
                exit 3
            fi
            read -r a b c _ <<<"${line}"
            p50s+=("${a}")
            p99s+=("${b}")
            ach+=("${c}")
            # 中央値だけでは 1 セッションの大幅未達を隠すため、セッションごとにも判定する。
            sv="$(ol_achieved_verdict "${c}" "${rate}")"
            if [ "${sv}" != "OK" ]; then
                short_runs=$((short_runs + 1))
                echo "警告: rate=${rate} の ${i} 回目が到着率未達（achieved=${c} rps、生成機律速の疑い）" >&2
            fi
        done
        local m50 m99 mach verdict
        m50="$(printf '%s\n' "${p50s[@]}" | med)"
        m99="$(printf '%s\n' "${p99s[@]}" | med)"
        mach="$(printf '%s\n' "${ach[@]}" | med)"
        verdict="$(ol_achieved_verdict "${mach}" "${rate}")"
        { [ "${verdict}" = "OK" ] && [ "${short_runs}" = "0" ]; } || any_short=1
        printf 'rate=%s rps (fraction=%s): p50=%s us p99=%s us achieved=%s rps [%s]\n' \
            "${rate}" "${frac}" "${m50}" "${m99}" "${mach}" \
            "$([ "${verdict}" = OK ] && echo 到達 || echo '未達（生成機律速の疑い）')"
        results+=("$(jq -n --argjson r "${rate}" --argjson f "${frac}" --argjson p50 "${m50}" --argjson p99 "${m99}" \
            --argjson a "${mach}" --arg v "${verdict}" --argjson sr "${short_runs}" \
            --argjson p50r "$(printf '%s\n' "${p50s[@]}" | to_json_array)" \
            --argjson p99r "$(printf '%s\n' "${p99s[@]}" | to_json_array)" \
            '{load_fraction:$f, target_rate_rps:$r, achieved_rate_rps:$a, p50_us:$p50, p99_us:$p99,
              achieved_verdict:$v, short_runs:$sr, p50_us_runs:$p50r, p99_us_runs:$p99r}')")
    done <<<"${specs}"
    emit_json "$(printf '%s\n' "${results[@]}" | jq -s --arg tool "${OHA_VERSION}" --argjson c "${CONNECTIONS}" --arg d "${DURATION}" \
        '{mode:"open", tool:$tool, connections:$c, duration:$d, corrected_for_coordinated_omission:true, results:.}')"
    [ "${any_short}" = "0" ] || exit 3
}

run_aa() {
    local rate="${AA_RATE:-}" pair order sys port line
    if [ -z "${rate}" ]; then
        # 閉ループの到達 RPS を参考に、その AA_FRACTION 倍を目標到着率にする。
        ol_start "${TARGET_PORT}"
        oha -z 3s -c "${CONNECTIONS}" --no-tui --output-format json "http://${TARGET_HOST}:${TARGET_PORT}${ENDPOINT}" >"${RAW_DIR}/probe.json" 2>/dev/null
        rate="$(jq -r --argjson f "${AA_FRACTION}" '(.summary.requestsPerSec * $f) | floor' "${RAW_DIR}/probe.json")"
        ol_stop "${LAST_PID}"
        echo "閉ループ参考 RPS から目標到着率を決定: ${rate} rps（AA_FRACTION=${AA_FRACTION}）"
    fi
    ol_validate_posint "AA 目標到着率" "${rate}" || exit 2
    local r50=() r99=() rach=() excluded=0
    echo "== A/A（同一バイナリ、${AA_PAIRS} 組、目標 ${rate} rps、${OHA_VERSION}）"
    for pair in $(seq 1 "${AA_PAIRS}"); do
        order="$(ol_pair_order "${pair}")"
        local pair_invalid=0 session_ok=1
        local a50="" a99="" aach="" b50="" b99="" bach="" first_p50="" second_p50=""
        for sys in ${order:0:1} ${order:1:1}; do
            if [ "${sys}" = "A" ]; then port="${TARGET_PORT}"; else port=$((TARGET_PORT + 1)); fi
            ol_start "${port}"
            session_ok=1
            line="$(ol_session "${rate}" "${port}" "aa-${pair}-${sys}")" || session_ok=0
            ol_stop "${LAST_PID}"
            if [ "${session_ok}" = "0" ]; then
                pair_invalid=1
                continue
            fi
            read -r x y z _ <<<"${line}"
            if [ "${sys}" = "A" ]; then a50="${x}"; a99="${y}"; aach="${z}"; else b50="${x}"; b99="${y}"; bach="${z}"; fi
            if [ -z "${first_p50}" ]; then first_p50="${x}"; else second_p50="${x}"; fi
        done
        if [ "${pair_invalid}" = "1" ]; then
            excluded=$((excluded + 1))
            printf 'pair %s (%s): 除外（無効セッションを含む）\n' "${pair}" "${order}"
            continue
        fi
        local va vb
        va="$(ol_achieved_verdict "${aach}" "${rate}")"
        vb="$(ol_achieved_verdict "${bach}" "${rate}")"
        local ratio50 ratio99 ratioach seq_ratio
        ratio50="$(ol_ratio "${a50}" "${b50}")"
        ratio99="$(ol_ratio "${a99}" "${b99}")"
        ratioach="$(ol_ratio "${aach}" "${bach}")"
        seq_ratio="$(ol_ratio "${first_p50}" "${second_p50}")"
        if [ "${va}" = "OK" ] && [ "${vb}" = "OK" ]; then
            r50+=("${ratio50}")
            r99+=("${ratio99}")
            rach+=("${ratioach}")
            printf 'pair %s (%s): p50 A=%s B=%s B/A=%s | p99 B/A=%s | achieved B/A=%s | 後/先(p50)=%s\n' \
                "${pair}" "${order}" "${a50}" "${b50}" "${ratio50}" "${ratio99}" "${ratioach}" "${seq_ratio}"
        else
            excluded=$((excluded + 1))
            printf 'pair %s (%s): 除外（到着率未達 A=%s B=%s、目標 %s、achieved A=%s B=%s）\n' \
                "${pair}" "${order}" "${va}" "${vb}" "${rate}" "${aach}" "${bach}"
        fi
    done
    if [ "${#r50[@]}" -eq 0 ]; then
        echo "A/A 判定不能: 採用できる組がありません（全組が到着率未達）" >&2
        exit 3
    fi
    local s50 s99 sach verdict
    s50="$(printf '%s\n' "${r50[@]}" | ol_ratio_stats)"
    s99="$(printf '%s\n' "${r99[@]}" | ol_ratio_stats)"
    sach="$(printf '%s\n' "${rach[@]}" | ol_ratio_stats)"
    read -r m50 mn50 mx50 <<<"${s50}"
    verdict="$(ol_aa_verdict "${m50}")"
    echo "採用 ${#r50[@]} 組 / 除外 ${excluded} 組"
    echo "p50 B/A: median=${m50} min=${mn50} max=${mx50}  判定(1±0.05): ${verdict}"
    echo "p99 B/A (median min max): ${s99}（合否にせず偏りの大きさとして記録）"
    echo "achieved B/A (median min max): ${sach}"
    emit_json "$(jq -n --arg tool "${OHA_VERSION}" --argjson rate "${rate}" --argjson used "${#r50[@]}" --argjson ex "${excluded}" \
        --arg s50 "${s50}" --arg s99 "${s99}" --arg sach "${sach}" --arg v "${verdict}" \
        '{mode:"aa", tool:$tool, target_rate_rps:$rate, pairs_used:$used, pairs_excluded:$ex,
          p50_ratio_median_min_max:($s50|split(" ")|map(tonumber)), p99_ratio_median_min_max:($s99|split(" ")|map(tonumber)),
          achieved_ratio_median_min_max:($sach|split(" ")|map(tonumber)), p50_verdict:$v}')"
}

run_co() {
    local rate="${CO_RATE:-2000}" corr line
    ol_validate_posint CO_RATE "${rate}" || exit 2
    ol_start "${TARGET_PORT}"
    local server_pid="${LAST_PID}" dur_s
    dur_s="$(ol_duration_secs "${DURATION}")"
    [ "${dur_s}" -gt $((STOP_SECS + 4)) ] || {
        echo "エラー: DURATION は STOP_SECS + 4 秒より長くしてください" >&2
        exit 2
    }
    echo "== CO 実証（${OHA_VERSION}、rate=${rate} rps、接続数 ${CO_CONNECTIONS}、サーバを ${STOP_SECS} 秒 SIGSTOP）"
    for corr in 1 0; do
        (
            sleep 3
            kill -STOP "${server_pid}" 2>/dev/null || true
            sleep "${STOP_SECS}"
            kill -CONT "${server_pid}" 2>/dev/null || true
        ) &
        local injector="$!"
        ol_oha "${rate}" "${CO_CONNECTIONS}" "${corr}" "${RAW_DIR}/co-${corr}.json" "${TARGET_PORT}" "${DURATION}" || true
        wait "${injector}" 2>/dev/null || true
        kill -CONT "${server_pid}" 2>/dev/null || true
        line="$(ol_parse "${RAW_DIR}/co-${corr}.json")" || exit 1
        read -r a b c d bad <<<"${line}"
        if [ "${bad}" != "0" ]; then
            echo "エラー: CO 実証の補正=${corr} は無効（200 以外の応答・通信エラー・ステータス集計欠落が ${bad} 件）。生データ: ${RAW_DIR}/co-${corr}.json" >&2
            exit 1
        fi
        printf '補正=%s: p50=%s us p99=%s us max=%s us achieved=%s rps\n' "${corr}" "${a}" "${b}" "${d}" "${c}"
        if [ "${corr}" = "1" ]; then CO_P99_1="${b}"; CO_MAX_1="${d}"; else CO_P99_0="${b}"; CO_MAX_0="${d}"; fi
    done
    local stop_us=$((STOP_SECS * 1000000))
    if LC_NUMERIC=C awk -v m="${CO_MAX_1}" -v s="${stop_us}" -v c="${CO_P99_1}" -v u="${CO_P99_0}" \
        'BEGIN { exit !(m + 0 >= s + 0 && c + 0 > u + 0) }'; then
        echo "判定: 補正ありの max が停止時間以上、かつ p99 が補正なしより大きい（CO を検出できている）"
    else
        echo "判定: CO の検出条件を満たしませんでした（補正あり max=${CO_MAX_1} us、停止 ${stop_us} us）" >&2
        exit 1
    fi
    emit_json "$(jq -n --arg tool "${OHA_VERSION}" --argjson stop "${stop_us}" --argjson m1 "${CO_MAX_1}" --argjson m0 "${CO_MAX_0}" \
        --argjson p1 "${CO_P99_1}" --argjson p0 "${CO_P99_0}" \
        '{mode:"co", tool:$tool, stop_us:$stop, corrected:{p99_us:$p1,max_us:$m1}, uncorrected:{p99_us:$p0,max_us:$m0}}')"
}

case "${MODE}" in
    open) run_open ;;
    aa) run_aa ;;
    co) run_co ;;
esac

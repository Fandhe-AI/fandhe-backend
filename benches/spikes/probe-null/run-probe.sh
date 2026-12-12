#!/usr/bin/env bash
# Phase P 上限プローブ: fandhe と固定応答サーバ 3 本（tokio / epoll / uring）の
# ワーカ数 × 接続数スイープ。目的・読み方は README.md。
# - 前提: Linux、oha・jq・curl、ビルド済みバイナリ（このスクリプトはビルドしない）
# - 使い方: run-probe.sh [--check-bytes | --render <result.json>]（引数なしでスイープ）
# - 環境変数: SERVERS WORKERS_LIST CONNS_LIST PROBE_DURATION PROBE_WARMUP PROBE_RUNS
#   PROBE_PORT OUT_DIR EXCLUSIVE(=1 で専有ロック+静穏確認) FANDHE_BIN TOKIO_BIN EPOLL_BIN
#   URING_BIN PROBE_TARGET_DIR
# - 終了コード: 0 成功 / 1 失敗 / 2 BLOCKED（専有ロック・静穏が得られない）
# - 注意: oha とサーバは CPU を共有する。ワーカ数が論理 CPU の半分超の点は参考値。
set -euo pipefail

SPIKE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BENCH_ROOT="$(cd "${SPIKE_DIR}/../.." && pwd)"

# common.sh は TARGET_PORT / TARGET_URL をここで決める（既定 3001 を避ける）。
TARGET_PORT="${PROBE_PORT:-3100}"
# shellcheck source=../../lib/common.sh
source "${BENCH_ROOT}/lib/common.sh"
# shellcheck source=../../lib/exclusive.sh
source "${BENCH_ROOT}/lib/exclusive.sh"
# shellcheck source=../../lib/cpu-probe.sh
source "${BENCH_ROOT}/lib/cpu-probe.sh"
# exclusive.sh は `set -e` を付けない契約だが、本スクリプトは -e で動かすため再度有効化する。
set -euo pipefail

SERVERS="${SERVERS:-fandhe tokio epoll uring}"
WORKERS_LIST="${WORKERS_LIST:-1 2 4 8 12}"
CONNS_LIST="${CONNS_LIST:-64 256 1024}"
DURATION="${PROBE_DURATION:-10}"
WARMUP="${PROBE_WARMUP:-2}"
RUNS="${PROBE_RUNS:-1}"
EXCLUSIVE="${EXCLUSIVE:-0}"
# probe 側の実効出力先。明示の PROBE_TARGET_DIR を優先し、無ければ common.sh と同じ順
# （CARGO_TARGET_DIR〔相対は WORKSPACE_ROOT 基準〕→ spike の manifest に対する cargo metadata → ${SPIKE_DIR}/target）で決める。
probe_derive_target_dir() {
    if [ -n "${CARGO_TARGET_DIR:-}" ]; then
        case "${CARGO_TARGET_DIR}" in
            /*) printf '%s\n' "${CARGO_TARGET_DIR}" ;;
            *) printf '%s\n' "${WORKSPACE_ROOT}/${CARGO_TARGET_DIR}" ;;
        esac
        return 0
    fi
    local dir=""
    if command -v cargo >/dev/null 2>&1 && command -v jq >/dev/null 2>&1; then
        dir="$(cargo metadata --format-version 1 --no-deps --manifest-path "${SPIKE_DIR}/Cargo.toml" 2>/dev/null \
            | jq -r '.target_directory // empty' 2>/dev/null || true)"
    fi
    printf '%s\n' "${dir:-${SPIKE_DIR}/target}"
}
PROBE_TARGET_DIR="${PROBE_TARGET_DIR:-$(probe_derive_target_dir)}"
FANDHE_BIN="${FANDHE_BIN:-${BENCH_TARGET_DIR}/release/examples/core-bench}"
TOKIO_BIN="${TOKIO_BIN:-${PROBE_TARGET_DIR}/release/probe-tokio}"
EPOLL_BIN="${EPOLL_BIN:-${PROBE_TARGET_DIR}/release/probe-epoll}"
URING_BIN="${URING_BIN:-${PROBE_TARGET_DIR}/release/probe-uring}"
BIND_ADDR_VALUE="${TARGET_HOST}:${TARGET_PORT}"
# TARGET_URL は common.sh で独立に上書きできる。本スクリプトのサーバ起動は common.sh の
# start_server（同様のアドレス整合性検証を持つ）を通らないため、ここで同じ検証を行う。
# 食い違うと別の稼働サーバをヘルスチェック・oha が測り、CPU は今回起動した pid から採る不整合になる。
if [ "${TARGET_URL}" != "http://${BIND_ADDR_VALUE}" ]; then
    echo "エラー: TARGET_URL（${TARGET_URL}）が起動先 http://${BIND_ADDR_VALUE} と一致しません。" >&2
    echo "        サーバは ${BIND_ADDR_VALUE} にバインドされるため、TARGET_URL は指定しないか同じ値に揃えてください" >&2
    exit 2
fi
# oha が deadline で打ち切った in-flight 要求は正常な計測終端として扱う（エラー計上しない）。
DEADLINE_ERR="aborted due to deadline"

# --- 引数 ---------------------------------------------------------------------------------

MODE="sweep"
RENDER_INPUT=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --check-bytes) MODE="check-bytes" ;;
        --render)
            MODE="render"
            RENDER_INPUT="${2:-}"
            shift
            ;;
        -h | --help)
            sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "エラー: 不明な引数 $1（--help 参照）" >&2
            exit 1
            ;;
    esac
    shift
done

# --- Markdown 生成（JSON が正本、md はそこから作る） ------------------------------------------

render_markdown() {
    local json="$1"
    jq -r '
      def median: sort | if length == 0 then null
                         elif length % 2 == 1 then .[(length / 2) | floor]
                         else (.[length / 2 - 1] + .[length / 2]) / 2 end;
      def fmt($d): if . == null then "-" else (. * pow(10; $d) | round / pow(10; $d) | tostring) end;
      def kfmt: if . == null then "-" else ((. / 1000) | round | tostring) + "k" end;
      # (server, workers, conns) ごとに有効な run の中央値へ集約する。
      def agg: group_by([.server, .workers, .conns])
        | map({
            server: .[0].server, workers: .[0].workers, conns: .[0].conns,
            runs: length, valid_runs: (map(select(.valid)) | length),
            rps: (map(select(.valid) | .rps) | median),
            us_per_req: (map(select(.valid) | .server_cpu_us_per_req) | median),
            machine_us_per_req: (map(select(.valid) | .machine_cpu_us_per_req) | median),
            server_cores: (map(select(.valid) | .server_cores) | median),
            worker_util: (map(select(.valid) | .worker_util) | median),
            oha_cores: (map(select(.valid) | .oha_cores) | median),
            machine_busy_pct: (map(select(.valid) | .machine.busy_pct) | median),
            softirq_pct: (map(select(.valid) | .machine.softirq_pct) | median),
            p99_ms: (map(select(.valid) | .p99_ms) | median),
            reasons: (map(select(.valid | not) | .invalid_reason) | unique)
          });
      . as $doc
      | ($doc.points | agg) as $a
      | ($doc.sweep.servers) as $servers
      | ($a | map(.workers) | unique) as $ws
      | ($a | map(.conns) | unique) as $cs
      | ($doc.environment.ncpu) as $ncpu
      | [
        "# Phase P 上限プローブ結果",
        "",
        "> **注意**: 負荷生成（oha）とサーバが同じマシンの CPU を共有する同一機計測。得られるのは相対差の粗い上限だけで、絶対値は参考にならない。",
        "> ワーカ数が論理 CPU 数 (\($ncpu)) の半分を超える点（`*` 印）は、負荷生成と CPU を奪い合う参考値として読む。",
        "> 各点は \($doc.sweep.duration_s) 秒計測（ウォームアップ \($doc.sweep.warmup_s) 秒）・RUNS=\($doc.sweep.runs)。`valid` でない run（非 2xx・接続エラー・サーバ異常）は集約から除外し、下表末尾に理由を列挙する。",
        "",
        "## 環境",
        "",
        "| 項目 | 値 |",
        "|---|---|",
        "| コミット | `\($doc.environment.commit)`（dirty: \($doc.environment.dirty)） |",
        "| kernel / arch | \($doc.environment.kernel) / \($doc.environment.arch) |",
        "| CPU | \($doc.environment.cpu_model)（論理 \($ncpu)） |",
        "| 実行環境 | \($doc.environment.virtualization) |",
        "| oha / jq / rustc | \($doc.environment.oha) / \($doc.environment.jq) / \($doc.environment.rustc) |",
        "| tokio / monoio | \($doc.environment.tokio) / \($doc.environment.monoio) |",
        "| governor | \($doc.environment.governor) |",
        "| ulimit -n | \($doc.environment.ulimit_n) |",
        "| io_uring 版 | \($doc.io_uring.status)\(if $doc.io_uring.reason != "" then "（\($doc.io_uring.reason)）" else "" end) |",
        "| perf | \($doc.perf.status)\(if $doc.perf.reason != "" then "（\($doc.perf.reason)）" else "" end) |",
        ""
      ]
      + (
        $cs | map(. as $c |
          [
            "## 接続数 c=\($c)",
            "",
            "### RPS（千）",
            "",
            "| workers | " + ($servers | join(" | ")) + " |",
            "|---:|" + ($servers | map("---:") | join("|")) + "|"
          ]
          + ($ws | map(. as $w |
              "| \($w)\(if $w * 2 > $ncpu then "*" else "" end) | "
              + ($servers | map(. as $s | ($a | map(select(.server == $s and .workers == $w and .conns == $c)) | .[0].rps) | kfmt) | join(" | ")) + " |"))
          + [
            "",
            "### サーバのリクエストあたり CPU（µs、utime+stime ÷ 完了数。小さいほど良い）",
            "",
            "| workers | " + ($servers | join(" | ")) + " |",
            "|---:|" + ($servers | map("---:") | join("|")) + "|"
          ]
          + ($ws | map(. as $w |
              "| \($w)\(if $w * 2 > $ncpu then "*" else "" end) | "
              + ($servers | map(. as $s | ($a | map(select(.server == $s and .workers == $w and .conns == $c)) | .[0].us_per_req) | fmt(2)) | join(" | ")) + " |"))
          + [
            "",
            "### 飽和の目安（サーバが使ったコア数 / ワーカ数。1.0 に近いほどワーカが飽和。oha のコア数・マシン全体の busy%）",
            "",
            "| workers | " + ($servers | join(" | ")) + " |",
            "|---:|" + ($servers | map("---:") | join("|")) + "|"
          ]
          + ($ws | map(. as $w |
              "| \($w)\(if $w * 2 > $ncpu then "*" else "" end) | "
              + ($servers | map(. as $s | ($a | map(select(.server == $s and .workers == $w and .conns == $c)) | .[0]) as $p
                  | if $p == null or $p.rps == null then "-"
                    else "\($p.worker_util | fmt(2)) / oha \($p.oha_cores | fmt(2)) / m \($p.machine_busy_pct | fmt(0))%" end) | join(" | ")) + " |"))
          + [""]
        ) | add
      )
      + [
        "## 無効だった run",
        ""
      ]
      + (($a | map(select(.reasons | length > 0))) as $bad
         | if ($bad | length) == 0 then ["なし"]
           else $bad | map("- \(.server) workers=\(.workers) c=\(.conns): \(.reasons | join(", "))（有効 \(.valid_runs)/\(.runs) run）") end)
      + [
        "",
        "## 判定（手で埋める）",
        "",
        "計画の分岐表のどれに当たるかを、上の表（特にワーカ数 1・2・4 の点）から記入する。",
        "",
        "| 結果 | 該当 | 根拠（数値） |",
        "|---|---|---|",
        "| fandhe が tokio 版に近く、tokio 版が epoll 版に近い | | |",
        "| fandhe と tokio 版の差が大きい（L1 優先） | | |",
        "| tokio 版と epoll 版の差が大きい（L3 優先） | | |",
        "| io_uring 版が epoll 版より大きく速い（L5 昇格を議論） | | |",
        "| io_uring 版と epoll 版の差が小さい（L5 打ち切り候補） | | |",
        "| ワーカ数の曲線が早く寝る（共有状態の競合を調べる） | | |"
      ]
      | join("\n")
    ' "${json}"
}

if [ "${MODE}" = "render" ]; then
    if [ -z "${RENDER_INPUT}" ] || [ ! -f "${RENDER_INPUT}" ]; then
        echo "エラー: --render には存在する result.json を指定してください" >&2
        exit 1
    fi
    render_markdown "${RENDER_INPUT}"
    exit 0
fi

# --- 前提検査 -------------------------------------------------------------------------------

if [ "$(uname -s)" != "Linux" ]; then
    echo "エラー: Linux 専用です（/proc・io_uring を使う）。macOS では docker 内で実行してください" >&2
    exit 1
fi
check_dependencies
validate_integer "${DURATION}" "PROBE_DURATION"
validate_integer "${WARMUP}" "PROBE_WARMUP"
validate_integer "${RUNS}" "PROBE_RUNS"
validate_integer "${TARGET_PORT}" "PROBE_PORT"
if [ "${DURATION}" -lt 1 ] || [ "${RUNS}" -lt 1 ]; then
    echo "エラー: DURATION・RUNS は 1 以上にしてください" >&2
    exit 1
fi
for w in ${WORKERS_LIST}; do validate_integer "${w}" "WORKERS_LIST の要素"; done
for c in ${CONNS_LIST}; do validate_integer "${c}" "CONNS_LIST の要素"; done
for s in ${SERVERS}; do
    case "${s}" in
        fandhe | tokio | epoll | uring) ;;
        *)
            echo "エラー: 不明な SERVERS 要素 ${s}（fandhe tokio epoll uring）" >&2
            exit 1
            ;;
    esac
done

server_bin() {
    case "$1" in
        fandhe) echo "${FANDHE_BIN}" ;;
        tokio) echo "${TOKIO_BIN}" ;;
        epoll) echo "${EPOLL_BIN}" ;;
        uring) echo "${URING_BIN}" ;;
    esac
}

NCPU="$(nproc)"
# /proc/stat の CPU 数（ホスト全体。コンテナでも cgroup・affinity を反映しない）。
NCPU_STAT="$(grep -c '^cpu[0-9]' /proc/stat)"
CLK_TCK="$(getconf CLK_TCK)"
OUT_DIR="${OUT_DIR:-${SPIKE_DIR}/out/$(date -u +%Y%m%dT%H%M%SZ)}"
mkdir -p "${OUT_DIR}/raw"
trap stop_server EXIT

# --- サーバ起動・停止 -----------------------------------------------------------------------

# workers を env で渡して起動する（fandhe は TOKIO_WORKER_THREADS、probe は PROBE_WORKERS。
# 両方を常に渡しても無害）。SERVER_PID に記録する。
start_probe_server() {
    local server="$1" workers="$2" bin
    bin="$(server_bin "${server}")"
    BIND_ADDR="${BIND_ADDR_VALUE}" TOKIO_WORKER_THREADS="${workers}" PROBE_WORKERS="${workers}" \
        "${bin}" >"${OUT_DIR}/raw/server-${server}.log" 2>&1 &
    SERVER_PID="$!"
}

# --- io_uring 可否・perf 可否の事前確認 ----------------------------------------------------------

IO_URING_STATUS="ok"
IO_URING_REASON=""
check_io_uring() {
    if [ ! -x "${URING_BIN}" ]; then
        IO_URING_STATUS="BLOCKED"
        IO_URING_REASON="probe-uring が見つからない（${URING_BIN}）"
        return
    fi
    local err
    if ! err="$("${URING_BIN}" --check 2>&1)"; then
        IO_URING_STATUS="BLOCKED"
        local disabled="n/a"
        [ -r /proc/sys/kernel/io_uring_disabled ] && disabled="$(cat /proc/sys/kernel/io_uring_disabled)"
        IO_URING_REASON="${err}; io_uring_disabled=${disabled}; kernel=$(uname -r)"
    fi
}

PERF_STATUS="SKIP"
PERF_REASON=""
check_perf() {
    if ! command -v perf >/dev/null 2>&1; then
        PERF_REASON="perf が無い"
        return
    fi
    local out
    out="$(perf stat -x, -e cycles:u,cycles:k -- true 2>&1 || true)"
    if printf '%s' "${out}" | grep -qi 'not supported\|not counted\|permission\|error\|no such'; then
        PERF_REASON="PMU イベントを取れない: $(printf '%s' "${out}" | head -n1 | cut -c1-160)"
        return
    fi
    PERF_STATUS="ok"
}

# --- 応答バイト列の一致確認（--check-bytes） ------------------------------------------------------

# 生ソケットで keep-alive の 2 リクエストを同一接続に順に送り、応答バイト列を保存する。
# 戻り値: 0 = 2 回とも応答あり
raw_exchange() {
    local out1="$1" out2="$2"
    local req=$'GET /health HTTP/1.1\r\nHost: probe\r\n\r\n'
    exec 3<>"/dev/tcp/${TARGET_HOST}/${TARGET_PORT}" || return 1
    printf '%s' "${req}" >&3
    timeout 0.5 cat <&3 >"${out1}" || true
    printf '%s' "${req}" >&3 2>/dev/null || true
    timeout 0.5 cat <&3 >"${out2}" || true
    exec 3<&- 3>&-
    [ -s "${out1}" ] && [ -s "${out2}" ]
}

run_check_bytes() {
    local ref="" ok=1 server
    : >"${OUT_DIR}/bytes-check.txt"
    for server in ${SERVERS}; do
        if [ "${server}" = "uring" ] && [ "${IO_URING_STATUS}" != "ok" ]; then
            echo "BLOCKED: uring（${IO_URING_REASON}）" | tee -a "${OUT_DIR}/bytes-check.txt"
            continue
        fi
        local bin
        bin="$(server_bin "${server}")"
        if [ ! -x "${bin}" ]; then
            echo "FAIL: ${server} のバイナリが見つからない（${bin}）" | tee -a "${OUT_DIR}/bytes-check.txt"
            ok=0
            continue
        fi
        start_probe_server "${server}" 1
        if ! wait_for_health 5000 >/dev/null; then
            echo "FAIL: ${server} が起動しない" | tee -a "${OUT_DIR}/bytes-check.txt"
            stop_server
            ok=0
            continue
        fi
        local r1="${OUT_DIR}/raw/bytes-${server}-1.bin" r2="${OUT_DIR}/raw/bytes-${server}-2.bin"
        if ! raw_exchange "${r1}" "${r2}"; then
            echo "FAIL: ${server} は同一接続の 2 リクエスト目に応答しない（keep-alive 不成立）" | tee -a "${OUT_DIR}/bytes-check.txt"
            ok=0
        fi
        # 参考表示（curl 経由のヘッダ付き応答）。
        curl -si "${TARGET_URL}/health" >"${OUT_DIR}/raw/bytes-${server}-curl.txt" || true
        stop_server
        SERVER_PID=""
        if [ -z "${ref}" ]; then
            ref="${r1}"
            echo "基準: ${server}（$(wc -c <"${r1}") バイト）" | tee -a "${OUT_DIR}/bytes-check.txt"
            od -c "${r1}" | tee -a "${OUT_DIR}/bytes-check.txt"
        fi
        if cmp -s "${ref}" "${r1}" && cmp -s "${r1}" "${r2}"; then
            echo "OK: ${server} の応答は基準と一致（1・2 回目とも）" | tee -a "${OUT_DIR}/bytes-check.txt"
        else
            echo "FAIL: ${server} の応答が基準と不一致" | tee -a "${OUT_DIR}/bytes-check.txt"
            ok=0
        fi
    done
    [ "${ok}" -eq 1 ]
}

# fandhe が先頭にいないと基準が fandhe にならないため、check-bytes は fandhe を先頭に並べ替える。
if [ "${MODE}" = "check-bytes" ]; then
    check_io_uring
    ordered=""
    case " ${SERVERS} " in *" fandhe "*) ordered="fandhe" ;; esac
    for s in ${SERVERS}; do [ "${s}" = "fandhe" ] || ordered="${ordered} ${s}"; done
    SERVERS="${ordered# }"
    if run_check_bytes; then
        echo "応答バイト列の一致確認: PASS（出力: ${OUT_DIR}/bytes-check.txt）"
        exit 0
    fi
    echo "応答バイト列の一致確認: FAIL（出力: ${OUT_DIR}/bytes-check.txt）" >&2
    exit 1
fi

# --- 計測 ----------------------------------------------------------------------------------

# サーバ以外が先に必要な資源の確認。fd 上限は接続数の最大値 + 余裕が要る（サーバ・oha とも）。
MAX_CONNS=0
for c in ${CONNS_LIST}; do [ "${c}" -gt "${MAX_CONNS}" ] && MAX_CONNS="${c}"; done
ulimit -n "$(ulimit -Hn)" 2>/dev/null || true
ULIMIT_N="$(ulimit -n)"

check_io_uring
check_perf
echo "io_uring: ${IO_URING_STATUS} ${IO_URING_REASON}" >&2
echo "perf: ${PERF_STATUS} ${PERF_REASON}" >&2
echo "ulimit -n: ${ULIMIT_N}（最大接続数 ${MAX_CONNS}）" >&2

if [ "${EXCLUSIVE}" = "1" ]; then
    if ! acquire_exclusive_lock; then
        echo "BLOCKED: 専有ロックを取得できない" >&2
        exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
    fi
    if ! wait_for_quiescence; then
        echo "BLOCKED: 静穏を確認できない（loadavg または cargo/rustc/oha が稼働中）" >&2
        exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
    fi
fi

# /proc/stat 先頭行を "user nice system idle iowait irq softirq steal" の 8 値で返す
# （bash 組み込みのみ。計測窓の中で子プロセスを増やさない）。
read_stat8() {
    local line
    read -r line </proc/stat
    # shellcheck disable=SC2086
    set -- ${line}
    echo "$2 $3 $4 $5 $6 $7 $8 $9"
}

# /proc/uptime の第 1 値（起動からの秒、単調時計）。経過時間の直接計測に使う。
# /proc/stat はホスト全 CPU の値なので、経過時間を nproc（affinity・cgroup 反映）で割って
# 換算すると両者が食い違う環境でコア数を過小表示する。そのため換算に CPU 数を使わない。
read_uptime() {
    local up _rest
    read -r up _rest </proc/uptime
    echo "${up}"
}

# 1 点を計測して JSONL を 1 行追記する。
# 引数: server workers conns run
measure_point() {
    local server="$1" workers="$2" conns="$3" run="$4"
    local tag="${server}-w${workers}-c${conns}-r${run}"
    local bin reason=""
    bin="$(server_bin "${server}")"
    local record_base
    record_base="$(jq -n --arg s "${server}" --argjson w "${workers}" --argjson c "${conns}" --argjson r "${run}" \
        '{server: $s, workers: $w, conns: $c, run: $r}')"

    emit_invalid() {
        jq -n -c --argjson base "${record_base}" --arg reason "$1" '$base + {valid: false, invalid_reason: $reason}' \
            >>"${OUT_DIR}/points.jsonl"
        echo "  INVALID ${tag}: $1" >&2
    }

    if [ "${server}" = "uring" ] && [ "${IO_URING_STATUS}" != "ok" ]; then
        emit_invalid "BLOCKED: io_uring を使えない"
        return 0
    fi
    if [ ! -x "${bin}" ]; then
        emit_invalid "バイナリが見つからない: ${bin}"
        return 0
    fi
    if [ "${ULIMIT_N}" != "unlimited" ] && [ "${ULIMIT_N}" -lt $((conns + 100)) ]; then
        emit_invalid "ulimit -n (${ULIMIT_N}) が接続数 ${conns} に対して不足"
        return 0
    fi

    start_probe_server "${server}" "${workers}"
    if ! wait_for_health 5000 >/dev/null 2>&1; then
        stop_server
        SERVER_PID=""
        emit_invalid "サーバが起動しない（${OUT_DIR}/raw/server-${server}.log 参照）"
        return 0
    fi
    local pid="${SERVER_PID}" threads
    if ! threads="$(find "/proc/${pid}/task" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l)" || [ "${threads}" -eq 0 ]; then
        stop_server
        SERVER_PID=""
        emit_invalid "スレッド情報を読めない（サーバが終了した可能性）"
        return 0
    fi

    # ウォームアップ（結果は捨てる）。
    if [ "${WARMUP}" -gt 0 ]; then
        oha -z "${WARMUP}s" -c "${conns}" --no-tui --output-format json "${TARGET_URL}/health" >/dev/null 2>&1 || true
    fi

    local perf_pid="" perf_out="${OUT_DIR}/raw/perf-${tag}.csv"
    local st0 st1 srv0 srv1 kid0 kid1 up0 up1
    up0="$(read_uptime)"
    st0="$(read_stat8)"
    srv0="$(probe_read_pid_jiffies "${pid}")" || srv0=""
    kid0="$(probe_read_self_children_jiffies)" || kid0=""
    if [ -z "${srv0}" ] || [ -z "${kid0}" ]; then
        stop_server
        SERVER_PID=""
        emit_invalid "計測開始前に CPU jiffies を読めない（サーバが終了した可能性）"
        return 0
    fi
    if [ "${PERF_STATUS}" = "ok" ]; then
        perf stat -x, -e cycles:u,cycles:k -p "${pid}" -o "${perf_out}" -- sleep "${DURATION}" >/dev/null 2>&1 &
        perf_pid="$!"
    fi
    local oha_json="${OUT_DIR}/raw/oha-${tag}.json" oha_status=0
    oha -z "${DURATION}s" -c "${conns}" --no-tui --output-format json "${TARGET_URL}/health" >"${oha_json}" 2>"${OUT_DIR}/raw/oha-${tag}.err" || oha_status=$?
    st1="$(read_stat8)"
    up1="$(read_uptime)"
    # 計測中にサーバが終了すると読み取りが失敗する。set -e で全体を止めず、空値のまま
    # 後段の判定（emit_invalid）へ進める。
    srv1="$(probe_read_pid_jiffies "${pid}")" || srv1=""
    kid1="$(probe_read_self_children_jiffies)" || kid1=""
    if [ -n "${perf_pid}" ]; then
        wait "${perf_pid}" 2>/dev/null || true
    fi

    local alive=1
    kill -0 "${pid}" 2>/dev/null || alive=0
    stop_server
    SERVER_PID=""

    if [ "${oha_status}" -ne 0 ] || ! jq -e '.summary' "${oha_json}" >/dev/null 2>&1; then
        emit_invalid "oha が失敗した（exit ${oha_status}）"
        return 0
    fi
    if [ -z "${srv0}" ] || [ -z "${srv1}" ] || [ -z "${kid0}" ] || [ -z "${kid1}" ]; then
        emit_invalid "CPU jiffies を読めない（サーバ ${srv0:-?}/${srv1:-?}、oha ${kid0:-?}/${kid1:-?}）"
        return 0
    fi
    if [ "${alive}" -eq 0 ]; then
        reason="計測中にサーバが終了した"
    fi

    # perf の生値（-x, 形式: value,unit,event,...）。取れなければ null。
    local perf_u="null" perf_k="null"
    if [ -n "${perf_pid}" ] && [ -s "${perf_out}" ]; then
        local u k
        u="$(awk -F, '$3 ~ /cycles:u/ { print $1 }' "${perf_out}" | head -n1)"
        k="$(awk -F, '$3 ~ /cycles:k/ { print $1 }' "${perf_out}" | head -n1)"
        [[ "${u}" =~ ^[0-9]+$ ]] && perf_u="${u}"
        [[ "${k}" =~ ^[0-9]+$ ]] && perf_k="${k}"
    fi

    jq -n -c \
        --argjson base "${record_base}" \
        --slurpfile oha "${oha_json}" \
        --arg st0 "${st0}" --arg st1 "${st1}" \
        --argjson srv0 "${srv0}" --argjson srv1 "${srv1}" \
        --argjson kid0 "${kid0}" --argjson kid1 "${kid1}" \
        --argjson clk "${CLK_TCK}" --argjson ncpu "${NCPU}" --argjson ncpu_stat "${NCPU_STAT}" \
        --argjson up0 "${up0}" --argjson up1 "${up1}" \
        --argjson threads "${threads}" --arg reason "${reason}" --arg deadline "${DEADLINE_ERR}" \
        --argjson perf_u "${perf_u}" --argjson perf_k "${perf_k}" '
        ($oha[0]) as $o
        | ($st0 | split(" ") | map(tonumber)) as $a
        | ($st1 | split(" ") | map(tonumber)) as $b
        | [range(0; 8) | $b[.] - $a[.]] as $d
        | ($d | add) as $total
        | (($up1 - $up0) * $clk) as $wall
        | ($total - $d[3] - $d[4]) as $busy
        | ($o.statusCodeDistribution // {}) as $sc
        | ([$sc | to_entries[] | .value] | add // 0) as $reqs
        | ([$sc | to_entries[] | select(.key | test("^2") | not) | .value] | add // 0) as $non2xx
        | ([($o.errorDistribution // {}) | to_entries[] | select(.key != $deadline) | .value] | add // 0) as $errs
        | ($srv1 - $srv0) as $srvj
        | ($kid1 - $kid0) as $kidj
        | $base + {
            valid: ($reason == "" and $reqs > 0 and $non2xx == 0 and $errs == 0),
            invalid_reason: (
              if $reason != "" then $reason
              elif $reqs == 0 then "完了した要求が 0 件"
              elif $non2xx > 0 then "非 2xx が \($non2xx) 件"
              elif $errs > 0 then "接続エラー等が \($errs) 件"
              else "" end),
            rps: $o.summary.requestsPerSec,
            requests: $reqs, non2xx: $non2xx, errors: $errs,
            p50_ms: (($o.latencyPercentiles.p50 // null) | if . == null then null else . * 1000 end),
            p99_ms: (($o.latencyPercentiles.p99 // null) | if . == null then null else . * 1000 end),
            oha_duration_s: $o.summary.total,
            server_threads: $threads,
            server_cpu_ms: ($srvj * 1000 / $clk),
            server_cpu_us_per_req: (if $reqs > 0 then ($srvj * 1000000 / $clk / $reqs) else null end),
            server_cores: (if $wall > 0 then $srvj / $wall else null end),
            worker_util: (if $wall > 0 then ($srvj / $wall) / $base.workers else null end),
            oha_cpu_ms: ($kidj * 1000 / $clk),
            oha_cores: (if $wall > 0 then $kidj / $wall else null end),
            machine_cpu_us_per_req: (if $reqs > 0 then ($busy * 1000000 / $clk / $reqs) else null end),
            machine: {
              ncpu: $ncpu, ncpu_stat: $ncpu_stat, window_jiffies: $total, elapsed_s: ($up1 - $up0),
              delta_jiffies: {user: $d[0], nice: $d[1], system: $d[2], idle: $d[3], iowait: $d[4], irq: $d[5], softirq: $d[6], steal: $d[7]},
              busy_pct: (if $total > 0 then 100 * $busy / $total else null end),
              user_pct: (if $total > 0 then 100 * ($d[0] + $d[1]) / $total else null end),
              system_pct: (if $total > 0 then 100 * $d[2] / $total else null end),
              softirq_pct: (if $total > 0 then 100 * ($d[5] + $d[6]) / $total else null end)
            },
            perf: (if $perf_u == null and $perf_k == null then null
                   else {cycles_user: $perf_u, cycles_kernel: $perf_k,
                         user_kernel_ratio: (if ($perf_k // 0) > 0 then ($perf_u / $perf_k) else null end)} end)
          }' >>"${OUT_DIR}/points.jsonl"
}

: >"${OUT_DIR}/points.jsonl"
echo "出力先: ${OUT_DIR}" >&2
snapshot_environment before >"${OUT_DIR}/raw/env-before.txt"

for workers in ${WORKERS_LIST}; do
    for conns in ${CONNS_LIST}; do
        for run in $(seq 1 "${RUNS}"); do
            for server in ${SERVERS}; do
                echo "計測: workers=${workers} conns=${conns} run=${run} server=${server}" >&2
                measure_point "${server}" "${workers}" "${conns}" "${run}"
            done
        done
    done
done

snapshot_environment after >"${OUT_DIR}/raw/env-after.txt"

# --- 環境情報と最終 JSON ---------------------------------------------------------------------

tool_version() { "$@" 2>&1 | head -n1 || echo "n/a"; }
cargo_lock_version() {
    local name="$1" lock="${SPIKE_DIR}/Cargo.lock"
    [ -f "${lock}" ] || { echo "n/a"; return; }
    awk -v n="${name}" '$0 == "name = \"" n "\"" { getline; gsub(/version = |"/, ""); print; exit }' "${lock}"
}
cpu_model="$(awk -F': ' '/model name|Model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || true)"
[ -n "${cpu_model}" ] || cpu_model="$(lscpu 2>/dev/null | awk -F': +' '/Model name/ { print $2; exit }' || true)"
[ -n "${cpu_model}" ] || cpu_model="unknown"
virt="bare-metal-or-unknown"
if [ -f /.dockerenv ] || grep -qE 'docker|containerd|kubepods' /proc/1/cgroup 2>/dev/null; then
    virt="container（Docker 等。VM 上の可能性あり）"
fi
governor="n/a"
[ -r /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor ] && governor="$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)"
dirty="false"
[ -n "$(git -C "${BENCH_ROOT}" status --porcelain 2>/dev/null || true)" ] && dirty="true"

jq -s \
    --arg commit "$(git -C "${BENCH_ROOT}" rev-parse HEAD 2>/dev/null || echo unknown)" \
    --arg dirty "${dirty}" --arg kernel "$(uname -r)" --arg arch "$(uname -m)" \
    --arg cpu "${cpu_model}" --argjson ncpu "${NCPU}" --arg virt "${virt}" --arg governor "${governor}" \
    --arg oha "$(tool_version oha --version)" --arg jqv "$(tool_version jq --version)" \
    --arg rustc "$(tool_version rustc --version)" \
    --arg tokio "$(cargo_lock_version tokio)" --arg monoio "$(cargo_lock_version monoio)" \
    --arg ulimit "${ULIMIT_N}" --arg somaxconn "$(cat /proc/sys/net/core/somaxconn 2>/dev/null || echo n/a)" \
    --arg servers "${SERVERS}" --arg workers "${WORKERS_LIST}" --arg conns "${CONNS_LIST}" \
    --argjson duration "${DURATION}" --argjson warmup "${WARMUP}" --argjson runs "${RUNS}" \
    --arg exclusive "${EXCLUSIVE}" \
    --arg uring_status "${IO_URING_STATUS}" --arg uring_reason "${IO_URING_REASON}" \
    --arg perf_status "${PERF_STATUS}" --arg perf_reason "${PERF_REASON}" \
    --arg created "$(date -u +%Y-%m-%dT%H:%M:%SZ)" '
    {
      schema: "probe-null/v1",
      created_utc: $created,
      environment: {
        commit: $commit, dirty: $dirty, kernel: $kernel, arch: $arch, cpu_model: $cpu, ncpu: $ncpu,
        virtualization: $virt, governor: $governor, oha: $oha, jq: $jqv, rustc: $rustc,
        tokio: $tokio, monoio: $monoio, ulimit_n: $ulimit, somaxconn: $somaxconn,
        exclusive_lock: ($exclusive == "1")
      },
      sweep: {
        servers: ($servers | split(" ") | map(select(length > 0))),
        workers: ($workers | split(" ") | map(select(length > 0) | tonumber)),
        conns: ($conns | split(" ") | map(select(length > 0) | tonumber)),
        duration_s: $duration, warmup_s: $warmup, runs: $runs
      },
      io_uring: {status: $uring_status, reason: $uring_reason},
      perf: {status: $perf_status, reason: $perf_reason},
      points: .
    }' "${OUT_DIR}/points.jsonl" >"${OUT_DIR}/result.json"

render_markdown "${OUT_DIR}/result.json" >"${OUT_DIR}/result.md"
echo "完了: ${OUT_DIR}/result.json ${OUT_DIR}/result.md" >&2

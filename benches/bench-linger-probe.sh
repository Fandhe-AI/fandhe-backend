#!/usr/bin/env bash
# 閉じる前の探り読みが短命接続に与える影響の計測（イシュー #1495）。手動専用・CI に配線しない。
#
# 読み捨て有効（既定。`LINGER_PROBE=on`）と無効（`linger_timeout(0)`。`off`）を、同じバイナリで
# 交互に測る。腕は on-a / off / on-b（on-b は A/A 番兵）。負荷の形は close11（HTTP/1.1 +
# `Connection: close`）と http10 で、どちらもサーバが閉じる経路になる。窓は件数（REQS）で区切る
# （時間で区切ると一時ポートが尽きる）。既存の窓は飛ばすので打ち切られても再開できる。
#
# 使い方: build / `CELL=close11:16 OUT_DIR=<絶対パス> run`（1 セル 1 回）/ `summarize <OUT_DIR>`
# 環境変数（run）: PAIRS=5（3 以上）REQS=6000 WARMUP_REQS=500 DRAIN_MAX=120 DRAIN_THRESHOLD=200
#   DRAIN_FALLBACK_SECS（TIME_WAIT を数えられないときの固定待ち。既定 macOS 2 * msl + 2 / Linux 62）TARGET_PORT=3020
#   LINGER_PROBE_BIN（絶対パス）。詳細は benches/README.md の「bench-linger-probe.sh」節
# 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・ガード違反 / 3 INCONCLUSIVE（summarize）
# 手動専用・CI に配線しない。負荷の宛先は自分で起動したループバックのサーバだけ。sysctl は読むだけ。

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TARGET_PORT="${TARGET_PORT:-3020}"
# shellcheck source=lib/common.sh
source "${HERE}/lib/common.sh"

MANIFEST="${HERE}/linger-probe/Cargo.toml"
BIN_NAME="linger-probe-bench"

usage() {
    sed -n '2,14p' "${BASH_SOURCE[0]}" >&2
    exit 2
}

resolve_bin() {
    if [ -n "${LINGER_PROBE_BIN:-}" ]; then
        case "${LINGER_PROBE_BIN}" in
            /*) ;;
            *) echo "エラー: LINGER_PROBE_BIN は絶対パスで指定してください" >&2; exit 2 ;;
        esac
        printf '%s\n' "${LINGER_PROBE_BIN}"
        return 0
    fi
    local dir
    dir="$(cargo metadata --manifest-path "${MANIFEST}" --no-deps --format-version 1 | jq -r '.target_directory')"
    printf '%s\n' "${dir}/release/${BIN_NAME}"
}

cmd_build() {
    cargo build --release --manifest-path "${MANIFEST}"
}

sysctl_val() {
    sysctl -n "$1" 2>/dev/null || echo "n/a"
}

write_env_json() {
    local out="$1"
    jq -n \
        --arg os "$(uname -sr)" \
        --arg os_ver "$(sw_vers -productVersion 2>/dev/null || echo n/a)" \
        --arg cpu "$(sysctl_val machdep.cpu.brand_string)" \
        --arg cores "$(sysctl_val hw.logicalcpu)" \
        --arg rustc "$(rustc -V)" \
        --arg oha "$(oha --version)" \
        --arg rev "$(git -C "${HERE}" rev-parse HEAD 2>/dev/null || echo n/a)" \
        --arg somaxconn "$(sysctl_val kern.ipc.somaxconn)" \
        --arg port_first "$(sysctl_val net.inet.ip.portrange.first)" \
        --arg port_last "$(sysctl_val net.inet.ip.portrange.last)" \
        --arg msl "$(sysctl_val net.inet.tcp.msl)" \
        '{os: $os, os_version: $os_ver, cpu: $cpu, logical_cores: $cores, rustc: $rustc, oha: $oha,
          git_rev: $rev, somaxconn: $somaxconn, portrange_first: $port_first,
          portrange_last: $port_last, tcp_msl_ms: $msl, cpu_pinning: false, exclusive: false}' >"${out}"
}

load1() {
    uptime | sed -E 's/.*load averages?: *//' | awk '{gsub(",", " "); print $1}'
}

# 指定ポートの TIME_WAIT 数。数えられない環境（netstat / ss が無い・失敗する・権限の制限で
# 1 行も返さない）では -1 を返し、呼び出し側が固定待ちへ落ちる（pipefail で止めない）。
time_wait_count() {
    local port="$1" out
    case "$(uname -s)" in
        Linux)
            command -v ss >/dev/null 2>&1 || { echo -1; return 0; }
            out="$(ss -H -tan state time-wait "( sport = :${port} or dport = :${port} )" 2>/dev/null)" || { echo -1; return 0; }
            printf '%s\n' "${out}" | awk 'NF { n++ } END { print n + 0 }'
            ;;
        *)
            out="$(netstat -an -p tcp 2>/dev/null)" || out=""
            printf '%s\n' "${out}" | awk -v p=".${port}" '
                NF { rows++ }
                $NF == "TIME_WAIT" && (substr($4, length($4) - length(p) + 1) == p || substr($5, length($5) - length(p) + 1) == p) { n++ }
                END { if (rows == 0) print -1; else print n + 0 }' || echo -1
            ;;
    esac
}

# 窓の間に TIME_WAIT が抜けるまで待つ。数えられない環境では 2 * msl + 2 秒を固定で待つ。
wait_drain() {
    local port="$1" start="${SECONDS}" n
    while :; do
        n="$(time_wait_count "${port}")"
        if [ "${n}" -lt 0 ]; then
            sleep "${DRAIN_FALLBACK_SECS}"
            return 0
        fi
        if [ "${n}" -le "${DRAIN_THRESHOLD}" ]; then
            return 0
        fi
        if [ $((SECONDS - start)) -ge "${DRAIN_MAX}" ]; then
            echo "警告: TIME_WAIT が ${n} 件残ったまま ${DRAIN_MAX} 秒経過" >&2
            return 0
        fi
        sleep 1
    done
}

# 形ごとの oha 引数と curl 引数。
shape_args() {
    case "$1" in
        close11) OHA_SHAPE=(-H 'Connection: close'); CURL_SHAPE=(-H 'Connection: close') ;;
        http10) OHA_SHAPE=(--http-version 1.0); CURL_SHAPE=(--http1.0) ;;
    esac
}

smoke_check() {
    local head
    head="$(curl -sS --max-time 3 -D - -o /dev/null "${CURL_SHAPE[@]}" "${TARGET_URL}/health" | tr -d '\r')"
    if ! printf '%s\n' "${head}" | head -n1 | grep -q ' 200'; then
        echo "エラー: smoke 検査で 200 が返りません" >&2
        return 1
    fi
    if ! printf '%s\n' "${head}" | grep -qi '^connection: close'; then
        echo "エラー: smoke 検査で connection: close が返りません（閉じる経路を測れない）" >&2
        return 1
    fi
}

# 起動直後の接続拒否に備えて 3 回まで試す。外れ続けるなら構成の誤りとして止める。
smoke_check_retry() {
    for _ in 1 2 3; do
        if smoke_check; then
            return 0
        fi
        sleep 1
    done
    return 1
}

run_window() {
    local shape="$1" conns="$2" pair="$3" arm="$4" mode="$5" dir="$6"
    local raw="${dir}/${pair}-${arm}.oha.json" win="${dir}/${pair}-${arm}.win.json"
    if [ -f "${win}" ]; then
        return 0
    fi
    wait_drain "${TARGET_PORT}"
    shape_args "${shape}"
    LINGER_PROBE="${mode}" BIND_ADDR="${TARGET_HOST}:${TARGET_PORT}" "${TARGET_BIN}" >/dev/null &
    SERVER_PID="$!"
    wait_for_health 5000 >/dev/null
    smoke_check_retry
    oha -n "${WARMUP_REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >/dev/null 2>&1 || true
    local before after
    before="$(load1)"
    oha -n "${REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >"${raw}"
    after="$(load1)"
    stop_server
    jq --arg cell "${shape}:${conns}" --argjson pair "${pair}" --arg arm "${arm}" \
        --argjson reqs "${REQS}" --arg lb "${before}" --arg la "${after}" '
        ((.statusCodeDistribution // {}) | to_entries) as $sc
        | ((.errorDistribution // {}) | to_entries) as $er
        | (if ($er | length) > 0 then "errors: " + ($er | map("\(.key)=\(.value)") | join(", "))
           elif ($sc | length) != 1 or $sc[0].key != "200" then "status: " + ($sc | map("\(.key)=\(.value)") | join(", "))
           elif $sc[0].value != $reqs then "count: \($sc[0].value) of \($reqs)"
           elif ((.summary.requestsPerSec | type == "number" and . > 0) | not) then "rps: missing or non-positive"
           elif ((.latencyPercentiles.p50 | type == "number" and . > 0) | not) or ((.latencyPercentiles.p99 | type == "number" and . > 0) | not) then "latency: percentiles missing or non-positive"
           else null end) as $why
        | {cell: $cell, pair: $pair, arm: $arm, valid: ($why == null), reason: $why,
           rps: (.summary.requestsPerSec // null),
           p50_ms: ((.latencyPercentiles.p50 // null) | if . == null then null else . * 1000 end),
           p99_ms: ((.latencyPercentiles.p99 // null) | if . == null then null else . * 1000 end),
           load_before: ($lb | tonumber), load_after: ($la | tonumber)}' "${raw}" >"${win}.tmp"
    # 成功したときだけ窓として確定する（失敗で空の窓が残り、再開時に飛ばされるのを防ぐ）
    mv "${win}.tmp" "${win}"
}

cmd_run() {
    local cell="${CELL:-}" out="${OUT_DIR:-}"
    if ! [[ "${cell}" =~ ^(close11|http10):[0-9]+$ ]]; then
        echo "エラー: CELL は <close11|http10>:<同時接続数> の形で指定してください" >&2
        exit 2
    fi
    case "${out}" in
        /*) ;;
        *) echo "エラー: OUT_DIR は絶対パスで必須です" >&2; exit 2 ;;
    esac
    local shape="${cell%%:*}" conns="${cell##*:}"
    PAIRS="${PAIRS:-5}"
    REQS="${REQS:-6000}"
    WARMUP_REQS="${WARMUP_REQS:-500}"
    DRAIN_MAX="${DRAIN_MAX:-120}"
    DRAIN_THRESHOLD="${DRAIN_THRESHOLD:-200}"
    # 固定待ちの既定: macOS は 2 * msl + 2 秒、Linux は TIME_WAIT 固定 60 秒に余裕を足した 62 秒
    local msl_ms fallback
    if [ "$(uname -s)" = Linux ]; then
        fallback=62
    else
        msl_ms="$(sysctl_val net.inet.tcp.msl)"
        [[ "${msl_ms}" =~ ^[0-9]+$ ]] || msl_ms=15000
        fallback=$((msl_ms * 2 / 1000 + 2))
    fi
    DRAIN_FALLBACK_SECS="${DRAIN_FALLBACK_SECS:-${fallback}}"
    local v
    for v in PAIRS REQS WARMUP_REQS DRAIN_MAX DRAIN_THRESHOLD DRAIN_FALLBACK_SECS; do
        validate_integer "${!v}" "${v}"
    done
    validate_integer "${TARGET_PORT}" TARGET_PORT
    if [ "${TARGET_PORT}" -lt 1 ] || [ "${TARGET_PORT}" -gt 65535 ]; then
        echo "エラー: TARGET_PORT は 1〜65535 の整数にしてください" >&2
        exit 2
    fi
    if [ "${REQS}" -lt 1 ]; then
        echo "エラー: REQS は 1 以上が必要です" >&2
        exit 2
    fi
    if [ "${PAIRS}" -lt 3 ]; then
        echo "エラー: PAIRS は 3 以上が必要です" >&2
        exit 2
    fi
    if [ "${conns}" -lt 1 ]; then
        echo "エラー: 同時接続数は 1 以上" >&2
        exit 2
    fi
    if [ "${conns}" -ge 128 ]; then
        echo "警告: 同時接続数 ${conns} は somaxconn（macOS 既定 128）以上。接続エラーで窓が invalid になりうる" >&2
    fi
    case "${TARGET_HOST}" in
        127.0.0.1) ;;
        *) echo "エラー: TARGET_HOST は 127.0.0.1 に限ります（IPv6 は非対応）" >&2; exit 2 ;;
    esac
    if [ "${TARGET_URL}" != "http://${TARGET_HOST}:${TARGET_PORT}" ]; then
        echo "エラー: TARGET_URL の外部指定は受け付けません" >&2
        exit 2
    fi
    check_dependencies
    TARGET_BIN="$(resolve_bin)"
    if [ ! -x "${TARGET_BIN}" ] || [ -d "${TARGET_BIN}" ]; then
        echo "エラー: 計測バイナリが実行できません: ${TARGET_BIN}（先に build を実行）" >&2
        exit 2
    fi
    trap stop_server EXIT

    local dir="${out}/${shape}-${conns}"
    mkdir -p "${dir}"
    [ -f "${out}/env.json" ] || write_env_json "${out}/env.json"
    local orders=("on-a off on-b" "off on-b on-a" "on-b on-a off")
    local pair arm
    for pair in $(seq 1 "${PAIRS}"); do
        for arm in ${orders[$(((pair - 1) % 3))]}; do
            run_window "${shape}" "${conns}" "${pair}" "${arm}" "${arm%%-*}" "${dir}"
        done
    done
    echo "完了: ${cell}（${PAIRS} ペア）→ ${dir}"
}

cmd_summarize() {
    local dir="${1:-}"
    if [ -z "${dir}" ] || [ ! -d "${dir}" ]; then
        usage
    fi
    local summary="${dir}/summary.json" status
    find "${dir}" -name '*.win.json' -print0 | xargs -0 cat | jq -s -f "${HERE}/lib/linger-probe-summary.jq" >"${summary}"
    jq -r '.cells[] | "\(.cell)\tpairs=\(.pairs_valid)/\(.pairs_total)\tverdict=\(.verdict)\trps: \(.rps.ratio_off_over_on_a.median) (W=\(.rps.noise_width_w)) \(.rps.verdict)\tp99: \(.p99_ms.ratio_off_over_on_a.median) (W=\(.p99_ms.noise_width_w)) \(.p99_ms.verdict)"' "${summary}"
    status="$(jq -r '.overall' "${summary}")"
    echo "overall=${status} → ${summary}"
    if [ "${status}" = "inconclusive" ]; then
        exit 3
    fi
}

case "${1:-}" in
    build) cmd_build ;;
    run) cmd_run ;;
    summarize) shift; cmd_summarize "$@" ;;
    *) usage ;;
esac

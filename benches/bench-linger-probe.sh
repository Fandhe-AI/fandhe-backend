#!/usr/bin/env bash
# 閉じる前の探り読みが短命接続に与える影響の計測（イシュー #1495）。計測は手動専用。
#
# 読み捨て有効（既定。`LINGER_PROBE=on`）と無効（`linger_timeout(0)`。`off`）を、同じバイナリで
# 交互に測る。腕は on-a / off / on-b（on-b は A/A 番兵）。負荷の形は close11（HTTP/1.1 +
# `Connection: close`）と http10 で、どちらもサーバが閉じる経路になる。窓は件数（REQS）で区切る
# （時間で区切ると一時ポートが尽きる）。有効な窓は飛ばし invalid の窓は測り直すので、打ち切られても再開できる。
# 再開時はセルごとの OUT_DIR/<形>-<接続数>/run-params.json（バイナリの sha256・セル・ポート・計測パラメータ）が
# 今回と一致しなければ止める。途中で止まった窓（oha の失敗・シグナルなど）は理由つきの invalid として残す。
#
# 使い方: build / `CELL=close11:16 OUT_DIR=<絶対パス> run`（1 セル 1 回）/ `summarize <OUT_DIR>`
# 環境変数（run）: PAIRS=5（3 以上）REQS=6000 WARMUP_REQS=500 DRAIN_MAX=120 DRAIN_THRESHOLD=200
#   DRAIN_FALLBACK_SECS（TIME_WAIT を数えられないときの固定待ち。既定 macOS 2 * msl + 2 / Linux 62）TARGET_PORT=3020
#   LINGER_PROBE_BIN（絶対パス）。詳細は benches/README.md の「bench-linger-probe.sh」節
# 終了コード: 0 成功 / 1 実行失敗（窓は invalid で残す）/ 2 使い方・ガード違反 / 3 inconclusive のセルあり（summarize）
#   / 129・130・143 シグナル（HUP・INT・TERM）で中断（窓は invalid で残す）
# 計測は手動専用（CI では回さない。判定規則と再開時の照合はセルフテストを CI で回す）。負荷の宛先は自分で起動したループバックのサーバだけ。sysctl・/proc は読むだけ。

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TARGET_PORT="${TARGET_PORT:-3020}"
# shellcheck source=lib/common.sh
source "${HERE}/lib/common.sh"
# shellcheck source=lib/sha256.sh
source "${HERE}/lib/sha256.sh"

MANIFEST="${HERE}/linger-probe/Cargo.toml"
BIN_NAME="linger-probe-bench"

usage() {
    sed -n '2,17p' "${BASH_SOURCE[0]}" >&2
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

# ファイルの中身を 1 行で返す。読めなければ n/a。
file_val() {
    if [ -r "$1" ]; then
        tr -s ' \t\n' ' ' <"$1" | sed -E 's/^ +| +$//g'
    else
        echo "n/a"
    fi
}

# 環境記録の各項目を OS ごとに集める（ENV_* に入れる）。Linux は /proc、macOS は sysctl。
collect_env() {
    if [ "$(uname -s)" = Linux ]; then
        local range
        # shellcheck disable=SC1091
        ENV_OS_VER="$( (. /etc/os-release 2>/dev/null && printf '%s\n' "${PRETTY_NAME:-n/a}") || echo n/a)"
        ENV_CPU="$(awk -F': *' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null)"
        ENV_CPU="${ENV_CPU:-n/a}"
        ENV_CORES="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo n/a)"
        ENV_SOMAXCONN="$(file_val /proc/sys/net/core/somaxconn)"
        range="$(file_val /proc/sys/net/ipv4/ip_local_port_range)"
        ENV_PORT_FIRST="${range%% *}"
        ENV_PORT_LAST="${range##* }"
        # Linux の TIME_WAIT は 60 秒固定で msl の設定は無い
        ENV_MSL="n/a"
    else
        ENV_OS_VER="$(sw_vers -productVersion 2>/dev/null || echo n/a)"
        ENV_CPU="$(sysctl_val machdep.cpu.brand_string)"
        ENV_CORES="$(sysctl_val hw.logicalcpu)"
        ENV_SOMAXCONN="$(sysctl_val kern.ipc.somaxconn)"
        ENV_PORT_FIRST="$(sysctl_val net.inet.ip.portrange.first)"
        ENV_PORT_LAST="$(sysctl_val net.inet.ip.portrange.last)"
        ENV_MSL="$(sysctl_val net.inet.tcp.msl)"
    fi
}

# 環境の記録を 1 行の JSON として OUT_DIR/env.jsonl に足す（run の呼び出しごと）。
# 再開やセルの追加で環境が変わっても、各回の環境が開始時刻とセルつきで残る。
append_env_record() {
    local out="$1" cell="$2"
    collect_env
    jq -n -c \
        --arg started "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        --arg cell "${cell}" \
        --arg os "$(uname -sr)" \
        --arg os_ver "${ENV_OS_VER}" \
        --arg cpu "${ENV_CPU}" \
        --arg cores "${ENV_CORES}" \
        --arg rustc "$(rustc -V)" \
        --arg oha "$(oha --version)" \
        --arg rev "$(git -C "${HERE}" rev-parse HEAD 2>/dev/null || echo n/a)" \
        --arg somaxconn "${ENV_SOMAXCONN}" \
        --arg port_first "${ENV_PORT_FIRST}" \
        --arg port_last "${ENV_PORT_LAST}" \
        --arg msl "${ENV_MSL}" \
        '{started_at: $started, cell: $cell, os: $os, os_version: $os_ver, cpu: $cpu, logical_cores: $cores, rustc: $rustc, oha: $oha,
          git_rev: $rev, somaxconn: $somaxconn, portrange_first: $port_first,
          portrange_last: $port_last, tcp_msl_ms: $msl, cpu_pinning: false, exclusive: false}' >>"${out}"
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

# 窓の間に TIME_WAIT が抜けるまで待つ。数えられない環境では 2 * msl + 2 秒を固定で待ち、終わった
# ものとして扱う。DRAIN_MAX 秒たっても閾値を下回らなければ、残数を DRAIN_LEFT に入れて 1 を返す。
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
            echo "警告: TIME_WAIT が ${n} 件残ったまま ${DRAIN_MAX} 秒経過（この窓は測らず invalid にする）" >&2
            DRAIN_LEFT="${n}"
            return 1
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
    # 有効と確定した窓だけ飛ばす。invalid・読めない窓は再開時に測り直す
    if [ -f "${win}" ]; then
        if jq -e '.valid == true' "${win}" >/dev/null 2>&1; then
            return 0
        fi
        rm -f "${win}"
    fi
    if ! wait_drain "${TARGET_PORT}"; then
        # 待ちが終わらない窓は測らず、理由つきの invalid として残す（再開時に測り直す）
        jq -n --arg cell "${shape}:${conns}" --argjson pair "${pair}" --arg arm "${arm}" \
            --argjson reqs "${REQS}" --arg lb "" --arg la "" \
            --arg drain "TIME_WAIT ${DRAIN_LEFT} left after ${DRAIN_MAX}s" --arg abort "" \
            -f "${HERE}/lib/linger-probe-window.jq" >"${win}.tmp"
        mv "${win}.tmp" "${win}"
        return 0
    fi
    # ここから窓の確定までに止まったら、EXIT の trap（on_exit）がこの窓を invalid として残す
    # （WIN_PATH は最後に入れる。途中でシグナルが来ても、欠けた印で記録しようとしない）
    WIN_CELL="${shape}:${conns}"
    WIN_PAIR="${pair}"
    WIN_ARM="${arm}"
    WIN_STAGE="server start"
    WIN_PATH="${win}"
    shape_args "${shape}"
    LINGER_PROBE="${mode}" BIND_ADDR="${TARGET_HOST}:${TARGET_PORT}" "${TARGET_BIN}" >/dev/null &
    SERVER_PID="$!"
    wait_for_health 5000 >/dev/null
    WIN_STAGE="smoke"
    smoke_check_retry
    WIN_STAGE="warmup"
    oha -n "${WARMUP_REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >/dev/null 2>&1 || true
    local before after
    before="$(load1)"
    WIN_STAGE="oha"
    oha -n "${REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >"${raw}"
    after="$(load1)"
    WIN_STAGE="server stop"
    stop_server
    WIN_STAGE="record"
    jq --arg cell "${shape}:${conns}" --argjson pair "${pair}" --arg arm "${arm}" \
        --argjson reqs "${REQS}" --arg lb "${before}" --arg la "${after}" --arg drain "" --arg abort "" \
        -f "${HERE}/lib/linger-probe-window.jq" "${raw}" >"${win}.tmp"
    # 成功したときだけ窓として確定する（失敗で空の窓が残り、再開時に飛ばされるのを防ぐ）
    mv "${win}.tmp" "${win}"
    WIN_PATH=""
}

# 測っている途中の窓（run_window が WIN_* に入れる）。空なら測っていない。
WIN_PATH=""
WIN_CELL=""
WIN_PAIR=""
WIN_ARM=""
WIN_STAGE=""
ABORT_SIGNAL=""

# run の EXIT trap。サーバを止め、途中で止まった窓があれば理由つきの invalid として 1 回だけ書く。
# 印は先に空にするので、trap が重ねて走っても二重に書かない。窓のファイルが既にあれば今回の成功分
# （冒頭で古い窓は消している）なので上書きしない。書き込みは .tmp から mv するので部分書き込みが残らない。
on_exit() {
    local rc=$? win="${WIN_PATH}" why
    WIN_PATH=""
    trap '' HUP INT TERM
    set +e
    stop_server
    if [ -n "${win}" ] && [ ! -f "${win}" ]; then
        if [ -n "${ABORT_SIGNAL}" ]; then
            why="signal ${ABORT_SIGNAL} during ${WIN_STAGE}"
        else
            why="${WIN_STAGE} failed (exit ${rc})"
        fi
        if jq -n --arg cell "${WIN_CELL}" --argjson pair "${WIN_PAIR}" --arg arm "${WIN_ARM}" \
            --argjson reqs "${REQS}" --arg lb "" --arg la "" --arg drain "" --arg abort "${why}" \
            -f "${HERE}/lib/linger-probe-window.jq" >"${win}.tmp" && mv "${win}.tmp" "${win}"; then
            echo "警告: 窓 ${WIN_PAIR}-${WIN_ARM} を中断したので invalid として残しました（aborted: ${why}）" >&2
        else
            rm -f "${win}.tmp"
            echo "警告: 中断した窓 ${WIN_PAIR}-${WIN_ARM} を記録できませんでした（再開時に測り直します）" >&2
        fi
        # 中断したのに成功の終了コードで終わらない
        [ "${rc}" -ne 0 ] || rc=1
    fi
    exit "${rc}"
}

# ファイルの sha256（lib/sha256.sh の sha256_of。sha256sum を優先し、無ければ shasum -a 256）。
# どちらも無ければ止める。
file_sha256() {
    if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1; then
        echo "エラー: sha256sum も shasum も見つかりません" >&2
        exit 1
    fi
    sha256_of "$1"
}

# 窓の条件（バイナリ・セル・ポートと計測パラメータ）をセルのディレクトリの run-params.json に残し、
# 再開時に照合する。同じ OUT_DIR にセルを足せるよう、記録と照合はセルごとに分ける。
# セルの窓があるのに記録が不一致・読めない・無い、のいずれかなら止めて別の OUT_DIR を求める。
# PAIRS は窓の条件ではない（腕の順はペア番号だけで決まる）ので含めず、ペアを足して再開できる。
check_run_params() {
    local out="$1" cell="$2" file="${3}/run-params.json" sha want got
    # 代入で受けて、ハッシュを取れないときに set -e で止める
    sha="$(file_sha256 "${TARGET_BIN}")"
    want="$(jq -n -S -c --arg sha "${sha}" --arg cell "${cell}" --argjson port "${TARGET_PORT}" \
        --argjson reqs "${REQS}" --argjson warmup "${WARMUP_REQS}" \
        --argjson dmax "${DRAIN_MAX}" --argjson dth "${DRAIN_THRESHOLD}" --argjson dfb "${DRAIN_FALLBACK_SECS}" \
        '{bin_sha256: $sha, cell: $cell, target_port: $port, reqs: $reqs, warmup_reqs: $warmup, drain_max: $dmax,
          drain_threshold: $dth, drain_fallback_secs: $dfb}')"
    local has_win=""
    if [ -n "$(find "${3}" -name '*.win.json' -print -quit 2>/dev/null)" ]; then
        has_win=1
    fi
    # 記録があっても窓が 0 件なら混ざる窓が無いので、今回の条件で書き直す
    if [ -f "${file}" ] && [ -n "${has_win}" ]; then
        got="$(jq -S -c . "${file}" 2>/dev/null)" || got="（読めない）"
        if [ "${got}" != "${want}" ]; then
            echo "エラー: ${out} のセル ${cell} の窓は別の条件で測られています。別の OUT_DIR を指定してください" >&2
            echo "  記録: ${got}" >&2
            echo "  今回: ${want}" >&2
            exit 2
        fi
        return 0
    fi
    if [ -n "${has_win}" ]; then
        echo "エラー: ${out} のセル ${cell} に窓がありますが ${file} がなく、条件を照合できません。別の OUT_DIR を指定してください" >&2
        exit 2
    fi
    mkdir -p "${3}"
    printf '%s\n' "${want}" >"${file}.tmp"
    mv "${file}.tmp" "${file}"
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
    local dir="${out}/${shape}-${conns}"
    check_run_params "${out}" "${cell}" "${dir}"
    # シグナルも EXIT に集め、on_exit でサーバを止めて途中の窓を invalid として残す
    trap on_exit EXIT
    trap 'ABORT_SIGNAL=HUP; exit 129' HUP
    trap 'ABORT_SIGNAL=INT; exit 130' INT
    trap 'ABORT_SIGNAL=TERM; exit 143' TERM

    mkdir -p "${dir}"
    append_env_record "${out}/env.jsonl" "${cell}"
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
    local summary="${dir}/summary.json" status inconclusive
    # 窓が 1 件も無ければ集計せず、既存の summary.json も上書きしない
    if [ -z "$(find "${dir}" -name '*.win.json' -print -quit)" ]; then
        echo "エラー: ${dir} に窓（*.win.json）がありません" >&2
        exit 1
    fi
    find "${dir}" -name '*.win.json' -print0 | xargs -0 cat | jq -s -f "${HERE}/lib/linger-probe-summary.jq" >"${summary}.tmp"
    mv "${summary}.tmp" "${summary}"
    jq -r '.cells[] | "\(.cell)\tpairs=\(.pairs_valid)/\(.pairs_total)\tverdict=\(.verdict)\trps: \(.rps.ratio_off_over_on_a.median) (W=\(.rps.noise_width_w)) \(.rps.verdict)\tp99: \(.p99_ms.ratio_off_over_on_a.median) (W=\(.p99_ms.noise_width_w)) \(.p99_ms.verdict)"' "${summary}"
    status="$(jq -r '.overall' "${summary}")"
    inconclusive="$(jq -r '.inconclusive_cells | join(",")' "${summary}")"
    echo "overall=${status} inconclusive_cells=${inconclusive:-none} → ${summary}"
    # overall が exceeds_noise でも、判定できないセルがあれば終了コードで知らせる
    if [ "${status}" = "inconclusive" ] || [ -n "${inconclusive}" ]; then
        exit 3
    fi
}

case "${1:-}" in
    build) cmd_build ;;
    run) cmd_run ;;
    summarize) shift; cmd_summarize "$@" ;;
    *) usage ;;
esac

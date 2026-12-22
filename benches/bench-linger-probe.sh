#!/usr/bin/env bash
# 閉じる前の探り読みが短命接続に与える影響の計測（イシュー #1495）。計測は手動専用。
#
# 読み捨て有効（既定。`LINGER_PROBE=on`）と無効（`linger_timeout(0)`。`off`）を、同じバイナリで
# 交互に測る。腕は on-a / off / on-b（on-b は A/A 番兵）。負荷の形は close11（HTTP/1.1 +
# `Connection: close`）と http10 で、どちらもサーバが閉じる経路になる。窓は件数（REQS）で区切る
# （時間で区切ると一時ポートが尽きる）。有効な窓は飛ばし invalid の窓は測り直すので、打ち切られても再開できる。
# 再開時はセルごとの OUT_DIR/<形>-<接続数>/run-params.json（バイナリの sha256・セル・ポート・計測パラメータ）が
# 今回と一致しなければ止める。途中で止まった窓（ウォームアップ・oha の失敗・シグナルなど）は理由つきの invalid として残す。
# 窓には TIME_WAIT の待ちの終わり方（件数で待った / 固定待ちとその失敗 / 打ち切りと残数）とウォームアップの結果も残す。
#
# 使い方: build / `CELL=close11:16 OUT_DIR=<絶対パス> run`（1 セル 1 回）/ `summarize <OUT_DIR>`
# 環境変数（run）: PAIRS=5（3 以上）REQS=6000 WARMUP_REQS=500 DRAIN_MAX=120 DRAIN_THRESHOLD=200
#   DRAIN_FALLBACK_SECS（TIME_WAIT を数えられないときの固定待ち。既定 macOS 2 * msl + 2 / Linux 62）TARGET_PORT=3020
#   0 の意味: WARMUP_REQS はウォームアップなし、DRAIN_MAX は 1 回だけ数えて閾値を超えていれば測らない、DRAIN_THRESHOLD は
#   1 件も残らなくなるまで待つ、DRAIN_FALLBACK_SECS は固定待ちなし。REQS は 1 以上。範囲外と整数でない値は 2 で止める
#   LINGER_PROBE_BIN（絶対パス）。詳細は benches/README.md の「bench-linger-probe.sh」節
# 終了コード: 0 成功 / 1 実行失敗（窓は invalid で残す）/ 2 使い方・ガード違反 / 3 inconclusive のセルあり（summarize）
#   / 4 その run で測った窓が 1 件以上あり、有効になったものが 1 件も無い（run。窓は invalid で残す。全窓を飛ばした run は 0）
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

# 冒頭コメント（2 行目から、最初の # で始まらない行の手前まで）を出す。行番号は決め打ちしない。
usage() {
    awk 'NR == 1 { next } /^#/ { print; next } { exit }' "${BASH_SOURCE[0]}" >&2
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
        ENV_CPU="$(awk -F': *' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || true)"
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

# 環境の記録を 1 行の JSON として OUT_DIR/env.jsonl に足す（run の呼び出しごと。collect_env の後に呼ぶ）。
# 再開やセルの追加で環境が変わっても、各回の環境・計測パラメータ・TIME_WAIT の数え方が開始時刻とセルつきで残る。
append_env_record() {
    local out="$1" cell="$2" sha="$3" counter="$4"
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
        --arg sha "${sha}" \
        --arg counter "${counter}" \
        --argjson params "$(run_params_json)" \
        '{started_at: $started, cell: $cell, os: $os, os_version: $os_ver, cpu: $cpu, logical_cores: $cores, rustc: $rustc, oha: $oha,
          git_rev: $rev, somaxconn: $somaxconn, portrange_first: $port_first,
          portrange_last: $port_last, tcp_msl_ms: $msl, cpu_pinning: false, exclusive: false,
          bin_sha256: $sha, time_wait_counter: $counter, params: $params}' >>"${out}"
}

# 計測パラメータ（PAIRS と、run-params.json の照合に使わない待ちの上限・試行回数も含む）。
run_params_json() {
    jq -n -c --argjson pairs "${PAIRS}" --argjson port "${TARGET_PORT}" --argjson reqs "${REQS}" \
        --argjson warmup "${WARMUP_REQS}" --argjson dmax "${DRAIN_MAX}" --argjson dth "${DRAIN_THRESHOLD}" \
        --argjson dfb "${DRAIN_FALLBACK_SECS}" --arg dfb_src "${DRAIN_FALLBACK_SOURCE}" \
        --argjson health "${HEALTH_TIMEOUT_MS}" --argjson tries "${SMOKE_TRIES}" --argjson smax "${SMOKE_MAX_TIME}" \
        '{pairs: $pairs, target_port: $port, reqs: $reqs, warmup_reqs: $warmup, drain_max: $dmax, drain_threshold: $dth,
          drain_fallback_secs: $dfb, drain_fallback_source: $dfb_src, health_timeout_ms: $health,
          smoke_tries: $tries, smoke_max_time_secs: $smax}'
}

# 1 分の load average。読めなければ空（窓の記録では欠損の null になり、窓の有効判定には使わない）。
load1() {
    { uptime 2>/dev/null || true; } | sed -E 's/.*load averages?: *//' | awk '{gsub(",", " "); print $1}'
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

# 待ちの終わり方を窓の記録用の JSON にして DRAIN_WAIT に入れる。
# 引数: 終わり方（count: 閾値以下まで減った / fixed: 数えられず固定で待った / fixed_failed: 固定待ちの失敗 /
# timeout: DRAIN_MAX で打ち切り）,
# 待った秒数, 最後に数えた TIME_WAIT の件数（数えられなければ -1 で、記録は null）。
set_drain_wait() {
    DRAIN_WAIT="$(jq -n -c --arg how "$1" --argjson secs "$2" --argjson left "$3" --argjson th "${DRAIN_THRESHOLD}" \
        '{how: $how, waited_secs: $secs, time_wait_left: (if $left < 0 then null else $left end), threshold: $th}')"
}

# 窓の間に TIME_WAIT が抜けるまで待ち、終わり方を DRAIN_WAIT に残す（invalid でない窓にも記録する）。
# 数えられない環境では DRAIN_FALLBACK_SECS 秒を固定で待ち、終わったものとして扱う。固定待ちの sleep が失敗するか、
# DRAIN_MAX 秒たっても閾値を下回らなければ、理由を DRAIN_REASON に入れて 1 を返す。
wait_drain() {
    local port="$1" start="${SECONDS}" n rc=0
    while :; do
        n="$(time_wait_count "${port}")"
        if [ "${n}" -lt 0 ]; then
            # if の条件として呼ばれる関数の中では set -e が効かないので、終了コードを自分で見る
            sleep "${DRAIN_FALLBACK_SECS}" || rc=$?
            if [ "${rc}" -ne 0 ]; then
                echo "警告: 固定待ちの sleep ${DRAIN_FALLBACK_SECS} が失敗（exit ${rc}。この窓は測らず invalid にする）" >&2
                DRAIN_REASON="fixed wait failed (sleep ${DRAIN_FALLBACK_SECS}, exit ${rc})"
                set_drain_wait fixed_failed $((SECONDS - start)) -1
                return 1
            fi
            set_drain_wait fixed $((SECONDS - start)) -1
            return 0
        fi
        if [ "${n}" -le "${DRAIN_THRESHOLD}" ]; then
            set_drain_wait count $((SECONDS - start)) "${n}"
            return 0
        fi
        if [ $((SECONDS - start)) -ge "${DRAIN_MAX}" ]; then
            echo "警告: TIME_WAIT が ${n} 件残ったまま ${DRAIN_MAX} 秒経過（この窓は測らず invalid にする）" >&2
            DRAIN_REASON="TIME_WAIT ${n} left after ${DRAIN_MAX}s"
            set_drain_wait timeout $((SECONDS - start)) "${n}"
            return 1
        fi
        sleep 1
    done
}

# 起動確認の上限（ミリ秒）と smoke の試行回数・1 回の上限（秒）。計測条件として環境記録に残す。
HEALTH_TIMEOUT_MS=5000
SMOKE_TRIES=3
SMOKE_MAX_TIME=3

# 自分で起動したサーバがまだ生きているか確かめる。bind に失敗して終わっていれば、同じポートで
# 答えた別のプロセスを測ったことになるので失敗にする（窓は on_exit が invalid で残す）。
# 終わったが回収されていないプロセス（ゾンビ）にも kill -0 は成功するので、ps の状態 Z も終了とみなす。
server_alive() {
    local st
    if ! kill -0 "${SERVER_PID}" 2>/dev/null; then
        st=""
    elif command -v ps >/dev/null 2>&1; then
        st="$(ps -o stat= -p "${SERVER_PID}" 2>/dev/null)" || st=""
    else
        # ps が無い環境では kill -0 だけで判定する（ゾンビは見分けられない）
        st="alive"
    fi
    if [ -z "${st}" ] || [[ "${st}" == *Z* ]]; then
        echo "エラー: 起動したサーバ（pid ${SERVER_PID}）が終了しています（別のプロセスに答えさせた可能性）" >&2
        return 1
    fi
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
    head="$(curl -sS --max-time "${SMOKE_MAX_TIME}" -D - -o /dev/null "${CURL_SHAPE[@]}" "${TARGET_URL}/health" | tr -d '\r')"
    if ! printf '%s\n' "${head}" | head -n1 | grep -q ' 200'; then
        echo "エラー: smoke 検査で 200 が返りません" >&2
        return 1
    fi
    if ! printf '%s\n' "${head}" | grep -qi '^connection: close'; then
        echo "エラー: smoke 検査で connection: close が返りません（閉じる経路を測れない）" >&2
        return 1
    fi
}

# 起動直後の接続拒否に備えて SMOKE_TRIES 回まで試す。外れ続けるなら構成の誤りとして止める。
smoke_check_retry() {
    local _i
    for _i in $(seq 1 "${SMOKE_TRIES}"); do
        if smoke_check; then
            return 0
        fi
        sleep 1
    done
    return 1
}

# 窓の記録に添える計測の付帯情報（窓の開始時刻・TIME_WAIT の待ちの終わり方・ウォームアップの結果）。
window_meta() {
    jq -n -c --arg at "${WIN_STARTED_AT}" --argjson wait "${DRAIN_WAIT:-null}" --argjson warmup "${WARMUP_RESULT:-null}" \
        '{started_at: $at, drain_wait: $wait, warmup: $warmup}'
}

run_window() {
    local shape="$1" conns="$2" pair="$3" arm="$4" mode="$5" dir="$6"
    local raw="${dir}/${pair}-${arm}.oha.json" warm="${dir}/${pair}-${arm}.warmup.json" win="${dir}/${pair}-${arm}.win.json"
    # 有効と確定した窓だけ飛ばす。invalid・読めない窓は再開時に測り直す
    if [ -f "${win}" ]; then
        if jq -e '.valid == true' "${win}" >/dev/null 2>&1; then
            return 0
        fi
        rm -f "${win}"
    fi
    WIN_STARTED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    DRAIN_WAIT=""
    WARMUP_RESULT=""
    if ! wait_drain "${TARGET_PORT}"; then
        # 待ちが終わらない窓は測らず、理由つきの invalid として残す（再開時に測り直す）
        jq -n --arg cell "${shape}:${conns}" --argjson pair "${pair}" --arg arm "${arm}" \
            --argjson reqs "${REQS}" --arg lb "" --arg la "" \
            --arg drain "${DRAIN_REASON}" --arg abort "" --argjson meta "$(window_meta)" \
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
    wait_for_health "${HEALTH_TIMEOUT_MS}" >/dev/null
    WIN_STAGE="smoke"
    smoke_check_retry
    WIN_STAGE="server check"
    server_alive
    # ウォームアップの失敗も本計測と同じく中断として残す。oha は応答がエラーでも 0 で終わるので、
    # エラーの件数は窓の記録（warmup）に残す（有効判定には使わない）
    WIN_STAGE="warmup"
    oha -n "${WARMUP_REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >"${warm}"
    WARMUP_RESULT="$(jq -c '{requests: ((.statusCodeDistribution // {}) | [.[]] | add // 0),
        errors: ((.errorDistribution // {}) | [.[]] | add // 0)}' "${warm}")"
    local before after
    WIN_STAGE="load"
    before="$(load1)"
    WIN_STAGE="oha"
    oha -n "${REQS}" -c "${conns}" --no-tui --output-format json --disable-keepalive \
        "${OHA_SHAPE[@]}" "${TARGET_URL}/health" >"${raw}"
    WIN_STAGE="server check"
    server_alive
    WIN_STAGE="load"
    after="$(load1)"
    WIN_STAGE="server stop"
    stop_server
    WIN_STAGE="record"
    jq --arg cell "${shape}:${conns}" --argjson pair "${pair}" --arg arm "${arm}" \
        --argjson reqs "${REQS}" --arg lb "${before}" --arg la "${after}" --arg drain "" --arg abort "" \
        --argjson meta "$(window_meta)" -f "${HERE}/lib/linger-probe-window.jq" "${raw}" >"${win}.tmp"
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
WIN_STARTED_AT=""
DRAIN_WAIT=""
WARMUP_RESULT=""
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
            --argjson meta "$(window_meta)" -f "${HERE}/lib/linger-probe-window.jq" >"${win}.tmp" && mv "${win}.tmp" "${win}"; then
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
    # （msl を読めなければ macOS の既定 15000 ms と仮定する。どれを使ったかは環境記録の drain_fallback_source に残す）
    local msl_ms fallback fb_src
    if [ "$(uname -s)" = Linux ]; then
        fallback=62
        fb_src="default: linux 60s + 2"
    else
        msl_ms="$(sysctl_val net.inet.tcp.msl)"
        fb_src="default: 2 * msl(${msl_ms} ms) + 2"
        if ! [[ "${msl_ms}" =~ ^[0-9]+$ ]]; then
            msl_ms=15000
            fb_src="default: msl unreadable, assumed 2 * 15000 ms + 2"
        fi
        fallback=$((msl_ms * 2 / 1000 + 2))
    fi
    if [ -n "${DRAIN_FALLBACK_SECS:-}" ]; then
        DRAIN_FALLBACK_SOURCE="env"
    else
        DRAIN_FALLBACK_SECS="${fallback}"
        DRAIN_FALLBACK_SOURCE="${fb_src}"
    fi
    local v
    # validate_integer は 1 で exit するので、サブシェルで受けてガード違反の 2 にそろえる
    for v in PAIRS REQS WARMUP_REQS DRAIN_MAX DRAIN_THRESHOLD DRAIN_FALLBACK_SECS TARGET_PORT; do
        (validate_integer "${!v}" "${v}") || exit 2
    done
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
    # somaxconn は決め打ちせず実値と比べる（読めなければ比べない）
    collect_env
    if [[ "${ENV_SOMAXCONN}" =~ ^[0-9]+$ ]] && [ "${conns}" -ge "${ENV_SOMAXCONN}" ]; then
        echo "警告: 同時接続数 ${conns} は somaxconn（${ENV_SOMAXCONN}）以上。接続エラーで窓が invalid になりうる" >&2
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
    # TIME_WAIT を数えられる環境か（数えられなければ窓の間は固定待ち）を開始時に 1 回調べて残す
    local counter=none
    if [ "$(time_wait_count "${TARGET_PORT}")" -ge 0 ]; then
        case "$(uname -s)" in Linux) counter=ss ;; *) counter=netstat ;; esac
    fi
    append_env_record "${out}/env.jsonl" "${cell}" "$(file_sha256 "${TARGET_BIN}")" "${counter}"
    local orders=("on-a off on-b" "off on-b on-a" "on-b on-a off")
    # 既に有効で飛ばした窓と、この run で測った窓を分けて数える
    local pair arm win skipped=0 valid=0 invalid=0
    for pair in $(seq 1 "${PAIRS}"); do
        for arm in ${orders[$(((pair - 1) % 3))]}; do
            win="${dir}/${pair}-${arm}.win.json"
            if jq -e '.valid == true' "${win}" >/dev/null 2>&1; then
                skipped=$((skipped + 1))
                continue
            fi
            run_window "${shape}" "${conns}" "${pair}" "${arm}" "${arm%%-*}" "${dir}"
            if jq -e '.valid == true' "${win}" >/dev/null 2>&1; then
                valid=$((valid + 1))
            else
                invalid=$((invalid + 1))
            fi
        done
    done
    echo "完了: ${cell}（${PAIRS} ペア、この run で有効 ${valid} 件・invalid ${invalid} 件、飛ばした有効な窓 ${skipped} 件）→ ${dir}"
    # この run で測った窓が 1 件も有効にならなければ成功にしない（以前の有効な窓があっても同じ）
    if [ $((valid + invalid)) -gt 0 ] && [ "${valid}" -eq 0 ]; then
        echo "エラー: ${cell} はこの run で測った窓が 1 件も有効になりませんでした（理由は各窓の reason）" >&2
        exit 4
    fi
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

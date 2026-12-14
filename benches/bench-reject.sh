#!/usr/bin/env bash
# bench-reject.sh: M5（拒否経路の RPS とリクエストあたり CPU）の計測ハーネス（イシュー #1086）。
# - 対象: gate 拒否 401/403/429・404・413・不正リクエスト 400 と、比の分母になる正常経路
# - 前提: cargo・jq・curl（CPU 計測は Linux の /proc。macOS では RPS だけ出る）
# - 使い方: bash benches/bench-reject.sh [--assemble <input.json> <out-dir>]
#   --assemble は計測せず、組み立て済み入力から result.json 等を作って検証する（セルフテスト用）
# - 環境変数: PATHS RUNS DURATION_S WARMUP_S CONNECTIONS_SWEEP SERVER_CPUS LOADGEN_CPUS
#   SAT_SERVER_CPU_PCT SAT_RPS_GROWTH_PCT SAT_LOADGEN_CPU_PCT EXCLUSIVE SKIP_BUILD QUICK
#   TARGET_HOST TARGET_PORT OUT_DIR REJECT_SERVER_BIN REJECT_LOAD_BIN
#   （SKIP_BUILD=1 のときだけ有効。絶対パスの実行可能ファイルを直接使う。S3 計測の腕ごとのバイナリ用）
# - 終了コード: 0 成功 / 1 実行失敗・結果 JSON が不正 / 2 使い方・ガード違反
# - 安全: 負荷は自分で起動した loopback のサーバにだけ向ける。外部 URL は受け付けない。
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
CRATE_DIR="${BENCH_DIR}/reject"

die_usage() { echo "エラー: $*" >&2; exit 2; }
# shellcheck source=lib/safe-out.sh
source "${BENCH_DIR}/lib/safe-out.sh"
# shellcheck source=lib/irq-time-accounting.sh
source "${BENCH_DIR}/lib/irq-time-accounting.sh"

# --- 組み立て（純関数の jq を呼ぶ）-------------------------------------------------------------

# assemble <input.json> <out-dir>: result.json・summary.json・report.md を作り、スキーマ検証する。
assemble() {
    local input="$1" out="$2" rc=0
    out="$(safe_out_abs "${out}")" || die_usage "出力先が不正（空または .. を含む）"
    safe_mkdir "${out}" "出力先" && safe_out_tree "${out}" "出力先" || die_usage "出力先の経路または配下に symlink がある"
    jq -f "${BENCH_DIR}/lib/reject-result.jq" "${input}" >"${out}/.assembled.json"
    jq '.result' "${out}/.assembled.json" >"${out}/result.json"
    jq '.summary' "${out}/.assembled.json" >"${out}/summary.json"
    jq -r -f "${BENCH_DIR}/lib/reject-report.jq" "${out}/summary.json" >"${out}/report.md"
    rm -f "${out}/.assembled.json"
    bash "${BENCH_DIR}/validate-result.sh" "${out}/result.json" || rc=$?
    case "${rc}" in
        0) ;;
        2) echo "警告: スキーマ検証の前提（python3 + jsonschema）がなく、検証していない" >&2
           echo "SCHEMA_VALIDATED=false" >&2 ;;
        *) echo "エラー: result.json がスキーマ v1 に適合しない" >&2; return 1 ;;
    esac
    return 0
}

if [ "${1:-}" = "--assemble" ]; then
    [ "$#" -eq 3 ] || die_usage "usage: bench-reject.sh --assemble <input.json> <out-dir>"
    command -v jq >/dev/null 2>&1 || die_usage "jq が必要"
    assemble "$2" "$3" || exit 1
    exit 0
fi
[ "$#" -eq 0 ] || die_usage "未知の引数: $1"

# --- パラメータ・ガード（ビルド前に評価する）-----------------------------------------------------

[ -z "${TARGET_URL:-}" ] || die_usage "TARGET_URL（外部 URL）は受け付けない。計測先は自分で起動した loopback のサーバのみ"
TARGET_HOST="${TARGET_HOST:-127.0.0.1}"
TARGET_PORT="${TARGET_PORT:-3010}"
if ! printf '%s' "${TARGET_HOST}" | grep -Eq '^(127(\.[0-9]{1,3}){3}|::1)$'; then
    die_usage "TARGET_HOST は loopback のリテラル IP（127.x.x.x か ::1）のみ: ${TARGET_HOST}"
fi
case "${TARGET_PORT}" in ''|*[!0-9]*) die_usage "TARGET_PORT は整数" ;; esac
[ "${TARGET_PORT}" -ge 1024 ] && [ "${TARGET_PORT}" -le 65535 ] || die_usage "TARGET_PORT は 1024..65535"
case "${TARGET_HOST}" in *:*) ADDR="[${TARGET_HOST}]:${TARGET_PORT}" ;; *) ADDR="${TARGET_HOST}:${TARGET_PORT}" ;; esac

if [ "${QUICK:-0}" = "1" ]; then
    RUNS="${RUNS:-1}"; DURATION_S="${DURATION_S:-3}"; WARMUP_S="${WARMUP_S:-1}"
    CONNECTIONS_SWEEP="${CONNECTIONS_SWEEP:-8 16}"
else
    RUNS="${RUNS:-3}"; DURATION_S="${DURATION_S:-15}"; WARMUP_S="${WARMUP_S:-5}"
    CONNECTIONS_SWEEP="${CONNECTIONS_SWEEP:-64 128 256}"
fi
PATHS="${PATHS:-gate_401 gate_403 gate_429 not_found_404 payload_too_large_413 malformed_400}"
SAT_SERVER_CPU_PCT="${SAT_SERVER_CPU_PCT:-95}"
SAT_RPS_GROWTH_PCT="${SAT_RPS_GROWTH_PCT:-2}"
SAT_LOADGEN_CPU_PCT="${SAT_LOADGEN_CPU_PCT:-70}"
SERVER_CPUS="${SERVER_CPUS:-}"
LOADGEN_CPUS="${LOADGEN_CPUS:-}"
EXCLUSIVE="${EXCLUSIVE:-0}"
SKIP_BUILD="${SKIP_BUILD:-0}"

is_uint() { case "$1" in ''|*[!0-9]*) return 1 ;; *) return 0 ;; esac; }
for v in RUNS DURATION_S WARMUP_S SAT_SERVER_CPU_PCT SAT_RPS_GROWTH_PCT SAT_LOADGEN_CPU_PCT; do
    is_uint "${!v}" || die_usage "${v} は 0 以上の整数: ${!v}"
done
[ "${RUNS}" -ge 1 ] && [ "${DURATION_S}" -ge 1 ] || die_usage "RUNS と DURATION_S は 1 以上"
# WARMUP_S=0 はウォームアップを省略する（reject-load は duration 0 を拒否するため）。
SWEEP_N=0; MAX_CONNS=0
for c in ${CONNECTIONS_SWEEP}; do
    is_uint "${c}" && [ "${c}" -ge 1 ] && [ "${c}" -le 4096 ] || die_usage "CONNECTIONS_SWEEP の値は 1..4096 の整数: ${c}"
    SWEEP_N=$((SWEEP_N + 1)); [ "${c}" -gt "${MAX_CONNS}" ] && MAX_CONNS="${c}"
done
[ "${SWEEP_N}" -ge 2 ] || die_usage "CONNECTIONS_SWEEP は 2 点以上が必要（rps_growth の比較先のため）"
VALID_PATHS="gate_401 gate_403 gate_429 not_found_404 payload_too_large_413 malformed_400"
for p in ${PATHS}; do
    case " ${VALID_PATHS} " in *" ${p} "*) ;; *) die_usage "未知の経路: ${p}（有効: ${VALID_PATHS}）" ;; esac
done
[ -n "${PATHS}" ] || die_usage "PATHS が空"
for t in jq curl cargo; do command -v "${t}" >/dev/null 2>&1 || die_usage "${t} が必要"; done
for v in SERVER_CPUS LOADGEN_CPUS; do
    if [ -n "${!v}" ]; then
        printf '%s' "${!v}" | grep -Eq '^[0-9]+([-,][0-9]+)*$' || die_usage "${v} は CPU リスト形式（例 0-3,6）"
        command -v taskset >/dev/null 2>&1 || die_usage "${v} の指定には taskset（Linux）が必要"
    fi
done
# expand_cpus は後段で定義されるため、重複検査は展開を自前で行う。
if [ -n "${SERVER_CPUS}" ] && [ -n "${LOADGEN_CPUS}" ]; then
    cpu_set() {
        local part
        for part in $(printf '%s' "$1" | tr ',' ' '); do
            case "${part}" in *-*) seq "${part%-*}" "${part#*-}" ;; *) echo "${part}" ;; esac
        done | sort -u
    }
    if [ -n "$(comm -12 <(cpu_set "${SERVER_CPUS}") <(cpu_set "${LOADGEN_CPUS}"))" ]; then
        die_usage "SERVER_CPUS と LOADGEN_CPUS が重複している（server_cpu_pct に負荷生成分が混入する）"
    fi
fi
ULIMIT_N="$(ulimit -n)"
if [ "${ULIMIT_N}" != "unlimited" ] && [ "${ULIMIT_N}" -lt $((MAX_CONNS + 128)) ]; then
    die_usage "ulimit -n（${ULIMIT_N}）が最大接続数 ${MAX_CONNS} + 128 に足りない"
fi
# 別プロセスを叩かないよう、ポートが使用中なら中止する。
if (exec 3<>"/dev/tcp/${TARGET_HOST}/${TARGET_PORT}") 2>/dev/null; then
    die_usage "${ADDR} は既に使用中。別のプロセスを計測しないよう中止する"
fi

# --- 実行環境 --------------------------------------------------------------------------------

NOW_UTC() { date -u +%Y-%m-%dT%H:%M:%SZ; }
COMMIT_SHA="$(git -C "${REPO_ROOT}" rev-parse HEAD 2>/dev/null)" || die_usage "git のコミット SHA を取得できない"
SHA12="${COMMIT_SHA:0:12}"
DIRTY=false
[ -z "$(git -C "${REPO_ROOT}" status --porcelain --untracked-files=no 2>/dev/null)" ] || DIRTY=true
RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-${SHA12}-reject"
OUT_DIR="${OUT_DIR:-${BENCH_DIR}/out/${RUN_ID}}"
OUT_DIR="$(safe_out_abs "${OUT_DIR}")" || die_usage "OUT_DIR が不正（空または .. を含む）"
safe_mkdir "${OUT_DIR}" OUT_DIR && safe_mkdir "${OUT_DIR}/raw" "OUT_DIR/raw" && safe_out_tree "${OUT_DIR}" OUT_DIR \
    || die_usage "OUT_DIR の経路または配下に symlink がある"
STARTED_AT="$(NOW_UTC)"

IS_LINUX=false
[ -r /proc/stat ] && [ -d /proc/self ] && IS_LINUX=true
CLK_TCK="$(getconf CLK_TCK 2>/dev/null || echo 100)"

if [ "${EXCLUSIVE}" = "1" ]; then
    # shellcheck disable=SC1091
    source "${BENCH_DIR}/lib/exclusive.sh"
    set -euo pipefail
    acquire_exclusive_lock || { echo "BLOCKED: 専有ロックを取得できない" >&2; exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE:-2}"; }
    wait_for_quiescence || { echo "BLOCKED: 静穏を確認できない" >&2; exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE:-2}"; }
fi

# --- ビルド ----------------------------------------------------------------------------------

# 外部バイナリの指定は SKIP_BUILD=1 と対でだけ受け付ける。symlink・相対パスは拒否する。
if [ -n "${REJECT_SERVER_BIN:-}${REJECT_LOAD_BIN:-}" ]; then
    [ "${SKIP_BUILD}" = "1" ] || die_usage "REJECT_SERVER_BIN / REJECT_LOAD_BIN は SKIP_BUILD=1 のときだけ指定できる"
    for v in REJECT_SERVER_BIN REJECT_LOAD_BIN; do
        f="${!v:-}"
        case "${f}" in /*) ;; *) die_usage "${v} は絶対パスで指定する" ;; esac
        case "${f}" in *..*) die_usage "${v} に .. を含められない" ;; esac
        [ -f "${f}" ] && [ -x "${f}" ] && [ ! -L "${f}" ] || die_usage "${v} が実行可能な通常ファイルでない（symlink 不可）: ${f}"
    done
fi

MANIFEST="${CRATE_DIR}/Cargo.toml"
if [ "${SKIP_BUILD}" != "1" ]; then
    cargo build --release --locked --manifest-path "${MANIFEST}" >&2
fi
# CARGO_TARGET_DIR の相対指定は cargo が cwd 基準で解くため、cargo metadata の解決結果をそのまま使う。
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps --manifest-path "${MANIFEST}" 2>/dev/null | jq -r '.target_directory // empty')"
case "${TARGET_DIR}" in /*) ;; *) TARGET_DIR="${CRATE_DIR}/${TARGET_DIR:-target}" ;; esac
SERVER_BIN="${TARGET_DIR}/release/reject-server"
LOAD_BIN="${TARGET_DIR}/release/reject-load"
if [ -n "${REJECT_SERVER_BIN:-}${REJECT_LOAD_BIN:-}" ]; then
    SERVER_BIN="${REJECT_SERVER_BIN}"
    LOAD_BIN="${REJECT_LOAD_BIN}"
fi
[ -x "${SERVER_BIN}" ] && [ -x "${LOAD_BIN}" ] || { echo "エラー: 実行可能なバイナリが見つからない: ${SERVER_BIN} / ${LOAD_BIN}" >&2; exit 1; }

# --- サーバ起動・後始末 ----------------------------------------------------------------------

SERVER_PID=""
cleanup() {
    if [ -n "${SERVER_PID}" ] && kill -0 "${SERVER_PID}" 2>/dev/null; then
        kill "${SERVER_PID}" 2>/dev/null || true
        wait "${SERVER_PID}" 2>/dev/null || true
    fi
    if [ "${EXCLUSIVE}" = "1" ] && declare -F release_exclusive_lock >/dev/null; then release_exclusive_lock || true; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

LIMITS_JSON="$("${SERVER_BIN}" --print-limits)"
if [ -n "${SERVER_CPUS}" ]; then
    BIND_ADDR="${ADDR}" taskset -c "${SERVER_CPUS}" "${SERVER_BIN}" >"${OUT_DIR}/server.log" 2>&1 &
else
    BIND_ADDR="${ADDR}" "${SERVER_BIN}" >"${OUT_DIR}/server.log" 2>&1 &
fi
SERVER_PID=$!
ready=0
for _ in $(seq 1 100); do
    kill -0 "${SERVER_PID}" 2>/dev/null || { echo "エラー: サーバが起動直後に終了した" >&2; exit 1; }
    if curl -s -o /dev/null -m 1 "http://${ADDR}/health"; then ready=1; break; fi
    sleep 0.1
done
[ "${ready}" = "1" ] || { echo "エラー: サーバが ${ADDR} で応答しない" >&2; exit 1; }
HEALTH_HEAD="$(curl -s -i -m 2 "http://${ADDR}/health" | tr -d '\r')"
HAS_DATE=false
printf '%s\n' "${HEALTH_HEAD}" | grep -qi '^date:' && HAS_DATE=true
CONTENT_TYPE="$(printf '%s\n' "${HEALTH_HEAD}" | awk -F': *' 'tolower($1)=="content-type"{print $2; exit}')"
CONTENT_TYPE="${CONTENT_TYPE:-(none)}"

# --- CPU 計測（Linux の /proc。取れなければ null）-------------------------------------------------

# pid_jiffies <pid>: utime+stime（comm の括弧を飛ばして読む）。
pid_jiffies() {
    awk '{ sub(/^.*\) /, ""); print $12 + $13 }' "/proc/$1/stat" 2>/dev/null || echo ""
}
# expand_cpus <list>: "0-2,5" → "0 1 2 5"（重複は排除して昇順。taskset の実 CPU 数と分母を一致させる）
expand_cpus() {
    local part out=""
    for part in $(printf '%s' "$1" | tr ',' ' '); do
        case "${part}" in *-*) out="${out} $(seq "${part%-*}" "${part#*-}" | tr '\n' ' ')" ;; *) out="${out} ${part}" ;; esac
    done
    # shellcheck disable=SC2086
    printf '%s\n' ${out} | sort -un | tr '\n' ' ' | sed 's/ $//'
    echo
}
# cores_stat <cpulist>: "busy total"（busy=user+nice+system+irq+softirq、total=8 値の和）の合計。
cores_stat() {
    local list; list="$(expand_cpus "$1")"
    awk -v list="${list}" 'BEGIN{n=split(list,a," "); for(i=1;i<=n;i++) w["cpu" a[i]]=1}
        ($1 in w){busy+=$2+$3+$4+$7+$8; tot+=$2+$3+$4+$5+$6+$7+$8+$9} END{printf "%d %d\n", busy, tot}' /proc/stat
}
cpu_count() { expand_cpus "$1" | wc -w | tr -d ' '; }

SERVER_CPU_REASON=""
LOADGEN_CPU_REASON=""
if [ "${IS_LINUX}" != "true" ]; then
    SERVER_CPU_REASON="/proc がない（Linux 以外）ため CPU を計測できない"
    LOADGEN_CPU_REASON="${SERVER_CPU_REASON}"
else
    [ -n "${SERVER_CPUS}" ] || SERVER_CPU_REASON="サーバ専用コア（SERVER_CPUS）の指定がなく、負荷生成と CPU を共有するため全コア値を採れない"
    [ -n "${LOADGEN_CPUS}" ] || LOADGEN_CPU_REASON="負荷生成専用コア（LOADGEN_CPUS）の指定がなく、占有率を採れない"
fi

LOADGEN_CORES=0
[ -z "${LOADGEN_CPUS}" ] || LOADGEN_CORES="$(cpu_count "${LOADGEN_CPUS}")"

# eff_threads <conns>: 実効並列数。LOADGEN_CPUS 指定時は min(コア数, 接続数, 64)（接続数を超える
# ワーカーは遊ぶため、分母を全コア数にすると律速を検出できない。64 は reject-load の
# --threads 上限）。未指定なら 2。
eff_threads() {
    local n
    if [ "${LOADGEN_CORES}" -le 0 ]; then echo 2; return; fi
    n="${LOADGEN_CORES}"
    [ "$1" -ge "${n}" ] || n="$1"
    [ "${n}" -le 64 ] || n=64
    echo "${n}"
}

# --- 計測ループ ------------------------------------------------------------------------------

sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

# --threads は実効並列数 eff_threads（loadgen_cpu_pct の分母と一致させる）。
run_load() { # <path> <lifetime> <conns> <duration>
    local cmd=("${LOAD_BIN}" --addr "${ADDR}" --path "$1" --lifetime "$2" --connections "$3" --duration "$4" --threads "$(eff_threads "$3")")
    if [ -n "${LOADGEN_CPUS}" ]; then taskset -c "${LOADGEN_CPUS}" "${cmd[@]}"; else "${cmd[@]}"; fi
}

# measure_group <key> <metric> <path> <lifetime> <healthy_key|"">
measure_group() {
    local key="$1" metric="$2" path="$3" lifetime="$4" healthy_key="$5"
    local dir="${OUT_DIR}/raw/${key}" runs_file="${OUT_DIR}/.runs-${key}.jsonl" c n
    mkdir -p "${dir}"; : >"${runs_file}"
    # 呼び出し元の path が healthy のときの reject-load 用の名前。
    local load_path="${path}"; [ "${metric}" = "M1" ] && load_path="healthy"
    for c in ${CONNECTIONS_SWEEP}; do
        echo "[${key}] connections=${c}" >&2
        if [ "${WARMUP_S}" -gt 0 ]; then
            run_load "${load_path}" "${lifetime}" "${c}" "${WARMUP_S}" >/dev/null || { echo "エラー: ウォームアップ失敗" >&2; return 1; }
        fi
        for n in $(seq 1 "${RUNS}"); do
            local sj0 sj1 cs0="0 0" cs1="0 0" out
            if [ "${IS_LINUX}" = "true" ]; then
                sj0="$(pid_jiffies "${SERVER_PID}")"
                [ -z "${SERVER_CPUS}" ] || cs0="$(cores_stat "${SERVER_CPUS}")"
            fi
            out="$(run_load "${load_path}" "${lifetime}" "${c}" "${DURATION_S}")" || { echo "エラー: 負荷実行失敗" >&2; return 1; }
            if [ "${IS_LINUX}" = "true" ]; then
                sj1="$(pid_jiffies "${SERVER_PID}")"
                [ -z "${SERVER_CPUS}" ] || cs1="$(cores_stat "${SERVER_CPUS}")"
            fi
            local rawfile="${dir}/run-${c}-${n}.json"
            jq -n --argjson load "${out}" --arg sj0 "${sj0:-}" --arg sj1 "${sj1:-}" \
                --arg cs0 "${cs0}" --arg cs1 "${cs1}" --argjson tck "${CLK_TCK}" \
                --argjson lgn "$([ "${LOADGEN_CORES}" -gt 0 ] && eff_threads "${c}" || echo 0)" \
                '{loadgen: $load, server_jiffies: (if $sj0 == "" or $sj1 == "" then null else {before: ($sj0|tonumber), after: ($sj1|tonumber)} end),
                  server_cores: (if $cs0 == "0 0" and $cs1 == "0 0" then null else {before: ($cs0|split(" ")|map(tonumber)), after: ($cs1|split(" ")|map(tonumber))} end),
                  clk_tck: $tck, loadgen_cores: $lgn}' >"${rawfile}"
            local rel="raw/${key}/run-${c}-${n}.json"
            jq -c --arg path "${rel}" --arg sha "$(sha256_of "${rawfile}")" --argjson bytes "$(wc -c <"${rawfile}" | tr -d ' ')" '
                . as $r | $r.loadgen as $l | ($r.clk_tck) as $t
                | {connections: $l.connections, rps: ($l.completed / $l.duration_s),
                   non_2xx: $l.unexpected_status, conn_errors: $l.conn_errors,
                   cpu_per_req_us: (if $r.server_jiffies != null and $l.completed > 0
                                    then (($r.server_jiffies.after - $r.server_jiffies.before) / $t / $l.completed * 1000000) else null end),
                   server_cpu_pct: (if $r.server_cores != null and ($r.server_cores.after[1] - $r.server_cores.before[1]) > 0
                                    then (($r.server_cores.after[0] - $r.server_cores.before[0]) / ($r.server_cores.after[1] - $r.server_cores.before[1]) * 100) else null end),
                   loadgen_cpu_pct: (if $l.cpu_jiffies != null and $r.loadgen_cores > 0
                                     then ($l.cpu_jiffies / $t / ($l.elapsed_s * $r.loadgen_cores) * 100) else null end),
                   raw: [{path: $path, sha256: $sha, bytes: $bytes}]}' "${rawfile}" >>"${runs_file}"
        done
    done
    jq -s -c --arg key "${key}" --arg metric "${metric}" --arg path "${path}" --arg lifetime "${lifetime}" --arg hk "${healthy_key}" '
        def med: map(select(. != null)) as $v | if ($v | length) == 0 then null else ($v | sort) as $s | (($s[(($s|length)-1)/2|floor] + $s[($s|length)/2|floor]) / 2) end;
        def medall: if any(. == null) then null else med end;
        {key: $key, metric: $metric, path: $path, lifetime: $lifetime}
        + (if $hk != "" then {healthy_key: $hk} else {} end)
        + {points: (group_by(.connections) | map(sort_by(.rps) | {
            connections: .[0].connections, rps: (map(.rps) | med),
            cpu_per_req_us: (map(.cpu_per_req_us) | medall),
            server_cpu_pct: (map(.server_cpu_pct) | medall),
            loadgen_cpu_pct: (map(.loadgen_cpu_pct) | medall),
            non_2xx: (map(.non_2xx) | add), conn_errors: (map(.conn_errors) | add),
            raw: (map(.raw) | add)}))}' "${runs_file}" >>"${OUT_DIR}/.groups.jsonl"
    rm -f "${runs_file}"
}

: >"${OUT_DIR}/.groups.jsonl"
NEED_KA=0; NEED_RE=0
for p in ${PATHS}; do
    case "${p}" in payload_too_large_413|malformed_400) NEED_RE=1 ;; *) NEED_KA=1 ;; esac
done
[ "${NEED_KA}" = "1" ] && measure_group "healthy.keep_alive" M1 healthy keep_alive ""
[ "${NEED_RE}" = "1" ] && measure_group "healthy.reconnect_each" M1 healthy reconnect_each ""
for p in ${PATHS}; do
    case "${p}" in
        payload_too_large_413|malformed_400) lt=reconnect_each ;;
        *) lt=keep_alive ;;
    esac
    measure_group "${p}" M5 "${p}" "${lt}" "healthy.${lt}"
done
FINISHED_AT="$(NOW_UTC)"

# --- 入力 JSON の組み立て --------------------------------------------------------------------

env_or_unavail() { # <値|空> <理由>
    if [ -n "$1" ]; then jq -n --arg v "$1" '$v'; else jq -n --arg r "$2" '{unavailable: {reason: $r}}'; fi
}
read_first() { [ -r "$1" ] && head -n1 "$1" || true; }
KERNEL="$(uname -r 2>/dev/null || true)"
CPU_MODEL="$(awk -F': *' '/^model name/{print $2; exit}' /proc/cpuinfo 2>/dev/null || true)"
[ -n "${CPU_MODEL}" ] || CPU_MODEL="$(sysctl -n machdep.cpu.brand_string 2>/dev/null || true)"
GOVERNOR="$(read_first /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)"
SMT="$(read_first /sys/devices/system/cpu/smt/control)"
IRQ_ACCT=""
[ "${IS_LINUX:-}" = "true" ] && IRQ_ACCT="$(irq_time_accounting_evidence "${KERNEL}" /boot /proc)"
RUSTC_V="$(rustc --version 2>/dev/null || true)"
HOST_TRIPLE="$(rustc -vV 2>/dev/null | awk '/^host:/{print $2}')"
SYSCTL_JSON="$(jq -n \
    --arg somaxconn "$(read_first /proc/sys/net/core/somaxconn)" \
    --arg range "$(read_first /proc/sys/net/ipv4/ip_local_port_range)" \
    --arg tw "$(read_first /proc/sys/net/ipv4/tcp_tw_reuse)" \
    '{"net.core.somaxconn": $somaxconn, "net.ipv4.ip_local_port_range": $range, "net.ipv4.tcp_tw_reuse": $tw} | with_entries(select(.value != ""))')"
ENV_JSON="$(jq -n \
    --argjson kernel "$(env_or_unavail "${KERNEL}" "uname -r を取得できない")" \
    --argjson cpu_model "$(env_or_unavail "${CPU_MODEL}" "CPU 型番を取得できない")" \
    --argjson governor "$(env_or_unavail "${GOVERNOR}" "cpufreq の governor を読めない")" \
    --argjson smt "$(env_or_unavail "${SMT}" "SMT の状態を読めない")" \
    --argjson rustc "$(env_or_unavail "${RUSTC_V}" "rustc がない")" \
    --argjson irqacct "$(env_or_unavail "${IRQ_ACCT}" "カーネル設定と /proc/cmdline を読めない（Linux 以外を含む）")" \
    --argjson unavail "$(env_or_unavail "" "env-manifest（#1078）未導入のため採取していない")" \
    --argjson sysctl "${SYSCTL_JSON}" \
    --arg jqv "$(jq --version 2>/dev/null || true)" --arg curlv "$(curl --version 2>/dev/null | head -n1 | cut -d' ' -f1,2)" \
    --arg loadv "0.0.0+${SHA12}" \
    '{kernel: $kernel, microcode: $unavail, cpu_model: $cpu_model, governor: $governor, turbo: $unavail,
      cstate: $unavail, smt: $smt, nic: $unavail, numa: $unavail, rustc: $rustc, irq_time_accounting: $irqacct, sysctl: $sysctl,
      tool_versions: {jq: $jqv, curl: $curlv, "reject-load": $loadv}}')"
WS_VERSION="$(awk -F'"' '/^version *=/{print $2; exit}' "${REPO_ROOT}/Cargo.toml")"
TARGET_JSON="$(jq -n --arg ver "${WS_VERSION}+${SHA12}" --arg lsha "$(sha256_of "${CRATE_DIR}/Cargo.lock")" \
    --arg rf "${RUSTFLAGS:-}" --arg triple "${HOST_TRIPLE}" --argjson limits "${LIMITS_JSON}" \
    --argjson date "${HAS_DATE}" --arg ct "${CONTENT_TYPE}" '
    {name: "reject-bench", kind: "fandhe", version: $ver, source: "benches/reject（本リポジトリ）",
     lockfile: {path: "benches/reject/Cargo.lock", sha256: $lsha},
     build: {profile: "release", lto: "fat", codegen_units: 1, opt_level: "3", panic: "unwind", rustflags: $rf, target_triple: $triple},
     features: [], limits: $limits,
     limits_golden: {status: "not_applicable", reason: "limits golden（#1087）が未導入"},
     response_headers: {date: $date, content_type: $ct}}')"
CPU_METHOD="CPU/req=サーバ pid の utime+stime 増分/CLK_TCK/完了数。softirq を含むかはカーネルの IRQ 時間計上で変わる（無効なら含みうる。#1107 の診断のカーネルでは含んでいた。ksoftirqd 分は含まない）。environment.irq_time_accounting 参照。server_cpu=SERVER_CPUS の /proc/stat、loadgen_cpu=負荷クライアントの /proc/self/stat"

jq -s -n --arg run_id "${RUN_ID}" --arg started "${STARTED_AT}" --arg finished "${FINISHED_AT}" \
    --arg sha "${COMMIT_SHA}" --argjson dirty "${DIRTY}" --arg loadv "0.0.0+${SHA12}" \
    --argjson env "${ENV_JSON}" --argjson target "${TARGET_JSON}" \
    --arg sweep "${CONNECTIONS_SWEEP}" --argjson runs "${RUNS}" --argjson dur "${DURATION_S}" --argjson warm "${WARMUP_S}" \
    --arg cpu_method "${CPU_METHOD}" \
    --argjson t_srv "${SAT_SERVER_CPU_PCT}" --argjson t_gr "${SAT_RPS_GROWTH_PCT}" --argjson t_lg "${SAT_LOADGEN_CPU_PCT}" \
    --arg srv_reason "${SERVER_CPU_REASON}" --arg lg_reason "${LOADGEN_CPU_REASON}" \
    --slurpfile groups "${OUT_DIR}/.groups.jsonl" '
    {meta: {run_id: $run_id, started_at: $started, finished_at: $finished, commit_sha: $sha, dirty: $dirty,
            load_tool_version: $loadv, environment: $env, target: $target,
            args: {connections_sweep: $sweep, runs: $runs, duration_s: $dur, cpu_method: $cpu_method, topology: "single_host"},
            runs: $runs, duration_s: $dur, warmup_s: $warm,
            thresholds: {server_cpu_pct: $t_srv, rps_growth_pct: $t_gr, loadgen_cpu_pct: $t_lg},
            server_cpu_reason: (if $srv_reason == "" then null else $srv_reason end),
            loadgen_cpu_reason: (if $lg_reason == "" then null else $lg_reason end)},
     groups: $groups}' >"${OUT_DIR}/input.json"
rm -f "${OUT_DIR}/.groups.jsonl"

assemble "${OUT_DIR}/input.json" "${OUT_DIR}" || exit 1
echo "出力: ${OUT_DIR}（result.json・summary.json・report.md）" >&2
cat "${OUT_DIR}/report.md"

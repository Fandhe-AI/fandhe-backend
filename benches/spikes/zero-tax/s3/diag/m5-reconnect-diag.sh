#!/usr/bin/env bash
# m5-reconnect-diag.sh: M5 の reconnect_each 経路（413・400）でサーバ CPU が 95% に届かない原因の診断（#1107）。
# 使い捨て VM 上でだけ実行する（sysctl・lo の RPS を一時的に変え、終了時に戻す）。
# 使い方（VM の ~/fandhe-backend で）: bash benches/spikes/zero-tax/s3/diag/m5-reconnect-diag.sh [<出力ディレクトリ>]
#   既定の出力は ~/m5diag。終了時に <出力の親>/<出力名>.tar.gz を作る。結果: benches/reports/issue1107-s3-m5-reconnect-diag.md
# 環境変数 BIN_DIR を指定するとビルドせずにそのディレクトリの reject-server・reject-load を使う。
# 環境変数: SRV_CPUS（既定 0,4）LG_CPUS（既定 1-3,5-7）OBS_CPU（既定 7）DUR（既定 15）WARM（既定 5）ONLY（実験名の正規表現）
set -euo pipefail

REPO="${HOME}/fandhe-backend"
OUT="${1:-${HOME}/m5diag}"
SRV_CPUS="${SRV_CPUS:-0,4}"
LG_CPUS="${LG_CPUS:-1-3,5-7}"
DUR="${DUR:-15}"
WARM="${WARM:-5}"
ONLY="${ONLY:-.}"
ADDR="127.0.0.1:3010"
LG_N="$(taskset -c "${LG_CPUS}" nproc)"
OBS_CPU="${OBS_CPU:-7}"

mkdir -p "${OUT}"
ulimit -n 65536 || ulimit -n "$(ulimit -Hn)"
# shellcheck disable=SC1091
source "${HOME}/.cargo/env"

log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "${OUT}/diag.log" >&2; }

# --- 準備: 道具とビルド ------------------------------------------------------------------------
export DEBIAN_FRONTEND=noninteractive
sudo apt-get install -y -qq sysstat >/dev/null 2>&1 || log "sysstat を入れられない"
sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >/dev/null 2>&1 \
    || sudo apt-get install -y -qq linux-tools-gcp linux-tools-common >/dev/null 2>&1 \
    || log "perf を入れられない"
HAVE_PERF=0
sudo perf --version >/dev/null 2>&1 && HAVE_PERF=1
if [ -n "${BIN_DIR:-}" ]; then
    BIN="${BIN_DIR}"
else
    cargo build --release --locked --manifest-path "${REPO}/benches/reject/Cargo.toml" >"${OUT}/build.log" 2>&1
    BIN="${REPO}/benches/reject/target/release"
fi
[ -x "${BIN}/reject-server" ] && [ -x "${BIN}/reject-load" ]

# 実行時の版・VM の型を取る。取れないものは unknown（正本 JSON 側で「不明」として扱う。値を仮定しない）。
gce_meta() { curl -s -m 2 -H 'Metadata-Flavor: Google' "http://metadata.google.internal/computeMetadata/v1/$1" 2>/dev/null | sed 's|.*/||' || true; }
tokio_ver="$(awk '$0 == "name = \"tokio\"" { getline; gsub(/"/, "", $3); print $3; exit }' "${REPO}/benches/reject/Cargo.lock" 2>/dev/null || true)"
git_commit="$(git -C "${REPO}" rev-parse HEAD 2>/dev/null || true)"
git_dirty=unknown
if [ -n "${git_commit}" ]; then
    if [ -z "$(git -C "${REPO}" status --porcelain 2>/dev/null)" ]; then git_dirty=false; else git_dirty=true; fi
fi

# --- 環境の記録 ---------------------------------------------------------------------------------
{
    echo "kernel=$(uname -r)"
    echo "os=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | tr -d '"' | tr ' ' '_' | grep . || echo unknown)"
    echo "machine_type=$(gce_meta instance/machine-type)"
    echo "zone=$(gce_meta instance/zone)"
    echo "vcpus=$(nproc --all)"
    echo "tokio=${tokio_ver:-unknown}"
    echo "commit=${git_commit:-unknown}"
    echo "dirty=${git_dirty}"
    echo "nproc=$(nproc) lg_n=${LG_N} srv_cpus=${SRV_CPUS} lg_cpus=${LG_CPUS} obs_cpu=${OBS_CPU} dur=${DUR} warm=${WARM}"
    echo "have_perf=${HAVE_PERF}"
    echo "cpuidle_driver=$(cat /sys/devices/system/cpu/cpuidle/current_driver 2>/dev/null || echo none)"
    echo "cpuidle_governor=$(cat /sys/devices/system/cpu/cpuidle/current_governor_ro 2>/dev/null || cat /sys/devices/system/cpu/cpuidle/current_governor 2>/dev/null || echo none)"
    for f in /sys/module/haltpoll/parameters/*; do [ -r "$f" ] && echo "haltpoll.$(basename "$f")=$(cat "$f")"; done
    echo "lo_rps_cpus=$(cat /sys/class/net/lo/queues/rx-0/rps_cpus)"
    echo "rps_sock_flow_entries=$(cat /proc/sys/net/core/rps_sock_flow_entries)"
    for k in net.core.somaxconn net.ipv4.tcp_max_syn_backlog net.ipv4.ip_local_port_range net.ipv4.tcp_tw_reuse \
        net.ipv4.tcp_fin_timeout net.ipv4.tcp_max_tw_buckets net.core.netdev_max_backlog kernel.sched_autogroup_enabled; do
        echo "${k}=$(sysctl -n "${k}" 2>/dev/null | tr '\t' ' ')"
    done
    echo "smt=$(cat /sys/devices/system/cpu/smt/control 2>/dev/null || echo unknown)"
    echo "irq_time_accounting=$(grep -h '^CONFIG_IRQ_TIME_ACCOUNTING' "/boot/config-$(uname -r)" 2>/dev/null || echo unknown)"
    echo "clocksource=$(cat /sys/devices/system/clocksource/clocksource0/current_clocksource)"
} >"${OUT}/env.txt"
lscpu -p=CPU,CORE,SOCKET >"${OUT}/lscpu.txt"
cat /proc/interrupts >"${OUT}/interrupts-layout.txt"
for d in /proc/irq/[0-9]*; do
    printf '%s %s\n' "$(basename "$d")" "$(cat "$d/smp_affinity_list" 2>/dev/null || echo '?')"
done >"${OUT}/irq-affinity.txt"

# 以降、このスクリプト自身と観測の子プロセスは OBS_CPU（負荷生成側）に固定する。
taskset -cp "${OBS_CPU}" $$ >/dev/null

# --- 1 回の計測 ---------------------------------------------------------------------------------
LO_RPS_ORIG="$(cat /sys/class/net/lo/queues/rx-0/rps_cpus)"
TW_ORIG="$(sysctl -n net.ipv4.tcp_tw_reuse)"
RANGE_ORIG="$(sysctl -n net.ipv4.ip_local_port_range | tr '\t' ' ')"
HALT_ORIG="$(cat /sys/module/haltpoll/parameters/guest_halt_poll_ns 2>/dev/null || true)"
SERVER_PID=""
restore() {
    [ -n "${SERVER_PID}" ] && kill "${SERVER_PID}" 2>/dev/null || true
    echo "${LO_RPS_ORIG}" | sudo tee /sys/class/net/lo/queues/rx-0/rps_cpus >/dev/null || true
    sudo sysctl -q -w "net.ipv4.tcp_tw_reuse=${TW_ORIG}" || true
    sudo sysctl -q -w "net.ipv4.ip_local_port_range=${RANGE_ORIG}" || true
    [ -z "${HALT_ORIG}" ] || echo "${HALT_ORIG}" | sudo tee /sys/module/haltpoll/parameters/guest_halt_poll_ns >/dev/null || true
}
trap restore EXIT

snap() { # <dir> <tag>
    local d="$1" t="$2" task
    cat /proc/net/sockstat >"${d}/sockstat.${t}"
    cat /proc/stat >"${d}/stat.${t}"
    cat /proc/softirqs >"${d}/softirqs.${t}"
    cat /proc/interrupts >"${d}/interrupts.${t}"
    cat /proc/net/netstat /proc/net/snmp >"${d}/net.${t}"
    cat /proc/schedstat >"${d}/schedstat.${t}"
    grep -E 'ctxt_switches|Threads' "/proc/${SERVER_PID}/status" >"${d}/status.${t}"
    for task in /proc/"${SERVER_PID}"/task/*; do
        printf '%s %s %s %s\n' "$(basename "${task}")" "$(tr ' ' '_' <"${task}/comm")" \
            "$(awk '{sub(/^.*\) /,""); print $12, $13, $37}' "${task}/stat")" "$(cat "${task}/schedstat")"
    done >"${d}/threads.${t}"
}

# run_exp <名前> <経路> <寿命> <接続数> [threads=<n>] [env=<K=V>] [setup=<関数>] [perf=1] [srv=<CPU リスト>]
run_exp() {
    local name="$1" path="$2" lt="$3" conns="$4"; shift 4
    local threads="" senv="" setup="" perf=0 srv="${SRV_CPUS}" kv
    for kv in "$@"; do
        case "${kv}" in threads=*) threads="${kv#*=}" ;; env=*) senv="${kv#*=}" ;; setup=*) setup="${kv#*=}" ;; perf=*) perf="${kv#*=}" ;; srv=*) srv="${kv#*=}" ;; esac
    done
    [[ "${name}" =~ ${ONLY} ]] || return 0
    local d="${OUT}/${name}"
    [ ! -e "${d}" ] || { log "${d} は既にある（別の出力先を指定する）"; return 1; }
    mkdir -p "${d}"
    [ -z "${threads}" ] && { threads="${LG_N}"; [ "${conns}" -ge "${threads}" ] || threads="${conns}"; }
    restore; SERVER_PID=""
    [ -z "${setup}" ] || "${setup}"
    log "${name}: ${path} ${lt} c=${conns} threads=${threads} env=${senv:-none} setup=${setup:-none} perf=${perf} srv=${srv}"
    echo "${srv}" >"${d}/srv_cpus.txt"
    echo "${LG_CPUS}" >"${d}/lg_cpus.txt"
    echo "${threads}" >"${d}/lg_threads.txt"
    # shellcheck disable=SC2086
    env BIND_ADDR="${ADDR}" ${senv} taskset -c "${srv}" "${BIN}/reject-server" >"${d}/server.log" 2>&1 &
    SERVER_PID=$!
    local ready=0
    for _ in $(seq 1 100); do curl -s -o /dev/null -m 1 "http://${ADDR}/health" && { ready=1; break; }; sleep 0.1; done
    [ "${ready}" = 1 ] || { log "${name}: サーバが起動しない"; return 1; }
    local load=("${BIN}/reject-load" --addr "${ADDR}" --path "${path}" --lifetime "${lt}" --connections "${conns}" --threads "${threads}")
    taskset -c "${LG_CPUS}" "${load[@]}" --duration "${WARM}" >/dev/null
    snap "${d}" 0
    taskset -c "${OBS_CPU}" mpstat -P ALL 1 "${DUR}" >"${d}/mpstat.txt" 2>&1 &
    local mp=$!
    # shellcheck disable=SC2016 # 引数は子の bash で展開する
    taskset -c "${OBS_CPU}" bash -c 'sleep "$1"; ss -s >"$2/ss-s.txt"; cat /proc/net/sockstat >"$2/sockstat.mid"; ss -ltn "sport = :3010" >"$2/listen.txt"' _ $((DUR / 2)) "${d}" &
    local ssp=$!
    local pp=""
    if [ "${perf}" = "1" ] && [ "${HAVE_PERF}" = "1" ]; then
        ( sleep 3; sudo taskset -c "${OBS_CPU}" perf record -q -C "${srv}" -g -F 997 -o "${d}/perf.data" -- sleep 8 >/dev/null 2>&1
          sudo taskset -c "${OBS_CPU}" perf stat -C "${srv}" -e 'sched:sched_switch,sched:sched_wakeup,irq:softirq_entry,irq_vectors:reschedule_entry,irq_vectors:call_function_single_entry' \
              -o "${d}/perf-stat.txt" -- sleep 2 >/dev/null 2>&1 || true ) &
        pp=$!
    fi
    taskset -c "${LG_CPUS}" "${load[@]}" --duration "${DUR}" >"${d}/load.json"
    snap "${d}" 1
    wait "${mp}" "${ssp}" || true
    [ -z "${pp}" ] || wait "${pp}" || true
    if [ -f "${d}/perf.data" ]; then
        sudo perf report -i "${d}/perf.data" --stdio --no-children --sort comm,sym --percent-limit 0.5 -g none \
            2>/dev/null | cat >"${d}/perf-report.txt" || true
        sudo perf report -i "${d}/perf.data" --stdio --no-children --sort comm --percent-limit 0.1 -g none \
            2>/dev/null | cat >"${d}/perf-comm.txt" || true
        sudo rm -f "${d}/perf.data"
    fi
    kill "${SERVER_PID}"; wait "${SERVER_PID}" 2>/dev/null || true; SERVER_PID=""
    sudo dmesg | tail -n 20 >"${d}/dmesg-tail.txt" 2>/dev/null || true
    sleep 2
}

# 実験用の設定（restore で既定へ戻る）
# CPU リスト（"0,4"・"1-3,5-7"）を RPS の 16 進マスクにする。32 以上の CPU は桁の扱いが変わるので拒否する。
cpu_mask() {
    local part a b c mask=0
    local IFS=,
    for part in $1; do
        a="${part%-*}"; b="${part#*-}"
        for ((c = a; c <= b; c++)); do
            [ "${c}" -lt 32 ] || { log "cpu_mask: CPU ${c} は 32 以上（未対応）"; return 1; }
            mask=$((mask | (1 << c)))
        done
    done
    printf '%x' "${mask}"
}
rps_srv() { cpu_mask "${SRV_CPUS}" | sudo tee /sys/class/net/lo/queues/rx-0/rps_cpus >/dev/null; }
rps_lg() { cpu_mask "${LG_CPUS}" | sudo tee /sys/class/net/lo/queues/rx-0/rps_cpus >/dev/null; }
tw_wide() { sudo sysctl -q -w net.ipv4.tcp_tw_reuse=1; sudo sysctl -q -w net.ipv4.ip_local_port_range="1024 65535"; }
no_haltpoll() { echo 0 | sudo tee /sys/module/haltpoll/parameters/guest_halt_poll_ns >/dev/null; }

# --- 実験 ---------------------------------------------------------------------------------------
# 基準と有望な介入は 3 回ずつ（基準の幅 93.9〜95.0% に対し 1 回では 1 pt の差を分けられない）。
run_exp ka_401_c256 gate_401 keep_alive 256
run_exp ka_health_c256 healthy keep_alive 256
run_exp re_health_c256 healthy reconnect_each 256
run_exp re_413_c256_a payload_too_large_413 reconnect_each 256
run_exp re_400_c256 malformed_400 reconnect_each 256
run_exp re_413_c128 payload_too_large_413 reconnect_each 128
run_exp re_413_c512 payload_too_large_413 reconnect_each 512
run_exp re_413_c1024 payload_too_large_413 reconnect_each 1024
run_exp re_413_c2048 payload_too_large_413 reconnect_each 2048
run_exp re_413_c256_lgthr12 payload_too_large_413 reconnect_each 256 threads=12
run_exp re_413_c256_srv1 payload_too_large_413 reconnect_each 256 srv=0
run_exp ka_401_c256_srv1 gate_401 keep_alive 256 srv=0
run_exp re_413_c256_tokio1 payload_too_large_413 reconnect_each 256 env=TOKIO_WORKER_THREADS=1
run_exp re_413_c256_tokio3 payload_too_large_413 reconnect_each 256 env=TOKIO_WORKER_THREADS=3
run_exp re_413_c256_tokio4_a payload_too_large_413 reconnect_each 256 env=TOKIO_WORKER_THREADS=4
run_exp ka_401_c256_tokio4 gate_401 keep_alive 256 env=TOKIO_WORKER_THREADS=4
run_exp re_413_c256_rpssrv payload_too_large_413 reconnect_each 256 setup=rps_srv
run_exp re_413_c256_rpslg payload_too_large_413 reconnect_each 256 setup=rps_lg
run_exp re_413_c256_twwide payload_too_large_413 reconnect_each 256 setup=tw_wide
if [ -r /sys/module/haltpoll/parameters/guest_halt_poll_ns ]; then
    run_exp re_413_c256_nohalt payload_too_large_413 reconnect_each 256 setup=no_haltpoll
fi
run_exp perf_ka_401 gate_401 keep_alive 256 perf=1
run_exp perf_re_413 payload_too_large_413 reconnect_each 256 perf=1
run_exp re_413_c256_b payload_too_large_413 reconnect_each 256
run_exp re_413_c256_tokio4_b payload_too_large_413 reconnect_each 256 env=TOKIO_WORKER_THREADS=4
run_exp re_413_c256_c payload_too_large_413 reconnect_each 256
run_exp re_413_c256_tokio4_c payload_too_large_413 reconnect_each 256 env=TOKIO_WORKER_THREADS=4

log "完了"
sudo chown -R "$(id -u):$(id -g)" "${OUT}"
tar -C "$(dirname "${OUT}")" -czf "${OUT}.tar.gz" "$(basename "${OUT}")"

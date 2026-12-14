#!/usr/bin/env bash
# accept-ab.sh: #1203（accept ループを worker で回す）の RPS A/B を使い捨て VM 1 台で測る。
# 使い捨て VM 上でだけ実行する（git worktree を作り、ビルドし、ループバックで負荷をかける）。
# - 計測対象: crates/core/examples/core-bench（`#[tokio::main]` で `bound.run().await` するだけ）。
#   benches/reject の reject-server は両 commit とも自前で accept を worker へ載せる（run_on_worker）ため使わない
# - 負荷: benches/reject の reject-load（--path healthy）。B の木から 1 回だけビルドし、両方の腕で同じものを使う
# - 順序: ラウンドごとに A→B / B→A を入れ替える（ABBA）。サーバはセッションごとに起動し直す
# 使い方（VM の ~/fandhe-backend で）:
#   bash benches/spikes/accept-ab/accept-ab.sh --a-sha <40 桁> --b-sha <40 桁> [--rounds N] [--out DIR]
# 環境変数: SRV_CPUS（既定 0,4）LG_CPUS（既定 1-3,5-7）DUR（既定 15）WARM（既定 5）CONNS（既定 256）
#   LIFETIMES（既定 "reconnect_each keep_alive"）BIN_DIR（指定時はビルドせず core-bench-a・core-bench-b・reject-load を使う）
# 集計: python3 benches/spikes/accept-ab/accept-ab-summarize.py <出力ディレクトリ>
set -euo pipefail

die() { echo "accept-ab.sh: $1" >&2; exit "${2:-1}"; }

A_SHA="" B_SHA="" ROUNDS=10 OUT="${HOME}/accept-ab"
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] || die "$1 には値が必要" 2
    case "$1" in
        --a-sha) A_SHA="$2" ;;
        --b-sha) B_SHA="$2" ;;
        --rounds) ROUNDS="$2" ;;
        --out) OUT="$2" ;;
        *) die "不明な引数 $1" 2 ;;
    esac
    shift 2
done
[[ "${A_SHA}" =~ ^[0-9a-f]{40}$ ]] || die "--a-sha は 40 桁の SHA" 2
[[ "${B_SHA}" =~ ^[0-9a-f]{40}$ ]] || die "--b-sha は 40 桁の SHA" 2
[[ "${ROUNDS}" =~ ^[1-9][0-9]?$ ]] || die "--rounds は 1〜99" 2
SRV_CPUS="${SRV_CPUS:-0,4}"
LG_CPUS="${LG_CPUS:-1-3,5-7}"
DUR="${DUR:-15}"
WARM="${WARM:-5}"
CONNS="${CONNS:-256}"
LIFETIMES="${LIFETIMES:-reconnect_each keep_alive}"
for v in DUR WARM CONNS; do [[ "${!v}" =~ ^[1-9][0-9]*$ ]] || die "${v} は正の整数" 2; done
for lt in ${LIFETIMES}; do [[ "${lt}" =~ ^(reconnect_each|keep_alive)$ ]] || die "LIFETIMES の値が不正: ${lt}" 2; done
ADDR="127.0.0.1:3002"
REPO="$(git rev-parse --show-toplevel)"

[ ! -e "${OUT}" ] || die "${OUT} が既にある（別の出力先を指定する）" 2
mkdir -p "${OUT}/bin" "${OUT}/sessions"
ulimit -n 65536 || ulimit -n "$(ulimit -Hn)"
# shellcheck disable=SC1091
[ -f "${HOME}/.cargo/env" ] && source "${HOME}/.cargo/env"
log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "${OUT}/run.log" >&2; }

# --- 配置の検査: サーバは 1 物理コア、負荷生成はそのコアを含まない ----------------------------------
expand() { # CPU リスト（"0,4"・"1-3,5-7"）を 1 行 1 個へ
    local part IFS=,
    for part in $1; do seq "${part%-*}" "${part#*-}"; done
}
lscpu -p=CPU,CORE | grep -v '^#' >"${OUT}/lscpu.txt"
core_of() { awk -F, -v c="$1" '$1 == c { print $2 }' "${OUT}/lscpu.txt"; }
srv_cores="$(for c in $(expand "${SRV_CPUS}"); do core_of "${c}"; done | sort -u)"
[ "$(printf '%s\n' "${srv_cores}" | grep -c .)" = 1 ] || die "SRV_CPUS（${SRV_CPUS}）が 1 物理コアに収まらない" 2
for c in $(expand "${LG_CPUS}"); do
    [ "$(core_of "${c}")" != "${srv_cores}" ] || die "LG_CPUS がサーバの物理コアを含む（cpu ${c}）" 2
done

# --- ビルド --------------------------------------------------------------------------------------
if [ -n "${BIN_DIR:-}" ]; then
    cp "${BIN_DIR}/core-bench-a" "${BIN_DIR}/core-bench-b" "${BIN_DIR}/reject-load" "${OUT}/bin/"
else
    for arm in a b; do
        sha="${A_SHA}"; [ "${arm}" = b ] && sha="${B_SHA}"
        src="${HOME}/ab-src-${arm}"
        git -C "${REPO}" fetch --quiet origin "${sha}" 2>/dev/null || true
        [ -d "${src}" ] || git -C "${REPO}" worktree add --quiet --detach "${src}" "${sha}"
        [ "$(git -C "${src}" rev-parse HEAD)" = "${sha}" ] || die "${src} が ${sha} ではない"
        log "build ${arm} ${sha}"
        cargo build --release --locked --manifest-path "${src}/Cargo.toml" -p fandhe-backend-core --example core-bench \
            >"${OUT}/build-${arm}.log" 2>&1
        cp "${src}/target/release/examples/core-bench" "${OUT}/bin/core-bench-${arm}"
        awk '$0 == "name = \"tokio\"" { getline; gsub(/"/, "", $3); print $3; exit }' "${src}/Cargo.lock" >"${OUT}/tokio-${arm}.txt"
    done
    log "build reject-load"
    cargo build --release --locked --manifest-path "${HOME}/ab-src-b/benches/reject/Cargo.toml" --bin reject-load \
        >"${OUT}/build-load.log" 2>&1
    cp "${HOME}/ab-src-b/benches/reject/target/release/reject-load" "${OUT}/bin/reject-load"
fi
BIN="${OUT}/bin"

# --- 環境の記録（ホスト名・IP・ユーザー名は記録しない） ---------------------------------------------
gce_meta() { curl -s -m 2 -H 'Metadata-Flavor: Google' "http://metadata.google.internal/computeMetadata/v1/$1" 2>/dev/null | sed 's|.*/||' || true; }
{
    echo "a_sha=${A_SHA}"
    echo "b_sha=${B_SHA}"
    for f in core-bench-a core-bench-b reject-load; do echo "sha256_${f//-/_}=$(sha256sum "${BIN}/${f}" | cut -d' ' -f1)"; done
    echo "tokio_a=$(cat "${OUT}/tokio-a.txt" 2>/dev/null || echo unknown)"
    echo "tokio_b=$(cat "${OUT}/tokio-b.txt" 2>/dev/null || echo unknown)"
    echo "rustc=$(rustc -V 2>/dev/null | tr ' ' '_' || echo unknown)"
    echo "kernel=$(uname -r)"
    echo "os=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | tr -d '"' | tr ' ' '_')"
    echo "machine_type=$(gce_meta instance/machine-type)"
    echo "cpu_model=$(lscpu | sed -n 's/^Model name: *//p' | tr ' ' '_')"
    echo "vcpus=$(nproc --all)"
    echo "srv_cpus=${SRV_CPUS} lg_cpus=${LG_CPUS} dur=${DUR} warm=${WARM} conns=${CONNS} rounds=${ROUNDS}"
    echo "lifetimes=${LIFETIMES// /,}"
    for k in net.core.somaxconn net.ipv4.ip_local_port_range net.ipv4.tcp_tw_reuse net.ipv4.tcp_fin_timeout; do
        echo "${k}=$(sysctl -n "${k}" 2>/dev/null | tr '\t' ' ')"
    done
    echo "smt=$(cat /sys/devices/system/cpu/smt/control 2>/dev/null || echo unknown)"
} >"${OUT}/env.txt"
[ "$(sed -n 's/^sha256_core_bench_a=//p' "${OUT}/env.txt")" != "$(sed -n 's/^sha256_core_bench_b=//p' "${OUT}/env.txt")" ] \
    || die "A と B のバイナリが同一（比較にならない）"

LG_N="$(taskset -c "${LG_CPUS}" nproc)"
SERVER_PID=""
trap '[ -z "${SERVER_PID}" ] || kill "${SERVER_PID}" 2>/dev/null || true' EXIT

snap() { # <dir> <tag>: サーバ CPU の /proc/stat 行・サーバの各スレッドの CPU 時間・TcpExt
    local d="$1" t="$2" task c
    for c in $(expand "${SRV_CPUS}"); do grep "^cpu${c} " /proc/stat; done >"${d}/stat.${t}"
    for task in /proc/"${SERVER_PID}"/task/*; do
        # tid comm utime+stime（comm の空白は _ に置き換える）
        printf '%s %s %s\n' "$(basename "${task}")" "$(tr ' ' '_' <"${task}/comm")" \
            "$(awk '{ sub(/^.*\) /, ""); print $12 + $13 }' "${task}/stat")"
    done >"${d}/threads.${t}"
    grep '^TcpExt:' /proc/net/netstat >"${d}/netstat.${t}"
}

run_session() { # <round> <arm> <lifetime>
    local r="$1" arm="$2" lt="$3"
    local d
    d="${OUT}/sessions/r$(printf '%02d' "${r}")-${lt}-${arm}"
    mkdir -p "${d}"
    env BIND_ADDR="${ADDR}" taskset -c "${SRV_CPUS}" "${BIN}/core-bench-${arm}" >"${d}/server.log" 2>&1 &
    SERVER_PID=$!
    echo "${SERVER_PID}" >"${d}/pid"
    local ready=0
    for _ in $(seq 1 100); do curl -s -o /dev/null -m 1 "http://${ADDR}/health" && { ready=1; break; }; sleep 0.1; done
    [ "${ready}" = 1 ] || die "r${r} ${arm} ${lt}: サーバが起動しない"
    local threads="${LG_N}"
    [ "${CONNS}" -ge "${threads}" ] || threads="${CONNS}"
    local load=("${BIN}/reject-load" --addr "${ADDR}" --path healthy --lifetime "${lt}" --connections "${CONNS}" --threads "${threads}")
    taskset -c "${LG_CPUS}" "${load[@]}" --duration "${WARM}" >/dev/null
    snap "${d}" 0
    taskset -c "${LG_CPUS}" "${load[@]}" --duration "${DUR}" >"${d}/load.json"
    snap "${d}" 1
    kill "${SERVER_PID}"; wait "${SERVER_PID}" 2>/dev/null || true; SERVER_PID=""
    log "r${r} ${lt} ${arm}: $(grep -o '"rps":[0-9.]*' "${d}/load.json")"
    sleep 2
}

log "start rounds=${ROUNDS} lifetimes=${LIFETIMES}"
for r in $(seq 1 "${ROUNDS}"); do
    order="a b"; [ $((r % 2)) = 0 ] && order="b a"
    for lt in ${LIFETIMES}; do
        for arm in ${order}; do run_session "${r}" "${arm}" "${lt}"; done
    done
done
log "完了"
tar -C "$(dirname "${OUT}")" -czf "${OUT}.tar.gz" "$(basename "${OUT}")"

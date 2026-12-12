#!/usr/bin/env bash
# loadgen-ceiling.sh: 2 台構成で負荷生成機の天井を較正する（イシュー #1089）。
# - server: サーバ VM で probe-epoll をワーカ数別に起動し、/proc/stat を 1 秒間隔で `LGC-CPU` に出す
# - client: 生成機で oha の接続数掃引と到着率の段階を実行し、`LGC-POINT` を出す
# - assemble / render: 手元で run ディレクトリから結果 JSON（スキーマ v1）と Markdown を作る
# - 使い方: benches/infra/README.md の較正の例。実行は手動専用（CI には配線しない）
# - 終了コード: 0 成功 / 1 実行失敗・結果不正 / 2 使い方・前提の誤り
# - 安全: bind・接続先はプライベート IPv4（試験用に 127.0.0.1）のみ。IP は出力に残さない
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
PY="${BENCH_DIR}/lib/loadgen_ceiling.py"
PROBE_MANIFEST="${BENCH_DIR}/spikes/probe-null/Cargo.toml"
OHA_VERSION="1.14.0"

die_usage() { echo "エラー: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }

# is_uint <値> <最小> <最大>
is_uint() { [[ "$1" =~ ^(0|[1-9][0-9]{0,8})$ ]] && [ "$1" -ge "$2" ] && [ "$1" -le "$3" ]; }
# list_of_uint <名前> <値> <最小> <最大>: 空白区切りの整数列（1 個以上）を検証する
list_of_uint() {
    local name="$1" v n=0
    for v in $2; do
        is_uint "${v}" "$3" "$4" || die_usage "${name} の値は ${3}..${4} の整数"
        n=$((n + 1))
    done
    [ "${n}" -ge 1 ] || die_usage "${name} が空"
}
# private_ipv4 <値>: 10/8・172.16/12・192.168/16 のみ真
private_ipv4() {
    local a b c d
    [[ "$1" =~ ^(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})$ ]] || return 1
    a="${BASH_REMATCH[1]}"; b="${BASH_REMATCH[2]}"; c="${BASH_REMATCH[3]}"; d="${BASH_REMATCH[4]}"
    [ "$((10#$a))" -le 255 ] && [ "$((10#$b))" -le 255 ] && [ "$((10#$c))" -le 255 ] && [ "$((10#$d))" -le 255 ] || return 1
    a=$((10#$a)); b=$((10#$b))
    [ "${a}" -eq 10 ] || { [ "${a}" -eq 172 ] && [ "${b}" -ge 16 ] && [ "${b}" -le 31 ]; } || { [ "${a}" -eq 192 ] && [ "${b}" -eq 168 ]; }
}
allowed_ip() { [ "$1" = "127.0.0.1" ] || private_ipv4 "$1"; }

now_ms() { echo $(( $(date +%s%N) / 1000000 )); }
now_utc() { date -u +%Y-%m-%dT%H:%M:%SZ; }
sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }

# GCE の machine-type の最後のセグメントだけ（プロジェクト・ゾーンを含むパスは出さない）
machine_type() {
    local t
    t="$(curl -s -m 2 -H 'Metadata-Flavor: Google' http://metadata.google.internal/computeMetadata/v1/instance/machine-type 2>/dev/null | awk -F/ '{print $NF}')" || t=""
    [[ "${t}" =~ ^[a-z0-9-]{1,40}$ ]] && echo "${t}" || echo ""
}
# chronyc の時計のずれ（秒、符号付き）。取れなければ空
clock_offset() {
    command -v chronyc >/dev/null 2>&1 || return 0
    chronyc tracking 2>/dev/null | awk '/^System time/{v=$4; if ($0 ~ /slow/) v=-v; print v; exit}' | grep -E '^-?[0-9.]+$' || true
}

# --- server -------------------------------------------------------------------------------------

cmd_server() {
    local bind="" workers_list="" port_base=3100 max_seconds=12600 dry=0
    while [ $# -gt 0 ]; do
        case "$1" in
            --bind) bind="${2:-}"; shift 2 ;;
            --workers-list) workers_list="${2:-}"; shift 2 ;;
            --port-base) port_base="${2:-}"; shift 2 ;;
            --max-seconds) max_seconds="${2:-}"; shift 2 ;;
            --dry-run) dry=1; shift ;;
            *) die_usage "server: 未知の引数" ;;
        esac
    done
    if [ -z "${workers_list}" ]; then
        local np; np="$(getconf _NPROCESSORS_ONLN)"
        workers_list="1 2 4"; [ "${np}" -le 4 ] || workers_list="${workers_list} ${np}"
    fi
    list_of_uint workers-list "${workers_list}" 1 1024
    is_uint "${port_base}" 1024 60000 || die_usage "--port-base は 1024..60000"
    is_uint "${max_seconds}" 60 86400 || die_usage "--max-seconds は 60..86400"
    if [ -z "${bind}" ]; then bind="$(hostname -I 2>/dev/null | awk '{print $1}')"; fi
    allowed_ip "${bind}" || die_usage "bind はプライベート IPv4（試験用に 127.0.0.1）のみ"
    if [ "${dry}" = 1 ]; then
        for w in ${workers_list}; do echo "[dry-run] PROBE_WORKERS=${w} BIND_ADDR=<bind>:$((port_base + w)) probe-epoll"; done
        return 0
    fi
    [ -r /proc/stat ] || die_usage "server は Linux（/proc）が必要"
    command -v jq >/dev/null 2>&1 || die_usage "jq が必要"
    load_cargo_env
    cargo build --release --locked --manifest-path "${PROBE_MANIFEST}" --bin probe-epoll >&2
    local tdir bin
    tdir="$(cargo metadata --format-version 1 --no-deps --manifest-path "${PROBE_MANIFEST}" | jq -r .target_directory)"
    bin="${tdir}/release/probe-epoll"
    [ -x "${bin}" ] || { echo "エラー: probe-epoll が見つからない" >&2; exit 1; }
    local need=$((4096 * 2 + 256))
    [ "$(ulimit -n)" = unlimited ] || [ "$(ulimit -n)" -ge "${need}" ] || ulimit -n "${need}" 2>/dev/null || die_usage "ulimit -n を ${need} 以上にできない"

    # shellcheck disable=SC2317
    # EXIT トラップは関数を抜けた後に動き、ローカル変数を参照できないため、PID はグローバルへ置く。
    SERVER_PIDS=() SERVER_SAMPLER=""
    # shellcheck disable=SC2317
    cleanup() { local p; for p in ${SERVER_PIDS[@]+"${SERVER_PIDS[@]}"} ${SERVER_SAMPLER:+"${SERVER_SAMPLER}"}; do kill "${p}" 2>/dev/null || true; done; }
    trap cleanup EXIT
    trap 'exit 143' TERM
    trap 'exit 130' INT
    local w
    for w in ${workers_list}; do
        PROBE_WORKERS="${w}" BIND_ADDR="${bind}:$((port_base + w))" "${bin}" >&2 &
        SERVER_PIDS+=("$!")
    done
    local tries
    for w in ${workers_list}; do
        for tries in $(seq 1 100); do
            (exec 3<>"/dev/tcp/${bind}/$((port_base + w))") 2>/dev/null && break
            sleep 0.1
            [ "${tries}" -lt 100 ] || { echo "エラー: probe-epoll が起動しない" >&2; exit 1; }
        done
    done
    local profile
    profile="$(python3 -I "${PY}" profile "${PROBE_MANIFEST}")"
    jq -nc --argjson nproc "$(getconf _NPROCESSORS_ONLN)" --arg mt "$(machine_type)" --arg wl "${workers_list}" \
        --argjson pb "${port_base}" --arg lock "$(sha256_of "${BENCH_DIR}/spikes/probe-null/Cargo.lock")" \
        --argjson profile "${profile}" --arg rf "${RUSTFLAGS:-}" --arg triple "$(rustc -vV | awk '/^host:/{print $2}')" \
        --arg co "$(clock_offset)" --arg ts "$(now_utc)" \
        '{kind:"server", nproc:$nproc, machine_type:(if $mt=="" then null else $mt end), workers_list:$wl, port_base:$pb,
          cargo_lock_sha256:$lock, profile:$profile, rustflags:$rf, target_triple:$triple,
          clock_offset_s:(if $co=="" then null else ($co|tonumber) end), started_at:$ts}' | sed 's/^/LGC-META /'
    echo "LGC-READY"
    # 1 秒間隔の /proc/stat 集計行（user nice system idle iowait irq softirq steal）
    (
        local_end=$(( $(date +%s) + max_seconds ))
        while [ "$(date +%s)" -lt "${local_end}" ]; do
            read -r _ u n s i w irq sirq st _ </proc/stat
            echo "LGC-CPU $(now_ms) ${u} ${n} ${s} ${i} ${w} ${irq} ${sirq} ${st}"
            sleep 1
        done
    ) &
    SERVER_SAMPLER=$!
    wait "${SERVER_SAMPLER}" || true
}

# --- client -------------------------------------------------------------------------------------

cpu_snapshot() { grep '^cpu' /proc/stat >"$1"; }
# cpu_diff <before> <after>: "全コア平均% 最大コア%"
cpu_diff() {
    awk 'FNR==NR{b0[$1]=$2+$3+$4+$7+$8; t0[$1]=$2+$3+$4+$5+$6+$7+$8+$9; next}
         {b=$2+$3+$4+$7+$8; t=$2+$3+$4+$5+$6+$7+$8+$9; dt=t-t0[$1]
          if (dt>0) { p=100*(b-b0[$1])/dt; if ($1=="cpu") avg=p; else if (p>mx) mx=p } }
         END{printf "%.2f %.2f\n", avg, mx}' "$1" "$2"
}

cmd_client() {
    local install_oha=0 wait_s=1200 dry=0
    while [ $# -gt 0 ]; do
        case "$1" in
            --install-oha) install_oha=1; shift ;;
            --wait-server) wait_s="${2:-}"; shift 2 ;;
            --dry-run) dry=1; shift ;;
            *) die_usage "client: 未知の引数" ;;
        esac
    done
    local conns_list="${CONNS_LIST:-64 128 256 512 1024 2048 4096}" duration="${DURATION:-15}" warmup="${WARMUP:-3}"
    local runs="${RUNS:-3}" workers_list="${WORKERS_LIST:-1 2 4 8}" port_base="${PORT_BASE:-3100}"
    local open_conns="${OPEN_CONNS:-1024}" rate_start="${RATE_START:-}" max_stages="${MAX_STAGES:-10}"
    list_of_uint CONNS_LIST "${conns_list}" 1 30000
    list_of_uint WORKERS_LIST "${workers_list}" 1 1024
    is_uint "${duration}" 1 300 || die_usage "DURATION は 1..300"
    is_uint "${warmup}" 0 60 || die_usage "WARMUP は 0..60"
    is_uint "${runs}" 1 9 || die_usage "RUNS は 1..9"
    is_uint "${port_base}" 1024 60000 || die_usage "PORT_BASE は 1024..60000"
    is_uint "${open_conns}" 1 30000 || die_usage "OPEN_CONNS は 1..30000"
    is_uint "${max_stages}" 0 10 || die_usage "MAX_STAGES は 0..10"
    [ -z "${rate_start}" ] || is_uint "${rate_start}" 1 100000000 || die_usage "RATE_START は正の整数"
    is_uint "${wait_s}" 0 7200 || die_usage "--wait-server は 0..7200"
    local max_conns=0 c max_w=0 w
    for c in ${conns_list} "${open_conns}"; do [ "${c}" -le "${max_conns}" ] || max_conns="${c}"; done
    for w in ${workers_list}; do [ "${w}" -le "${max_w}" ] || max_w="${w}"; done

    if [ "${dry}" = 1 ]; then
        for w in ${workers_list}; do for c in ${conns_list}; do
            echo "[dry-run] oha -z ${duration}s -c ${c} --no-tui --output-format json http://<BENCH_SERVER_IP>:$((port_base + w))/health  # runs=${runs}"
        done; done
        echo "[dry-run] open-loop: oha -z ${duration}s -c ${open_conns} -q <rate> --latency-correction ... port=$((port_base + max_w)) 最大 ${max_stages} 段"
        return 0
    fi
    local ip="${BENCH_SERVER_IP:-}"
    if [ -z "${ip}" ] || ! allowed_ip "${ip}"; then die_usage "BENCH_SERVER_IP がプライベート IPv4（試験用に 127.0.0.1）でない"; fi
    [ -r /proc/stat ] || die_usage "client は Linux（/proc）が必要"
    for t in jq curl; do command -v "${t}" >/dev/null 2>&1 || die_usage "${t} が必要"; done
    export PATH="${HOME}/.cargo/bin:${PATH}"
    load_cargo_env
    if [ "$(oha --version 2>/dev/null || true)" != "oha ${OHA_VERSION}" ]; then
        [ "${install_oha}" = 1 ] || die_usage "oha ${OHA_VERSION} が必要（使い捨て VM なら --install-oha）"
        cargo install --locked oha --version "${OHA_VERSION}" >&2
        [ "$(oha --version 2>/dev/null || true)" = "oha ${OHA_VERSION}" ] || die_usage "oha ${OHA_VERSION} を導入できない"
    fi
    local need=$((max_conns * 2 + 256)) range lo hi
    [ "$(ulimit -n)" = unlimited ] || [ "$(ulimit -n)" -ge "${need}" ] || ulimit -n "${need}" 2>/dev/null || die_usage "ulimit -n を ${need} 以上にできない"
    range="$(cat /proc/sys/net/ipv4/ip_local_port_range 2>/dev/null || echo "")"
    lo="${range%%[[:space:]]*}"; hi="${range##*[[:space:]]}"
    is_uint "${lo:-x}" 0 65535 && is_uint "${hi:-x}" 0 65535 && [ $((hi - lo)) -ge "${max_conns}" ] || die_usage "ip_local_port_range が最大接続数に足りない"


    local tmp; tmp="$(mktemp -d)"
    # shellcheck disable=SC2064
    trap "rm -rf '${tmp}'" EXIT
    local deadline=$(( $(date +%s) + wait_s ))
    for w in ${workers_list}; do
        until (exec 3<>"/dev/tcp/${ip}/$((port_base + w))") 2>/dev/null; do
            [ "$(date +%s)" -lt "${deadline}" ] || { echo "エラー: サーバのポートが開かない（待機上限）" >&2; exit 1; }
            sleep 5
        done
    done

    local started commit dirty
    started="$(now_utc)"
    commit="$(git -C "${REPO_ROOT}" rev-parse HEAD)"
    [ -z "$(git -C "${REPO_ROOT}" status --porcelain --untracked-files=no)" ] && dirty=false || dirty=true

    # 成功応答が 0 件の点（全件接続エラー等）では oha の遅延が null になるため、遅延は 0 とし、
    # 飽和判定は non_2xx / conn_errors 側で行う（null との乗算で jq が落ちてランが失われるのを防ぐ）。
    # oha を 1 回走らせ、`LGC-POINT` を出す。引数: ワーカ 接続数 秒 レート(空=閉ループ) 出力するか
    run_point() {
        local wk="$1" cn="$2" dur="$3" rate="$4" emit="$5" url oha_args=() t0 t1 rc=0 out="${tmp}/oha.json"
        url="http://${ip}:$((port_base + wk))/health"
        oha_args=(-z "${dur}s" -c "${cn}" --no-tui --output-format json)
        [ -z "${rate}" ] || oha_args+=(-q "${rate}" --latency-correction)
        cpu_snapshot "${tmp}/s0"
        t0="$(now_ms)"
        timeout --kill-after=10s "$((dur + 60))s" oha "${oha_args[@]}" "${url}" >"${out}" 2>/dev/null || rc=$?
        t1="$(now_ms)"
        cpu_snapshot "${tmp}/s1"
        if [ "${rc}" -ne 0 ] || ! jq -e '.summary' "${out}" >/dev/null 2>&1; then echo "エラー: oha が失敗した（exit ${rc}）" >&2; exit 1; fi
        [ "${emit}" = 1 ] || return 0
        read -r avg mx < <(cpu_diff "${tmp}/s0" "${tmp}/s1")
        jq -c --argjson wk "${wk}" --argjson cn "${cn}" --arg rate "${rate}" --argjson t0 "${t0}" --argjson t1 "${t1}" \
            --argjson avg "${avg}" --argjson mx "${mx}" --arg dl "${DEADLINE_ERR:-aborted due to deadline}" '
            ((.statusCodeDistribution // {}) | to_entries) as $sc
            | ([$sc[] | select(.key | test("^2")) | .value] | add // 0) as $ok
            | ([$sc[] | select(.key | test("^2") | not) | .value] | add // 0) as $bad
            | ([(.errorDistribution // {}) | to_entries[] | select(.key != $dl) | .value] | add // 0) as $ce
            | (.latencyPercentiles // {}) as $lp
            | {workers:$wk, model:(if $rate=="" then "closed" else "open" end), conns:$cn,
               rate:(if $rate=="" then null else ($rate|tonumber) end), t0_ms:$t0, t1_ms:$t1,
               rps:($ok / ([(.summary.total // 0), 1e-9] | max)), non_2xx:$bad, conn_errors:$ce,
               lat:{p50_us:((($lp.p50 // 0)*1e6)), p90_us:((($lp.p90 // 0)*1e6)), p99_us:((($lp.p99 // 0)*1e6)), p999_us:((($lp["p99.9"] // 0)*1e6)),
                    max_us:(((.summary.slowest // 0)*1e6)), count:($ok+$bad)},
               lg_cpu_pct:$avg, lg_max_core_pct:$mx}' "${out}" | sed 's/^/LGC-POINT /'
        jq -r '([(.statusCodeDistribution // {}) | to_entries[] | select(.key | test("^2")) | .value] | add // 0) / ([(.summary.total // 0), 1e-9] | max)' "${out}" >"${tmp}/last_rps"
    }

    jq -nc --argjson nproc "$(getconf _NPROCESSORS_ONLN)" --arg mt "$(machine_type)" --arg oha "oha ${OHA_VERSION}" \
        --arg commit "${commit}" --argjson dirty "${dirty}" --arg ts "${started}" --arg co "$(clock_offset)" \
        --arg cl "${conns_list}" --argjson d "${duration}" --argjson wu "${warmup}" --argjson r "${runs}" \
        --argjson oc "${open_conns}" --arg wl "${workers_list}" \
        '{kind:"client", nproc:$nproc, machine_type:(if $mt=="" then null else $mt end), oha_version:$oha, commit:$commit, dirty:$dirty,
          started_at:$ts, clock_offset_s:(if $co=="" then null else ($co|tonumber) end),
          args:{conns_list:$cl, duration_s:$d, warmup_s:$wu, runs:$r, open_connections:$oc, workers_list:$wl}}' | sed 's/^/LGC-META /'

    local n best=0
    for w in ${workers_list}; do
        for c in ${conns_list}; do
            echo "[w=${w} conns=${c}]" >&2
            [ "${warmup}" -eq 0 ] || run_point "${w}" "${c}" "${warmup}" "" 0
            for n in $(seq 1 "${runs}"); do
                run_point "${w}" "${c}" "${duration}" "" 1
                if [ "${w}" -eq "${max_w}" ]; then
                    best="$(awk -v a="${best}" -v b="$(cat "${tmp}/last_rps")" 'BEGIN{print (b>a)?b:a}')"
                fi
            done
        done
    done

    # 開ループ: サーバ全コアのインスタンスへ、閉ループ最大 RPS の 50% から 1.25 倍ずつ上げる
    local rate
    rate="${rate_start:-$(awk -v b="${best}" 'BEGIN{printf "%d\n", b*0.5}')}"
    for _ in $(seq 1 "${max_stages}"); do
        [ "${rate}" -ge 1 ] || break
        echo "[open w=${max_w} rate=${rate}]" >&2
        run_point "${max_w}" "${open_conns}" "${duration}" "${rate}" 1
        awk -v a="$(cat "${tmp}/last_rps")" -v t="${rate}" 'BEGIN{exit !(a < t*0.99)}' && break
        rate="$(awk -v r="${rate}" 'BEGIN{printf "%d\n", r*1.25 + 1}')"
    done
    jq -nc --arg ts "$(now_utc)" '{kind:"client_done", finished_at:$ts}' | sed 's/^/LGC-META /'
}

# --- assemble / render --------------------------------------------------------------------------

cmd_assemble() {
    local run_dir="" out="" extra=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --run-dir) run_dir="${2:-}"; shift 2 ;;
            --out) out="${2:-}"; shift 2 ;;
            --thr-server-cpu|--thr-rps-growth|--thr-loadgen-cpu) extra+=("$1" "${2:-}"); shift 2 ;;
            *) die_usage "assemble: 未知の引数" ;;
        esac
    done
    [ -d "${run_dir}" ] && [ -n "${out}" ] || die_usage "assemble: --run-dir と --out が必要"
    command -v python3 >/dev/null 2>&1 || die_usage "python3 が必要"
    # 検証に通るまで最終パスへ置かない（不正な JSON を残さない）。
    local stage="${out}.staging.$$" rc=0
    python3 -I "${PY}" assemble --run-dir "${run_dir}" --out "${stage}" ${extra[@]+"${extra[@]}"} || { rm -f "${stage}"; exit 1; }
    bash "${BENCH_DIR}/validate-result.sh" "${stage}" || rc=$?
    case "${rc}" in
        0) ;;
        2) echo "警告: スキーマ検証の前提（python3 + jsonschema）がなく、検証していない（未検証）" >&2 ;;
        *) rm -f "${stage}"; echo "エラー: 結果 JSON がスキーマ v1 に適合しない" >&2; exit 1 ;;
    esac
    mv -f "${stage}" "${out}"
}

cmd_render() {
    [ "${1:-}" = "--input" ] && [ -n "${2:-}" ] || die_usage "render: --input <json> が必要"
    python3 -I "${PY}" render --input "$2"
}

# oha が deadline で打ち切った in-flight 要求は計測の終端であり誤りに数えない
DEADLINE_ERR="aborted due to deadline"

case "${1:-}" in
    server) shift; cmd_server "$@" ;;
    client) shift; cmd_client "$@" ;;
    assemble) shift; cmd_assemble "$@" ;;
    render) shift; cmd_render "$@" ;;
    -h|--help) usage ;;
    *) die_usage "サブコマンドは server / client / assemble / render" ;;
esac

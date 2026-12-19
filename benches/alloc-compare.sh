#!/usr/bin/env bash
# alloc-compare.sh: グローバルアロケータ（システム / mimalloc / jemalloc）の M1・M3 を 2 台構成で比べる（イシュー #1140）。
# 手動専用（CI には配線しない）。ハーネスは #1091 の baseline-2host.sh を再利用し、腕の名前だけ BL_IMPLS で差し替える。
# - build:     サーバ VM。alloc-ref を 3 構成（feature なし / mimalloc / jemalloc）で bench-compare プロファイルでビルドする。
#              同じ feature なしのバイナリをもう 1 本コピーし、実行内の A/A 対（glibcaa）にする
# - serve:     サーバ VM。4 腕を CPU 固定（既定 1,2）で同時起動し CPU・RSS サンプルを出す（run.sh の BENCH_SERVER_CMD から）
# - drive:     負荷生成 VM。baseline-2host.sh drive の薄い委譲（腕の並びは --impls で渡す。ラウンドごとに入れ替える）
# - summarize: 手元で回収した <run-dir>/client-<n>.out と server-<n>.log（n=ラウンド）から比較表を出す
# - drive-sessions: 負荷生成 VM。large-rc・c=256 を 4 腕とも毎回 RESTART する独立セッションで ALLOC_SESSIONS 回（既定 40、8 の倍数）。順序は回転・反転
# - run <run-id> --out-dir D [--sessions N] [--profile on|ab] [--dry-run]: 作成済みの VM 組で build →（--profile なら perf-setup）→ drive-sessions → 回収（--profile ありなら
#              ${out}/profile/large-rc.tar.gz も sha256 を照合して回収）。VM・NAT の作成と削除は呼び出し側（benches/infra/README.md）
# - 使い方・手順: benches/reports/issue1140-allocator.md の「再現手順」（セッション方式は benches/README.md）
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
BUILD_DIR="${HOME}/alloc-build"
# 腕の名前（ポートはこの並び順で割り当たる）。glibc = システムアロケータ、glibcaa = 同一バイナリの A/A 対
ARMS="glibc,glibcaa,mimalloc,jemalloc"
SESSIONS="${ALLOC_SESSIONS:-40}"
SESSION_CELL="large-rc"

die_usage() { echo "エラー: $*" >&2; exit 2; }
# shellcheck source=lib/profile-collect.sh
source "${BENCH_DIR}/lib/profile-collect.sh"
# shellcheck source=lib/perf-setup.sh
source "${BENCH_DIR}/lib/perf-setup.sh"
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }
sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
# round_order（lib/baseline_2host.py）は 2 x 腕数のセッションで回転・反転が 1 周する。端数は腕の測定位置を偏らせるので拒否する
check_sessions() {
    [[ "$1" =~ ^[1-9][0-9]{0,3}$ ]] || die_usage "セッション数は正の整数: $1"
    [ $(($1 % 8)) -eq 0 ] || die_usage "セッション数 $1 は 8（2 x 腕数 4）の倍数にする"
}
# 来歴（sha256sum の出力）の検査。4 腕とも 64 桁の 16 進がちょうど 1 つあり、番兵 glibcaa が glibc と一致すること（空・欠落・重複は失敗）
check_build_sha() {
    local f="$1" a h g=""
    for a in glibc glibcaa mimalloc jemalloc; do
        h="$(awk -v a="${a}" '$2 == a {print $1}' "${f}")"
        [[ "${h}" =~ ^[0-9a-f]{64}$ ]] || die_usage "来歴に ${a} の sha256 が無い、または不正"
        [ "${a}" != glibc ] || g="${h}"
        [ "${a}" != glibcaa ] || [ "${h}" = "${g}" ] || die_usage "番兵 glibcaa が glibc と byte 同一でない"
    done
}

cmd_build() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build は Linux のサーバ VM で実行する"
    mkdir -p "${BUILD_DIR}"
    export REPO_ROOT
    # shellcheck source=lib/build-profile.sh
    # shellcheck disable=SC1091
    source "${BENCH_DIR}/lib/build-profile.sh"
    bp_check >/dev/null
    cd "${REPO_ROOT}/benches/refs"
    local tgt
    tgt="$(cargo metadata --format-version 1 --no-deps | jq -r '.target_directory')"
    local out="${tgt}/${BP_PROFILE_NAME}/alloc-ref"
    cargo build --profile "${BP_PROFILE_NAME}" --locked -p alloc-ref >&2
    cp "${out}" "${BUILD_DIR}/glibc"
    cargo build --profile "${BP_PROFILE_NAME}" --locked -p alloc-ref --features mimalloc >&2
    cp "${out}" "${BUILD_DIR}/mimalloc"
    cargo build --profile "${BP_PROFILE_NAME}" --locked -p alloc-ref --features jemalloc >&2
    cp "${out}" "${BUILD_DIR}/jemalloc"
    cp "${BUILD_DIR}/glibc" "${BUILD_DIR}/glibcaa"
    local sums
    sums="$(cd "${BUILD_DIR}" && sha256sum glibc glibcaa mimalloc jemalloc | awk '{print $2"="substr($1,1,12)}' | tr '\n' ' ')"
    printf '%s\n' "$(for a in glibc glibcaa mimalloc jemalloc; do printf '%s=%s/%s,' "${a}" "${BUILD_DIR}" "${a}"; done | sed 's/,$//')" >"${BUILD_DIR}/bins"
    bp_dump "${BUILD_DIR}/build-profile.json" "${BUILD_DIR}/glibc" "${BUILD_DIR}/mimalloc" "${BUILD_DIR}/jemalloc" >&2 || echo "警告: build-profile のダンプに失敗" >&2
    wc -c "${BUILD_DIR}/glibc" "${BUILD_DIR}/mimalloc" "${BUILD_DIR}/jemalloc" | awk '$2 != "total" {print "サイズ", $1, $2}' >&2
    echo "build 完了（sha256 先頭 12 桁: ${sums}）"
}

cmd_serve() {
    local cpus="${BASELINE_SERVER_CPUS:-1,2}" ip topo
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die_usage "自分の内部 IP を取得できない"
    [ -r "${BUILD_DIR}/bins" ] || die_usage "先に build を実行する"
    topo="$(lscpu -p=CPU,CORE,SOCKET 2>/dev/null | grep -v '^#' | tr '\n' ' ' || true)"
    ulimit -n 65536 2>/dev/null || true
    BL_IMPLS="${ARMS}" exec python3 -I "${BENCH_DIR}/lib/baseline_2host.py" serve --bind "${ip}" --cpus "${cpus}" \
        --bins "$(cat "${BUILD_DIR}/bins")" --topology "${topo}" --pidfile "${HOME}/alloc-serve.pid" "$@"
}

cmd_drive() {
    # 開ループ・perf は取らない（--open-runs 0 --perf-secs 0）。M1（飽和 RPS・CPU/req）と M3（p99・RSS）に絞る。
    export BL_IMPLS="${ARMS}"
    exec bash "${BENCH_DIR}/baseline-2host.sh" drive --open-runs 0 --perf-secs 0 "$@"
}

# large-rc の独立セッション（#1321）。毎回 RESTART するので、遅い回が「起動ごとに当たり外れが決まる」型でも回ごとに独立に引き直せる
cmd_drive_sessions() {
    check_sessions "${SESSIONS}"
    export BL_IMPLS="${ARMS}"
    exec bash "${BENCH_DIR}/baseline-2host.sh" drive --impls "${ARMS//,/ }" --cells "${SESSION_CELL}" --conns 256 --duration 10 --warmup 2 \
        --sessions "${SESSIONS}" --runs 1 --open-runs 0 --perf-secs 0 "$@"
}

cmd_run() {
    local id="" out="" dry=0 n="${SESSIONS}" prof=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --out-dir) out="${2:-}"; shift 2 ;;
            --sessions) n="${2:-}"; shift 2 ;;
            --profile) prof="${2:-}"; shift 2 ;;
            --dry-run) dry=1; shift ;;
            -*) die_usage "run: 未知の引数 $1" ;;
            *) [ -z "${id}" ] || die_usage "run: run-id は 1 つだけ"; id="$1"; shift ;;
        esac
    done
    [[ "${id}" =~ ^[A-Za-z0-9-]{1,40}$ ]] || die_usage "run: run-id が不正"
    check_sessions "${n}"
    case "${prof}" in "" | on | ab) ;; *) die_usage "run: --profile は on か ab" ;; esac
    case "${out}" in "" | *..*) die_usage "run: --out-dir が不正（空または .. を含む）" ;; /*) ;; *) die_usage "run: --out-dir は絶対パス" ;; esac
    # serve の寿命の上限（1 窓 10 秒 + 暖機 2 秒 + 再起動の余裕。採取ありは窓ごとに 20 秒を足す）。計測が終われば BYE で先に止まる
    local est=$((n * 4 * 18 + 600))
    [ -z "${prof}" ] || est=$((est + 20 * n * 4))
    [ "${est}" -le 14400 ] || die_usage "run: --sessions ${n} は serve の寿命の上限 14400 秒を超える（見積もり ${est} 秒）。セッション数を減らすか分けて測る"
    local runsh="${BENCH_DIR}/infra/run.sh" base="${BENCH_INFRA_OUT_BASE:-${BENCH_DIR}/out/infra}"
    local serve="bash benches/alloc-compare.sh serve --max-seconds ${est}" prof_drive=()
    [ -z "${prof}" ] || { serve="${serve} --profile"; prof_drive=(--profile "${prof}"); }
    local plan=("prepare ${id}" "detach ${id} build -- bash benches/alloc-compare.sh build")
    [ -z "${prof}" ] || plan+=("exec ${id} -- bash benches/alloc-compare.sh perf-setup（linux-tools・perf 用の sysctl）")
    plan+=("measure(sessions x${n}, arms=${ARMS}, ${SESSION_CELL}, c=256) serve='${serve}' -> ${out}/sessions/client-1.out")
    [ -z "${prof}" ] || plan+=("profile(${prof}): profile-fold → profile-pack → get -> ${out}/profile/${SESSION_CELL}.tar.gz（sha256 を照合）→ profile-summary")
    plan+=("collect build-sha256.txt・env-manifest -> ${out}")
    if [ "${dry}" = 1 ]; then
        printf '計画: %s\n' "${plan[@]}"
        return 0
    fi
    [ ! -e "${out}" ] || [ -z "$(ls -A "${out}")" ] || die_usage "run: --out-dir は空か未作成にする（既存の生データを上書きしない）"
    mkdir -p "${out}/sessions"
    local job rc
    job="allocbuild-$(date +%s)"
    bash "${runsh}" prepare "${id}"
    bash "${runsh}" detach "${id}" "${job}" -- bash benches/alloc-compare.sh build
    while :; do
        rc=0
        bash "${runsh}" status "${id}" "${job}" || rc=$?
        [ "${rc}" -ne 3 ] && break
        sleep 20
    done
    [ "${rc}" -eq 0 ] || { bash "${runsh}" exec "${id}" -- bash -lc 'tail -30 "$HOME/detached/'"${job}"'/out.log"' || true; die_usage "ビルドが失敗した"; }
    # 来歴: 腕ごとの sha256（ファイル名だけ。パスは残さない）。glibcaa は glibc と byte 同一でなければ番兵にならない
    bash "${runsh}" exec "${id}" -- bash -lc 'cd "$HOME/alloc-build" && sha256sum glibc glibcaa mimalloc jemalloc' >"${out}/build-sha256.txt"
    check_build_sha "${out}/build-sha256.txt"
    if [ -n "${prof}" ]; then
        bash "${runsh}" exec "${id}" -- bash benches/alloc-compare.sh perf-setup
        mkdir -p "${out}/profile"
    fi
    BENCH_SERVER_CMD="${serve}" bash "${runsh}" measure "${id}" -- env "ALLOC_SESSIONS=${n}" bash benches/alloc-compare.sh drive-sessions --install-oha ${prof_drive[@]+"${prof_drive[@]}"}
    cp "${base}/${id}/client.out" "${out}/sessions/client-1.out"
    cp "${base}/${id}/server.log" "${out}/sessions/server-1.log"
    cp "${base}/${id}/"env-manifest-*.json "${out}/" 2>/dev/null || true
    if [ ! -s "${out}/sessions/server-1.log" ] || ! grep -q '"client_done"' "${out}/sessions/client-1.out"; then die_usage "セッションのログが完了していない"; fi
    if [ -n "${prof}" ]; then
        collect_profile "${runsh}" "${id}" "${out}" "${SESSION_CELL}"
        bash "${BENCH_DIR}/baseline-2host.sh" profile-summary --out "${out}/profile/summary.json" --server-log "${out}/sessions/server-1.log" \
            --client-out "${out}/sessions/client-1.out" >/dev/null || echo "警告: profile-summary に失敗した" >&2
    fi
    echo "run 完了: ${out}"
}

# perf_probe <cpus>: serve（lib/session_profile.py の既定）と同じイベント・CPU 指定で 1 秒だけ採取し、データが書けたら 0
# 権限不足（perf_event_paranoid）やイベント不可を、計測の前に検出するため
perf_probe() {
    local d rc=0
    d="$(mktemp -d "${TMPDIR:-/tmp}/alloc-perf-probe.XXXXXX")"
    perf record -q -a -C "$1" -e cpu-clock -F 499 -g -o "${d}/probe.data" -- sleep 1 >/dev/null 2>&1 || rc=$?
    if [ "${rc}" -eq 0 ] && [ ! -s "${d}/probe.data" ]; then rc=1; fi
    rm -f "${d}/probe.data" "${d}/probe.data.old"
    rmdir "${d}"
    return "${rc}"
}

# perf-setup: サーバ VM。perf を準備し、実際に採取できなければ失敗する（採取なしのまま計測時間を使わない）
cmd_perf_setup() {
    [ "$(uname -s)" = Linux ] || die_usage "perf-setup は Linux のサーバ VM で実行する"
    perf_setup
    perf_probe "${BASELINE_SERVER_CPUS:-1,2}" || die_usage "perf で採取できない（未導入・権限不足・イベント不可）"
}

cmd_summarize() {
    python3 -I "${BENCH_DIR}/lib/alloc_compare.py" "$@"
}

# 直接実行のときだけ振り分ける（セルフテストは source して関数を呼ぶ）
if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi
case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive) shift; cmd_drive "$@" ;;
    drive-sessions) shift; cmd_drive_sessions "$@" ;;
    run) shift; cmd_run "$@" ;;
    perf-setup) shift; cmd_perf_setup "$@" ;;
    summarize) shift; cmd_summarize "$@" ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは build / serve / drive / drive-sessions / run / perf-setup / summarize" ;;
esac

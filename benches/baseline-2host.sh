#!/usr/bin/env bash
# baseline-2host.sh: 2 台構成で比較実装の M1・M1'・M5 のベースラインを取る（イシュー #1091）。手動専用（CI には配線しない）。
# - build:    サーバ VM。bench-compare プロファイルで 4 実装と reject-bench をビルドし、perf を導入し、build.json を作る
# - serve:    サーバ VM。4 実装を CPU 固定で同時起動し、CPU サンプルを出す（`benches/infra/run.sh` の BENCH_SERVER_CMD から）
# - drive:    負荷生成 VM。接続数掃引（M1）と開ループ（M1'）を実行し `BL-*` 行を出す（run.sh measure のクライアントコマンド）
# - m5:       サーバ VM。固定 CPU とコア分割で M5（拒否経路）を loopback で計測する（detach で実行）
# - profile-fold / profile-pack / profile-summary: serve --profile で採ったセッション別プロファイルの畳み込み（サーバ VM、計測後）・
#             tar 化（サーバ VM。`files=N sha256=H` を出力）・匿名化した集計（手元。lib/session_profile.py、#1311）
# - profile-compare: 速い回と遅い回のプロファイル・VM 指標の差の集計（手元。lib/profile_compare.py、#1312）
# - assemble / render: 手元で run ディレクトリから結果 JSON（スキーマ v1）と Markdown を作る
# - 使い方・手順: benches/reports/issue1091-baseline.md の「再現手順」と benches/infra/README.md
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
PY="${BENCH_DIR}/lib/baseline_2host.py"
OHA_VERSION="1.15.0"
BUILD_DIR="${BASELINE_BUILD_DIR:-${HOME}/baseline-build}"

die_usage() { echo "エラー: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }

cmd_build() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build は Linux のサーバ VM で実行する"
    mkdir -p "${BUILD_DIR}"
    export REPO_ROOT
    # perf（cpu-clock サンプリング用）。導入できなくても続行し、採取側が「perf なし」と記録する。
    sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >&2 || echo "警告: perf を導入できない" >&2
    sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >&2 || echo "警告: perf 用の sysctl を設定できない" >&2
    cd "${REPO_ROOT}"
    local golden=pass
    cargo test --locked -p fandhe-backend-core --test limits_golden >&2 || golden=fail
    # shellcheck source=lib/build-profile.sh
    # shellcheck disable=SC1091
    source "${BENCH_DIR}/lib/build-profile.sh"
    bp_check >/dev/null
    cargo build --profile "${BP_PROFILE_NAME}" --locked -p axum-ref --bin axum-ref >&2
    cargo build --profile "${BP_PROFILE_NAME}" --locked -p fandhe-backend-core --example core-bench >&2
    cargo build --profile "${BP_PROFILE_NAME}" --locked --manifest-path benches/refs/Cargo.toml -p actix-ref -p hyper-ref >&2
    cargo build --release --locked --manifest-path benches/reject/Cargo.toml >&2
    local rt ft rj
    rt="$(cargo metadata --format-version 1 --no-deps | jq -r '.target_directory')"
    ft="$(cargo metadata --format-version 1 --no-deps --manifest-path benches/refs/Cargo.toml | jq -r '.target_directory')"
    rj="$(cargo metadata --format-version 1 --no-deps --manifest-path benches/reject/Cargo.toml | jq -r '.target_directory')"
    local bins="fandhe=${rt}/${BP_PROFILE_NAME}/examples/core-bench,axum=${rt}/${BP_PROFILE_NAME}/axum-ref,hyper=${ft}/${BP_PROFILE_NAME}/hyper-ref,actix=${ft}/${BP_PROFILE_NAME}/actix-ref"
    echo "${bins}" >"${BUILD_DIR}/bins"
    echo "${rj}/release/reject-load" >"${BUILD_DIR}/reject-load"
    echo "${rj}/release/reject-server" >"${BUILD_DIR}/reject-server"
    bp_dump "${BUILD_DIR}/build-profile.json" "${rt}/${BP_PROFILE_NAME}/examples/core-bench" "${rt}/${BP_PROFILE_NAME}/axum-ref" \
        "${ft}/${BP_PROFILE_NAME}/hyper-ref" "${ft}/${BP_PROFILE_NAME}/actix-ref" >&2
    python3 -I "${PY}" build-info --repo "${REPO_ROOT}" --bins "${bins}" --commit "$(git rev-parse HEAD)" --golden-test "${golden}" \
        --profile-dump "${BUILD_DIR}/build-profile.json" --out "${BUILD_DIR}/build.json"
    echo "build 完了（golden テスト: ${golden}）"
}

# build-s1: S1（イシュー #1100）のスパイク（benches/spikes/per-core）を 1 回ビルドし、基準 tokio・腕 a・腕 b の起動ラッパーを
# 通常用（plain）と AC13 用（ac13）の 2 組で作る。ワーカ数は S1_WORKERS（既定 2、CPU 固定 1,2 と合わせる）。
# 使い方: BASELINE_BUILD_DIR=~/s1-build/plain bash benches/baseline-2host.sh serve ...（ac13 も同様）
# S1 用のラッパー: per-core-spike を腕・ワーカ数・固定の有無つきで exec する。
# バイナリのパスは %q でエスケープし、ワーカ数は正の整数だけを受け付ける（環境変数をそのままシェルへ埋め込まない）
write_s1_wrapper() { # <ラッパーのパス> <バイナリのパス> <腕 a|b|baseline> <ワーカ数> <pin 0|1> <ac13 0|1> <統計ファイルの名前>
    local wrap="$1" bin="$2" arm="$3" workers="$4" pin="$5" ac="$6" name="$7"
    case "${arm}" in a | b | baseline) ;; *) die_usage "S1 の腕は a / b / baseline" ;; esac
    [[ "${workers}" =~ ^[1-9][0-9]{0,3}$ ]] || die_usage "S1_WORKERS は正の整数（1〜9999）: ${workers}"
    [[ "${name}" =~ ^[a-z0-9-]{1,20}$ ]] || die_usage "S1 の実装名が不正: ${name}"
    {
        printf '#!/usr/bin/env bash\n'
        printf 'exec %q --arm %s --workers %s' "${bin}" "${arm}" "${workers}"
        [ "${pin}" = 1 ] && printf ' --pin'
        [ "${ac}" = 1 ] && printf ' --ac13'
        # shellcheck disable=SC2016 # ラッパー側で展開させるため単一引用符で書く
        printf ' --count-requests "${S1_COUNT:-off}" --stats-file "${HOME}/s1-stats-%s.json" --stats-interval-secs 1 --bind "${BIND_ADDR}"\n' "${name}"
    } >"${wrap}"
    chmod +x "${wrap}"
}

cmd_build_s1() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build-s1 は Linux のサーバ VM で実行する"
    local root="${HOME}/s1-build" w="${S1_WORKERS:-2}"
    [[ "${w}" =~ ^[1-9][0-9]{0,3}$ ]] || die_usage "S1_WORKERS は正の整数（1〜9999）: ${w}"
    sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >&2 || echo "警告: perf を導入できない" >&2
    sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >&2 || echo "警告: perf 用の sysctl を設定できない" >&2
    cd "${REPO_ROOT}"
    local golden=pass
    cargo test --locked -p fandhe-backend-core --test limits_golden >&2 || golden=fail
    (cd benches/spikes/per-core && cargo build --release --locked >&2)
    local bin="${REPO_ROOT}/benches/spikes/per-core/target/release/per-core-spike" mode arm name kv pin ac
    [ -x "${bin}" ] || die_usage "per-core-spike が無い"
    for mode in plain ac13; do
        mkdir -p "${root}/${mode}"
        local bins=""
        ac=0; [ "${mode}" = ac13 ] && ac=1
        for kv in tokio:baseline arm-a:a arm-b:b; do
            name="${kv%%:*}"; arm="${kv#*:}"
            pin=1; [ "${arm}" = baseline ] && pin=0
            write_s1_wrapper "${root}/${mode}/${name}" "${bin}" "${arm}" "${w}" "${pin}" "${ac}" "${name}"
            bins="${bins:+${bins},}${name}=${root}/${mode}/${name}"
        done
        echo "${bins}" >"${root}/${mode}/bins"
        python3 -I "${PY}" build-info --s1 --repo "${REPO_ROOT}" --bins "${bins}" --commit "$(git rev-parse HEAD)" --golden-test "${golden}" \
            --spike-bin "${bin}" --workers "${w}" --out "${root}/${mode}/build.json"
    done
    echo "build-s1 完了（golden テスト: ${golden}）"
}

cmd_serve() {
    local cpus="${BASELINE_SERVER_CPUS:-1,2}" ip
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die_usage "自分の内部 IP を取得できない"
    [ -r "${BUILD_DIR}/bins" ] || die_usage "先に build を実行する（${BUILD_DIR}/bins が無い）"
    local topo
    topo="$(lscpu -p=CPU,CORE,SOCKET 2>/dev/null | grep -v '^#' | tr '\n' ' ' || true)"
    ulimit -n 65536 2>/dev/null || true
    exec python3 -I "${PY}" serve --bind "${ip}" --cpus "${cpus}" --bins "$(cat "${BUILD_DIR}/bins")" --topology "${topo}" "$@"
}

cmd_drive() {
    local install_oha=0 args=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --install-oha) install_oha=1; shift ;;
            *) args+=("$1"); shift ;;
        esac
    done
    load_cargo_env
    export PATH="${HOME}/.cargo/bin:${PATH}"
    local ip="${BENCH_SERVER_IP:-}"
    [ -n "${ip}" ] || die_usage "BENCH_SERVER_IP が未設定"
    if [ "$(oha --version 2>/dev/null || true)" != "oha ${OHA_VERSION}" ]; then
        [ "${install_oha}" = 1 ] || die_usage "oha ${OHA_VERSION} が必要（使い捨て VM なら --install-oha）"
        cargo install --locked oha --version "${OHA_VERSION}" >&2
    fi
    # 毎回張り直す接続（reconnect_each）で一時ポートと TIME_WAIT が律速にならないようにする。値は環境マニフェストの sysctl に残る。
    sudo sysctl -q net.ipv4.tcp_tw_reuse=1 "net.ipv4.ip_local_port_range=1024 65535" >&2 || echo "警告: sysctl を設定できない" >&2
    exec python3 -I "${PY}" drive --server-ip "${ip}" --oha "$(command -v oha)" ${args[@]+"${args[@]}"}
}

# M5 用のラッパー: 実装のバイナリを exec する。バイナリのパスは %q でシェル用にエスケープして埋め込む
write_m5_wrapper() { # <ラッパーのパス> <バイナリのパス>
    local wrap="$1" bin="$2"
    {
        printf '#!/usr/bin/env bash\n'
        # shellcheck disable=SC2016 # ラッパー側で展開させるため単一引用符で書く
        printf 'if [ "${1:-}" = "--print-limits" ]; then echo %s; exit 0; fi\n' "'{}'"
        printf 'exec %q "$@"\n' "${bin}"
    } >"${wrap}"
    chmod +x "${wrap}"
}

cmd_m5() {
    load_cargo_env
    [ -r "${BUILD_DIR}/bins" ] || die_usage "先に build を実行する"
    local out="${M5_OUT:-${HOME}/baseline-m5}" load server_cpus="${M5_SERVER_CPUS:-1,2}" loadgen_cpus="${M5_LOADGEN_CPUS:-0,3,4,7}"
    load="$(cat "${BUILD_DIR}/reject-load")"
    rm -rf "${out}" && mkdir -p "${out}/wrap"
    pkill -f 'baseline_2host.py serve' 2>/dev/null || true
    sleep 2
    local kv name bin i=0 kvs=()
    # 空白で分割しない（パスに空白があっても壊れない）。区切りは , のみ
    IFS=',' read -r -a kvs <"${BUILD_DIR}/bins"
    for kv in "${kvs[@]}"; do
        name="${kv%%=*}"; bin="${kv#*=}"
        write_m5_wrapper "${out}/wrap/${name}" "${bin}"
        echo "[m5 ${name}]" >&2
        (cd "${REPO_ROOT}" && SKIP_BUILD=1 REJECT_SERVER_BIN="${out}/wrap/${name}" REJECT_LOAD_BIN="${load}" SERVER_CPUS="${server_cpus}" \
            LOADGEN_CPUS="${loadgen_cpus}" PATHS="not_found_404 malformed_400" RUNS="${M5_RUNS:-3}" DURATION_S="${M5_DURATION:-10}" WARMUP_S="${M5_WARMUP:-2}" \
            CONNECTIONS_SWEEP="${M5_SWEEP:-64 128 256}" TARGET_PORT=$((3310 + i)) OUT_DIR="${out}/${name}" bash benches/bench-reject.sh >/dev/null)
        i=$((i + 1))
    done
    echo "[m5 fandhe-reject-server]" >&2
    (cd "${REPO_ROOT}" && SKIP_BUILD=1 REJECT_SERVER_BIN="$(cat "${BUILD_DIR}/reject-server")" REJECT_LOAD_BIN="${load}" SERVER_CPUS="${server_cpus}" \
        LOADGEN_CPUS="${loadgen_cpus}" RUNS="${M5_RUNS:-3}" DURATION_S="${M5_DURATION:-10}" WARMUP_S="${M5_WARMUP:-2}" \
        CONNECTIONS_SWEEP="${M5_SWEEP:-64 128 256}" TARGET_PORT=3320 OUT_DIR="${out}/fandhe-reject-server" bash benches/bench-reject.sh >/dev/null)
    rm -rf "${out}/wrap"
    tar -C "$(dirname "${out}")" -czf "${out}.tar.gz" "$(basename "${out}")"
    echo "m5 完了: ${out}.tar.gz"
}

cmd_assemble() {
    local run_dir="" out=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --run-dir) run_dir="${2:-}"; shift 2 ;;
            --out) out="${2:-}"; shift 2 ;;
            *) die_usage "assemble: 未知の引数" ;;
        esac
    done
    [ -d "${run_dir}" ] && [ -n "${out}" ] || die_usage "assemble: --run-dir と --out が必要"
    local stage="${out}.staging.$$" ext="${out%.json}.ext.json" rc=0
    python3 -I "${PY}" assemble --run-dir "${run_dir}" --out "${stage}" --ext-out "${ext}.staging.$$" || { rm -f "${stage}" "${ext}.staging.$$"; exit 1; }
    bash "${BENCH_DIR}/validate-result.sh" "${stage}" || rc=$?
    case "${rc}" in
        0) ;;
        2) echo "警告: スキーマ検証の前提（python3 + jsonschema）がなく、検証していない（未検証）" >&2 ;;
        *) rm -f "${stage}" "${ext}.staging.$$"; echo "エラー: 結果 JSON がスキーマ v1 に適合しない" >&2; exit 1 ;;
    esac
    mv -f "${stage}" "${out}"
    mv -f "${ext}.staging.$$" "${ext}"
}

cmd_render() {
    [ "${1:-}" = "--input" ] && [ -n "${2:-}" ] || die_usage "render: --input <json> が必要"
    python3 -I "${PY}" render --input "$2"
}

SP="${BENCH_DIR}/lib/session_profile.py"
cmd_profile_fold() { python3 -I "${SP}" fold "$@"; }
cmd_profile_pack() { python3 -I "${SP}" pack "$@"; }
cmd_profile_summary() { python3 -I "${SP}" summary "$@"; }
cmd_profile_compare() { python3 -I "${BENCH_DIR}/lib/profile_compare.py" compare "$@"; }

# 直接実行のときだけ振り分ける（セルフテストは source して関数を呼ぶ）
if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi
case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    build-s1) shift; cmd_build_s1 "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive) shift; cmd_drive "$@" ;;
    m5) shift; cmd_m5 "$@" ;;
    assemble) shift; cmd_assemble "$@" ;;
    render) shift; cmd_render "$@" ;;
    profile-fold) shift; cmd_profile_fold "$@" ;;
    profile-pack) shift; cmd_profile_pack "$@" ;;
    profile-summary) shift; cmd_profile_summary "$@" ;;
    profile-compare) shift; cmd_profile_compare "$@" ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは build / serve / drive / m5 / assemble / render / profile-fold / profile-pack / profile-summary / profile-compare" ;;
esac

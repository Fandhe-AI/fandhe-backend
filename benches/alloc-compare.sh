#!/usr/bin/env bash
# alloc-compare.sh: グローバルアロケータ（システム / mimalloc / jemalloc）の M1・M3 を 2 台構成で比べる（イシュー #1140）。
# 手動専用（CI には配線しない）。ハーネスは #1091 の baseline-2host.sh を再利用し、腕の名前だけ BL_IMPLS で差し替える。
# - build:     サーバ VM。alloc-ref を 3 構成（feature なし / mimalloc / jemalloc）で bench-compare プロファイルでビルドする。
#              同じ feature なしのバイナリをもう 1 本コピーし、実行内の A/A 対（glibcaa）にする
# - serve:     サーバ VM。4 腕を CPU 固定（既定 1,2）で同時起動し CPU・RSS サンプルを出す（run.sh の BENCH_SERVER_CMD から）
# - drive:     負荷生成 VM。baseline-2host.sh drive の薄い委譲（腕の並びは --impls で渡す。ラウンドごとに入れ替える）
# - summarize: 手元で回収した <run-dir>/client-<n>.out と server-<n>.log（n=ラウンド）から比較表を出す
# - 使い方・手順: benches/reports/issue1140-allocator.md の「再現手順」
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
BUILD_DIR="${HOME}/alloc-build"
# 腕の名前（ポートはこの並び順で割り当たる）。glibc = システムアロケータ、glibcaa = 同一バイナリの A/A 対
ARMS="glibc,glibcaa,mimalloc,jemalloc"

die_usage() { echo "エラー: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }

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

cmd_summarize() {
    python3 -I "${BENCH_DIR}/lib/alloc_compare.py" "$@"
}

case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive) shift; cmd_drive "$@" ;;
    summarize) shift; cmd_summarize "$@" ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは build / serve / drive / summarize" ;;
esac

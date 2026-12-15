#!/usr/bin/env bash
# pgo-bolt.sh: fandhe の PGO・BOLT の効果を 2 台構成で測り、ビルドの再現性を記録する（イシュー #1139）。手動専用（CI には配線しない）。
# - build:   サーバ VM。base / PGO / BOLT / PGO+BOLT を作る（計装ビルド -> 学習負荷 -> プロファイル -> 再ビルド）。
#            再現性の対照（クリーンな target での再ビルド・同じプロファイルでの再最適化・プロファイル再採取）も行い build.json を作る。
#            BOLT の導入に失敗したら PGO のみで続け、段階の終了コードに残す
# - serve:   サーバ VM。変種を CPU 固定で同時起動する（`benches/infra/run.sh` の BENCH_SERVER_CMD から。引数は baseline_2host.py serve へ）
# - analyze: 手元。セッションの出力（client.out・server.log）と build.json から JSON を作る（`--session DIR` を繰り返す）
# - render:  手元。analyze の JSON から Markdown を出す
# - 負荷側は `baseline-2host.sh drive --rounds N` をそのまま使う。手順と結果は benches/reports/issue1139-pgo-bolt.md
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
PY="${BENCH_DIR}/lib/pgo_bolt.py"
BL_PY="${BENCH_DIR}/lib/baseline_2host.py"
WORK="${PGOBOLT_WORK:-${HOME}/pgobolt}"
OHA_VERSION="1.15.0"
BOLT_VER="${PGOBOLT_BOLT_VER:-20}"
SERVER_CPUS="${PGOBOLT_SERVER_CPUS:-1,2}"
LOAD_CPUS="${PGOBOLT_LOAD_CPUS:-0,3,4,5,6,7}"
TRAIN_SECS="${PGOBOLT_TRAIN_SECS:-20}"
TRAIN_RC_SECS="${PGOBOLT_TRAIN_RC_SECS:-10}"
TRAIN_CONNS="${PGOBOLT_TRAIN_CONNS:-128}"
TRAIN_PORT="${PGOBOLT_TRAIN_PORT:-3400}"
RELOC_FLAGS="-Clink-arg=-Wl,--emit-relocs"
# BOLT の最適化オプション（rustc・Rust プロジェクトの BOLT 適用で使われる組）。
BOLT_OPTS=(-reorder-blocks=ext-tsp -reorder-functions=hfsort -split-functions -split-all-cold -split-eh -dyno-stats)

die_usage() { echo "エラー: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
log() { echo "[pgo-bolt $(date -u +%H:%M:%S)] $*" >&2; }
fact() { printf '%s\t%s\n' "$1" "$2" >>"${WORK}/facts.tsv"; }
reg_file() { printf '%s\t%s\n' "$1" "$2" >>"${WORK}/files.tsv"; }
pair() { printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" >>"${WORK}/pairs.tsv"; }

init_env() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build は Linux のサーバ VM で実行する"
    mkdir -p "${WORK}"/{bin,logs,prof,fdata}
    TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
    [ -n "${TRIPLE}" ] || die_usage "rustc のホスト triple を取得できない"
    PROFDATA="$(find "$(rustc --print sysroot)" -name llvm-profdata -type f 2>/dev/null | head -1 || true)"
    BOLT_BIN="$(command -v "llvm-bolt-${BOLT_VER}" 2>/dev/null || true)"
}

# bld <name> <RUSTFLAGS>: クリーンな target ディレクトリで core-bench をビルドし、バイナリのパスを標準出力へ。
# --target を明示して RUSTFLAGS をビルドスクリプト・proc-macro（ホスト側成果物）へ効かせない。
bld() {
    local name="$1" flags="$2" tdir="${WORK}/t-$1"
    rm -rf "${tdir}"
    (cd "${REPO_ROOT}" && CARGO_TARGET_DIR="${tdir}" RUSTFLAGS="${flags}" cargo build --profile bench-compare --locked \
        --target "${TRIPLE}" -p fandhe-backend-core --example core-bench) >"${WORK}/logs/build-${name}.log" 2>&1 || {
        tail -20 "${WORK}/logs/build-${name}.log" >&2
        return 1
    }
    echo "${tdir}/${TRIPLE}/bench-compare/examples/core-bench"
}

wait_port() {
    local i
    for _ in $(seq 1 100); do
        if (exec 3<>"/dev/tcp/127.0.0.1/${TRAIN_PORT}") 2>/dev/null; then return 0; fi
        sleep 0.2
    done
    return 1
}

# train <bin> <label>: 計装バイナリを CPU 固定で起動し、学習負荷（keep-alive・毎回張り直し x 小・大の応答）をかけ、SIGTERM で正常終了させる。
train() {
    local bin="$1" label="$2" log="${WORK}/logs/train-$2.log" pid rc=0
    BIND_ADDR="127.0.0.1:${TRAIN_PORT}" RUST_BACKTRACE=0 taskset -c "${SERVER_CPUS}" "${bin}" >"${log}" 2>&1 &
    pid=$!
    wait_port || { kill -KILL "${pid}" 2>/dev/null || true; echo "学習: サーバが起動しない（${label}）" >&2; return 1; }
    local spec path secs flag
    for spec in "/health:${TRAIN_SECS}:ka" "/bench/large:${TRAIN_SECS}:ka" "/health:${TRAIN_RC_SECS}:rc" "/bench/large:${TRAIN_RC_SECS}:rc"; do
        path="${spec%%:*}"; secs="${spec#*:}"; flag="${secs#*:}"; secs="${secs%%:*}"
        local extra=()
        [ "${flag}" = rc ] && extra=(--disable-keepalive)
        taskset -c "${LOAD_CPUS}" oha -z "${secs}s" -c "${TRAIN_CONNS}" --no-tui --output-format json ${extra[@]+"${extra[@]}"} \
            "http://127.0.0.1:${TRAIN_PORT}${path}" >>"${log}.oha" 2>&1 || { echo "学習: oha が失敗（${label} ${path}）" >&2; rc=1; }
    done
    kill -TERM "${pid}" 2>/dev/null || true
    for _ in $(seq 1 120); do
        kill -0 "${pid}" 2>/dev/null || break
        sleep 0.5
    done
    if kill -0 "${pid}" 2>/dev/null; then
        kill -KILL "${pid}" 2>/dev/null || true
        echo "学習: SIGTERM で終了しない（${label}）。プロファイルは書かれない" >&2
        return 1
    fi
    wait "${pid}" 2>/dev/null || { local e=$?; [ "${e}" -eq 0 ] || { echo "学習: サーバの終了コード ${e}（${label}）" >&2; return 1; }; }
    return "${rc}"
}

stage_prep() {
    init_env
    # shellcheck source=lib/build-profile.sh
    # shellcheck disable=SC1091
    source "${BENCH_DIR}/lib/build-profile.sh"
    export REPO_ROOT
    # RUSTFLAGS を設定する前に bench-compare プロファイルの固定条件を検査する（以降の変種は RUSTFLAGS だけが違う）。
    env -u RUSTFLAGS bash -c "source '${BENCH_DIR}/lib/build-profile.sh'; REPO_ROOT='${REPO_ROOT}' bp_check" >"${WORK}/logs/bp-check.json" 2>&1 || die_usage "bench-compare の設定検査に失敗"
    sudo apt-get install -y -qq binutils util-linux >&2 || true
    rustup component add llvm-tools >&2 || echo "警告: llvm-tools を導入できない" >&2
    init_env
    [ -n "${PROFDATA}" ] || die_usage "llvm-profdata が見つからない"
    if [ "$(oha --version 2>/dev/null || true)" != "oha ${OHA_VERSION}" ]; then
        cargo install --locked oha --version "${OHA_VERSION}" >&2
    fi
    sudo sysctl -q kernel.perf_event_paranoid=-1 >&2 || true
    sudo sysctl -q net.ipv4.tcp_tw_reuse=1 "net.ipv4.ip_local_port_range=1024 65535" >&2 || true
    ulimit -n 65536 2>/dev/null || true
    fact rustc "$(rustc -V)"
    fact cargo "$(cargo -V)"
    fact triple "${TRIPLE}"
    fact llvm_profdata "$("${PROFDATA}" --version 2>&1 | tr '\n' ' ')"
    fact commit "$(git -C "${REPO_ROOT}" rev-parse HEAD)"
    fact kernel "$(uname -r)"
    fact cpu_model "$(lscpu | sed -n 's/^Model name: *//p' | head -1)"
    fact oha "$(oha --version)"
    fact reloc_flags "${RELOC_FLAGS}"
    fact bolt_opts "${BOLT_OPTS[*]}"
    fact train "server_cpus=${SERVER_CPUS} load_cpus=${LOAD_CPUS} conns=${TRAIN_CONNS} ka_secs=${TRAIN_SECS} rc_secs=${TRAIN_RC_SECS} loopback"
}

stage_base() {
    init_env
    local b b2
    b="$(bld base "${RELOC_FLAGS}")"
    cp "${b}" "${WORK}/bin/fandhe"
    cp "${b}" "${WORK}/bin/fandhe-aa"
    reg_file fandhe "${WORK}/bin/fandhe"; reg_file fandhe-aa "${WORK}/bin/fandhe-aa"
    b2="$(bld base-rebuild "${RELOC_FLAGS}")"
    cp "${b2}" "${WORK}/bin/base-rebuild"
    reg_file base-rebuild "${WORK}/bin/base-rebuild"
    pair "base: クリーンな target で再ビルド" fandhe base-rebuild same
    pair "A/A コピー" fandhe fandhe-aa same
    printf 'fandhe\nfandhe-aa\n' >>"${WORK}/bins.tsv"
}

# 計装 PGO ビルド -> 学習 2 回（プロファイルの再採取の対照）-> 統合 -> PGO 再ビルド。
stage_pgo() {
    init_env
    local gen p1="${WORK}/prof/p1" p2="${WORK}/prof/p2" b
    gen="$(bld pgogen "-Cprofile-generate=${WORK}/prof/raw-gen ${RELOC_FLAGS}")"
    mkdir -p "${p1}" "${p2}"
    rm -rf "${WORK}/prof/raw-gen"
    LLVM_PROFILE_FILE="${p1}/pgo-%m.profraw" train "${gen}" pgo-1
    LLVM_PROFILE_FILE="${p2}/pgo-%m.profraw" train "${gen}" pgo-2
    local n
    for n in 1 2; do
        # shellcheck disable=SC2012
        [ -n "$(find "${WORK}/prof/p${n}" -name '*.profraw' -size +0 2>/dev/null | head -1)" ] || { echo "profraw が空（p${n}）" >&2; return 1; }
        "${PROFDATA}" merge -o "${WORK}/prof/pgo-${n}.profdata" "${WORK}/prof/p${n}"/*.profraw
        "${PROFDATA}" show "${WORK}/prof/pgo-${n}.profdata" >"${WORK}/logs/profdata-show-${n}.txt" 2>&1 || true
        reg_file "profdata-${n}" "${WORK}/prof/pgo-${n}.profdata"
    done
    pair "プロファイル再採取（同じ負荷・同じ手順の profdata）" profdata-1 profdata-2 same
    b="$(bld pgo "-Cprofile-use=${WORK}/prof/pgo-1.profdata -Cllvm-args=-pgo-warn-missing-function ${RELOC_FLAGS}")"
    cp "${b}" "${WORK}/bin/fandhe-pgo"
    reg_file fandhe-pgo "${WORK}/bin/fandhe-pgo"
    printf 'fandhe-pgo\n' >>"${WORK}/bins.tsv"
    pair "PGO は base と異なる（適用の確認）" fandhe fandhe-pgo differ
    b="$(bld pgo-rebuild "-Cprofile-use=${WORK}/prof/pgo-1.profdata -Cllvm-args=-pgo-warn-missing-function ${RELOC_FLAGS}")"
    cp "${b}" "${WORK}/bin/pgo-rebuild"
    reg_file pgo-rebuild "${WORK}/bin/pgo-rebuild"
    pair "PGO: 同じ profdata・クリーンな target で再ビルド" fandhe-pgo pgo-rebuild same
    b="$(bld pgo-p2 "-Cprofile-use=${WORK}/prof/pgo-2.profdata -Cllvm-args=-pgo-warn-missing-function ${RELOC_FLAGS}")"
    cp "${b}" "${WORK}/bin/pgo-p2"
    reg_file pgo-p2 "${WORK}/bin/pgo-p2"
    pair "PGO: 再採取した別の profdata からのビルド" fandhe-pgo pgo-p2 same
    grep -c "no profile data available" "${WORK}/logs/build-pgo.log" >"${WORK}/logs/pgo-missing-count.txt" 2>/dev/null || true
    fact pgo_missing_function_warnings "$(cat "${WORK}/logs/pgo-missing-count.txt" 2>/dev/null || echo 0)"
}

# bolt_run <入力バイナリ> <fdata> <出力> <ログ>: BOLT は出力の `.note.bolt_info` に実行時のコマンドライン（入力・出力・fdata のパス）を残す。
# パスが違うだけで出力が変わり再現性の比較が壊れるため、固定のディレクトリ・固定の相対パスで同じ argv にして実行する（イシュー #1139）。
bolt_run() {
    local in="$1" fd="$2" out="$3" lg="$4" tmp="${WORK}/bolt-tmp"
    mkdir -p "${tmp}"
    cp "${in}" "${tmp}/in.bin" && cp "${fd}" "${tmp}/in.fdata" || return 1
    (cd "${tmp}" && "${BOLT_BIN}" in.bin -o out.bin -data=in.fdata "${BOLT_OPTS[@]}") >"${lg}" 2>&1 || return 1
    mv "${tmp}/out.bin" "${out}"
}

# bolt_one <src-name> <out-name> <label>: 計装 -> 学習 2 回 -> 最適化（同じ fdata で 2 回、再採取の fdata で 1 回）。
bolt_one() {
    local src="$1" out="$2" label="$3" srcbin instr
    srcbin="${WORK}/bin/${src}"
    instr="${WORK}/bin/${label}-instr"
    "${BOLT_BIN}" "${srcbin}" -instrument --instrumentation-file="${WORK}/fdata/${label}-1.fdata" -o "${instr}" >"${WORK}/logs/bolt-instr-${label}.log" 2>&1 || return 1
    train "${instr}" "${label}-1" || return 1
    cp "${WORK}/fdata/${label}-1.fdata" "${WORK}/fdata/${label}-1.keep" 2>/dev/null || return 1
    # 2 回目の学習は別のファイルへ書かせるため、計装バイナリを別名で作り直す。
    "${BOLT_BIN}" "${srcbin}" -instrument --instrumentation-file="${WORK}/fdata/${label}-2.fdata" -o "${instr}2" >"${WORK}/logs/bolt-instr2-${label}.log" 2>&1 || return 1
    train "${instr}2" "${label}-2" || return 1
    [ -s "${WORK}/fdata/${label}-1.fdata" ] && [ -s "${WORK}/fdata/${label}-2.fdata" ] || { echo "fdata が空（${label}）" >&2; return 1; }
    bolt_run "${srcbin}" "${WORK}/fdata/${label}-1.fdata" "${WORK}/bin/${out}" "${WORK}/logs/bolt-opt-${label}.log" || return 1
    bolt_run "${srcbin}" "${WORK}/fdata/${label}-1.fdata" "${WORK}/bin/${out}-rerun" "${WORK}/logs/bolt-opt-${label}-rerun.log" || return 1
    bolt_run "${srcbin}" "${WORK}/fdata/${label}-2.fdata" "${WORK}/bin/${out}-p2" "${WORK}/logs/bolt-opt-${label}-p2.log" || return 1
    reg_file "${out}" "${WORK}/bin/${out}"
    reg_file "${out}-rerun" "${WORK}/bin/${out}-rerun"
    reg_file "${out}-p2" "${WORK}/bin/${out}-p2"
    reg_file "fdata-${label}-1" "${WORK}/fdata/${label}-1.fdata"
    reg_file "fdata-${label}-2" "${WORK}/fdata/${label}-2.fdata"
    chmod +x "${WORK}/bin/${out}" "${WORK}/bin/${out}-rerun" "${WORK}/bin/${out}-p2"
    printf '%s\n' "${out}" >>"${WORK}/bins.tsv"
    pair "BOLT(${label}) は入力と異なる（適用の確認）" "${src}" "${out}" differ
    pair "BOLT(${label}): 同じ fdata で再最適化" "${out}" "${out}-rerun" same
    pair "BOLT(${label}): 再採取した別の fdata からの最適化" "${out}" "${out}-p2" same
}

stage_bolt() {
    init_env
    [ -n "${BOLT_BIN}" ] || { sudo apt-get install -y -qq "bolt-${BOLT_VER}" >&2 && init_env; }
    [ -n "${BOLT_BIN}" ] || { echo "llvm-bolt-${BOLT_VER} が無い" >&2; return 1; }
    fact llvm_bolt "$("${BOLT_BIN}" --version 2>&1 | tr '\n' ' ')"
    local rc=0
    bolt_one fandhe fandhe-bolt bolt-base || { echo "BOLT(base) が失敗" >&2; rc=1; }
    if [ -x "${WORK}/bin/fandhe-pgo" ]; then
        bolt_one fandhe-pgo fandhe-pgobolt bolt-pgo || { echo "BOLT(pgo) が失敗" >&2; rc=1; }
    fi
    return "${rc}"
}

# 変種ごとの .text サイズ（size -A の .text 行）。
stage_summary() {
    init_env
    : >"${WORK}/text-size.tsv"
    local name path t
    while IFS=$'\t' read -r name path; do
        [ -f "${path}" ] || continue
        t="$(size -A "${path}" 2>/dev/null | awk '$1==".text"{print $2}' | head -1 || true)"
        [ -z "${t}" ] || printf '%s\t%s\n' "${name}" "${t}" >>"${WORK}/text-size.tsv"
    done <"${WORK}/files.tsv"
    python3 -I "${PY}" build-info --work "${WORK}" --out "${WORK}/build.json"
    tr '\n' ' ' <"${WORK}/bins.tsv" | sed 's/ $//' >"${WORK}/impls"
    local kv="" n
    for n in $(cat "${WORK}/bins.tsv"); do kv="${kv:+${kv},}${n}=${WORK}/bin/${n}"; done
    echo "${kv}" >"${WORK}/bins"
    tar -C "${WORK}" -czf "${WORK}.tar.gz" build.json facts.tsv stages.tsv logs prof/pgo-1.profdata prof/pgo-2.profdata fdata 2>/dev/null || true
}

run_stage() {
    local name="$1" rc=0
    log "段階 ${name} 開始"
    bash "${BASH_SOURCE[0]}" "stage-${name}" >"${WORK}/logs/stage-${name}.log" 2>&1 || rc=$?
    printf '%s\t%d\n' "${name}" "${rc}" >>"${WORK}/stages.tsv"
    log "段階 ${name} 終了 rc=${rc}"
    return "${rc}"
}

cmd_build() {
    init_env
    rm -rf "${WORK}"
    mkdir -p "${WORK}"/{bin,logs,prof,fdata}
    : >"${WORK}/stages.tsv"; : >"${WORK}/files.tsv"; : >"${WORK}/pairs.tsv"; : >"${WORK}/facts.tsv"; : >"${WORK}/bins.tsv"
    run_stage prep || { echo "準備に失敗" >&2; tail -20 "${WORK}/logs/stage-prep.log" >&2; exit 1; }
    run_stage base || { echo "base のビルドに失敗" >&2; tail -20 "${WORK}/logs/stage-base.log" >&2; exit 1; }
    run_stage pgo || echo "警告: PGO 段階が失敗（理由は logs/stage-pgo.log）" >&2
    run_stage bolt || echo "警告: BOLT 段階が失敗または一部失敗（理由は logs/stage-bolt.log）" >&2
    bash "${BASH_SOURCE[0]}" stage-summary >"${WORK}/logs/stage-summary.log" 2>&1 || { tail -20 "${WORK}/logs/stage-summary.log" >&2; exit 1; }
    echo "build 完了: $(cat "${WORK}/impls")（${WORK}.tar.gz）"
}

cmd_serve() {
    local ip
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die_usage "自分の内部 IP を取得できない"
    [ -r "${WORK}/bins" ] || die_usage "先に build を実行する"
    local topo
    topo="$(lscpu -p=CPU,CORE,SOCKET 2>/dev/null | grep -v '^#' | tr '\n' ' ' || true)"
    ulimit -n 65536 2>/dev/null || true
    exec python3 -I "${BL_PY}" serve --bind "${ip}" --cpus "${SERVER_CPUS}" --bins "$(cat "${WORK}/bins")" --topology "${topo}" "$@"
}

case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    stage-prep) stage_prep ;;
    stage-base) stage_base ;;
    stage-pgo) stage_pgo ;;
    stage-bolt) stage_bolt ;;
    stage-summary) stage_summary ;;
    analyze) shift; exec python3 -I "${PY}" analyze "$@" ;;
    render) shift; exec python3 -I "${PY}" render "$@" ;;
    -h | --help | help) usage ;;
    *) usage >&2; exit 2 ;;
esac

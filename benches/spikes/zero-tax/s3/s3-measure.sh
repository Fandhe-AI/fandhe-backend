#!/usr/bin/env bash
# s3-measure.sh: S3 の各スパイクを腕ごとの独立セッションで交互に測り、項目ごとに Go / No-Go を判定する。
# - サブコマンド: run | resume | analyze | render | --dry-run | --help
#   run     --run-dir D --arms-dir A --rounds N --m5-rounds M --seed S [--max-sessions K] [--run-sessions K]
#   resume  --run-dir D [--max-sessions K] [--run-sessions K] [--next-run]
#     --max-sessions   この呼び出しで実行する件数の上限（既定 16）
#     --run-sessions   この実行（VM）で記録する件数の合計の上限。BLOCKED 後に同じ値で resume しても次の実行のぶんまで走らない
#     --next-run       別の VM へ持ち越した後の最初の resume に付ける（実行番号を 1 進める）。VM の識別は boot_id の短縮ハッシュ。
#                      同じ VM なら付けず（別 VM なのに付け忘れると拒否）、同じ VM に付けると拒否する
#   analyze --run-dir D --out FILE --v1-dir DIR [--t-ref FILE]   （JSON 正本と腕ごとの結果 JSON v1 を作る）
#   render  --input JSON                                         （md を標準出力）
#   --dry-run --rounds N --m5-rounds M --seed S [--arms a,b,..]  （予定表・環境変数・時間見積り。計測しない）
# - 前提: Linux・oha・jq・python3、build-arms.sh の出力（--arms-dir）、run-probe.sh、bench-reject.sh
# - 静穏確認は毎セッション直前に通す。未達は BLOCKED（exit 2）で、resume で続きから再開する
# - 終了コード: 0 成功 / 1 失敗 / 2 BLOCKED・前提エラー・使い方の誤り
# - 環境変数: S3_WORKERS_LIST S3_CONNS_LIST S3_M5_SWEEP S3_M5_PATHS S3_SERVER_CPUS S3_LOADGEN_CPUS
#   PROBE_DURATION PROBE_WARMUP S3_M5_DURATION S3_M5_WARMUP S3_RUN_PROBE S3_BENCH_REJECT S3_EXCLUSIVE_LIB S3_BOOT_ITERS S3_LSCPU_FILE S3_BOOT_ID_FILE（後ろ 6 つはテスト用。S3_LSCPU_FILE は `lscpu -p=CPU,CORE,SOCKET` の出力 fixture、S3_BOOT_ID_FILE は boot_id の fixture。S3_BOOT_ITERS は analyze のブートストラップ回数で整数のみ）
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BENCH_DIR="$(cd "${HERE}/../../.." && pwd)"
PY="${BENCH_DIR}/lib/s3_measure.py"
# shellcheck source=../../../lib/safe-out.sh
source "${BENCH_DIR}/lib/safe-out.sh"
RUN_PROBE="${S3_RUN_PROBE:-${BENCH_DIR}/spikes/probe-null/run-probe.sh}"
BENCH_REJECT="${S3_BENCH_REJECT:-${BENCH_DIR}/bench-reject.sh}"
WORKERS_LIST="${S3_WORKERS_LIST:-1 2}"
CONNS_LIST="${S3_CONNS_LIST:-256}"
M5_SWEEP="${S3_M5_SWEEP:-128 256}"
M5_PATHS="${S3_M5_PATHS:-gate_401 gate_403 gate_429 not_found_404 payload_too_large_413 malformed_400}"
SERVER_CPUS="${S3_SERVER_CPUS:-}"
LOADGEN_CPUS="${S3_LOADGEN_CPUS:-}"
ARMS_DEFAULT="base,base-aa,derived-flags,sync-direct,s3-time"

die() { echo "エラー: $*" >&2; exit "${2:-2}"; }
py() { python3 -E "${PY}" "$@"; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
int_arg() { [[ "$2" =~ ^[0-9]+$ ]] || die "$1 は 0 以上の整数にしてください（現在: $2）"; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

# 出力先・入力先の検査と絶対パス化（共通実装は lib/safe-out.sh）。<変数名> を絶対パスへ置き換える。
check_path() { # <変数名> <名前>
    local v
    v="$(safe_out_abs "${!1}" 2>/dev/null)" || die "$2 が不正（空または .. を含む）"
    printf -v "$1" '%s' "${v}"
    safe_out_path "${v}" "$2" || die "$2 の経路に symlink がある"
}
check_run_files() {
    local f
    safe_out_tree "${RUN_DIR}" "run-dir" || die "run-dir 配下に symlink がある"
    for f in bin sessions m5 manifest.json sessions.jsonl m5.jsonl schedule.json meta.json meta.json.tmp meta.merged.json blocked.jsonl last.log; do
        [ ! -L "${RUN_DIR}/${f}" ] || die "run-dir 内の ${f} が symlink"
    done
    for f in sessions m5 bin; do
        if [ -d "${RUN_DIR}/${f}" ] && [ -n "$(find "${RUN_DIR}/${f}" -type l -print -quit 2>/dev/null)" ]; then
            die "${f}/ 配下に symlink がある"
        fi
    done
}

MODE="${1:-}"
[ "$#" -gt 0 ] && shift
NEXT_RUN=0 RUN_SESSIONS=""
RUN_DIR="" ARMS_DIR="" ROUNDS="" ROUNDS5="" SEED="" MAXS=16 OUT="" INPUT="" V1_DIR="" T_REF="" ARMS="${ARMS_DEFAULT}"
[ "${MODE}" != "--dry-run" ] || MODE="dry-run"
while [ "$#" -gt 0 ]; do
    if [ "$1" = --next-run ]; then NEXT_RUN=1; shift; continue; fi
    case "$1" in
        --run-dir | --arms-dir | --rounds | --m5-rounds | --seed | --max-sessions | --run-sessions | --out | --input | --v1-dir | --t-ref | --arms)
            [ "$#" -ge 2 ] || die "$1 には値が必要" ;;
    esac
    case "$1" in
        --run-dir) RUN_DIR="$2" ;;
        --arms-dir) ARMS_DIR="$2" ;;
        --rounds) ROUNDS="$2" ;;
        --m5-rounds) ROUNDS5="$2" ;;
        --seed) SEED="$2" ;;
        --max-sessions) MAXS="$2" ;;
        --run-sessions) RUN_SESSIONS="$2" ;;
        --out) OUT="$2" ;;
        --input) INPUT="$2" ;;
        --v1-dir) V1_DIR="$2" ;;
        --t-ref) T_REF="$2" ;;
        --arms) ARMS="$2" ;;
        *) die "不明な引数 $1（--help 参照）" ;;
    esac
    shift 2
done

# 見積り: M1/M3 は 1 セッション約 (計測+warmup)*点数+起動、M5 は経路数*(健全 2 + 経路)*(warmup+計測)*接続点数。
estimate() { # <rounds> <rounds5> <narms>
    local dur="${PROBE_DURATION:-10}" warm="${PROBE_WARMUP:-2}" d5="${S3_M5_DURATION:-10}" w5="${S3_M5_WARMUP:-3}" np nc nw nsw
    np="$(wc -w <<<"${M5_PATHS}")"; nc="$(wc -w <<<"${CONNS_LIST}")"; nw="$(wc -w <<<"${WORKERS_LIST}")"; nsw="$(wc -w <<<"${M5_SWEEP}")"
    echo "見積り（静穏待ち・ビルドを除く）: M1/M3 約 $(( $1 * $3 * nw * nc * (dur + warm + 3) / 60 )) 分、M5 約 $(( $2 * $3 * (np + 2) * nsw * (d5 + w5) / 60 )) 分"
}

case "${MODE}" in
    -h | --help | help) usage; exit 0 ;;
    dry-run)
        int_arg "--rounds" "${ROUNDS:-x}"; int_arg "--m5-rounds" "${ROUNDS5:-x}"
        [ -n "${SEED}" ] || die "--seed が必要"
        py schedule --seed "${SEED}" --rounds "${ROUNDS}" --m5-rounds "${ROUNDS5}" --arms "${ARMS}"
        echo "M1/M3 の子（run-probe.sh）へ渡す環境変数: SERVERS=fandhe WORKERS_LIST=\"${WORKERS_LIST}\" CONNS_LIST=\"${CONNS_LIST}\" PROBE_RUNS=1 EXCLUSIVE=0 PROBE_RSS=1 FANDHE_BIN=<run-dir>/bin/<arm>/core-bench OUT_DIR=<run-dir>/sessions/<連番>-<arm>"
        echo "M5 の子（bench-reject.sh）へ渡す環境変数: SKIP_BUILD=1 RUNS=1 EXCLUSIVE=0 CONNECTIONS_SWEEP=\"${M5_SWEEP}\" PATHS=\"${M5_PATHS}\" REJECT_SERVER_BIN=<run-dir>/bin/<arm>/reject-server REJECT_LOAD_BIN=<run-dir>/bin/reject-load SERVER_CPUS=\"${SERVER_CPUS}\" LOADGEN_CPUS=\"${LOADGEN_CPUS}\" OUT_DIR=<run-dir>/m5/<連番>-<arm>"
        estimate "${ROUNDS}" "${ROUNDS5}" "$(tr ',' '\n' <<<"${ARMS}" | wc -l | tr -d ' ')" >&2
        exit 0
        ;;
    render)
        [ -n "${INPUT}" ] || die "--input が必要"
        py render --input "${INPUT}"
        exit $?
        ;;
    analyze)
        check_path RUN_DIR "--run-dir"; check_run_files
        check_path OUT "--out"; check_path V1_DIR "--v1-dir"
        safe_out_path "${OUT}.tmp" "--out の一時ファイル" || die "--out の一時ファイルの経路に symlink がある"
        safe_out_tree "${V1_DIR}" "--v1-dir" || die "--v1-dir 配下に symlink がある"
        jq -e . "${RUN_DIR}/meta.json" >/dev/null || die "meta.json が不正"
        [ -n "${SEED}" ] || SEED="$(jq -r '.harness.seed' "${RUN_DIR}/meta.json")"
        blocked=0
        [ ! -f "${RUN_DIR}/blocked.jsonl" ] || blocked="$(grep -c . "${RUN_DIR}/blocked.jsonl" || true)"
        jq --argjson b "${blocked:-0}" '.harness.blocked_events = $b' "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.merged.json"
        targs=()
        [ -z "${T_REF}" ] || targs=(--t-ref "${T_REF}")
        if [ -n "${S3_BOOT_ITERS:-}" ]; then int_arg S3_BOOT_ITERS "${S3_BOOT_ITERS}"; targs+=(--boot "${S3_BOOT_ITERS}"); fi
        py analyze --sessions "${RUN_DIR}/sessions.jsonl" --m5 "${RUN_DIR}/m5.jsonl" --meta "${RUN_DIR}/meta.merged.json" \
            --manifest "${RUN_DIR}/manifest.json" --schedule "${RUN_DIR}/schedule.json" --seed "${SEED}" --out-dir "${V1_DIR}" \
            "${targs[@]+"${targs[@]}"}" >"${OUT}.tmp"
        mv "${OUT}.tmp" "${OUT}"
        rm -f "${RUN_DIR}/meta.merged.json"
        # 腕ごとの結果 JSON をスキーマ v1 で検証する（前提がなければ検証していないと明示する）。
        rc=0
        bash "${BENCH_DIR}/validate-result.sh" "${V1_DIR}"/*.json || rc=$?
        case "${rc}" in
            0) ;;
            2) echo "警告: スキーマ検証の前提（python3 + jsonschema）がなく、結果 JSON v1 を検証していない" >&2 ;;
            *) die "腕ごとの結果 JSON がスキーマ v1 に適合しない" 1 ;;
        esac
        exit 0
        ;;
    run | resume) ;;
    *) usage >&2; exit 2 ;;
esac

# --- run / resume ---------------------------------------------------------------------------

# 子（bench-reject.sh）は絶対パスを要求するため、check_path が相対指定を絶対パスへ正規化する。
check_path RUN_DIR "--run-dir"
check_run_files
int_arg "--max-sessions" "${MAXS}"
[ -z "${RUN_SESSIONS}" ] || int_arg "--run-sessions" "${RUN_SESSIONS}"
[ "${MODE}" = resume ] || [ "${NEXT_RUN}" = 0 ] || die "--next-run は resume にだけ付けられる"
command -v jq >/dev/null 2>&1 || die "jq が必要"
[ -f "${RUN_PROBE}" ] && [ -f "${BENCH_REJECT}" ] || die "run-probe.sh / bench-reject.sh が見つからない"
DURATION_S="${PROBE_DURATION:-10}"; WARMUP_S="${PROBE_WARMUP:-2}"
M5_DURATION="${S3_M5_DURATION:-10}"; M5_WARMUP="${S3_M5_WARMUP:-3}"
if [ "${MODE}" = "resume" ]; then
    # 計測条件は run 時に meta.json へ保存した値へ固定する。
    [ -f "${RUN_DIR}/meta.json" ] || die "meta.json が無い（先に run）"
    h() { jq -r ".harness.$1 // empty" "${RUN_DIR}/meta.json"; }
    WORKERS_LIST="$(h workers_list)"; CONNS_LIST="$(h conns_list)"; DURATION_S="$(h duration_s)"; WARMUP_S="$(h warmup_s)"
    M5_SWEEP="$(h m5_sweep)"; M5_PATHS="$(h m5_paths)"; M5_DURATION="$(h m5_duration_s)"; M5_WARMUP="$(h m5_warmup_s)"
    SERVER_CPUS="$(h server_cpus)"; LOADGEN_CPUS="$(h loadgen_cpus)"
    [ -n "${WORKERS_LIST}" ] && [ -n "${CONNS_LIST}" ] && [ -n "${M5_SWEEP}" ] && [ -n "${M5_PATHS}" ] || die "meta.json に計測条件が無い"
    saved_load="$(jq -r '.environment.quiesce_load1_max // empty' "${RUN_DIR}/meta.json")"
    [ -n "${saved_load}" ] || die "meta.json に quiesce_load1_max が無い"
    [ -z "${LOAD1_MAX:-}" ] || [ "${LOAD1_MAX}" = "${saved_load}" ] || die "LOAD1_MAX（${LOAD1_MAX}）が run 時の ${saved_load} と異なる"
    export LOAD1_MAX="${saved_load}"
fi
for v in ${WORKERS_LIST} ${CONNS_LIST} ${M5_SWEEP} "${DURATION_S}" "${WARMUP_S}" "${M5_DURATION}" "${M5_WARMUP}"; do
    int_arg "計測条件の要素" "${v}"
done
[[ "${SERVER_CPUS}${LOADGEN_CPUS}" =~ ^[0-9,-]*$ ]] || die "S3_SERVER_CPUS / S3_LOADGEN_CPUS は数字・, ・- のみ"
# サーバ・負荷生成の CPU 集合が SMT の兄弟（同じ物理コア）を共有しないことを、計測を始める前に検査する（#1195）。
# resume は別の VM で再開されうるため、run 時の値でも必ず現在のトポロジで検査し直す。トポロジを読めなければ失敗する。
TOPO_SHA=""
if [ -n "${SERVER_CPUS}" ] && [ -n "${LOADGEN_CPUS}" ]; then
    topo_file="${S3_LSCPU_FILE:-}"
    if [ -z "${topo_file}" ]; then
        command -v lscpu >/dev/null 2>&1 || die "lscpu が無くトポロジを読めない（Linux の計測機で実行する）"
        topo_file="$(mktemp)"
        lscpu -p=CPU,CORE,SOCKET >"${topo_file}" 2>/dev/null || { rm -f "${topo_file}"; die "lscpu -p の実行に失敗しトポロジを読めない"; }
        py check-topology --server "${SERVER_CPUS}" --loadgen "${LOADGEN_CPUS}" --topology "${topo_file}" || { rm -f "${topo_file}"; die "CPU の割り当てがトポロジの検査に失敗（計測を始めない）"; }
        TOPO_SHA="$(sha_of "${topo_file}" | cut -c1-16)"
        rm -f "${topo_file}"
    else
        py check-topology --server "${SERVER_CPUS}" --loadgen "${LOADGEN_CPUS}" --topology "${topo_file}" || die "CPU の割り当てがトポロジの検査に失敗（計測を始めない）"
        TOPO_SHA="$(sha_of "${topo_file}" | cut -c1-16)"
    fi
fi
# shellcheck source=../../../lib/exclusive.sh
source "${S3_EXCLUSIVE_LIB:-${BENCH_DIR}/lib/exclusive.sh}"
set -euo pipefail

harness_dirty=false
[ -z "$(git -C "${BENCH_DIR}" status --porcelain 2>/dev/null || true)" ] || harness_dirty=true
now_utc() { date -u +%Y-%m-%dT%H:%M:%SZ; }
# この VM の識別子（boot_id の sha256 先頭 16 桁。boot_id 自体は成果物に残さない）。読めなければ失敗する。
# /proc のファイルは stat の大きさが 0 なので `-s` では判定できない（#1107 の実機で、常に「読めない」になった）。中身を 1 回だけ読み、空でないことで判定する。
boot_hash() {
    local f="${S3_BOOT_ID_FILE:-/proc/sys/kernel/random/boot_id}" id
    id="$(cat "${f}" 2>/dev/null || true)"
    [ -n "${id}" ] || die "boot_id を読めない（${f}）。VM を識別できないため実行番号を付けられない"
    if command -v sha256sum >/dev/null 2>&1; then printf '%s\n' "${id}" | sha256sum | cut -c1-16; else printf '%s\n' "${id}" | shasum -a 256 | cut -c1-16; fi
}
# 実行の環境（計測の種類によらず、実行の開始時に採取する。M5 だけの実行でも欠けないようにするため）。取れない項目は null。
env_snapshot_json() {
    local cpu ncpu
    cpu="$(lscpu 2>/dev/null | awk -F: '/^Model name/ { sub(/^[ \t]+/, "", $2); print $2; exit }')"
    [ -n "${cpu}" ] || cpu="$(sysctl -n machdep.cpu.brand_string 2>/dev/null || true)"
    ncpu="$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || true)"
    jq -cn --arg kernel "$(uname -r)" --arg arch "$(uname -m)" --arg cpu "${cpu}" --arg ncpu "${ncpu}" \
        --arg oha "$(oha --version 2>/dev/null | awk '{ print $2 }')" --arg jq "$(jq --version 2>/dev/null)" --arg rustc "$(rustc --version 2>/dev/null)" '
        def nz: if . == "" then null else . end;
        {kernel: ($kernel | nz), arch: ($arch | nz), cpu_model: ($cpu | nz), ncpu: ($ncpu | if test("^[0-9]+$") then tonumber else null end),
         oha: ($oha | nz), jq: ($jq | nz), rustc: ($rustc | nz)}'
}
# env-manifest（実行ごとに採取し、実行番号に紐づける）。採取できなければ {}。
env_manifest_json() {
    if [ -f "${BENCH_DIR}/lib/env-manifest.sh" ]; then
        bash "${BENCH_DIR}/lib/env-manifest.sh" 2>/dev/null | jq -c '{host: (.host // {} | {kernel_release, cpu_model, microcode, virtualization, logical_cpus}),
            cpu_power: (.cpu_power // {} | {governor, turbo, cstate_states, smt_control}), irq_numa: (.irq_numa // {} | {numa_nodes})}' 2>/dev/null || echo '{}'
    else
        echo '{}'
    fi
}

if [ "${MODE}" = "run" ]; then
    check_path ARMS_DIR "--arms-dir"
    int_arg "--rounds" "${ROUNDS:-x}"; int_arg "--m5-rounds" "${ROUNDS5:-x}"
    [ "${ROUNDS}" -ge 3 ] && [ "${ROUNDS5}" -ge 3 ] || die "--rounds と --m5-rounds は 3 以上にしてください"
    [ -n "${SEED}" ] || die "--seed が必要"
    [ -f "${ARMS_DIR}/manifest.json" ] || die "arms-dir に manifest.json が無い（先に build-arms.sh）"
    if [ -e "${RUN_DIR}" ]; then
        [ -d "${RUN_DIR}" ] && [ -z "$(ls -A "${RUN_DIR}")" ] || die "--run-dir は存在しないか空のディレクトリにしてください（run 済みなら resume）"
    fi
    if [ -z "${SERVER_CPUS}" ] || [ -z "${LOADGEN_CPUS}" ]; then
        echo "警告: S3_SERVER_CPUS / S3_LOADGEN_CPUS が未指定。M5 は飽和せず、非退行を評価できないため全項目が判定不能（保留）になる" >&2
    fi
    safe_mkdir "${RUN_DIR}" "--run-dir" && safe_mkdir "${RUN_DIR}/sessions" "run-dir/sessions" && safe_mkdir "${RUN_DIR}/m5" "run-dir/m5" \
        && safe_mkdir "${RUN_DIR}/bin" "run-dir/bin" || die "run-dir の作成・検査に失敗" 1
    check_run_files
    cp "${ARMS_DIR}/manifest.json" "${RUN_DIR}/manifest.json"
    arms_csv="$(jq -r '.arm_order | join(",")' "${RUN_DIR}/manifest.json")"
    [[ "${arms_csv}" =~ ^[a-z0-9,-]+$ ]] || die "manifest の arm_order が不正"
    # 計測する全バイナリの sha256 が manifest と一致することを確かめてから run-dir へ写す。
    cp "${ARMS_DIR}/bin/reject-load" "${RUN_DIR}/bin/reject-load"
    [ "$(sha_of "${RUN_DIR}/bin/reject-load")" = "$(jq -r '.reject_load_sha256' "${RUN_DIR}/manifest.json")" ] || die "reject-load の sha256 が manifest と一致しない" 1
    for arm in ${arms_csv//,/ }; do
        safe_mkdir "${RUN_DIR}/bin/${arm}" "run-dir/bin/${arm}" || die "run-dir/bin/${arm} の作成・検査に失敗" 1
        for b in core-bench reject-server; do
            cp "${ARMS_DIR}/bin/${arm}/${b}" "${RUN_DIR}/bin/${arm}/${b}"
            chmod +x "${RUN_DIR}/bin/${arm}/${b}"
            want="$(jq -r --arg a "${arm}" --arg k "${b//-/_}_sha256" '.arms[$a][$k] // empty' "${RUN_DIR}/manifest.json")"
            [ -n "${want}" ] && [ "$(sha_of "${RUN_DIR}/bin/${arm}/${b}")" = "${want}" ] || die "${arm}/${b} の sha256 が manifest と一致しない" 1
        done
    done
    chmod +x "${RUN_DIR}/bin/reject-load"
    # A/A 対照は base と同一バイナリでなければならない。
    for b in core-bench reject-server; do
        [ "$(sha_of "${RUN_DIR}/bin/base/${b}")" = "$(sha_of "${RUN_DIR}/bin/base-aa/${b}")" ] || die "base と base-aa の ${b} が同一でない" 1
    done
    py schedule --seed "${SEED}" --rounds "${ROUNDS}" --m5-rounds "${ROUNDS5}" --arms "${arms_csv}" >"${RUN_DIR}/schedule.json"
    envm="$(env_manifest_json)"
    RUN_NO=1
    boot="$(boot_hash)"
    envs="$(env_snapshot_json)"
    stamp="$(date -u +%Y%m%dT%H%M%SZ)"
    jq -n --arg commit "$(git -C "${BENCH_DIR}" rev-parse HEAD 2>/dev/null || echo unknown)" --argjson dirty "${harness_dirty}" \
        --arg seed "${SEED}" --argjson r "${ROUNDS}" --argjson r5 "${ROUNDS5}" --arg wl "${WORKERS_LIST}" --arg cl "${CONNS_LIST}" \
        --arg dur "${DURATION_S}" --arg warm "${WARMUP_S}" --arg sw "${M5_SWEEP}" --arg pa "${M5_PATHS}" --arg d5 "${M5_DURATION}" --arg w5 "${M5_WARMUP}" \
        --arg scpu "${SERVER_CPUS}" --arg lcpu "${LOADGEN_CPUS}" --arg load "${LOAD1_MAX}" --arg stamp "${stamp}" --arg now "$(now_utc)" --argjson em "${envm}" \
        --arg boot "${boot}" --arg topo "${TOPO_SHA}" --argjson envs "${envs}" '
        {harness: {commit: $commit, dirty: $dirty, seed: $seed, rounds_m13: $r, rounds_m5: $r5, workers_list: $wl, conns_list: $cl,
                   duration_s: $dur, warmup_s: $warm, m5_sweep: $sw, m5_paths: $pa, m5_duration_s: $d5, m5_warmup_s: $w5,
                   server_cpus: $scpu, loadgen_cpus: $lcpu},
         environment: ({quiesce_load1_max: $load} + $envs), env_manifest: $em,
         runs: [{run: 1, boot: $boot, topology_sha256_16: (if $topo == "" then null else $topo end), started: $now, finished: $now, env_manifest: $em, environment: $envs}],
         run_stamp: {stamp: $stamp, started: $now, finished: $now}}' >"${RUN_DIR}/meta.json"
else
    for f in schedule.json meta.json manifest.json; do [ -f "${RUN_DIR}/${f}" ] || die "${f} が無い（先に run）"; done
    arms_csv="$(jq -r '.arms | join(",")' "${RUN_DIR}/schedule.json")"
    py check-schedule --file "${RUN_DIR}/schedule.json" --arms "${arms_csv}" || die "schedule.json が不正"
    # 計測に使うバイナリが run 時から差し替わっていないことを確かめる。
    for arm in ${arms_csv//,/ }; do
        for b in core-bench reject-server; do
            want="$(jq -r --arg a "${arm}" --arg k "${b//-/_}_sha256" '.arms[$a][$k] // empty' "${RUN_DIR}/manifest.json")"
            [ -x "${RUN_DIR}/bin/${arm}/${b}" ] && [ "$(sha_of "${RUN_DIR}/bin/${arm}/${b}")" = "${want}" ] || die "bin/${arm}/${b} が無いか sha256 が一致しない（resume 不可）" 1
        done
    done
    [ "$(sha_of "${RUN_DIR}/bin/reject-load")" = "$(jq -r '.reject_load_sha256' "${RUN_DIR}/manifest.json")" ] || die "reject-load の sha256 が一致しない" 1
    # 記録が欠けたまま続けると、測定済みのセッションを重複して測ってしまう。欠落は黙って作り直さず拒否する。
    for f in sessions.jsonl m5.jsonl; do [ -f "${RUN_DIR}/${f}" ] || die "${f} が無い（持ち越しの欠落。resume 不可）" 1; done
    # 実行（VM）番号。meta.runs と記録の整合を、測る前に検査する。
    jq -e '(.runs | type == "array") and (.runs | length) > 0' "${RUN_DIR}/meta.json" >/dev/null 2>&1 || die "meta.json に runs が無い（実行番号に対応する前の形式。resume 不可）" 1
    py check-runs --meta "${RUN_DIR}/meta.json" --sessions "${RUN_DIR}/sessions.jsonl" --m5 "${RUN_DIR}/m5.jsonl" --schedule "${RUN_DIR}/schedule.json" \
        || die "実行番号の検査に失敗（連番・重複・順序。resume 不可）" 1
    # 空ディレクトリは tar に入らないため、持ち越し先に sessions/・m5/ が無いことがある（M5 を始める実行など）。作り直す。
    safe_mkdir "${RUN_DIR}/sessions" "run-dir/sessions" && safe_mkdir "${RUN_DIR}/m5" "run-dir/m5" || die "run-dir の作成・検査に失敗" 1
    boot="$(boot_hash)"
    last_run="$(jq -r '.runs[-1].run' "${RUN_DIR}/meta.json")"
    last_boot="$(jq -r '.runs[-1].boot' "${RUN_DIR}/meta.json")"
    if [ "${NEXT_RUN}" = 1 ]; then
        [ "$(jq --arg b "${boot}" '[.runs[] | select(.boot == $b)] | length' "${RUN_DIR}/meta.json")" = 0 ] \
            || die "--next-run だが、この VM は既に実行（run=${last_run} 以前）で使われている。同じ VM の続きなら --next-run を付けない" 1
        # ハーネスが run 時と同じ commit であること（実行の間に BENCH_GIT_REF が動くと、ハーネスが黙って変わる）
        saved_commit="$(jq -r '.harness.commit // empty' "${RUN_DIR}/meta.json")"
        cur_commit="$(git -C "${BENCH_DIR}" rev-parse HEAD 2>/dev/null || echo unknown)"
        [ -n "${saved_commit}" ] && [ "${saved_commit}" = "${cur_commit}" ] \
            || die "ハーネスの commit が run 時（${saved_commit:-不明}）と異なる（${cur_commit}）。3 回とも同じ BENCH_GIT_REF を使う" 1
        RUN_NO=$((last_run + 1))
        jq --argjson n "${RUN_NO}" --arg b "${boot}" --arg t "${TOPO_SHA}" --arg now "$(now_utc)" --argjson em "$(env_manifest_json)" --argjson envs "$(env_snapshot_json)" \
            '.runs += [{run: $n, boot: $b, topology_sha256_16: (if $t == "" then null else $t end), started: $now, finished: $now, env_manifest: $em, environment: $envs}]
             | .environment += $envs' \
            "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.json.tmp"
        mv "${RUN_DIR}/meta.json.tmp" "${RUN_DIR}/meta.json"
        echo "実行 ${RUN_NO} を開始（持ち越し後の最初の resume）" >&2
    else
        [ "${boot}" = "${last_boot}" ] || die "この VM は実行 ${last_run} の VM と異なる。持ち越し後の最初の resume には --next-run を付ける" 1
        RUN_NO="${last_run}"
    fi
fi
touch "${RUN_DIR}/sessions.jsonl" "${RUN_DIR}/m5.jsonl"

acquire_exclusive_lock || die "専有ロックを取得できない（BLOCKED）"
trap 'release_exclusive_lock >/dev/null 2>&1 || true' EXIT

done_count=0
# この実行（VM）で既に記録した件数（BLOCKED 後の resume で --run-sessions の残りだけを回すため）
run_done="$(cat "${RUN_DIR}/sessions.jsonl" "${RUN_DIR}/m5.jsonl" | jq -s --argjson r "${RUN_NO}" '[.[] | select(.run == $r)] | length')"
within_limits() { [ "${done_count}" -lt "${MAXS}" ] && { [ -z "${RUN_SESSIONS}" ] || [ "${run_done}" -lt "${RUN_SESSIONS}" ]; }; }
block() { # <session> <arm> <kind>
    echo "BLOCKED: ${3} セッション ${1} の直前に静穏を確認できない。resume で続きから再開できる" >&2
    printf '{"session":%s,"arm":"%s","kind":"%s","blocked":true}\n' "$1" "$2" "$3" >>"${RUN_DIR}/blocked.jsonl"
    exit 2
}
touch_finished() {
    jq --arg now "$(now_utc)" '.run_stamp.finished = $now | .runs[-1].finished = $now' "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.json.tmp"
    mv "${RUN_DIR}/meta.json.tmp" "${RUN_DIR}/meta.json"
}

# M1/M3 セッション。
while IFS=$'\t' read -r idx arm; do
    [[ "${idx}" =~ ^[0-9]+$ ]] && [[ "${arm}" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || die "schedule.json の index/arm が不正"
    [ -z "$(jq -c --argjson i "${idx}" 'select(.session == $i)' "${RUN_DIR}/sessions.jsonl" 2>/dev/null || true)" ] || continue
    within_limits || break
    wait_for_quiescence || block "${idx}" "${arm}" m13
    sdir="${RUN_DIR}/sessions/$(printf '%04d' "${idx}")-${arm}"
    check_run_files
    [ ! -L "${sdir}" ] || die "${sdir##*/} が symlink"
    # 記録（jsonl の行）が無いのに残っているディレクトリは、timeout 等で止まった書きかけ。消して測り直す。
    [ ! -e "${sdir}" ] || { echo "書きかけの ${sdir##*/} を消して測り直す" >&2; rm -rf "${sdir}"; }
    echo "M1/M3 セッション ${idx} arm=${arm}" >&2
    if ! SERVERS=fandhe WORKERS_LIST="${WORKERS_LIST}" CONNS_LIST="${CONNS_LIST}" PROBE_RUNS=1 EXCLUSIVE=0 PROBE_RSS=1 \
        PROBE_DURATION="${DURATION_S}" PROBE_WARMUP="${WARMUP_S}" FANDHE_BIN="${RUN_DIR}/bin/${arm}/core-bench" OUT_DIR="${sdir}" \
        bash "${RUN_PROBE}" >"${RUN_DIR}/last.log" 2>&1; then
        die "run-probe.sh が失敗（${RUN_DIR}/last.log）" 1
    fi
    load="$(awk -F= '$1 == "snapshot_loadavg1" { print $2 }' "${sdir}/raw/env-before.txt" 2>/dev/null || true)"
    [[ "${load}" =~ ^[0-9.]+$ ]] || load=""
    jq -c --argjson i "${idx}" --arg arm "${arm}" --arg load "${load}" --argjson run "${RUN_NO}" '
      def clean: if . == null then null else (tostring | gsub("[/~]"; "_") | gsub("\\.\\."; "_") | .[0:80]) end;
      {session: $i, arm: $arm, run: $run, order_index: $i, loadavg_before: (if $load == "" then null else ($load | tonumber) end),
       points: [.points[] | {
         workers, conns, valid, invalid_reason: (.invalid_reason | clean), worker_util, oha_cores, server_cpu_us_per_req, rps,
         machine_cpu_us_per_req, p99_ms, rss_hwm_kib: .rss_kib.hwm, rss_end_kib: .rss_kib.end,
         machine: {busy_pct: .machine.busy_pct, softirq_pct: .machine.softirq_pct,
                   steal_pct: (if (.machine.window_jiffies // 0) > 0 then 100 * .machine.delta_jiffies.steal / .machine.window_jiffies else null end)}
       } | del(..|nulls)]}' "${sdir}/result.json" >>"${RUN_DIR}/sessions.jsonl"
    jq --slurpfile r "${sdir}/result.json" '
      ($r[0].environment | {kernel, arch, cpu_model, ncpu, virtualization, governor, oha, jq, rustc, tokio, ulimit_n, somaxconn}) as $e
      | .environment += $e | .runs[-1].environment = $e' \
        "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.json.tmp"
    mv "${RUN_DIR}/meta.json.tmp" "${RUN_DIR}/meta.json"
    touch_finished
    done_count=$((done_count + 1))
    run_done=$((run_done + 1))
done < <(jq -r '.m13[] | [.index, .arm] | @tsv' "${RUN_DIR}/schedule.json")

# M5 セッション。
while IFS=$'\t' read -r idx arm; do
    [[ "${idx}" =~ ^[0-9]+$ ]] && [[ "${arm}" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || die "schedule.json の index/arm が不正"
    [ -z "$(jq -c --argjson i "${idx}" 'select(.session == $i)' "${RUN_DIR}/m5.jsonl" 2>/dev/null || true)" ] || continue
    within_limits || break
    wait_for_quiescence || block "${idx}" "${arm}" m5
    sdir="${RUN_DIR}/m5/$(printf '%04d' "${idx}")-${arm}"
    check_run_files
    [ ! -L "${sdir}" ] || die "${sdir##*/} が symlink"
    # 記録（jsonl の行）が無いのに残っているディレクトリは、timeout 等で止まった書きかけ。消して測り直す。
    [ ! -e "${sdir}" ] || { echo "書きかけの ${sdir##*/} を消して測り直す" >&2; rm -rf "${sdir}"; }
    echo "M5 セッション ${idx} arm=${arm}" >&2
    if ! SKIP_BUILD=1 RUNS=1 EXCLUSIVE=0 CONNECTIONS_SWEEP="${M5_SWEEP}" PATHS="${M5_PATHS}" DURATION_S="${M5_DURATION}" WARMUP_S="${M5_WARMUP}" \
        REJECT_SERVER_BIN="${RUN_DIR}/bin/${arm}/reject-server" REJECT_LOAD_BIN="${RUN_DIR}/bin/reject-load" \
        SERVER_CPUS="${SERVER_CPUS}" LOADGEN_CPUS="${LOADGEN_CPUS}" OUT_DIR="${sdir}" \
        bash "${BENCH_REJECT}" >"${RUN_DIR}/last.log" 2>&1; then
        die "bench-reject.sh が失敗（${RUN_DIR}/last.log）" 1
    fi
    jq -c --argjson i "${idx}" --arg arm "${arm}" --argjson run "${RUN_NO}" --slurpfile r "${sdir}/result.json" '
      ($r[0].cases | map(select(.metric == "M5") | {key: .id, value: {saturation, sweep}}) | from_entries) as $c
      | {session: $i, arm: $arm, run: $run, paths: [.paths[] | select(.metric == "M5")
          | . as $p | ($c["m5-reject-bench-" + ($p.path | gsub("_"; "-"))]) as $x
          | {path: $p.path, rps, cpu_per_request_us, ratio_vs_healthy_rps, saturated, denominator_saturated, connections,
             saturation: $x.saturation, sweep: $x.sweep} | with_entries(select(.value != null))]}' "${sdir}/summary.json" >>"${RUN_DIR}/m5.jsonl"
    touch_finished
    done_count=$((done_count + 1))
    run_done=$((run_done + 1))
done < <(jq -r '.m5[] | [.index, .arm] | @tsv' "${RUN_DIR}/schedule.json")

remaining=$(( $(jq '(.m13 | length) + (.m5 | length)' "${RUN_DIR}/schedule.json") - $(grep -c . "${RUN_DIR}/sessions.jsonl" || true) - $(grep -c . "${RUN_DIR}/m5.jsonl" || true) ))
echo "今回 ${done_count} 件を実行。残り ${remaining} 件" >&2
exit 0

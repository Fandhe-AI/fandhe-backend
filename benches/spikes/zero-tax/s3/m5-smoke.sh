#!/usr/bin/env bash
# m5-smoke.sh: S3 の M5 だけを全腕で測る smoke（#1202）。M1/M3 は回さない。
# - 本番の M5 セッション（s3-measure.sh）と同じ子の条件で bench-reject.sh を呼ぶ（RUNS=1・接続 128 256・10 秒・ウォームアップ 3 秒・6 経路）。
#   飽和の閾値（SAT_*）は子へ渡さない（既定の 95 / 70 / 2 のまま）。
# - サブコマンド:
#   run --arms-dir A --out-dir D --rounds N --seed S --server-cpus C --loadgen-cpus C [--max-sessions K]
#       finalize 済みの腕（build-arms.sh）を、s3-measure.sh と同じ予定表の M5 部分の順（シード付き無作為順）で測る。
#       記録済みのセッションは飛ばす（同じコマンドで続きから再開できる）。静穏未達は exit 2（BLOCKED）
#   summarize --out-dir D --out FILE [--notes FILE]   セッションごとの値と飽和判定を JSON（正本）にまとめる
#   render --input FILE                               JSON から md を標準出力へ出す
# - 各セッションのサーバの出力に `accept loop thread: tokio-rt-worker` が無ければ止まる（変更前の reject-server を測らない）
# - 終了コード: 0 成功 / 1 失敗 / 2 BLOCKED・使い方の誤り
# - 環境変数（テスト用）: S3_BENCH_REJECT S3_EXCLUSIVE_LIB S3_LSCPU_FILE S3_SMOKE_NO_METADATA（1 でメタデータサーバを読まない）
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BENCH_DIR="$(cd "${HERE}/../../.." && pwd)"
S3PY="${BENCH_DIR}/lib/s3_measure.py"
SMOKEPY="${HERE}/m5_smoke.py"
BENCH_REJECT="${S3_BENCH_REJECT:-${BENCH_DIR}/bench-reject.sh}"
ARMS="base,base-aa,derived-flags,sync-direct,s3-time"
# 本番の M5 の子と同じ条件（s3-measure.sh の S3_M5_SWEEP / S3_M5_PATHS / S3_M5_DURATION / S3_M5_WARMUP の既定）
M5_SWEEP="128 256"
M5_PATHS="gate_401 gate_403 gate_429 not_found_404 payload_too_large_413 malformed_400"
M5_DURATION=10
M5_WARMUP=3
WORKER_LINE="accept loop thread: tokio-rt-worker"

die() { echo "m5-smoke.sh: $1" >&2; exit "${2:-2}"; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
# shellcheck source=../../../lib/safe-out.sh
source "${BENCH_DIR}/lib/safe-out.sh"
# 書き込み先の検査（全パス要素に symlink が無いこと）。書き込み・mkdir・削除の直前に必ず通す。
guard() { safe_out_path "$1" "$2" || die "$2 の経路に symlink がある（または不正）" "${3:-2}"; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
now_utc() { date -u +%Y-%m-%dT%H:%M:%SZ; }

CMD="${1:-}"
[ "$#" -gt 0 ] && shift
ARMS_DIR="" OUT_DIR="" ROUNDS="" SEED="" SCPU="" LCPU="" MAXS=100000 OUT="" INPUT="" NOTES=""
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] || die "$1 には値が必要"
    case "$1" in
        --arms-dir) ARMS_DIR="$2" ;;
        --out-dir) OUT_DIR="$2" ;;
        --rounds) ROUNDS="$2" ;;
        --seed) SEED="$2" ;;
        --server-cpus) SCPU="$2" ;;
        --loadgen-cpus) LCPU="$2" ;;
        --max-sessions) MAXS="$2" ;;
        --out) OUT="$2" ;;
        --input) INPUT="$2" ;;
        --notes) NOTES="$2" ;;
        *) die "不明な引数 $1" ;;
    esac
    shift 2
done

case "${CMD}" in
    summarize)
        [ -n "${OUT_DIR}" ] && [ -n "${OUT}" ] || die "--out-dir と --out が必要"
        OUT="$(safe_out_abs "${OUT}")" || die "--out が不正（空または .. を含む）"
        guard "${OUT}" "--out"; guard "${OUT}.tmp" "--out の一時ファイル"
        guard "$(dirname "${OUT}")" "--out の親"
        nargs=()
        [ -z "${NOTES}" ] || nargs=(--notes "${NOTES}")
        python3 -I "${SMOKEPY}" summarize --out-dir "${OUT_DIR}" "${nargs[@]+"${nargs[@]}"}" >"${OUT}.tmp" || { rm -f "${OUT}.tmp"; die "summarize に失敗" 1; }
        mv "${OUT}.tmp" "${OUT}"
        exit 0
        ;;
    render)
        [ -n "${INPUT}" ] || die "--input が必要"
        python3 -I "${SMOKEPY}" render --input "${INPUT}"
        exit $?
        ;;
    run) ;;
    -h | --help | help | "") usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

# --- run ---------------------------------------------------------------------------------------
[ -n "${ARMS_DIR}" ] && [ -n "${OUT_DIR}" ] && [ -n "${SEED}" ] && [ -n "${SCPU}" ] && [ -n "${LCPU}" ] \
    || die "--arms-dir / --out-dir / --seed / --server-cpus / --loadgen-cpus が必要"
[[ "${ROUNDS}" =~ ^[1-9][0-9]*$ ]] || die "--rounds は 1 以上の整数"
[[ "${MAXS}" =~ ^[0-9]+$ ]] || die "--max-sessions は整数"
[[ "${SEED}" =~ ^[A-Za-z0-9_-]+$ ]] || die "--seed は英数字・_・- のみ"
[[ "${SCPU}${LCPU}" =~ ^[0-9,-]+$ ]] || die "--server-cpus / --loadgen-cpus は数字・, ・- のみ"
case "${ARMS_DIR}${OUT_DIR}" in *..*) die "パスに .. を含められない" ;; esac
case "${ARMS_DIR}" in /*) ;; *) die "--arms-dir は絶対パス" ;; esac
case "${OUT_DIR}" in /*) ;; *) die "--out-dir は絶対パス" ;; esac
guard "${OUT_DIR}" "--out-dir"
safe_out_tree "${OUT_DIR}" "--out-dir" || die "--out-dir 配下に symlink がある"
[ -f "${ARMS_DIR}/manifest.json" ] || die "${ARMS_DIR}/manifest.json が無い（build-arms.sh finalize を先に）"
[ -x "${ARMS_DIR}/bin/reject-load" ] || die "bin/reject-load が無い"
for a in ${ARMS//,/ }; do
    [ -x "${ARMS_DIR}/bin/${a}/reject-server" ] || die "bin/${a}/reject-server が無い"
    [ "$(sha_of "${ARMS_DIR}/bin/${a}/reject-server")" = "$(jq -r --arg a "${a}" '.arms[$a].reject_server_sha256 // empty' "${ARMS_DIR}/manifest.json")" ] \
        || die "bin/${a}/reject-server の sha256 が manifest と一致しない" 1
done
[ "$(sha_of "${ARMS_DIR}/bin/reject-load")" = "$(jq -r '.reject_load_sha256' "${ARMS_DIR}/manifest.json")" ] || die "reject-load の sha256 が manifest と一致しない" 1

# CPU の割り当て: SMT の兄弟がサーバと負荷生成にまたがらないこと（s3-measure.sh と同じ検査）
topo_file="${S3_LSCPU_FILE:-}"
tmp_topo=""
if [ -z "${topo_file}" ]; then
    command -v lscpu >/dev/null 2>&1 || die "lscpu が無くトポロジを読めない"
    tmp_topo="$(mktemp)"; topo_file="${tmp_topo}"
    lscpu -p=CPU,CORE,SOCKET >"${topo_file}" 2>/dev/null || { rm -f "${tmp_topo}"; die "lscpu -p の実行に失敗"; }
fi
python3 -E "${S3PY}" check-topology --server "${SCPU}" --loadgen "${LCPU}" --topology "${topo_file}" \
    || { [ -z "${tmp_topo}" ] || rm -f "${tmp_topo}"; die "CPU の割り当てがトポロジの検査に失敗（計測を始めない）"; }
TOPO_SHA="$(sha_of "${topo_file}" | cut -c1-16)"
[ -z "${tmp_topo}" ] || rm -f "${tmp_topo}"

# メタデータサーバの型・ゾーン（プロジェクト番号を含むパスで返るため、最後の要素だけを残す）
md() {
    [ "${S3_SMOKE_NO_METADATA:-0}" != 1 ] || return 0
    curl -s -m 2 -H 'Metadata-Flavor: Google' "http://metadata.google.internal/computeMetadata/v1/instance/$1" 2>/dev/null | awk -F/ '{ print $NF }' || true
}
commit="$(git -C "${BENCH_DIR}" rev-parse HEAD 2>/dev/null || echo unknown)"
dirty=false
[ -z "$(git -C "${BENCH_DIR}" status --porcelain 2>/dev/null || true)" ] || dirty=true
env_json="$(jq -cn --arg commit "${commit}" --argjson dirty "${dirty}" --arg seed "${SEED}" --argjson rounds "${ROUNDS}" \
    --arg scpu "${SCPU}" --arg lcpu "${LCPU}" --arg topo "${TOPO_SHA}" \
    --arg mt "$(md machine-type)" --arg zone "$(md zone)" --arg kernel "$(uname -r)" \
    --arg cpu "$(lscpu 2>/dev/null | awk -F: '/^Model name/ { sub(/^[ \t]+/, "", $2); print $2; exit }')" \
    --arg ncpu "$(nproc 2>/dev/null || true)" --arg rustc "$(rustc --version 2>/dev/null || true)" \
    --arg sweep "${M5_SWEEP}" --arg paths "${M5_PATHS}" --argjson d "${M5_DURATION}" --argjson w "${M5_WARMUP}" \
    --slurpfile man "${ARMS_DIR}/manifest.json" '
    def nz: if . == "" then null else . end;
    {schema: "s3-m5-smoke/v1",
     harness: {commit: $commit, dirty: $dirty, seed: $seed, rounds: $rounds, arms: ($man[0].arm_order),
               child_env: {RUNS: 1, CONNECTIONS_SWEEP: $sweep, PATHS: $paths, DURATION_S: $d, WARMUP_S: $w, SAT: "既定（95 / 70 / 2）"}},
     cpus: {server: $scpu, loadgen: $lcpu, topology_sha256_16: $topo},
     environment: {machine_type: ($mt | nz), zone: ($zone | nz), kernel: ($kernel | nz), cpu_model: ($cpu | nz),
                   ncpu: ($ncpu | if test("^[0-9]+$") then tonumber else null end), rustc: ($rustc | nz)},
     binaries: {base: $man[0].base, reject_load_sha256: $man[0].reject_load_sha256,
                reject_src: ([$man[0].arms[] | .reject_src] | unique),
                reject_server_sha256: ($man[0].arms | map_values(.reject_server_sha256))}}')"
guard "${OUT_DIR}/env.json" "--out-dir/env.json"
if [ -f "${OUT_DIR}/env.json" ]; then
    # 再開: 計測の条件（commit・シード・ラウンド・CPU・バイナリ）が同じであること
    same="$(jq -n --argjson a "$(jq -c 'del(.started)' "${OUT_DIR}/env.json")" --argjson b "${env_json}" \
        '[$a, $b] | map({harness, cpus, binaries}) | .[0] == .[1]')"
    [ "${same}" = true ] || die "既存の env.json と条件（commit・シード・ラウンド・CPU・バイナリ）が違う。別の --out-dir を使う" 1
fi

# 予定表（s3-measure.sh と同じ生成器の M5 部分。M1/M3 の --rounds は予定表の M5 の順に影響しない最小値）。
# 条件の照合（上）を通った後にだけ書く。既存の予定表は書き換えず、内容が同じことだけを確かめる。
sched="$(python3 -E "${S3PY}" schedule --seed "${SEED}" --rounds 3 --m5-rounds "${ROUNDS}" --arms "${ARMS}")" || die "予定表を作れない" 1
safe_mkdir "${OUT_DIR}" "--out-dir" && safe_mkdir "${OUT_DIR}/m5" "--out-dir/m5" || die "--out-dir の作成・検査に失敗"
safe_out_tree "${OUT_DIR}" "--out-dir" || die "--out-dir 配下に symlink がある"
for f in env.json env.json.tmp schedule.json schedule.json.tmp m5.jsonl last.log; do guard "${OUT_DIR}/${f}" "--out-dir/${f}"; done
if [ -f "${OUT_DIR}/schedule.json" ]; then
    [ "$(jq -cS . "${OUT_DIR}/schedule.json" 2>/dev/null)" = "$(jq -cS . <<<"${sched}")" ] || die "既存の schedule.json が今回の予定表と違う。別の --out-dir を使う" 1
else
    printf '%s\n' "${sched}" >"${OUT_DIR}/schedule.json.tmp"
    mv "${OUT_DIR}/schedule.json.tmp" "${OUT_DIR}/schedule.json"
fi
if [ ! -f "${OUT_DIR}/env.json" ]; then
    jq --arg now "$(now_utc)" '.started = $now' <<<"${env_json}" >"${OUT_DIR}/env.json.tmp"
    mv "${OUT_DIR}/env.json.tmp" "${OUT_DIR}/env.json"
fi
touch "${OUT_DIR}/m5.jsonl"

# shellcheck source=../../../lib/exclusive.sh
source "${S3_EXCLUSIVE_LIB:-${BENCH_DIR}/lib/exclusive.sh}"
set -euo pipefail
acquire_exclusive_lock || die "専有ロックを取得できない（BLOCKED）"
trap 'release_exclusive_lock >/dev/null 2>&1 || true' EXIT

done_count=0
while IFS=$'\t' read -r idx arm round; do
    [[ "${idx}" =~ ^[0-9]+$ ]] && [[ "${round}" =~ ^[0-9]+$ ]] && [[ "${arm}" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || die "schedule.json の index/arm/round が不正" 1
    [ -z "$(jq -c --argjson i "${idx}" 'select(.session == $i)' "${OUT_DIR}/m5.jsonl")" ] || continue
    [ "${done_count}" -lt "${MAXS}" ] || break
    if ! wait_for_quiescence; then
        echo "BLOCKED: M5 セッション ${idx} の直前に静穏を確認できない。同じコマンドで続きから再開できる" >&2
        exit 2
    fi
    load="$(awk '{ print $1 }' /proc/loadavg 2>/dev/null || true)"
    [[ "${load}" =~ ^[0-9.]+$ ]] || load=""
    sdir="${OUT_DIR}/m5/$(printf '%04d' "${idx}")-${arm}"
    guard "${sdir}" "セッションの出力先" 1
    for f in m5.jsonl last.log; do guard "${OUT_DIR}/${f}" "--out-dir/${f}" 1; done
    # 記録の無いディレクトリは書きかけ。消して測り直す。
    [ ! -e "${sdir}" ] || { echo "書きかけの ${sdir##*/} を消して測り直す" >&2; rm -rf "${sdir}"; }
    echo "M5 セッション ${idx} arm=${arm} round=${round}" >&2
    started="$(now_utc)"
    if ! env -u SAT_SERVER_CPU_PCT -u SAT_RPS_GROWTH_PCT -u SAT_LOADGEN_CPU_PCT \
        SKIP_BUILD=1 RUNS=1 EXCLUSIVE=0 CONNECTIONS_SWEEP="${M5_SWEEP}" PATHS="${M5_PATHS}" DURATION_S="${M5_DURATION}" WARMUP_S="${M5_WARMUP}" \
        REJECT_SERVER_BIN="${ARMS_DIR}/bin/${arm}/reject-server" REJECT_LOAD_BIN="${ARMS_DIR}/bin/reject-load" \
        SERVER_CPUS="${SCPU}" LOADGEN_CPUS="${LCPU}" OUT_DIR="${sdir}" \
        bash "${BENCH_REJECT}" >"${OUT_DIR}/last.log" 2>&1; then
        die "bench-reject.sh が失敗（${OUT_DIR}/last.log）" 1
    fi
    grep -qxF "${WORKER_LINE}" "${sdir}/server.log" 2>/dev/null \
        || die "セッション ${idx}（${arm}）のサーバの出力に「${WORKER_LINE}」が無い。accept ループが worker で回る reject-server ではない" 1
    # 経路ごと（M5 の 6 経路と分母の healthy 2 種）の値を、飽和判定の条件の値ごと残す
    jq -cn --argjson i "${idx}" --arg arm "${arm}" --argjson round "${round}" --arg load "${load}" --arg st "${started}" --arg fin "$(now_utc)" \
        --arg th "${WORKER_LINE#accept loop thread: }" --slurpfile r "${sdir}/result.json" --slurpfile s "${sdir}/summary.json" '
      ($r[0].cases | map({key: .id, value: .saturation}) | from_entries) as $sat
      | {session: $i, arm: $arm, round: $round, loadavg_before: (if $load == "" then null else ($load | tonumber) end),
         started: $st, finished: $fin, accept_loop_thread: $th,
         paths: [$s[0].paths[]
           | (if .metric == "M5" then "m5-reject-bench-" + (.path | gsub("_"; "-")) else "m1-reject-bench-health-" + (.lifetime | gsub("_"; "-")) end) as $id
           | $sat[$id] as $x
           | {path, metric, lifetime, connections, rps, cpu_per_request_us, saturated, unsaturated_reasons, denominator_saturated,
              server_cpu_pct: $x.conditions.server_cpu.value, loadgen_cpu_pct: $x.conditions.loadgen_cpu.value,
              rps_growth_pct: $x.conditions.rps_growth.value, errors: $x.conditions.errors.value,
              thresholds: {server_cpu: $x.conditions.server_cpu.threshold, loadgen_cpu: $x.conditions.loadgen_cpu.threshold,
                           rps_growth: $x.conditions.rps_growth.threshold}}]}' >>"${OUT_DIR}/m5.jsonl"
    done_count=$((done_count + 1))
done < <(jq -r '.m5[] | [.index, .arm, .round] | @tsv' "${OUT_DIR}/schedule.json")

remaining=$(( $(jq '.m5 | length' "${OUT_DIR}/schedule.json") - $(grep -c . "${OUT_DIR}/m5.jsonl" || true) ))
echo "今回 ${done_count} 件を実行。残り ${remaining} 件" >&2
exit 0

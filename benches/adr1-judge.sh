#!/usr/bin/env bash
# adr1-judge.sh: ADR-1（docs/design/world-fastest-benchmark-definition.md）8.1 節の判定手順を回す（イシュー #1237）。手動専用（CI には配線しない）。
# 手順: 事前のスイープ（fandhe・actix、c=64〜512）→ セルごとに fandhe・fandhe-aa（同一バイナリの番兵）・actix を交互の独立セッション
# （毎回サーバを再起動、CPU 1,2 固定・ワーカ 2・c=256）で N 回ずつ → 条件 1・4 で除外 → セル・全体の判定。
# - prepare:     サーバ VM。`baseline-2host.sh build` の後に、番兵 fandhe-aa（fandhe の byte 同一のコピー）を作り判定用の bins を作る
# - verify-build: サーバ VM。prepare の来歴（commit・実行ファイルと build-profile.json の sha256）を実物と照合し、通れば commit を出す
# - serve:       サーバ VM。fandhe・fandhe-aa・actix を CPU 1,2 固定で起動する制御エージェント（baseline_2host.py serve。RESTART 対応）
# - perf-setup:  サーバ VM。perf を準備し、serve と同じ条件で試し採りする。採れなければ（perf なし・権限不足・サンプル 0 件）非 0
# - drive:       負荷生成 VM。セッションモード（baseline_2host.py drive --sessions）。既定は 3 系統 x 40 セッション、c=256
# - sweep-drive: 負荷生成 VM。事前のスイープ（fandhe・actix、c=64・128・256・512、3 窓の中央値）。追加の引数は drive へ渡す
#                （--restart cell・--profile on のスイープは診断用。preflight は終了コード 2、judge は BLOCKED で、事前の確認・判定に使わない）
# - run <run-id> --out-dir D [--cells "..."] [--resume] [--profile on|ab]: 作成済みの VM 組に対し、ビルド → スイープ → セル別セッション → 回収 → 判定を 1 コマンドで回す。
#                VM・NAT の作成と削除は呼び出し側（benches/infra/README.md）。--dry-run は計画だけ表示し gcloud を呼ばない
#                --profile on|ab: セッションの窓ごとに perf と VM の指標を採り（診断用。採取ありの回は判定が PASS にならない）、
#                セルごとに畳んで ${out}/profile/<セル>.tar.gz へ回収する（#1311、benches/README.md）
#                --sweep-only [--sweep-restart cell] [--sweep-profile on [--sweep-tag-base N]]: スイープだけ測って回収し、判定せずに診断用の preflight を残す（#1322）
#                --profile・--sweep-profile の回は最初の計測の前に 1 回 perf-setup を行い、採れなければ計測を始めずに終了コード 2（標準エラーに「エラー:」）で止まる。
#                --resume で残りの計測が無ければ行わない（#1334）
#                --malloc-arena-max N（1〜64）: セッションのサーバの子プロセスにだけ MALLOC_ARENA_MAX を渡す（診断用、#1320。スイープには渡さない。
#                判定は PASS にならない）。値は server META に残り、--resume は回収済みのセルの記録値が違えば止める
# - judge:       手元。`--sweep <結果 JSON>` か `--sweep-dir <生ログ>`、`--run-dir <セッションの生ログ>`、`--out <JSON>`。結果 JSON に
#                セル別の判定・除外理由・T を残す。終了コード 0 PASS / 1 FAIL / 2 BLOCKED / 4 入力不正
# - preflight / render: スイープだけの 4 条件評価 / 結果 JSON から Markdown
# - 環境変数: ADR1_SESSIONS（系統あたりのセッション数、既定 40。T は採用数以下の最大の評価段 20・30・40… で求める。10 章）
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PY="${BENCH_DIR}/lib/adr1_judge.py"
BASELINE="${BENCH_DIR}/baseline-2host.sh"
BUILD_DIR="${BASELINE_BUILD_DIR:-${HOME}/baseline-build}"
SESSIONS="${ADR1_SESSIONS:-40}"
# サーバを固定する CPU。serve の採取（perf record -C）と perf-setup の試し採りは同じ CPU を使う
SERVER_CPUS="${BASELINE_SERVER_CPUS:-1,2}"
CELLS_DEFAULT="small-rc large-ka large-rc small-ka" # T が未測定のセルを先に（途中で止まっても必須分が残る）

die_usage() { echo "エラー: $*" >&2; exit 2; }
# shellcheck source=lib/profile-collect.sh
source "${BENCH_DIR}/lib/profile-collect.sh"
# shellcheck source=lib/perf-setup.sh
source "${BENCH_DIR}/lib/perf-setup.sh"
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
[[ "${SESSIONS}" =~ ^[0-9]{1,4}$ ]] || die_usage "ADR1_SESSIONS は整数"

sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

cmd_prepare() {
    [ -r "${BUILD_DIR}/bins" ] || die_usage "先に baseline-2host.sh build を実行する（${BUILD_DIR}/bins が無い）"
    local kv fandhe="" actix=""
    local kvs=()
    IFS=',' read -r -a kvs <"${BUILD_DIR}/bins"
    for kv in "${kvs[@]}"; do
        case "${kv%%=*}" in
            fandhe) fandhe="${kv#*=}" ;;
            actix) actix="${kv#*=}" ;;
        esac
    done
    [ -x "${fandhe}" ] && [ -x "${actix}" ] || die_usage "bins に fandhe・actix の実行ファイルが無い"
    mkdir -p "${BUILD_DIR}/judge"
    rm -f "${BUILD_DIR}/judge/fandhe-aa"
    cp "${fandhe}" "${BUILD_DIR}/judge/fandhe-aa"
    chmod +x "${BUILD_DIR}/judge/fandhe-aa"
    cmp -s "${fandhe}" "${BUILD_DIR}/judge/fandhe-aa" || die_usage "番兵が fandhe と byte 同一でない"
    printf 'fandhe=%s,fandhe-aa=%s,actix=%s\n' "${fandhe}" "${BUILD_DIR}/judge/fandhe-aa" "${actix}" >"${BUILD_DIR}/bins-judge"
    # 来歴: ビルドした commit とバイナリの sha256。run が再利用時に要求 commit と照合し、judge が計測の commit と照合して結果に残す
    local commit
    commit="$(git -C "${BENCH_DIR}" rev-parse HEAD)"
    [ -r "${BUILD_DIR}/build-profile.json" ] || die_usage "build-profile.json が無い（baseline-2host.sh build が完了していない）"
    printf '{"commit": "%s", "build_profile_sha256": "%s", "sha256": {"fandhe": "%s", "fandhe-aa": "%s", "actix": "%s"}}\n' "${commit}" \
        "$(sha256_of "${BUILD_DIR}/build-profile.json")" \
        "$(sha256_of "${fandhe}")" "$(sha256_of "${BUILD_DIR}/judge/fandhe-aa")" "$(sha256_of "${actix}")" >"${BUILD_DIR}/judge/build-ref.json"
    echo "prepare 完了（fandhe-aa は fandhe と byte 同一）"
}

# verify-build: サーバ VM。保存した来歴（build-ref.json）と実バイナリ・ビルドプロファイルを照合し、再利用してよいときだけ commit を出す
cmd_verify_build() {
    [ -r "${BUILD_DIR}/bins-judge" ] && [ -r "${BUILD_DIR}/judge/build-ref.json" ] || die_usage "verify-build: 先に prepare を実行する"
    python3 -I "${PY}" verify-build --ref "${BUILD_DIR}/judge/build-ref.json" --bins "$(cat "${BUILD_DIR}/bins-judge")" --profile "${BUILD_DIR}/build-profile.json"
}

# serve --profile の採取は sudo なしの perf なので、試し採りも sudo なしで行い権限不足を見つける。
# perf_setup はビルドでも呼ばれるが、失敗しても続くうえ、ビルドを省く回では呼ばれないのでここでも行う（繰り返しても害はない）
cmd_perf_setup() {
    [ "$(uname -s)" = Linux ] || die_usage "perf-setup は Linux のサーバ VM で実行する"
    perf_setup
    perf_probe "${SERVER_CPUS}" || die_usage "perf で採取できない（未導入・権限不足・イベント不可・サンプル 0 件）"
}

cmd_serve() {
    local ip
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die_usage "自分の内部 IP を取得できない"
    [ -r "${BUILD_DIR}/bins-judge" ] || die_usage "先に prepare を実行する"
    ulimit -n 65536 2>/dev/null || true
    local topo
    topo="$(lscpu -p=CPU,CORE,SOCKET 2>/dev/null | grep -v '^#' | tr '\n' ' ' || true)"
    exec python3 -I "${BENCH_DIR}/lib/baseline_2host.py" serve --bind "${ip}" --cpus "${SERVER_CPUS}" --bins "$(cat "${BUILD_DIR}/bins-judge")" --topology "${topo}" "$@"
}

cmd_drive() {
    exec bash "${BASELINE}" drive --impls "fandhe fandhe-aa actix" --conns 256 --sessions "${SESSIONS}" --runs 1 --open-runs 0 --perf-secs 0 "$@"
}

cmd_sweep_drive() {
    exec bash "${BASELINE}" drive --impls "fandhe actix" --conns "64 128 256 512" --runs 3 --open-runs 0 --perf-secs 0 "$@"
}

cmd_judge() { python3 -I "${PY}" judge "$@"; }

# --- run: 作成済みの VM 組で全体を回す ----------------------------------------------------------

# run --sweep-only の後半: スイープの採取の回収・集計と、判定しない preflight（診断用なら終了コード 2 を受け付ける）
run_sweep_only() {
    local runsh="$1" id="$2" out="$3" base="$4" sw_prof="$5" rc=0
    if [ -n "${sw_prof}" ]; then
        mkdir -p "${out}/profile"
        [ -s "${out}/profile/sweep.tar.gz" ] || collect_profile "${runsh}" "${id}" "${out}" sweep
        bash "${BASELINE}" profile-summary --out "${out}/profile/summary.json" --server-log "${out}/sweep/server-1.log" \
            --client-out "${out}/sweep/client-1.out" >/dev/null || echo "警告: profile-summary に失敗した" >&2
    fi
    cp "${base}/${id}/"env-manifest-*.json "${out}/" 2>/dev/null || true
    python3 -I "${PY}" preflight --sweep-dir "${out}/sweep" >"${out}/sweep-preflight.json" || rc=$?
    [ "${rc}" -eq 0 ] || [ "${rc}" -eq 2 ] || die_usage "スイープの preflight が失敗した（終了コード ${rc}）"
    echo "スイープだけ完了（判定しない）: ${out}/sweep-preflight.json" >&2
}

cmd_run() {
    local id="" out="" cells="${CELLS_DEFAULT}" dry=0 resume=0 prof="" sweep_only=0 sw_restart="" sw_prof="" sw_base="" arena="" arena_set=0
    while [ $# -gt 0 ]; do
        case "$1" in
            --out-dir) out="${2:-}"; shift 2 ;;
            --cells) cells="${2:-}"; shift 2 ;;
            --dry-run) dry=1; shift ;;
            --resume) resume=1; shift ;;
            --profile) prof="${2:-}"; shift 2 ;;
            --sweep-only) sweep_only=1; shift ;;
            --sweep-restart) sw_restart="${2:-}"; shift 2 ;;
            --sweep-profile) sw_prof="${2:-}"; shift 2 ;;
            --sweep-tag-base) sw_base="${2:-}"; shift 2 ;;
            --malloc-arena-max) [ $# -ge 2 ] || die_usage "run: --malloc-arena-max に値が無い"; arena="$2"; arena_set=1; shift 2 ;;
            -*) die_usage "run: 未知の引数 $1" ;;
            *) [ -z "${id}" ] || die_usage "run: run-id は 1 つだけ"; id="$1"; shift ;;
        esac
    done
    [[ "${id}" =~ ^[A-Za-z0-9-]{1,40}$ ]] || die_usage "run: run-id が不正"
    case "${prof}" in "" | on | ab) ;; *) die_usage "run: --profile は on か ab" ;; esac
    case "${sw_restart}" in "" | cell) ;; *) die_usage "run: --sweep-restart は cell" ;; esac
    case "${sw_prof}" in "" | on) ;; *) die_usage "run: --sweep-profile は on" ;; esac
    [ -z "${sw_base}" ] || { [[ "${sw_base}" =~ ^[0-9]{1,6}$ ]] && [ "${sw_base}" -le 900000 ] && [ -n "${sw_prof}" ]; } || die_usage "run: --sweep-tag-base は --sweep-profile on と併用する 0〜900000 の整数"
    # 判定の回の事前のスイープは使い回し・採取なしに限る（診断用のスイープは --sweep-only で別の --out-dir に測る）
    [ "${sweep_only}" = 1 ] || [ -z "${sw_restart}${sw_prof}" ] || die_usage "run: --sweep-restart・--sweep-profile は --sweep-only と併用する"
    [ "${sweep_only}" = 0 ] || [ -z "${prof}" ] || die_usage "run: --sweep-only は --profile（セッションの採取）と併用できない"
    # child_env（baseline_2host.py）と同じ規則。先頭 0 は glibc が 8 進として読みうるため拒む
    [ "${arena_set}" = 0 ] || { [[ "${arena}" =~ ^[1-9][0-9]?$ ]] && [ "${arena}" -le 64 ]; } || die_usage "run: --malloc-arena-max は 1〜64 の整数（先頭 0 なし）"
    [ "${arena_set}" = 0 ] || [ "${sweep_only}" = 0 ] || die_usage "run: --malloc-arena-max はセッションにだけ渡すため --sweep-only と併用できない"
    case "${out}" in "" | *..*) die_usage "run: --out-dir が不正（空または .. を含む）" ;; /*) ;; *) die_usage "run: --out-dir は絶対パス" ;; esac
    local c
    [ -n "${cells//[[:space:]]/}" ] || die_usage "run: --cells が空"
    for c in ${cells}; do
        case "${c}" in small-ka | large-ka | small-rc | large-rc) ;; *) die_usage "run: 未知のセル ${c}" ;; esac
    done
    local runsh="${BENCH_DIR}/infra/run.sh" base="${BENCH_INFRA_OUT_BASE:-${BENCH_DIR}/out/infra}"
    local perf_plan=()
    [ -z "${prof}${sw_prof}" ] || perf_plan=("exec ${id} -- bash benches/adr1-judge.sh perf-setup（linux-tools・perf 用の sysctl・試し採り。採れなければ計測せずに止まる）")
    local plan=(
        "prepare ${id}" "detach ${id} build -- bash benches/baseline-2host.sh build" "exec ${id} -- bash benches/adr1-judge.sh prepare"
        ${perf_plan[@]+"${perf_plan[@]}"} "measure(sweep) ${id} -> ${out}/sweep" "measure(sessions x${SESSIONS}) ${id} cells=[${cells}] -> ${out}/sessions/client-<セル>.out" "judge -> ${out}/adr1-judge.json")
    [ "${arena_set}" = 0 ] || plan+=("malloc-arena-max=${arena}: セッションのサーバの子プロセスにだけ渡す（スイープには渡さない。判定は PASS にならない）")
    [ -z "${prof}" ] || plan+=("profile(${prof}) ${id}: セル別に profile-fold → profile-pack → get -> ${out}/profile/<セル>.tar.gz（sha256 を照合）→ profile-summary")
    if [ "${sweep_only}" = 1 ]; then
        plan=("${plan[@]:0:3}" ${perf_plan[@]+"${perf_plan[@]}"} "measure(sweep restart=${sw_restart:-off} profile=${sw_prof:-off}${sw_base:+ tag-base=${sw_base}}) ${id} -> ${out}/sweep")
        [ -z "${sw_prof}" ] || plan+=("profile(sweep) ${id}: profile-fold → profile-pack → get -> ${out}/profile/sweep.tar.gz（sha256 を照合）→ profile-summary")
        plan+=("preflight（判定しない） -> ${out}/sweep-preflight.json")
    fi
    if [ "${dry}" = 1 ]; then
        printf '計画: %s\n' "${plan[@]}"
        return 0
    fi
    # 既定は空か未作成の --out-dir だけ。--resume は同じ --out-dir の続き（回収済みの部分はやり直さない）
    [ "${resume}" = 1 ] || [ ! -e "${out}" ] || [ -z "$(ls -A "${out}")" ] || die_usage "run: --out-dir は空か未作成にする（既存の生データを上書きしない。続きは --resume）"
    mkdir -p "${out}/sweep" "${out}/sessions"
    local rc want have ref="${out}/build-ref.json"
    want="${BENCH_GIT_REF:-$(git -C "${BENCH_DIR}" rev-parse HEAD)}"
    # ビルド済みでも、要求する commit と一致し、かつ来歴の照合に通るときだけ再利用する（別の commit のバイナリを新しい版の測定値にしない）
    # さらに、保存済みの sha256 と実バイナリ・ビルドプロファイルが一致し、番兵が byte 同一のままであることを VM 上で確かめる
    # （別構成で上書きされていれば検証が失敗し、再ビルドへ進む）
    have="$(bash "${runsh}" exec "${id}" -- bash benches/adr1-judge.sh verify-build 2>/dev/null || true)"
    if [ "${have}" = "${want}" ]; then
        echo "ビルド済み（commit が一致）。ビルドを省く" >&2
    else
        # 切り離しジョブ名はビルドごとに一意にする（~/detached/<名前> が残っていると detach は同名を拒否するため、再ビルドできなくなる）
        local job
        job="build-$(date +%s)"
        bash "${runsh}" prepare "${id}"
        bash "${runsh}" detach "${id}" "${job}" -- bash benches/baseline-2host.sh build
        while :; do
            rc=0
            bash "${runsh}" status "${id}" "${job}" || rc=$?
            [ "${rc}" -ne 3 ] && break
            sleep 20
        done
        [ "${rc}" -eq 0 ] || { bash "${runsh}" exec "${id}" -- bash -lc 'tail -30 "$HOME/detached/'"${job}"'/out.log"' || true; die_usage "ビルドが失敗した"; }
        bash "${runsh}" exec "${id}" -- bash benches/adr1-judge.sh prepare
    fi
    bash "${runsh}" exec "${id}" -- bash -lc 'cat "$HOME/baseline-build/judge/build-ref.json"' >"${ref}.tmp"
    [ "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "${ref}.tmp")" = "${want}" ] || die_usage "ビルドの commit が要求（${want}）と一致しない"
    # 続き（--resume）では、回収済みのスイープ・セッションを測ったビルド（プロファイル・全バイナリのハッシュ・commit）と現在のビルドが
    # 同一であることを確かめる。別構成で作り直されていれば、旧構成の生ログと混ぜず、新しい --out-dir でスイープから測り直す
    if [ -e "${ref}" ] && ! cmp -s "${ref}" "${ref}.tmp"; then
        rm -f "${ref}.tmp"
        die_usage "run: 回収済みのログを測ったビルドの来歴（build-ref.json）と現在のビルドが一致しない。新しい --out-dir でスイープから測り直す"
    fi
    mv "${ref}.tmp" "${ref}"
    # 回収済みの判定は client・server の両ログがそろい、client が完了 META を持つものだけ（途中で切れた組はやり直す）
    slice_done() { [ -s "$1" ] && [ -s "$2" ] && grep -q '"client_done"' "$1"; }
    # プロファイル有効の回は、回収済みのプロファイル tar もそろったセルだけを完了とみなす
    cell_done() { slice_done "${out}/sessions/client-$1.out" "${out}/sessions/server-$1.log" && { [ -z "${prof}" ] || [ -s "${out}/profile/$1.tar.gz" ]; }; }
    # セルの server ログの MALLOC_ARENA_MAX の記録が今回の要求（未指定は unset）と同じか（--resume で別の設定の値を混ぜない）
    arena_check() { python3 -I "${PY}" arena-check --server-log "$1" --want "${arena:-unset}" || die_usage "run: セル $2 の MALLOC_ARENA_MAX の記録が要求と違う（新しい --out-dir で測り直す）"; }
    # 採取ありの回だけ、実際に測る直前に 1 回呼ぶ（採取なしのまま計測時間と VM の費用を使わない）
    local perf_ready=0
    ensure_perf() {
        [ -n "${prof}${sw_prof}" ] && [ "${perf_ready}" = 0 ] || return 0
        bash "${runsh}" exec "${id}" -- bash benches/adr1-judge.sh perf-setup \
            || die_usage "run: サーバ VM で perf の準備か試し採りに失敗した。計測を始めない（直した後の続きは同じ --out-dir に --resume）"
        perf_ready=1
    }
    local sw_serve="bash benches/adr1-judge.sh serve --max-seconds 3000" sw_extra=()
    [ -z "${sw_restart}" ] || sw_extra+=(--restart "${sw_restart}")
    # 採取ありは窓ごとに PROFSTART/PROFSTOP が挟まるため、セッションの採取と同じく窓あたり 20 秒の余裕を足す（2 実装 x 4 セル x 4 接続数 x 3 窓）
    [ -z "${sw_prof}" ] || { sw_serve="bash benches/adr1-judge.sh serve --max-seconds $((3000 + 20 * 96)) --profile"; sw_extra+=(--profile on); }
    [ -z "${sw_base}" ] || sw_extra+=(--profile-tag-base "${sw_base}")
    if ! slice_done "${out}/sweep/client-1.out" "${out}/sweep/server-1.log"; then
        ensure_perf
        BENCH_SERVER_CMD="${sw_serve}" \
            bash "${runsh}" measure "${id}" -- bash benches/adr1-judge.sh sweep-drive --install-oha ${sw_extra[@]+"${sw_extra[@]}"}
        cp "${base}/${id}/client.out" "${out}/sweep/client-1.out"
        cp "${base}/${id}/server.log" "${out}/sweep/server-1.log"
        slice_done "${out}/sweep/client-1.out" "${out}/sweep/server-1.log" || die_usage "スイープのログが完了していない"
    fi
    # 回収済み（--resume）・今回測ったもののどちらも、再起動・採取・タグの始まりが今回の要求と同じでなければ止める（別の設定の値を返さない）
    python3 -I "${PY}" sweep-check --client-out "${out}/sweep/client-1.out" --restart "${sw_restart:-off}" --profile "${sw_prof:-off}" \
        --tag-base "$((10#${sw_base:-0}))" || die_usage "run: スイープの設定が一致しない（新しい --out-dir で測り直す）"
    if [ "${sweep_only}" = 1 ]; then
        run_sweep_only "${runsh}" "${id}" "${out}" "${base}" "${sw_prof}"
        return 0
    fi
    # セッションの回収ファイル名はセル名（--resume で --cells の順序・対象を変えても別セルと取り違えない）
    local cmd_serve_args="--max-seconds 3000" drive_extra=()
    if [ -n "${prof}" ]; then
        cmd_serve_args="--max-seconds $((3000 + 20 * SESSIONS * 3)) --profile"
        drive_extra=(--profile "${prof}")
        mkdir -p "${out}/profile"
    fi
    [ "${arena_set}" = 0 ] || cmd_serve_args+=" --malloc-arena-max ${arena}"
    for c in ${cells}; do
        if cell_done "${c}"; then
            arena_check "${out}/sessions/server-${c}.log" "${c}"
            continue
        fi
        ensure_perf
        BENCH_SERVER_CMD="bash benches/adr1-judge.sh serve ${cmd_serve_args}" \
            bash "${runsh}" measure "${id}" -- bash benches/adr1-judge.sh drive --cells "${c}" --sessions "${SESSIONS}" ${drive_extra[@]+"${drive_extra[@]}"}
        cp "${base}/${id}/client.out" "${out}/sessions/client-${c}.out"
        cp "${base}/${id}/server.log" "${out}/sessions/server-${c}.log"
        slice_done "${out}/sessions/client-${c}.out" "${out}/sessions/server-${c}.log" || die_usage "セル ${c} のログが完了していない"
        arena_check "${out}/sessions/server-${c}.log" "${c}"
        [ -z "${prof}" ] || collect_profile "${runsh}" "${id}" "${out}" "${c}"
    done
    if [ -n "${prof}" ]; then
        local sum_args=() f
        for f in "${out}"/sessions/server-*.log; do sum_args+=(--server-log "${f}"); done
        for f in "${out}"/sessions/client-*.out; do sum_args+=(--client-out "${f}"); done
        bash "${BASELINE}" profile-summary --out "${out}/profile/summary.json" "${sum_args[@]}" >/dev/null || echo "警告: profile-summary に失敗した（判定は続ける）" >&2
    fi
    cp "${base}/${id}/"env-manifest-*.json "${out}/" 2>/dev/null || true
    cmd_judge --sweep-dir "${out}/sweep" --run-dir "${out}/sessions" --build-info "${ref}" --out "${out}/adr1-judge.json" --cells "${cells}"
}

case "${1:-}" in
    prepare) shift; cmd_prepare "$@" ;;
    verify-build) shift; cmd_verify_build "$@" ;;
    perf-setup) shift; cmd_perf_setup "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive) shift; cmd_drive "$@" ;;
    sweep-drive) shift; cmd_sweep_drive "$@" ;;
    run) shift; cmd_run "$@" ;;
    judge) shift; cmd_judge "$@" ;;
    preflight | render) python3 -I "${PY}" "$@" ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは prepare / verify-build / perf-setup / serve / drive / sweep-drive / run / judge / preflight / render" ;;
esac

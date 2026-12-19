#!/usr/bin/env bash
# regress-dedicated.sh: 層 3（専有機 2 台での退行判定）を手元から手動で実行し、結果を履歴に残す。
# 手動専用。定期実行・GitHub Actions には配線しない（.claude/rules/ci.md）。設計は
# docs/design/bench-regression-detection.md 12 章、手順・費用は benches/infra/README.md。
#
# 使い方:
#   run [--dry-run] [--base-sha SHA] [--prev-sha SHA] [--phase-base] [--alarm]
#       VM を作って A（base）・A2（A のコピー）・B（cur）・C（prev、任意）を測り、判定して履歴へ保存する
#   judge --run-dir D --base-sha SHA --cur-sha SHA [--prev-sha SHA] [--phase-base] [--cells w:c,..]
#       assemble 済みの run-dir だけで判定する（GCP に触れない）
#   changepoint [--alarm]   履歴だけから緩やかな退行（変化点）を検知する（GCP に触れない）。run の後段でも同じ処理を呼ぶ
#   history          履歴の要約（基準 commit・直前・連続 BLOCKED 数）を JSON で表示する
#   mark-phase-base <履歴エントリ名>   PASS の履歴エントリを Phase 基準に指定する
# 必須環境変数（run）: BENCH_GCP_PROJECT / BENCH_GCP_ZONE。任意: BENCH_GIT_REF（cur、既定 HEAD。push 済みの 40 桁 SHA）、
#   REGRESS_RAW_DIR（未加工の回収先。リポジトリ外。既定 ~/.local/share/fandhe-regress-dedicated）、
#   REGRESS_PAIRS（系統あたりのセッション数、既定 24）、REGRESS_POINTS（既定 "1x256"。2x256 は実機で未飽和になった、設計 12.2）、REGRESS_DURATION / REGRESS_WARMUP、
#   REGRESS_BLOCKED_ALARM_N（連続 BLOCKED を警報にする回数、既定 3）、REGRESS_MAIN_REF（main の祖先判定の基準、既定 origin/main）。
#   テスト用の差し替え: REGRESS_{RUN_SH,ALARM_SH,AA_SH,GCLOUD,HISTORY_DIR,CHANGEPOINT_PY}
# 終了コード: 0 PASS / 1 FAIL / 2 BLOCKED・入力・前提エラー・履歴の保存失敗 / 3 INCONCLUSIVE（1 は退行の FAIL にだけ使う）
# 専有機が使えない・ビルド失敗などは計測せず BLOCKED を履歴に残す（PASS にしない）。VM の後始末は run.sh に任せる。
# 内部（VM 上で run.sh から呼ばれる）: vm-server / vm-drive
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
JUDGE="${BENCH_DIR}/lib/regression_judge.py"
AA="${REGRESS_AA_SH:-${BENCH_DIR}/aa-mde.sh}"
RUN_SH="${REGRESS_RUN_SH:-${BENCH_DIR}/infra/run.sh}"
ALARM="${REGRESS_ALARM_SH:-${REPO_ROOT}/scripts/bench-alarm-issue.sh}"
HIST="${REGRESS_HISTORY_DIR:-${BENCH_DIR}/reports/data/regress-dedicated}"
CPY="${REGRESS_CHANGEPOINT_PY:-${BENCH_DIR}/lib/changepoint.py}"
BLOCKED_N="${REGRESS_BLOCKED_ALARM_N:-3}"
INDICATOR="M1 small keep-alive c256"
# shellcheck source=infra/lib/safety.sh
source "${BENCH_DIR}/infra/lib/safety.sh"

log() { printf '[regress-dedicated] %s\n' "$*" >&2; }
die() {
    local code="$1"
    shift
    printf '[regress-dedicated] エラー: %s\n' "$*" >&2
    exit "$code"
}
judge_py() { python3 -I "${JUDGE}" "$@"; }
is_sha() { [[ "${1:-}" =~ ^[0-9a-f]{40}$ ]]; }
need_uint() { [[ "$2" =~ ^[1-9][0-9]{0,5}$ ]] || die 2 "$1 は正の整数にしてください（${2}）"; }

# ---- VM 上で動く部分 ----

# サーバ側が計測を始められないとき、クライアントの vm_drive が待ち続けないよう、失敗の印を専用ポート
# （計測の制御ポートとは別）で一定時間返す。印は固定の 2 種だけで、接続ごとに 1 行返して閉じる
FAIL_PORT=3301
fail_notify() { # <ip> <marker>
    python3 -I -c '
import socket, sys, time
ip, marker = sys.argv[1], sys.argv[2].encode() + b"\n"
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind((ip, int(sys.argv[3])))
s.listen(4)
end = time.time() + int(sys.argv[4])
while time.time() < end:
    s.settimeout(max(0.5, end - time.time()))
    try:
        c, _ = s.accept()
    except OSError:
        continue
    try:
        c.sendall(marker)
    finally:
        c.close()
' "$1" "$2" "${FAIL_PORT}" "${REGRESS_FAIL_NOTIFY_S:-900}" || true
}

vm_server() {
    local base="" cur="" prev="" seed="" arms="" pairs="" nonce=""
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --base) base="$2" ;; --cur) cur="$2" ;; --prev) prev="$2" ;; --seed) seed="$2" ;;
            --arms) arms="$2" ;; --pairs) pairs="$2" ;; --nonce) nonce="$2" ;;
            *) die 2 "vm-server: 不明な引数 $1" ;;
        esac
        shift 2
    done
    local out="${HOME}/regress-arms" rc=0 ip
    local -a extra=()
    [ -z "${prev}" ] || extra=(--prev "${prev}")
    bash "${AA}" build-arms-commits --out-dir "${out}" --base "${base}" --cur "${cur}" ${extra[@]+"${extra[@]}"} || rc=$?
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die 2 "自分の内部 IP を取得できない"
    case "${rc}" in
        0) ;;
        3) echo "REGRESS-IDENTICAL-BINARY"; fail_notify "${ip}" REGRESS-IDENTICAL-BINARY; exit 3 ;;
        *) echo "REGRESS-BUILD-FAILED"; fail_notify "${ip}" REGRESS-BUILD-FAILED; exit "${rc}" ;;
    esac
    ulimit -n 65536 2>/dev/null || true
    exec bash "${AA}" serve --bind "${ip}" --port 3300 --bin-dir "${out}/bin" --seed "${seed}" --arms "${arms}" \
        --pairs "${pairs}" --nonce "${nonce}" --max-seconds 14000
}

vm_drive() {
    local seed="" arms="" pairs="" nonce="" points="" duration="" warmup="" wait_s="" deadline=""
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --seed) seed="$2" ;; --arms) arms="$2" ;; --pairs) pairs="$2" ;; --nonce) nonce="$2" ;;
            --points) points="$2" ;; --duration) duration="$2" ;; --warmup) warmup="$2" ;;
            --wait-s) wait_s="$2" ;; --deadline-s) deadline="$2" ;;
            *) die 2 "vm-drive: 不明な引数 $1" ;;
        esac
        shift 2
    done
    local ip="${BENCH_SERVER_IP:-}"
    [ -n "${ip}" ] || die 2 "BENCH_SERVER_IP が未設定"
    # shellcheck disable=SC1091
    [ ! -f "${HOME}/.cargo/env" ] || source "${HOME}/.cargo/env"
    if [ "$(oha --version 2>/dev/null || true)" != "oha 1.15.0" ]; then
        cargo install --locked oha --version 1.15.0 >&2
    fi
    sudo sysctl -q net.ipv4.tcp_tw_reuse=1 "net.ipv4.ip_local_port_range=1024 65535" >&2 || true
    # serve は制御接続を 1 本しか受けないため、到達確認はせず AAR-META が出るまで drive を再試行する
    local tmp end rc mark
    tmp="$(mktemp)"
    end=$((SECONDS + wait_s))
    while :; do
        # shellcheck disable=SC2016 # $1・$2 は子の bash で展開する
        mark="$(timeout 5 bash -c 'exec 3<>/dev/tcp/$1/$2; IFS= read -r -t 3 l <&3; echo "$l"' _ "${ip}" "${FAIL_PORT}" 2>/dev/null || true)"
        case "${mark}" in
            REGRESS-IDENTICAL-BINARY) rm -f "${tmp}"; echo "${mark}"; exit 3 ;;
            REGRESS-BUILD-FAILED) rm -f "${tmp}"; echo "${mark}"; exit 1 ;;
        esac
        rc=0
        bash "${AA}" drive --server "${ip}" --port 3300 --seed "${seed}" --arms "${arms}" --pairs "${pairs}" --nonce "${nonce}" \
            --points "${points}" --duration "${duration}" --warmup "${warmup}" --deadline-s "${deadline}" \
            --quiesce-wait 600 >"${tmp}" || rc=$?
        if grep -q '^AAR-META ' "${tmp}"; then
            cat "${tmp}"
            rm -f "${tmp}"
            exit "${rc}"
        fi
        if [ "${SECONDS}" -ge "${end}" ]; then
            rm -f "${tmp}"
            die 2 "サーバへ接続できないまま待機上限に達した"
        fi
        sleep 45
    done
}

# ---- 手元で動く部分 ----

# 履歴へ置く。許可リストの形式だけを、秘密情報の検査を通ってから置く（通らなければ置かずに失敗する）
publish_history() { # <verdict.json> <cur-sha> <run-dir|""> <env-manifest|""> <job-config.json>
    local verdict="$1" cur="$2" rd="$3" env="$4" job="$5" stamp dest stage pat grc=0
    # 名前は同じ日の複数回でも時刻順に並ぶよう秒まで入れる（履歴は名前順で読む）
    stamp="$(date -u +%Y%m%d-%H%M%S)-${cur:0:12}"
    dest="${HIST}/${stamp}"
    [ ! -e "${dest}" ] || dest="${dest}-$$"
    stage="$(mktemp -d)"
    jq --arg t "$(date -u +%Y-%m-%dT%H:%M:%SZ)" '.created_utc = $t' "${verdict}" >"${stage}/verdict.json" || { rm -rf "${stage}"; die 2 "verdict に時刻を足せない"; }
    cp "${job}" "${stage}/job-config.json"
    [ -z "${rd}" ] || { cp "${rd}/sessions.jsonl" "${stage}/sessions.jsonl"; cp "${rd}/meta.json" "${stage}/meta.json"; }
    [ -z "${env}" ] || cp "${env}" "${stage}/env-manifest.json"
    pat="/home/|/Users/|fandhe-bench-r[0-9]{8}|r[0-9]{8}-[0-9]{6}-[0-9a-f]{4}|${BENCH_GCP_PROJECT:-__none__}|(^|[^0-9.])10\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.[0-9]{1,3}\.[0-9]{1,3}|@[A-Za-z0-9.-]+\.[a-z]{2,}"
    grep -rEq -- "${pat}" "${stage}" >/dev/null 2>&1 || grc=$?
    if [ "${grc}" -ne 1 ]; then
        rm -rf "${stage}"
        die 2 "履歴に識別子らしき文字列が含まれる、または検査が実行できないため置かない（grep rc=${grc}）"
    fi
    mkdir -p "${HIST}"
    cp -R "${stage}" "${dest}"
    rm -rf "${stage}"
    HIST_ENTRY="$(basename "${dest}")"
    log "履歴を置いた: ${dest}（コミットは手動）"
}

# 警報。FAIL・INCONCLUSIVE は常に、BLOCKED は連続 BLOCKED_N 回以上で、PASS は BLOCKED の回復コメント。
# 判定とは独立に、累積予算の超過（budget.exceeded）は PASS でも [層3/BUDGET] で起票する（ADR-1 の退行予算、自動停止はしない）。
# 本文は bench-alarm-issue.sh が verdict.json の検証済みの値だけから組み立てる（自由文は渡さない）
raise_alarm() { # <verdict> <apply: 0|1> <verdict.json> [<今回より前の連続 BLOCKED 数>]
    local v="$1" apply="$2" vf="$3" was_blocked="${4:-0}" streak ap=() ent=()
    [ "${apply}" = 0 ] || ap=(--apply)
    [ -z "${HIST_ENTRY:-}" ] || ent=(--entry "${HIST_ENTRY}")
    local -a common=(--layer 3 --indicator "${INDICATOR}")
    case "${v}" in
        FAIL | INCONCLUSIVE) bash "${ALARM}" "${common[@]}" --verdict "${v}" --verdict-file "${vf}" ${ent[@]+"${ent[@]}"} ${ap[@]+"${ap[@]}"} || log "警報の起票に失敗（判定は変えない）" ;;
        BLOCKED)
            streak="$(judge_py history --dir "${HIST}" | jq -r .consecutive_blocked)"
            if [ "${streak}" -ge "${BLOCKED_N}" ]; then
                bash "${ALARM}" "${common[@]}" --verdict BLOCKED --verdict-file "${vf}" ${ent[@]+"${ent[@]}"} ${ap[@]+"${ap[@]}"} || log "警報の起票に失敗（判定は変えない）"
            else
                log "連続 BLOCKED ${streak} 回（${BLOCKED_N} 回で警報）"
            fi
            ;;
        PASS)
            # 直前の判定が BLOCKED だったときだけ回復を知らせる（open の issue は人が閉じるまで残るため、毎回は付けない）
            if [ "${was_blocked}" -ge 1 ]; then
                bash "${ALARM}" "${common[@]}" --verdict BLOCKED --recover ${ap[@]+"${ap[@]}"} || log "回復コメントに失敗"
            fi
            ;;
    esac
    if [ "$(jq -r '.budget.exceeded // false' "${vf}")" = true ]; then
        bash "${ALARM}" "${common[@]}" --verdict BUDGET --verdict-file "${vf}" ${ent[@]+"${ent[@]}"} ${ap[@]+"${ap[@]}"} || log "予算超過の起票に失敗（判定は変えない）"
    fi
}

# 履歴から変化点を検知し、あれば [層3/CHANGEPOINT] を警報する。層 3 の合否とは独立（判定は変えない）。
# 履歴の cur のうち main の祖先だけを系列に使う。祖先判定が git の失敗で出せなければ全件を含めず中止する。
# 戻り値: 検知器の終了コード（0 PASS / 1 変化点あり / 2 BLOCKED・入力不正）
changepoint_check() { # <apply: 0|1>
    local apply="$1" ref="${REGRESS_MAIN_REF:-origin/main}" d s r rc=0 ap=()
    [ "${apply}" = 0 ] || ap=(--apply)
    git -C "${REPO_ROOT}" rev-parse --verify -q "${ref}^{commit}" >/dev/null || die 2 "${ref} を解決できず、main の祖先を判定できない"
    d="$(mktemp -d)" || die 2 "一時ディレクトリを作れない"
    : >"${d}/allowed"
    for s in $(jq -r '.commits.cur // empty' "${HIST}"/*/verdict.json 2>/dev/null | sort -u); do
        is_sha "${s}" || continue
        git -C "${REPO_ROOT}" cat-file -e "${s}^{commit}" 2>/dev/null || continue # 手元に無い commit は main 外として除く
        r=0
        git -C "${REPO_ROOT}" merge-base --is-ancestor "${s}" "${ref}" || r=$?
        case "${r}" in
            0) echo "${s}" >>"${d}/allowed" ;;
            1) ;;
            *) rm -rf "${d}"; die 2 "main の祖先判定に失敗した（git rc=${r}）" ;;
        esac
    done
    python3 -I "${CPY}" detect --dir "${HIST}" --allowed-commits "${d}/allowed" --out "${d}/changepoint.json" || rc=$?
    case "${rc}" in
        1)
            bash "${ALARM}" --layer 3 --indicator "${INDICATOR}" --verdict CHANGEPOINT --changepoint-file "${d}/changepoint.json" ${ap[@]+"${ap[@]}"} || log "変化点の起票に失敗（判定は変えない）"
            ;;
        0) log "変化点なし" ;;
        2) log "変化点検知は BLOCKED か入力不正（合否は出さない）" ;;
        *) log "変化点の検知器が想定外の終了コード ${rc} で失敗した" ;;
    esac
    rm -rf "${d}"
    return "${rc}"
}

cmd_changepoint() {
    local alarm=0
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --alarm) alarm=1; shift ;;
            *) die 2 "changepoint: 不明な引数 $1" ;;
        esac
    done
    changepoint_check "${alarm}"
}

cmd_history() { judge_py history --dir "${HIST}"; }

cmd_mark() {
    local name="${1:-}" f
    [[ "${name}" =~ ^[0-9]{8}-[0-9]{6}-[0-9a-f]{12}(-[0-9]+)?$ ]] || die 2 "履歴エントリ名が不正"
    f="${HIST}/${name}/verdict.json"
    [ -f "${f}" ] && [ ! -L "${f}" ] || die 2 "${f} が無い"
    [ "$(jq -r .verdict "${f}")" = PASS ] || die 2 "PASS のエントリだけを Phase 基準にできる"
    jq '.phase_base = true' "${f}" >"${f}.tmp"
    judge_py validate-verdict --input "${f}.tmp" || { rm -f "${f}.tmp"; die 2 "検証に失敗"; }
    mv "${f}.tmp" "${f}"
    log "${name} を Phase 基準にした"
}

cmd_judge() {
    local rd="" base="" cur="" prev="" cells="" phase=0 out
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --phase-base) phase=1; shift; continue ;;
            --run-dir) rd="$2" ;; --base-sha) base="$2" ;; --cur-sha) cur="$2" ;; --prev-sha) prev="$2" ;; --cells) cells="$2" ;;
            *) die 2 "judge: 不明な引数 $1" ;;
        esac
        shift 2
    done
    if [ -z "${rd}" ] || ! is_sha "${base}" || ! is_sha "${cur}"; then die 2 "--run-dir・--base-sha・--cur-sha（40 桁）が必要"; fi
    out="$(mktemp)"
    local rc=0
    local -a ex=()
    [ "${phase}" = 0 ] || ex+=(--phase-base)
    [ -z "${prev}" ] || ex+=(--prev-sha "${prev}")
    [ -z "${cells}" ] || ex+=(--cells "${cells}")
    judge_py judge --run-dir "${rd}" --out "${out}" --base-sha "${base}" --cur-sha "${cur}" ${ex[@]+"${ex[@]}"} || rc=$?
    cat "${out}"
    rm -f "${out}"
    return "${rc}"
}

cmd_run() {
    # run.sh も古い bash を拒否する。何も測らない起動を BLOCKED として履歴に残さないよう、履歴を読む前に止める
    bi_require_bash regress-dedicated
    local dry=0 base="" prev="" phase=0 alarm=0
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --dry-run) dry=1; shift ;; --phase-base) phase=1; shift ;; --alarm) alarm=1; shift ;;
            --base-sha) base="${2:-}"; shift 2 ;; --prev-sha) prev="${2:-}"; shift 2 ;;
            *) die 2 "run: 不明な引数 $1" ;;
        esac
    done
    local cur="${BENCH_GIT_REF:-$(git -C "${REPO_ROOT}" rev-parse HEAD)}"
    is_sha "${cur}" || die 2 "BENCH_GIT_REF は 40 桁の SHA にしてください"
    local pairs="${REGRESS_PAIRS:-24}" points="${REGRESS_POINTS:-1x256}" dur="${REGRESS_DURATION:-10}" warm="${REGRESS_WARMUP:-2}"
    need_uint REGRESS_PAIRS "${pairs}"
    need_uint REGRESS_DURATION "${dur}"
    [[ "${warm}" =~ ^[0-9]{1,2}$ ]] || die 2 "REGRESS_WARMUP が不正"
    [[ "${points}" =~ ^[0-9]{1,2}x[0-9]{1,5}( [0-9]{1,2}x[0-9]{1,5})*$ ]] || die 2 "REGRESS_POINTS が不正"
    [ "${pairs}" -ge 22 ] || die 2 "REGRESS_PAIRS は 22 以上（除外を見込んでも系統あたり 20 件を確保するため）"

    # 履歴から基準・直前を選ぶ
    local hs hbase hprev
    hs="$(judge_py history --dir "${HIST}")" || die 2 "履歴を読めない（壊れた履歴は握りつぶさない）"
    hbase="$(jq -r '.base_sha // empty' <<<"${hs}")"
    hprev="$(jq -r '.prev_sha // empty' <<<"${hs}")"
    [ -n "${base}" ] || base="${hbase}"
    [ -n "${prev}" ] || prev="${hprev}"
    local -a arms_l=(A A2 B)
    [ -z "${prev}" ] || [ "${prev}" = "${base}" ] || [ "${prev}" = "${cur}" ] || arms_l+=(C)
    [ "${prev}" != "${cur}" ] || prev=""
    local arms
    arms="$(IFS=,; echo "${arms_l[*]}")"
    local est=$((pairs * ${#arms_l[@]} * $(wc -w <<<"${points}") * (dur + warm + 10) + 2400))
    local seed nonce run_id
    seed="r$(date -u +%Y%m%d)"
    nonce="$(LC_ALL=C od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"
    run_id="r$(date +%Y%m%d-%H%M%S)-$(LC_ALL=C od -An -N2 -tx1 /dev/urandom | tr -d ' \n')"

    if [ "${dry}" = 1 ]; then
        log "dry-run: gcloud は呼びません"
        log "cur=${cur} base=${base:-<履歴なし>} prev=${prev:-<なし>} 系統=${arms} 系統あたり=${pairs} 点=${points}"
        log "見積もり時間 約 ${est} 秒（VM 上限 4h = 14400 秒）。run.sh run -- vm-drive、サーバは vm-server"
        return 0
    fi

    local tmpd job vfile
    tmpd="$(mktemp -d)"
    trap 'rm -rf "${tmpd}"' EXIT
    job="${tmpd}/job-config.json"
    vfile="${tmpd}/verdict.json"
    jq -n --arg arms "${arms}" --argjson pairs "${pairs}" --arg points "${points}" --argjson d "${dur}" --argjson w "${warm}" \
        '{schema:"regress-dedicated-job/v1", layer:3, arms:$arms, sessions_per_arm:$pairs, points:$points, duration_s:$d, warmup_s:$w}' >"${job}"

    # BLOCKED を履歴へ残して返す（PASS に丸めない）
    blocked() { # <reason> <detail>
        judge_py blocked --reason "$1" --detail "$2" ${base:+--base-sha "${base}"} --cur-sha "${cur}" ${prev:+--prev-sha "${prev}"} --out "${vfile}" || true
        publish_history "${vfile}" "${cur}" "" "" "${job}"
        raise_alarm BLOCKED "${alarm}" "${vfile}"
        log "BLOCKED（${1}）: $2"
        exit 2
    }

    [ -n "${base}" ] || blocked insufficient_history "基準 commit が履歴に無い。--base-sha で明示し、PASS 後に --phase-base を付けて基準を作る"
    is_sha "${base}" || die 2 "--base-sha は 40 桁の SHA"
    [ -z "${prev}" ] || is_sha "${prev}" || die 2 "--prev-sha は 40 桁の SHA"
    [ "${est}" -le 13500 ] || die 2 "見積もり ${est} 秒が VM の上限寿命（4h）に収まらない。REGRESS_PAIRS・REGRESS_POINTS を減らす"
    [ "${base}" != "${cur}" ] || die 2 "base と cur が同じ commit"
    local s
    for s in "${base}" "${cur}" ${prev:+"${prev}"}; do
        [ "${REGRESS_TEST_SKIP_PUSH_CHECK:-0}" = 1 ] || [ -n "$(git -C "${REPO_ROOT}" branch -r --contains "${s}" 2>/dev/null)" ] || die 2 "commit ${s} は origin に push されていない。VM は GitHub から取得する"
    done

    local gcl="${REGRESS_GCLOUD:-gcloud}"
    command -v "${gcl}" >/dev/null 2>&1 || blocked unavailable "gcloud が無い"
    [ -n "${BENCH_GCP_PROJECT:-}" ] && [ -n "${BENCH_GCP_ZONE:-}" ] || blocked unavailable "BENCH_GCP_PROJECT / BENCH_GCP_ZONE が未設定"
    [ -n "$("${gcl}" auth list --filter=status:ACTIVE --format='value(account)' 2>/dev/null)" ] || blocked unavailable "gcloud の認証が無効"

    local raw_base="${REGRESS_RAW_DIR:-${HOME}/.local/share/fandhe-regress-dedicated}" raw_real repo_real
    [[ "${raw_base}" == /* && "${raw_base}" != *..* ]] || die 2 "REGRESS_RAW_DIR は .. を含まない絶対パス"
    repo_real="$(cd "${REPO_ROOT}" && pwd -P)"
    case "${raw_base}" in "${repo_real}" | "${repo_real}"/*) die 2 "REGRESS_RAW_DIR はリポジトリの外にしてください" ;; esac
    mkdir -p "${raw_base}"
    raw_real="$(cd "${raw_base}" && pwd -P)"
    repo_real="$(cd "${REPO_ROOT}" && pwd -P)"
    case "${raw_real}" in "${repo_real}" | "${repo_real}"/*) die 2 "REGRESS_RAW_DIR はリポジトリの外にしてください" ;; esac

    export BENCH_RUN_ID="${run_id}" BENCH_INFRA_OUT_BASE="${raw_real}" BENCH_GIT_REF="${cur}"
    export BENCH_GCP_MAX_RUN_DURATION="${BENCH_GCP_MAX_RUN_DURATION:-4h}"
    local server_cmd
    server_cmd="bash benches/regress-dedicated.sh vm-server --base ${base} --cur ${cur} ${prev:+--prev ${prev} }--seed ${seed} --arms ${arms} --pairs ${pairs} --nonce ${nonce}"
    export BENCH_SERVER_CMD="${server_cmd}"
    log "計測を開始する（run-id=${run_id}、見積もり約 ${est} 秒）"
    local rc=0
    # 検査した bash で起動する（PATH の先頭が古い bash でも run.sh に拒否されない）
    "${BASH}" "${RUN_SH}" run -- bash benches/regress-dedicated.sh vm-drive --seed "${seed}" --arms "${arms}" --pairs "${pairs}" \
        --nonce "${nonce}" --points "${points}" --duration "${dur}" --warmup "${warm}" --wait-s 3600 --deadline-s $((est + 1200)) || rc=$?
    local out="${raw_real}/${run_id}"
    if [ "${rc}" -ne 0 ]; then
        if [ -f "${out}/server.log" ] && grep -q '^REGRESS-IDENTICAL-BINARY' "${out}/server.log"; then
            judge_py blocked --reason unavailable --cur-sha "${cur}" --base-sha "${base}" --out "${vfile}" >/dev/null || true
            jq '.verdict="INCONCLUSIVE" | .exit_code=3 | .reason="identical_binary" | .detail="cur が base と同一バイナリ"' "${vfile}" >"${vfile}.n" && mv "${vfile}.n" "${vfile}"
            judge_py validate-verdict --input "${vfile}" || die 2 "verdict の検証に失敗"
            publish_history "${vfile}" "${cur}" "" "" "${job}"
            log "cur が base と同一バイナリのため計測しなかった（履歴には残す。異常ではないので警報は出さない）"
            exit 3
        fi
        if [ -f "${out}/server.log" ] && grep -q '^REGRESS-BUILD-FAILED' "${out}/server.log"; then
            blocked build_failed "VM 上のビルドに失敗した"
        fi
        blocked unavailable "run.sh が失敗した（rc=${rc}）。VM の後始末結果は run.sh の出力を確認する"
    fi

    local rd="${out}/run"
    bash "${AA}" assemble --client-out "${out}/client.out" --server-log "${out}/server.log" --run-dir "${rd}" || blocked unavailable "回収物の組み立てに失敗した（assemble）"
    local env="${out}/env-manifest-server.json" benv=""
    [ -f "${env}" ] || env=""
    local phase_dir
    phase_dir="$(jq -r '.phase_base_entry // empty' <<<"${hs}")"
    [ -z "${phase_dir}" ] || [ ! -f "${HIST}/${phase_dir}/env-manifest.json" ] || benv="${HIST}/${phase_dir}/env-manifest.json"
    # 基準にマニフェストがあるのに今回のものが無ければ、比べられないので env_drift にする（一致扱いにしない）
    [ -z "${benv}" ] || [ -n "${env}" ] || blocked env_drift "今回の環境マニフェストを回収できず、Phase 基準と比べられない"
    local jrc=0 phase_flag=""
    [ "${phase}" = 0 ] || phase_flag=1
    judge_py judge --run-dir "${rd}" --out "${vfile}" --base-sha "${base}" --cur-sha "${cur}" --seed "${seed}" \
        ${prev:+--prev-sha "${prev}"} ${benv:+--env-manifest "${env}" --base-env-manifest "${benv}"} \
        ${phase_flag:+--phase-base} || jrc=$?
    [ -s "${vfile}" ] || die 2 "判定器が verdict を出さなかった（rc=${jrc}）"
    publish_history "${vfile}" "${cur}" "${rd}" "${env}" "${job}"
    local verdict
    verdict="$(jq -r .verdict "${vfile}")"
    raise_alarm "${verdict}" "${alarm}" "${vfile}" "$(jq -r '.consecutive_blocked // 0' <<<"${hs}")"
    log "判定: ${verdict}"
    # 変化点は判定とは独立の記録と起票。失敗しても run の終了コードは変えない（ログは必ず出す）
    ( changepoint_check "${alarm}" ) || true  # 終了コードごとの記録は changepoint_check 内で済み、run の判定は変えない
    exit "${jrc}"
}

main() {
    local sub="${1:-}"
    [ -n "${sub}" ] || { sed -n '2,26p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2; exit 2; }
    shift
    case "${sub}" in
        run) cmd_run "$@" ;;
        judge) cmd_judge "$@" ;;
        changepoint) cmd_changepoint "$@" ;;
        history) cmd_history ;;
        mark-phase-base) cmd_mark "$@" ;;
        vm-server) vm_server "$@" ;;
        vm-drive) vm_drive "$@" ;;
        -h | --help) sed -n '2,26p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2 ;;
        *) die 2 "不明なサブコマンド ${sub}" ;;
    esac
}
main "$@"

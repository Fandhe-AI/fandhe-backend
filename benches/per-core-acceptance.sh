#!/usr/bin/env bash
# per-core-acceptance.sh: unstable-per-core の受入計測のうち専有機が要るもの（イシュー #1128）。手動専用（CI には配線しない）。
# 対応表・判定基準・手順: docs/acceptance/per-core-l3.md。サーバは crates/core/examples/per_core_accept.rs。
# - build:    example と skew-client をビルドする
# - mixed:    AC-L3-2 長寿命 HTTP 接続と WebSocket 接続を抱えたまま短い要求を流し、偏り指標の最大値と p99 を出す
# - skew:     AC-L3-2 skew-client の skew と spread を同条件で比べる
# - cpu-limit: AC-L3-3 cpuset / CPU quota の下の N と根拠ログの照合、スロットリング時の p99.9（A/A 基準）
# - block:    AC-L3-4 定常負荷の下で /block と /panic を注入し、影響が 1/N 以内か確かめる
# - sigterm / rolling: AC-L3-5 負荷中の SIGTERM（rolling は旧停止直後に同じアドレスで新を起動）で default と per-core を比べる
# - rollback: AC-L3-7 per-core 起動 → 停止 → 同じバイナリを default で起動して /health を確かめる
# 前提: Linux・PER_CORE_DEDICATED=1（専有機であることの明示）・oha / jq / curl / taskset（cpu-limit は systemd-run）。欠けたら計測せず BLOCKED。
# 環境変数: PER_CORE_PORT（既定 3005）・PER_CORE_SECS（既定 20）・PER_CORE_CONNS（既定 64）・PER_CORE_WS_CONNS（mixed の WebSocket 保持本数、既定 16）・
#   PER_CORE_IMBALANCE_MAX（mixed の合否上限。未指定なら合否を出さず INCONCLUSIVE）・
#   PER_CORE_BIN（起動する per_core_accept のパス。TARGET_BIN は読まない）
# 出力: 結果の JSON 1 行を標準出力、要約を標準エラー。
# 終了コード: 0 PASS / 1 FAIL / 2 BLOCKED・前提・使い方の誤り / 3 INCONCLUSIVE
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
# shellcheck source=lib/common.sh
source "${BENCH_DIR}/lib/common.sh"

PORT="${PER_CORE_PORT:-3005}"
SECS="${PER_CORE_SECS:-20}"
CONNS="${PER_CORE_CONNS:-64}"
WS_CONNS="${PER_CORE_WS_CONNS:-16}"
# common.sh が TARGET_BIN を axum-ref に確定させるため、ここで `${TARGET_BIN:-...}` と書くと既定値が効かない。
# 起動対象は専用の PER_CORE_BIN だけで決め、外の TARGET_BIN は見ない（誤って axum-ref を計測しない）。
TARGET_BIN="${PER_CORE_BIN:-${BENCH_TARGET_DIR}/release/examples/per_core_accept}"
# skew-client は空の [workspace] を持つ standalone クレートで、成果物は自身の target 配下に出る。
# CARGO_TARGET_DIR の影響を避けるため、ビルドは --target-dir で出力先をここへ固定する。
SKEW_TARGET="${REPO_ROOT}/benches/spikes/skew-client/target"
SKEW_BIN="${SKEW_TARGET}/release/skew-client"
TARGET_HOST="127.0.0.1"
TARGET_PORT="${PORT}"
TARGET_URL="http://${TARGET_HOST}:${TARGET_PORT}"
WORK=""

log() { printf '[per-core-acceptance] %s\n' "$*" >&2; }
die() {
    local code="$1"
    shift
    printf '[per-core-acceptance] エラー: %s\n' "$*" >&2
    exit "$code"
}
cleanup() {
    # バックグラウンドの oha 等も止める（途中終了時の残留防止）。
    local j
    for j in $(jobs -p); do kill "${j}" 2>/dev/null || true; done
    stop_server
    if [ -n "${WORK}" ] && [ -d "${WORK}" ]; then
        rm -f "${WORK:?}"/* 2>/dev/null || true
        rmdir "${WORK}" 2>/dev/null || true
    fi
}
trap cleanup EXIT

need_uint() { [[ "$2" =~ ^[1-9][0-9]{0,5}$ ]] || die 2 "$1 は正の整数にしてください（${2}）"; }
need_uint PER_CORE_PORT "${PORT}"
need_uint PER_CORE_SECS "${SECS}"
need_uint PER_CORE_CONNS "${CONNS}"
need_uint PER_CORE_WS_CONNS "${WS_CONNS}"
# 比の上限は正の整数か小数だけ受ける（非数値は awk で文字列比較になり PASS へ倒れる）。
if [ -n "${PER_CORE_IMBALANCE_MAX:-}" ]; then
    if ! [[ "${PER_CORE_IMBALANCE_MAX}" =~ ^([0-9]+\.?[0-9]*|\.[0-9]+)$ ]] ||
        ! LC_ALL=C awk -v m="${PER_CORE_IMBALANCE_MAX}" 'BEGIN{exit !(m+0>0)}'; then
        die 2 "PER_CORE_IMBALANCE_MAX は正の整数または小数にしてください（${PER_CORE_IMBALANCE_MAX}）"
    fi
fi

# 前提が欠けたら計測せず BLOCKED（PASS にしない）。
require_dedicated() {
    [ "$(uname -s)" = "Linux" ] || die 2 "BLOCKED: Linux 専用です"
    [ "${PER_CORE_DEDICATED:-}" = "1" ] || die 2 "BLOCKED: 専有機を示す PER_CORE_DEDICATED=1 がありません（共有環境の数値は採用しない）"
    local t
    for t in oha jq curl taskset "$@"; do
        command -v "${t}" >/dev/null 2>&1 || die 2 "BLOCKED: ${t} がありません"
    done
    [ -x "${TARGET_BIN}" ] || die 2 "BLOCKED: ${TARGET_BIN} がありません（先に build）"
}

mkwork() { WORK="$(mktemp -d)"; }

# サーバを起動する。第 1 引数は FANDHE_MODE、残りは起動コマンドの前置き（taskset 等）。
launch() {
    local mode="$1"
    shift
    FANDHE_MODE="${mode}" BIND_ADDR="${TARGET_HOST}:${PORT}" PER_CORE_STATS_INTERVAL_MS=500 \
        "$@" "${TARGET_BIN}" >"${WORK}/out.${mode}" 2>>"${WORK}/err.${mode}" &
    SERVER_PID="$!"
    wait_for_health 10000 >/dev/null || die 2 "BLOCKED: サーバが起動しない（${mode}。ポート使用中・systemd-run の user バス無し等）"
}

oha_json() { # 引数: 秒 接続数 パス
    oha -z "${1}s" -c "$2" --no-tui --output-format json "${TARGET_URL}$3" 2>/dev/null
}
max_ratio() { # 引数: 指標名 ファイル。最大値（無ければ空）
    grep -o "$1=[0-9.]*" "$2" 2>/dev/null | cut -d= -f2 | sort -g | tail -1 || true
}
# 結果 JSON を出して終了コードへ変換する。引数: verdict JSON
finish() {
    printf '%s\n' "$2"
    log "判定: $1"
    case "$1" in
        PASS) exit 0 ;; FAIL) exit 1 ;; INCONCLUSIVE) exit 3 ;; *) exit 2 ;;
    esac
}
require_skew() { [ -x "${SKEW_BIN}" ] || die 2 "BLOCKED: skew-client がありません（先に build）"; }

cmd_build() {
    # cargo の失敗（101 等）を契約外の終了コードで返さず BLOCKED に揃える。
    cargo build --release -p fandhe-backend-core --example per_core_accept \
        --features unstable-per-core,websocket --manifest-path "${REPO_ROOT}/Cargo.toml" ||
        die 2 "BLOCKED: per_core_accept のビルドに失敗"
    cargo build --release --manifest-path "${BENCH_DIR}/spikes/skew-client/Cargo.toml" --target-dir "${SKEW_TARGET}" ||
        die 2 "BLOCKED: skew-client のビルドに失敗"
}

cmd_mixed() {
    require_dedicated
    require_skew
    mkwork
    launch per-core
    "${SKEW_BIN}" --addr "${TARGET_HOST}:${PORT}" --conns "${CONNS}" --secs "${SECS}" --mode spread --rate 100 --ws "${WS_CONNS}" --ready-file "${WORK}/ready" >"${WORK}/held.json" &
    local held="$!" p99 conn busy json verdict=INCONCLUSIVE
    # skew-client が HTTP・WebSocket の長寿命接続を張り終えた通知（ready ファイル）を待ってから oha の計測窓を始める。
    for _ in $(seq 1 100); do
        [ -e "${WORK}/ready" ] && break
        kill -0 "${held}" 2>/dev/null || die 2 "BLOCKED: skew-client が接続確立前に終了した"
        sleep 0.2
    done
    [ -e "${WORK}/ready" ] || die 2 "BLOCKED: skew-client の接続確立通知がない"
    p99="$(oha_json "${SECS}" "${CONNS}" /hello | jq -er '.latencyPercentiles.p99 * 1000')" || die 2 "BLOCKED: oha の計測に失敗（mixed）"
    wait "${held}" || die 2 "BLOCKED: skew-client が失敗した（長寿命接続を維持できていない）"
    jq -e --argjson n "${CONNS}" --argjson w "${WS_CONNS}" \
        '.conns_used == $n and .errors == 0 and .ws_established == $w and .ws_alive == $w' "${WORK}/held.json" >/dev/null ||
        die 2 "BLOCKED: 必要な長寿命接続（HTTP ${CONNS} 本・WebSocket ${WS_CONNS} 本）が確立・維持されていない"
    conn="$(max_ratio connection_imbalance "${WORK}/err.per-core")"
    busy="$(max_ratio busy_imbalance "${WORK}/err.per-core")"
    json="$(jq -nc --argjson p "${p99}" --arg c "${conn}" --arg b "${busy}" \
        '{ac:"AC-L3-2",sub:"mixed",p99_ms:$p,max_connection_imbalance:$c,max_busy_imbalance:$b}')"
    if [ -n "${PER_CORE_IMBALANCE_MAX:-}" ] && [ -n "${conn}" ]; then
        verdict="$(LC_ALL=C awk -v v="${conn}" -v m="${PER_CORE_IMBALANCE_MAX}" 'BEGIN{print (v+0<=m+0)?"PASS":"FAIL"}')"
    fi
    finish "${verdict}" "${json}"
}

cmd_skew() {
    require_dedicated
    require_skew
    mkwork
    launch per-core
    local mode workers factor
    # 接続はワーカへほぼ均等に振られるので、w0 へ CONNS 本を確保するには約 N×CONNS 本の探索が要る。
    # 既定の 12 倍ではワーカ数 12 超の専有機で足りず BLOCKED になるため、起動ログのワーカ数の 3 倍（下限 12）にする。
    workers="$(logged_workers)"
    [[ "${workers}" =~ ^[1-9][0-9]{0,4}$ ]] || die 2 "BLOCKED: 起動ログからワーカ数を読めない（探索上限を決められない）"
    factor=$((workers * 3))
    [ "${factor}" -ge 12 ] || factor=12
    for mode in skew spread; do
        "${SKEW_BIN}" --max-tries-factor "${factor}" --addr "${TARGET_HOST}:${PORT}" --conns "${CONNS}" --secs "${SECS}" --mode "${mode}" --target w0 --path /hello >"${WORK}/${mode}.json" || die 2 "BLOCKED: skew-client の計測に失敗（${mode}）"
    done
    # 上限は未実測。比を出すだけで合否にしない。
    local out
    out="$(jq -nc --slurpfile s "${WORK}/skew.json" --slurpfile p "${WORK}/spread.json" \
        '{ac:"AC-L3-2",sub:"skew",p99_us_skew:$s[0].p99_us,p99_us_spread:$p[0].p99_us,ratio:($s[0].p99_us/$p[0].p99_us)}')" ||
        die 2 "BLOCKED: skew-client の出力を読めない"
    finish INCONCLUSIVE "${out}"
}

# 起動ログ（標準エラー）の 1 行からワーカ数を取り出す。
logged_workers() { grep -o 'ワーカ数 [0-9]*' "${WORK}/err.per-core" | head -1 | grep -o '[0-9]*$'; }

cmd_cpu_limit() {
    require_dedicated systemd-run
    mkwork
    local cpu="${PER_CORE_CPUSET:-0-1}" quota="${PER_CORE_QUOTA:-100%}" n expect verdict=PASS
    launch per-core taskset -c "${cpu}"
    n="$(logged_workers || true)"
    stop_server
    [ -n "${n}" ] || die 2 "BLOCKED: 起動ログからワーカ数を取れない"
    expect="$(taskset -c "${cpu}" nproc)" || die 2 "BLOCKED: taskset -c ${cpu} が使えない（PER_CORE_CPUSET を確かめる）"
    [ "${n}" = "${expect}" ] || verdict=FAIL
    local pc dflt
    launch per-core systemd-run --user --scope --quiet -p "CPUQuota=${quota}" taskset -c "${cpu}"
    # quota 適用後の起動ログ（2 回目の起動の行）で N と根拠を照合する。quota を無視して N を決める退行を検出する。
    local qn qline qq qp lo hi
    qline="$(grep 'ワーカ数 [0-9]*' "${WORK}/err.per-core" | tail -1 || true)"
    qn="$(printf '%s' "${qline}" | grep -o 'ワーカ数 [0-9]*' | grep -o '[0-9]*$' || true)"
    qq="$(printf '%s' "${qline}" | grep -o 'cgroup_cpu_quota=[0-9]*/[0-9]*' | head -1 | cut -d= -f2 | cut -d/ -f1 || true)"
    qp="$(printf '%s' "${qline}" | grep -o 'cgroup_cpu_quota=[0-9]*/[0-9]*' | head -1 | cut -d/ -f2 || true)"
    if [ -z "${qn}" ] || [ -z "${qq}" ] || [ -z "${qp}" ]; then
        stop_server
        die 2 "BLOCKED: quota 適用後の起動ログに cgroup_cpu_quota が無い（user の cgroup 委譲が無い等。N と quota を照合できない）"
    fi
    # 期待 N は quota/period の切り下げ（最小 1）から切り上げの範囲、かつ cpuset の数以下（丸め方は std 実装差を許す）。
    lo=$((qq / qp)); [ "${lo}" -ge 1 ] || lo=1
    hi=$(((qq + qp - 1) / qp)); [ "${hi}" -ge 1 ] || hi=1
    [ "${hi}" -le "${expect}" ] || hi="${expect}"
    [ "${lo}" -le "${hi}" ] || lo="${hi}"
    if [ "${qn}" -lt "${lo}" ] || [ "${qn}" -gt "${hi}" ]; then verdict=FAIL; fi
    pc="$(oha_json "${SECS}" "${CONNS}" /hello | jq -er '.latencyPercentiles["p99.9"] * 1000')" || die 2 "BLOCKED: oha の計測に失敗（cpu-limit）"
    stop_server
    launch default systemd-run --user --scope --quiet -p "CPUQuota=${quota}" taskset -c "${cpu}"
    dflt="$(oha_json "${SECS}" "${CONNS}" /hello | jq -er '.latencyPercentiles["p99.9"] * 1000')" || die 2 "BLOCKED: oha の計測に失敗（cpu-limit）"
    # 同条件の A/A（default vs default）の揺れを許容差にするまで、p99.9 は合格にしない。
    local out
    out="$(jq -nc --arg n "${n}" --arg e "${expect}" --arg qn "${qn}" --arg qq "${qq}/${qp}" --arg v "${verdict}" --argjson pc "${pc}" --argjson d "${dflt}" \
        '{ac:"AC-L3-3",sub:"cpu-limit",logged_workers:$n,expected_workers:$e,quota_logged_workers:$qn,quota_basis:$qq,count_check:$v,p999_ms_per_core:$pc,p999_ms_default:$d,note:"A/A 未取得のため p99.9 は合否に使わない"}')"
    if [ "${verdict}" = FAIL ]; then finish FAIL "${out}"; fi
    finish INCONCLUSIVE "${out}"
}

cmd_block() {
    require_dedicated
    mkwork
    PER_CORE_ALLOW_PANIC=1 PER_CORE_LOOP_LAG_MS=200 launch per-core
    local errs n load slow lag bound verdict=PASS slows="" kind slow_over=0 inj panics
    n="$(logged_workers || true)"
    [ -n "${n}" ] || die 2 "BLOCKED: 起動ログからワーカ数を取れない"
    # 閉ループ負荷では、塞がれたワーカ上の接続は塞ぎ 1 回につき遅い応答をちょうど 1 つ出す。
    # 全体の要求数ではなく「塞ぎの窓の遅い応答数」を接続数 / N 以下と比べると、影響が複数ワーカへ及べば超える。
    bound=$(((CONNS + n - 1) / n))
    local maxconn=0
    for kind in block block block panic; do
        oha_json 3 "${CONNS}" /hello >"${WORK}/load.json" &
        load="$!"
        sleep 1
        if [ "${kind}" = block ]; then
            # 注入が実際に 800ms 塞いだことを応答と実行時間で確かめる（届いていなければ遅延の検知を判定できない）。
            inj="$(curl -s -o /dev/null --max-time 5 -w '%{http_code} %{time_total}' "${TARGET_URL}/block?ms=800")" || inj=""
            LC_ALL=C awk -v r="${inj}" 'BEGIN{split(r,a," "); exit !(a[1]=="200" && a[2]+0>=0.7)}' ||
                die 2 "BLOCKED: /block の注入が成立しなかった（応答: ${inj:-なし}）"
        else
            # panic はハンドラ側の出力（既定の panic hook）が増えたことで実行を確かめる。
            panics="$(grep -c '計測用の意図的な panic' "${WORK}/err.per-core" || true)"
            curl -s -o /dev/null --max-time 5 "${TARGET_URL}/panic" || true
            [ "$(grep -c '計測用の意図的な panic' "${WORK}/err.per-core" || true)" -gt "${panics}" ] ||
                die 2 "BLOCKED: /panic の注入が成立しなかった（panic の出力が増えない）"
        fi
        wait "${load}" || die 2 "BLOCKED: oha が失敗した（block）"
        # 400ms を超えた応答数（ヒストグラムの階級の開始が 0.4 秒超のもの）。
        slow="$(jq -r '[.responseTimeHistogram // {} | to_entries[] | select((.key|tonumber) > 0.4) | .value] | add // 0' "${WORK}/load.json")" ||
            die 2 "BLOCKED: oha の JSON を読めない（block）"
        # 負荷中のリセット・タイムアウト（oha のエラー分布）も影響に数える。成功応答の遅延だけでは見えない。
        errs="$(jq -r '[.errorDistribution // {} | .[]] | add // 0' "${WORK}/load.json")" ||
            die 2 "BLOCKED: oha の JSON を読めない（block のエラー分布）"
        # 塞がれた 1 ワーカの接続は遅延または失敗のどちらかになる。合計が接続数 / N を超えたら他ワーカへ及んでいる。
        slow=$((slow + errs))
        slows="${slows}${slows:+,}${slow}"
        [ "${slow}" -le "${bound}" ] || slow_over=1
    done
    lag="$(grep -c 'イベントループ遅延' "${WORK}/err.per-core" || true)"
    # 上限は接続が均等に配られる前提。ワーカ単位の接続数の最大が bound を超えたら前提が崩れたとみなし、
    # 遅延件数の超過を FAIL にせず INCONCLUSIVE にする（+1 は注入用 curl の接続 1 本分）。
    maxconn="$(grep -o 'worker [0-9]*: connections=[0-9]*' "${WORK}/err.per-core" | grep -o '[0-9]*$' | sort -n | tail -1 || true)"
    if [ "${slow_over}" = 1 ]; then
        if [ -n "${maxconn}" ] && [ "${maxconn}" -gt $((bound + 1)) ]; then verdict=INCONCLUSIVE; else verdict=FAIL; fi
    fi
    [ "${lag}" -ge 1 ] || verdict=FAIL
    if [ "${verdict}" = PASS ] && [ -n "${maxconn}" ] && [ "${maxconn}" -gt $((bound + 1)) ]; then
        verdict=INCONCLUSIVE
    fi
    finish "${verdict}" "$(jq -nc --arg s "${slows}" --argjson b "${bound}" --arg n "${n}" --argjson l "${lag}" --arg m "${maxconn}" \
        '{ac:"AC-L3-4",sub:"block",slow_per_round:$s,bound:$b,workers:$n,lag_lines:$l,max_worker_connections:$m}')"
}

# 負荷中に旧サーバへ SIGTERM を送り、接続拒否を除く oha のエラー数（途中で断たれた要求）を SHUTDOWN_RESULT へ入れる。
# 親シェルで実行する（サブシェルだと途中終了時に EXIT trap が子を止められない）。引数: モード rolling(0/1)
SHUTDOWN_RESULT=""
shutdown_run() {
    local mode="$1" rolling="$2" errs ok load old
    # SECS が短いと SIGTERM までの待ちが 0〜1 秒になり、負荷が成立する前に止めてしまう。
    [ "${SECS}" -ge 3 ] || die 2 "BLOCKED: shutdown 計測は PER_CORE_SECS を 3 以上にする（負荷成立前に停止するため）"
    launch "${mode}"
    oha_json "${SECS}" "${CONNS}" /hello >"${WORK}/load.${mode}.json" &
    load="$!"
    sleep $((SECS / 3))
    old="${SERVER_PID}"
    # 停止前に旧プロセスへ負荷が成立していることを確かめる（成立していなければ新プロセスへの成功だけで PASS しうる）。
    # 旧プロセスが成功応答を返し、負荷が生きており、処理中の接続（旧側の ESTABLISHED）が接続数以上あること。
    kill -0 "${load}" 2>/dev/null || die 2 "BLOCKED: 停止前に oha が終了した（${mode}）"
    [ "$(curl -s -o /dev/null -w '%{http_code}' --max-time 3 "${TARGET_URL}/hello" || true)" = "200" ] ||
        die 2 "BLOCKED: 停止前の旧プロセスが成功応答を返さない（${mode}）"
    local inflight
    inflight="$(ss -Htn state established "( sport = :${PORT} )" 2>/dev/null | wc -l | tr -d ' ')"
    [[ "${inflight}" =~ ^[0-9]+$ ]] && [ "${inflight}" -ge "${CONNS}" ] ||
        die 2 "BLOCKED: 停止前に旧プロセスへ負荷が掛かっていない（処理中の接続 ${inflight} < ${CONNS}。${mode}）"
    kill -TERM "${old}"
    if [ "${rolling}" = "1" ]; then
        # 旧プロセスが listener を閉じるまで bind に失敗しうるので、立ち上がるまで再試行する（最大約 10 秒）。
        for _ in $(seq 1 100); do
            FANDHE_MODE="${mode}" BIND_ADDR="${TARGET_HOST}:${PORT}" "${TARGET_BIN}" >>"${WORK}/out.${mode}" 2>>"${WORK}/err.${mode}" &
            SERVER_PID="$!"
            sleep 0.1
            kill -0 "${SERVER_PID}" 2>/dev/null && break
        done
    fi
    wait "${old}" 2>/dev/null || true
    if [ "${rolling}" = "1" ]; then
        # per-core の bind は SO_REUSEPORT を使わないため、旧プロセスが listener を持つ間は
        # 新プロセスの bind が失敗しうる。新プロセスが立たないまま比較しない（fail-closed）。
        wait_for_health 10000 >/dev/null || die 2 "BLOCKED: rolling の新プロセスが起動しない（${mode}）"
        kill -0 "${SERVER_PID}" 2>/dev/null || die 2 "BLOCKED: rolling の新プロセスが終了した（${mode}）"
    fi
    wait "${load}" || die 2 "BLOCKED: oha が失敗した（${mode}）"
    stop_server
    # 確立時の拒否（connection refused・error trying to connect）は停止期間の長さで決まるので除く。
    # 確立後のリセット・切断（connection reset / closed）は集計する。
    [ -s "${WORK}/load.${mode}.json" ] || die 2 "BLOCKED: oha の JSON が空（${mode}）"
    # 停止前に負荷が成立していたこと（成功要求が接続数以上ある）を確かめる。足りなければ比較せず BLOCKED。
    ok="$(jq -er '[.statusCodeDistribution // {} | to_entries[] | select(.key | test("^2")) | .value] | add // 0' \
        "${WORK}/load.${mode}.json")" || die 2 "BLOCKED: oha の JSON を読めない（${mode}）"
    [ "${ok}" -ge "${CONNS}" ] || die 2 "BLOCKED: 負荷が成立していない（成功要求 ${ok} 件 < 接続数 ${CONNS}。${mode}）"
    errs="$(jq -er '[.errorDistribution // {} | to_entries[] | select(.key | test("refused|error trying to connect|tcp connect error"; "i") | not) | .value] | add // 0' \
        "${WORK}/load.${mode}.json")" || die 2 "BLOCKED: oha の JSON を読めない（${mode}）"
    SHUTDOWN_RESULT="${errs}"
}

cmd_shutdown() { # 引数: rolling(0/1)
    require_dedicated ss
    mkwork
    local d p verdict=PASS
    shutdown_run default "$1"
    d="${SHUTDOWN_RESULT}"
    shutdown_run per-core "$1"
    p="${SHUTDOWN_RESULT}"
    # per-core ≤ default を、途中で断たれた要求数（接続拒否を除く）で見る。
    LC_ALL=C awk -v d="${d}" -v p="${p}" 'BEGIN{exit !(p+0<=d+0)}' || verdict=FAIL
    finish "${verdict}" "$(jq -nc --arg d "${d}" --arg p "${p}" --argjson r "$1" \
        '{ac:"AC-L3-5",sub:(if $r==1 then "rolling" else "sigterm" end),default:$d,per_core:$p,unit:"断たれた要求数（接続拒否除く）"}')"
}

cmd_rollback() {
    require_dedicated
    mkwork
    launch per-core
    stop_server
    launch default
    curl -fsS "${TARGET_URL}/health" >/dev/null || die 2 "BLOCKED: default 再起動後の /health が応答しない"
    finish PASS "$(jq -nc '{ac:"AC-L3-7",sub:"rollback",restarted_as:"default",health:"ok"}')"
}

case "${1:-}" in
    build) cmd_build ;;
    mixed) cmd_mixed ;;
    skew) cmd_skew ;;
    cpu-limit) cmd_cpu_limit ;;
    block) cmd_block ;;
    sigterm) cmd_shutdown 0 ;;
    rolling) cmd_shutdown 1 ;;
    rollback) cmd_rollback ;;
    *)
        sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//' >&2
        exit 2
        ;;
esac

#!/usr/bin/env bash
# `openapi` feature の NFR-6（docs/spec/archive/04-requirements.pre-behavior.md）計測スクリプト。
#
# 役割: `openapi` だけを有効にしたとき、無関係パス（`GET /health`）の RPS・p95 が誤差範囲に収まるかを、
#   ベースライン `examples/minimal` と比較対象 `examples/openapi_nfr6`（`Server::openapi` 登録済み）へ
#   `oha` で負荷をかけて比べる。
# 測り方: 2 つのサーバを起動したまま 1 回ごとに交互に測り、先に測る側も回ごとに入れ替える
#   （共有機の負荷の変化が片側だけに乗るのを避ける）。比は RUNS 回の中央値どうしで求める。
# 計測の前に、比較対象の `GET /openapi.json` が 200、ベースラインが 404 を返すことを確かめ、外れれば中止する。
#
# 前提（自動ビルドしない）:
#   - `cargo build --release -p fandhe-backend-core --example minimal --no-default-features`
#   - `cargo build --release -p fandhe-backend-core --example openapi_nfr6 --no-default-features --features openapi`
#
# 呼び出し元: 人間が直接、または `TARGETS=openapi bash benches/nfr6-exclusive.sh`・
#   `scripts/accept/openapi-accept.sh`。
# 環境変数: RUNS（既定 5、3 以上）・DURATION（5s）・CONNECTIONS（32）。OPENAPI_BIN・OPENAPI_PORT は比較対象の差し替え
#   （事前確認が失敗することの検証用。OPENAPI_PORT はバイナリの待受を変えないので、差し替えたバイナリの待受に合わせる）。
# 終了コード: 0 = 計測完了（判定の結果によらない） / 1 = 前提の不足・事前確認の失敗・計測の失敗。

set -euo pipefail

# lib/common.sh は source 時に DURATION・CONNECTIONS を確定させるため、呼び出し元の指定を先に退避する。
_CALLER_DURATION="${DURATION-}"
_CALLER_CONNECTIONS="${CONNECTIONS-}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"
# shellcheck source=../scripts/accept/lib/nfr6-ratio.sh
source "${WORKSPACE_ROOT}/scripts/accept/lib/nfr6-ratio.sh"

RUNS="${RUNS:-5}"
DURATION="${_CALLER_DURATION:-5s}"
CONNECTIONS="${_CALLER_CONNECTIONS:-32}"

BASELINE_BIN="${BENCH_TARGET_DIR}/release/examples/minimal"
OPENAPI_BIN="${OPENAPI_BIN:-${BENCH_TARGET_DIR}/release/examples/openapi_nfr6}"
BASELINE_PORT=3000
OPENAPI_PORT="${OPENAPI_PORT:-3012}"

if ! [[ "${RUNS}" =~ ^[1-9][0-9]*$ ]]; then
    echo "エラー: RUNS は 3 以上の整数で指定してください（現在: ${RUNS}）" >&2
    exit 1
fi
check_runs_minimum
check_dependencies
if [ ! -x "${BASELINE_BIN}" ]; then
    echo "エラー: ${BASELINE_BIN} が見つかりません。先に" >&2
    echo "  cargo build --release -p fandhe-backend-core --example minimal --no-default-features" >&2
    echo "を実行してください" >&2
    exit 1
fi
if [ ! -x "${OPENAPI_BIN}" ]; then
    echo "エラー: ${OPENAPI_BIN} が見つかりません。先に" >&2
    echo "  cargo build --release -p fandhe-backend-core --example openapi_nfr6 --no-default-features --features openapi" >&2
    echo "を実行してください" >&2
    exit 1
fi

SERVER_PIDS=()
cleanup() {
    local pid
    for pid in ${SERVER_PIDS[@]+"${SERVER_PIDS[@]}"}; do
        kill "${pid}" 2>/dev/null || true
        wait "${pid}" 2>/dev/null || true
    done
}
trap cleanup EXIT

http_code() {
    curl -s --max-time 2 -o /dev/null -w '%{http_code}' "$1" 2>/dev/null || true
}

# サーバを起動し、`GET /health` が 200 を返すまで待つ。
# 別プロセスの応答を測らないよう、ポートの先客と、起動したプロセスの終了を失敗として扱う。
# 引数: $1 バイナリ、$2 ポート
launch() {
    local bin="$1" port="$2" pid i
    if (exec 3<>"/dev/tcp/127.0.0.1/${port}") 2>/dev/null; then
        echo "エラー: 127.0.0.1:${port} は既に使用されています" >&2
        return 1
    fi
    "${bin}" >/dev/null 2>&1 &
    pid="$!"
    SERVER_PIDS+=("${pid}")
    for ((i = 0; i < 100; i++)); do
        if ! kill -0 "${pid}" 2>/dev/null; then
            echo "エラー: ${bin} が起動中に終了しました（ポートの競合の可能性）" >&2
            return 1
        fi
        if [ "$(http_code "http://127.0.0.1:${port}/health")" = "200" ]; then
            return 0
        fi
        sleep 0.05
    done
    echo "エラー: http://127.0.0.1:${port}/health が 200 を返しませんでした" >&2
    return 1
}

# `GET /openapi.json` の応答コードが期待どおりかを確かめる。
# 引数: $1 ポート、$2 期待するコード、$3 ラベル
expect_openapi_json() {
    local got
    got="$(http_code "http://127.0.0.1:$1/openapi.json")"
    if [ "${got}" != "$2" ]; then
        echo "エラー: 事前確認に失敗: $3 の GET /openapi.json（期待 $2、実際 ${got}）。誤った比較を記録しないため中止します" >&2
        return 1
    fi
}

# `GET /health` へ 1 回負荷をかけ、"rps p95" を返す。200 以外の応答・通信失敗があれば失敗する。
# `-w` は期限到達時に実行中の要求の完了を待つ（待たないと通信失敗として数えられる）。
# 引数: $1 ポート、$2 負荷時間、$3 ラベル
run_load() {
    local json
    json="$(oha -w -z "$2" -c "${CONNECTIONS}" --no-tui --output-format json "http://127.0.0.1:$1/health")" || return 1
    if ! jq -er '
        select(.summary.successRate == 1
            and ((.errorDistribution // {}) | length == 0)
            and ((.statusCodeDistribution // {}) | keys == ["200"]))
        | "\(.summary.requestsPerSec) \(.latencyPercentiles.p95)"' <<<"${json}"; then
        echo "エラー: 計測失敗（$3）: 200 以外の応答または通信失敗があります" >&2
        jq -c '{successRate: .summary.successRate, statusCodeDistribution, errorDistribution}' <<<"${json}" >&2 || true
        return 1
    fi
}

baseline_rps_values=() baseline_p95_values=()
openapi_rps_values=() openapi_p95_values=()

# 1 系統を 1 回測って記録する。引数: $1 baseline | openapi、$2 回
measure_once() {
    local label="$1" port="${BASELINE_PORT}" result rps p95
    if [ "${label}" = openapi ]; then port="${OPENAPI_PORT}"; fi
    result="$(run_load "${port}" "${DURATION}" "${label} run $2")"
    read -r rps p95 <<<"${result}"
    echo "  [${label}] run $2: rps=${rps} p95=${p95}" >&2
    if [ "${label}" = openapi ]; then
        openapi_rps_values+=("${rps}")
        openapi_p95_values+=("${p95}")
    else
        baseline_rps_values+=("${rps}")
        baseline_p95_values+=("${p95}")
    fi
}

ratio() {
    LC_NUMERIC=C awk -v a="$1" -v b="$2" 'BEGIN { printf "%.2f", (a / b) * 100 }'
}

echo "=== NFR-6 計測（RUNS=${RUNS} DURATION=${DURATION} CONNECTIONS=${CONNECTIONS}） ===" >&2
echo "baseline    : ${BASELINE_BIN}（openapi feature 無効、127.0.0.1:${BASELINE_PORT}、GET /health）" >&2
echo "openapi_nfr6: ${OPENAPI_BIN}（openapi feature 有効、127.0.0.1:${OPENAPI_PORT}、GET /health）" >&2

launch "${OPENAPI_BIN}" "${OPENAPI_PORT}"
expect_openapi_json "${OPENAPI_PORT}" 200 "比較対象"
launch "${BASELINE_BIN}" "${BASELINE_PORT}"
expect_openapi_json "${BASELINE_PORT}" 404 "ベースライン"
echo "事前確認 OK（GET /openapi.json: 比較対象 200、ベースライン 404）" >&2

# ウォームアップ（記録しない）。
run_load "${BASELINE_PORT}" 2s "baseline warmup" >/dev/null
run_load "${OPENAPI_PORT}" 2s "openapi warmup" >/dev/null

for ((run = 1; run <= RUNS; run++)); do
    if ((run % 2 == 1)); then
        order=(baseline openapi)
    else
        order=(openapi baseline)
    fi
    for label in "${order[@]}"; do
        measure_once "${label}" "${run}"
    done
done

baseline_rps="$(printf '%s\n' "${baseline_rps_values[@]}" | median)"
baseline_p95="$(printf '%s\n' "${baseline_p95_values[@]}" | median)"
openapi_rps="$(printf '%s\n' "${openapi_rps_values[@]}" | median)"
openapi_p95="$(printf '%s\n' "${openapi_p95_values[@]}" | median)"
rps_ratio_pct="$(ratio "${openapi_rps}" "${baseline_rps}")"
p95_ratio_pct="$(ratio "${openapi_p95}" "${baseline_p95}")"
verdict="$(evaluate_nfr6_ratio "${rps_ratio_pct}" "${p95_ratio_pct}")"

{
    echo ""
    echo "=== 結果（中央値、対象: GET /health 無関係パス） ==="
    echo "baseline     RPS 中央値: ${baseline_rps}"
    echo "openapi_nfr6 RPS 中央値: ${openapi_rps}（baseline 比 ${rps_ratio_pct}%）"
    echo "baseline     p95 中央値: ${baseline_p95}"
    echo "openapi_nfr6 p95 中央値: ${openapi_p95}（baseline 比 ${p95_ratio_pct}%）"
    echo "判定: ${verdict}"
} >&2

# machine-readable な結果（nfr6-exclusive.sh と openapi-accept.sh が rps_ratio_pct= と p95_ratio_pct= を読む）。
printf 'baseline_rps=%s\nopenapi_rps=%s\nrps_ratio_pct=%s\nbaseline_p95=%s\nopenapi_p95=%s\np95_ratio_pct=%s\nverdict=%s\n' \
    "${baseline_rps}" "${openapi_rps}" "${rps_ratio_pct}" "${baseline_p95}" "${openapi_p95}" "${p95_ratio_pct}" "${verdict}"

#!/usr/bin/env bash
# benches/bench-ws-load.sh のセルフテスト（イシュー #1376）。
#
# 偽のサーバ・クライアント・curl・ps で本体を最後まで流し、一度に接続する本数の決め方・警告・
# 失敗の種類の記録・測定順を確かめる。計測・ビルド・ポートの使用はしない（jq が必要）。
#
# 呼び出し元: ci.yml の unsafe-triage ジョブ、または手元で
# `bash scripts/tests/run-bench-ws-load-tests.sh`。

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
mkdir "${TMP}/bin"

FAIL_COUNT=0
assert_eq() {
    if [ "$2" = "$3" ]; then
        echo "PASS: $1"
    else
        echo "FAIL: $1（期待: '$2'、実際: '$3'）" >&2
        FAIL_COUNT=$((FAIL_COUNT + 1))
    fi
}
# 引数: $1 説明、$2 含まれるべき件数、$3 文字列（本体の標準エラー出力から数える）
assert_log_count() {
    assert_eq "$1" "$2" "$(grep -cF -- "$3" "${TMP}/log" || true)"
}

stub() {
    cat >"${TMP}/$1"
    chmod +x "${TMP}/$1"
}
stub server <<'STUB'
#!/usr/bin/env bash
exec /bin/sleep 60
STUB
# 8 本中 3 本の接続に失敗し、1 本が維持中に切れた結果を返す。
stub client <<'STUB'
#!/usr/bin/env bash
/bin/sleep 0.2
cat >"${RESULT_JSON}" <<JSON
{"connected": 5, "failed": 3, "connect_failures": {"connection_reset": 2, "timeout": 1},
 "dropped_during_hold": 1, "success_rate_percent": 50.00,
 "heartbeat_rtt_us": {"p50": 1, "p95": 2, "p99": 3, "max": 4}}
JSON
if [ -n "${STUB_OLD_CLIENT:-}" ]; then
    json="$(jq 'del(.connect_failures)' "${RESULT_JSON}")"
    printf '%s\n' "${json}" >"${RESULT_JSON}"
fi
echo "${TARGET_URL} ${RAMP_BATCH}" >>"${STUB_DIR}/calls"
STUB
stub bin/curl <<'STUB'
#!/usr/bin/env bash
printf 200
STUB
stub bin/sleep <<'STUB'
#!/usr/bin/env bash
exec /bin/sleep 0.02
STUB
# 同じサーバの 1 回目はアイドル時、2 回目からは負荷時の RSS を返す。
stub bin/ps <<'STUB'
#!/usr/bin/env bash
seen="${STUB_DIR}/rss-${!#}"
if [ -e "${seen}" ]; then echo 2000; else : >"${seen}"; echo 1000; fi
STUB
stub bin/uname <<'STUB'
#!/usr/bin/env bash
echo "${STUB_UNAME:-Linux}"
STUB

# 本体を流す。引数は追加の環境変数（NAME=value）。
run_bench() {
    rm -f "${TMP}/calls" "${TMP}/result.json" "${TMP}"/rss-*
    status=0
    env -u RAMP_BATCH -u SOMAXCONN -u RAMP_DELAY_MS STUB_DIR="${TMP}" PATH="${TMP}/bin:${PATH}" \
        BENCH_TARGET_DIR="${TMP}" RUNS=3 CONNECTION_TIERS=8 RESULT_JSON="${TMP}/result.json" \
        FULLSCRATCH_BIN="${TMP}/server" AXUM_BIN="${TMP}/server" CLIENT_BIN="${TMP}/client" \
        FULLSCRATCH_PORT=3007 AXUM_PORT=3008 "$@" \
        bash "${ROOT}/benches/bench-ws-load.sh" 2>"${TMP}/log" || status=$?
}
result() { jq -c "$1" "${TMP}/result.json"; }

over="を超えています"
unreadable="読み取れません。128 とみなします"

echo "===== 一度に接続する本数と警告 ====="
# 引数: $1 説明、$2 期待する本数、$3 期待する上限、$4 超過の警告の件数、$5〜 環境変数
check_ramp() {
    local desc="$1" batch="$2" limit="$3" warnings="$4"
    shift 4
    run_bench "$@"
    assert_eq "${desc}: 記録" "[${batch},${limit}]" "$(result '[.ramp_batch, .backlog_limit]')"
    assert_eq "${desc}: クライアントに渡る本数" "${batch}" "$(cut -d' ' -f2 "${TMP}/calls" | sort -u)"
    assert_log_count "${desc}: 超過の警告" "${warnings}" "${over}"
}
check_ramp "上限 128 の既定" 96 128 0 SOMAXCONN=128
assert_log_count "読み取れたら、読み取り失敗の警告は出ない" 0 "${unreadable}"
check_ramp "上限 4096 の既定" 200 1024 0 SOMAXCONN=4096
check_ramp "上限と同じ指定" 128 128 0 SOMAXCONN=128 RAMP_BATCH=128
check_ramp "上限を超える指定" 129 128 1 SOMAXCONN=128 RAMP_BATCH=129
check_ramp "上限が読み取れない" 96 128 0 SOMAXCONN=unknown
assert_log_count "上限が読み取れないときは警告を出す" 1 "${unreadable}"
run_bench RAMP_BATCH=0
assert_eq "0 本の指定はエラー" "1 no" "${status} $([ -e "${TMP}/calls" ] && echo yes || echo no)"

echo "===== 接続数の既定 ====="
# 引数: $1 説明、$2 期待する接続数、$3 省いた警告の件数、$4〜 環境変数
check_tiers() {
    local desc="$1" tiers="$2" warnings="$3"
    shift 3
    run_bench "$@"
    assert_eq "${desc}: 測る接続数" "${tiers}" "$(result '[.matrix[].connections] | unique')"
    assert_log_count "${desc}: 省いた警告" "${warnings}" "10,000 接続を省きます"
}
# 偽のサーバは fd を使わないので、上限の検査を通すためだけに引き上げる。
ulimit -n 10240
check_tiers "macOS の既定" "[1000,5000]" 1 CONNECTION_TIERS= STUB_UNAME=Darwin
check_tiers "macOS 以外の既定" "[1000,5000,10000]" 0 CONNECTION_TIERS= STUB_UNAME=Linux
check_tiers "macOS での明示" "[10000]" 0 CONNECTION_TIERS=10000 STUB_UNAME=Darwin

echo "===== この OS の上限の読み取り・失敗の種類・測定順 ====="
run_bench
assert_log_count "この OS の上限を読み取れる" 0 "${unreadable}"
assert_eq "失敗の種類と件数が JSON に出る" \
    '[{"failed":3,"connect_failures":{"connection_reset":2,"timeout":1},"dropped_during_hold":1}]' \
    "$(result '[.trials[] | {failed, connect_failures, dropped_during_hold}] | unique')"
assert_log_count "失敗の種類と件数がログに出る" 6 '接続失敗=3 失敗の種類={"connection_reset":2,"timeout":1}'
assert_eq "測定順が JSON に残る" \
    '["1 1 fullscratch","2 1 axum","3 2 fullscratch","4 2 axum","5 3 fullscratch","6 3 axum"]' \
    "$(result '[.trials[] | "\(.order) \(.trial) \(.impl)"]')"
assert_eq "実際に交互に測る" "3007 3008 3007 3008 3007 3008" \
    "$(sed -E 's/.*:([0-9]+)\/.*/\1/' "${TMP}/calls" | paste -s -d' ' -)"
assert_eq "測定順がログに残る" "fullscratch axum fullscratch axum fullscratch axum" \
    "$(sed -nE 's/^--- 測定順 .* impl=([a-z]+) ---$/\1/p' "${TMP}/log" | paste -s -d' ' -)"

echo "===== 既存の項目と判定 ====="
assert_eq "既存の項目が残る" \
    '[3,60,100,8,[["fullscratch",8,200,50,{"p50":1,"p95":2,"p99":3,"max":4}],["axum",8,200,50,{"p50":1,"p95":2,"p99":3,"max":4}]],{"fullscratch":100,"axum":100}]' \
    "$(result '[.runs, .hold_secs, .axum_ratio_pct_at_max_connections, .max_connections,
        [.matrix[] | [.impl, .connections, .rss_increment_kb, .success_rate_pct, .heartbeat_rtt_us]],
        .heartbeat_rtt_p95_degradation.heartbeat_rtt_p95_degradation_pct] | walk(if type == "number" then floor else . end)')"
assert_eq "成功率が基準未満なら失敗で終わる" 1 "${status}"
run_bench SUCCESS_RATE_MIN_PCT=50
assert_eq "基準を満たせば成功で終わる" 0 "${status}"

run_bench STUB_OLD_CLIENT=1
assert_eq "失敗の種類が無い古いクライアントはエラーで、結果を残さない" "1 no" \
    "${status} $([ -e "${TMP}/result.json" ] && echo yes || echo no)"
assert_log_count "古いクライアントの理由を出す" 1 "ビルドし直してください"

if [ "${FAIL_COUNT}" -gt 0 ]; then
    echo "===== 失敗 ${FAIL_COUNT} 件。最後の実行のログ =====" >&2
    cat "${TMP}/log" >&2
    exit 1
fi
echo "===== すべて成功 ====="

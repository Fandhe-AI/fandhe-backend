#!/usr/bin/env bash
# benches/spikes/accept-ab のセルフテスト（イシュー #1203）。計測はしない。
# - 集計: 偽の出力ディレクトリから改善幅・main スレッドの割合・判定を確かめる
# - ガード: 不正な引数が計測の前に exit 2 で止まること
# ci.yml の unsafe-triage ジョブから呼ばれる。実行: bash scripts/tests/run-bench-accept-ab-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DIR="${ROOT}/benches/spikes/accept-ab"
PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }
expect_rc() { if [[ "$2" -eq "$1" ]]; then ok "$3"; else ng "$3 (rc=$2)"; fi; }

python3 -I "${DIR}/accept-ab-summarize.py" --self-test >/dev/null 2>&1
expect_rc 0 $? "集計の self-test"
python3 -I "${DIR}/accept-ab-summarize.py" >/dev/null 2>&1
expect_rc 2 $? "集計: 引数なしは exit 2"

# 回帰: 主条件は改善・エラー 0 でも、参考条件（keep_alive）にエラーがあれば不合格
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
mk_session() { # <名前> <rps> <conn_errors> <unexpected_status>
    local d="${TMP}/out/sessions/$1"
    mkdir -p "${d}"
    echo 100 >"${d}/pid"
    printf '{"rps":%s,"conn_errors":%s,"unexpected_status":%s}\n' "$2" "$3" "$4" >"${d}/load.json"
    printf 'cpu0 0 0 0 0 0 0 0 0\n' >"${d}/stat.0"
    printf 'cpu0 90 0 5 5 0 0 0 0\n' >"${d}/stat.1"
    printf '100 core-bench 0\n' >"${d}/threads.0"
    printf '100 core-bench 10\n' >"${d}/threads.1"
    printf 'TcpExt: ListenOverflows\nTcpExt: 0\n' >"${d}/netstat.0"
    printf 'TcpExt: ListenOverflows\nTcpExt: 0\n' >"${d}/netstat.1"
}
expect_verdict() { # <True|False> <名前>
    local got
    got="$(verdict)"
    if [[ "${got}" == "$1" ]]; then ok "$2"; else ng "$2 (pass=${got})"; fi
}
verdict() { python3 -I "${DIR}/accept-ab-summarize.py" "${TMP}/out" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["verdict"]["pass"])'; }
mk_session r01-reconnect_each-a 100 0 0
mk_session r01-reconnect_each-b 104 0 0
mk_session r01-keep_alive-a 300 0 0
mk_session r01-keep_alive-b 300 0 0
expect_verdict True "全条件エラー 0 なら合格"
mk_session r01-keep_alive-b 300 3 0
expect_verdict False "keep_alive の conn_errors で不合格"
mk_session r01-keep_alive-b 300 0 1
expect_verdict False "keep_alive の unexpected_status で不合格"
mk_session r01-keep_alive-b 300 0 0
rm -rf "${TMP}/out/sessions/r01-keep_alive-b"
expect_verdict False "対の欠けたラウンドで不合格"

bash -n "${DIR}/accept-ab.sh"
expect_rc 0 $? "accept-ab.sh の構文"
SHA="$(printf 'a%.0s' $(seq 1 40))"
bash "${DIR}/accept-ab.sh" --a-sha bad --b-sha "${SHA}" >/dev/null 2>&1
expect_rc 2 $? "不正な --a-sha は exit 2"
bash "${DIR}/accept-ab.sh" --a-sha "${SHA}" --b-sha "${SHA}" --rounds 0 >/dev/null 2>&1
expect_rc 2 $? "--rounds 0 は exit 2"
DUR=x bash "${DIR}/accept-ab.sh" --a-sha "${SHA}" --b-sha "${SHA}" >/dev/null 2>&1
expect_rc 2 $? "不正な DUR は exit 2"
LIFETIMES=forever bash "${DIR}/accept-ab.sh" --a-sha "${SHA}" --b-sha "${SHA}" >/dev/null 2>&1
expect_rc 2 $? "不正な LIFETIMES は exit 2"

echo "PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

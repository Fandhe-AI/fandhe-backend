#!/usr/bin/env bash
# benches/spikes/accept-ab のセルフテスト（イシュー #1203）。計測はしない。
# - 集計: 偽の出力ディレクトリから改善幅・main スレッドの割合・判定を確かめる
# - ガード: 不正な引数が計測の前に exit 2 で止まること
# 手動実行（CI 常設はしない）: bash scripts/tests/run-bench-accept-ab-tests.sh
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

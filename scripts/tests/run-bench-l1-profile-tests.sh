#!/usr/bin/env bash
# benches/spikes/probe-null/classify-l1.sh・perf-fold.awk のセルフテスト（イシュー #1101）。
#
# 手で作った folded 入力と perf script 形式の入力だけを使い、Linux・perf・oha に依存しない
# （awk と jq のみ）。期待値は実測ではなく入力から手計算した値。
# 実行: bash scripts/tests/run-bench-l1-profile-tests.sh（CI からは呼ばれない手動実行）。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
SPIKE="${REPO_ROOT}/benches/spikes/probe-null"
FX="${SCRIPT_DIR}/fixtures/probe-null"

PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
eq() { # desc actual expected
    if [ "$2" = "$3" ]; then ok "$1"; else ng "$1（実測 '$2' / 期待 '$3'）"; fi
}

out="$(bash "${SPIKE}/classify-l1.sh" "${FX}/l1-folded-fandhe.txt")"
b() { jq -r --arg k "$1" '.buckets[$k].period // 0' <<<"${out}"; }
eq "総量" "$(jq -r .total_period <<<"${out}")" "592"
eq "vDSO で呼び出し元が復元できない分" "$(jq -r .vdso_unresolved_period <<<"${out}")" "20"
eq "RequestHead の破棄は parse_route（free の呼び出し元で決まる）" "$(b parse_route)" "140"
eq "runtime_io は recv の 200 と tokio の I/O readiness の 7 だけ（型引数の tokio 語・turbofish で落ちない）" "$(b runtime_io)" "207"
eq "turbofish 付きの接続ループのフレームは conn_loop" "$(b conn_loop)" "30"
eq "top の型修飾付きシンボルはメソッド名を残す（空にしない）" "$(jq -r '.buckets.conn_loop.top[0].sym' <<<"${out}")" "fmt"
eq "top に空のシンボルが出ない" "$(jq '[.buckets[].top[] | select(.sym == "")] | length' <<<"${out}")" "0"
eq "ready の malloc は handler_box" "$(b handler_box)" "100"
eq "vDSO + date の呼び出し元は date" "$(b date)" "50"
eq "未復元分は既定で time（30 + 20）" "$(b time)" "50"
eq "Response の破棄は serialize" "$(b serialize)" "5"
eq "規則に当たらないものは unclassified として出る" "$(b unclassified)" "10"
sum="$(jq '[.buckets[].period] | add' <<<"${out}")"
eq "項目の合計 = 総量（落ちるサンプルがない）" "${sum}" "592"

half="$(bash "${SPIKE}/classify-l1.sh" --vdso-date-frac 0.5 "${FX}/l1-folded-fandhe.txt")"
eq "--vdso-date-frac 0.5: date に半分" "$(jq -r '.buckets.date.period' <<<"${half}")" "60"
eq "--vdso-date-frac 0.5: time に半分" "$(jq -r '.buckets.time.period' <<<"${half}")" "40"
nodate_in="$(mktemp)"
printf '10\t__kernel_clock_gettime|[vdso][1];[unknown]\n5\trecv\n' >"${nodate_in}"
nodate="$(bash "${SPIKE}/classify-l1.sh" "${nodate_in}")"
rm -f "${nodate_in}"
eq "date を持たない入力（未復元は全て time）では date の項目を出さない" "$(jq -r '.buckets | has("date")' <<<"${nodate}")" "false"
eq "share の合計は 1" "$(jq '[.buckets[].share] | add | . * 1000 | round' <<<"${half}")" "1000"

for bad in 2 1.05 0.5abc -0.1 abc; do
    if bash "${SPIKE}/classify-l1.sh" --vdso-date-frac "${bad}" "${FX}/l1-folded-fandhe.txt" >/dev/null 2>&1; then
        ng "範囲外の --vdso-date-frac ${bad} を拒否する"
    else
        ok "範囲外の --vdso-date-frac ${bad} を拒否する"
    fi
done
if bash "${SPIKE}/classify-l1.sh" "${FX}/no-such-file" >/dev/null 2>&1; then
    ng "存在しない入力を拒否する"
else
    ok "存在しない入力を拒否する"
fi

# perf-fold.awk: インライン連鎖は葉→外、絶対パスは basename、連鎖なしの srcline は残る
folded="$(awk -f "${SPIKE}/perf-fold.awk" "${FX}/perf-script-sample.txt")"
eq "perf-fold: 期間が取れる" "$(cut -f1 <<<"${folded}")" "200040"
eq "perf-fold: 連鎖の順序と basename" "$(cut -f2 <<<"${folded}")" \
    "inner<u8>|a.rs:10;outer|b.rs:20;real_sym;recv|c.rs:5"
if grep -q "/home/\|/Users/" <<<"${folded}"; then ng "perf-fold: 絶対パスが残らない"; else ok "perf-fold: 絶対パスが残らない"; fi

# profile-l1.sh: PERF_EVENT は user 限定のみ受理（検査は perf・バイナリの有無より前）
for ev in cycles cpu-clock cycles:k cycles:uk cycles:uh cycles: cycles:k,cycles:u cycles:u,cycles:k "{cycles:u,cycles:k}"; do
    msg="$(PERF_EVENT="${ev}" FANDHE_BIN=/nonexistent TOKIO_BIN=/nonexistent bash "${SPIKE}/profile-l1.sh" 2>&1 || true)"
    if grep -q "user 限定" <<<"${msg}"; then ok "PERF_EVENT=${ev} を拒否する"; else ng "PERF_EVENT=${ev} を拒否する"; fi
done
for ev in cycles:u cpu-clock:u cycles:up; do
    msg="$(PERF_EVENT="${ev}" FANDHE_BIN=/nonexistent TOKIO_BIN=/nonexistent bash "${SPIKE}/profile-l1.sh" 2>&1 || true)"
    if grep -q "PERF_EVENT は user 限定" <<<"${msg}"; then ng "PERF_EVENT=${ev} を受理する"; else ok "PERF_EVENT=${ev} を受理する"; fi
done

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

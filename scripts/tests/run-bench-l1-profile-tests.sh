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

# profile-l1.sh: PROFILE_RECLASSIFY（保存済みの folded を現在の規則で分け直す。awk・jq・gzip のみ）
RT="$(mktemp -d)"
trap 'rm -rf "${RT}"' EXIT
mkraw() { # dir: 疑似 OUT_DIR/raw を作る（古い buckets を持つ有効 run 2 件と無効 run 1 件）
    mkdir -p "$1/raw"
    echo '{"arch":"x86_64","perf_event":"cycles:u"}' >"$1/raw/environment.json"
    cp "${FX}/l1-folded-fandhe.txt" "$1/raw/fandhe-w1-r1.folded.txt"
    gzip -n -c "${FX}/l1-folded-fandhe.txt" >"$1/raw/tokio-w1-r1.folded.txt.gz"
    for t in fandhe tokio; do
        jq -n --arg t "${t}" '{tag: ($t + "-w1-r1"), valid: true, server: $t, workers: 1, run: 1, requests: 1000,
            user_us_per_req: 10, sys_us_per_req: 2, vdso_date_frac: 0, samples_total: 1, vdso_unresolved_share: 0,
            buckets: {stale_bucket: {share: 1, period: 1, top: []}}}' >"$1/raw/${t}-w1-r1.json"
    done
    echo '{"tag":"tokio-w1-r2","valid":false}' >"$1/raw/tokio-w1-r2.json"
}
hash_raw() { (cd "$1/raw" && cat -- *.json | cksum); }
mkraw "${RT}/a"
before="$(hash_raw "${RT}/a")"
PROFILE_RECLASSIFY=1 OUT_DIR="${RT}/a" bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1
rc=$?
eq "再分類が成功する" "${rc}" "0"
cell() { jq -r --arg s "$1" "$2" "${RT}/a/summary.json"; }
eq "再分類: fandhe の runtime_io は修正後の規則の share（207/592）" \
    "$(cell fandhe '.cells[] | select(.server == "fandhe") | .buckets.runtime_io.share * 592 | round')" "207"
eq "再分類: gz の folded も読める（tokio の conn_loop 30/592）" \
    "$(cell tokio '.cells[] | select(.server == "tokio") | .buckets.conn_loop.share * 592 | round')" "30"
eq "再分類: 古い buckets が残らない" "$(jq '[.cells[].buckets | has("stale_bucket")] | any' "${RT}/a/summary.json")" "false"
eq "再分類: user µs/req を引き継ぐ" "$(cell fandhe '.cells[] | select(.server == "fandhe") | .user_us_per_req')" "10"
eq "再分類: 環境を引き継ぐ" "$(jq -r .environment.arch "${RT}/a/summary.json")" "x86_64"
eq "再分類: 無効 run は invalid_runs" "$(jq -r '.invalid_runs | join(",")' "${RT}/a/summary.json")" "tokio-w1-r2"
eq "再分類: classification.reclassified" "$(jq -r .classification.reclassified "${RT}/a/summary.json")" "true"
eq "再分類: 規則の sha256 を記録する" "$(jq -r '.classification.rules_sha256 | length' "${RT}/a/summary.json")" "64"
eq "再分類: raw/*.json を書き換えない" "$(hash_raw "${RT}/a")" "${before}"

# 従来の再集計は分類をやり直さず、raw JSON の buckets をそのまま使う
PROFILE_SUMMARIZE_ONLY=1 OUT_DIR="${RT}/a" bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1
eq "再集計（SUMMARIZE_ONLY）は旧 buckets のまま" \
    "$(jq -r '[.cells[].buckets | keys[]] | unique | join(",")' "${RT}/a/summary.json")" "stale_bucket"
eq "再集計は reclassified=false" "$(jq -r .classification.reclassified "${RT}/a/summary.json")" "false"
eq "再集計は rules_sha256 を null にする" "$(jq -r '.classification.rules_sha256 | tostring' "${RT}/a/summary.json")" "null"

# fp の folded があれば date の按分率を計算し直す（葉 vDSO の 1 サンプルのうち date 経由が半分）
printf '10\t__kernel_clock_gettime|[vdso][1];core::date::now|d.rs:1\n10\t__kernel_clock_gettime|[vdso][1];other\n' >"${RT}/a/raw/fandhe-w1-r1.folded-fp.txt"
PROFILE_RECLASSIFY=1 OUT_DIR="${RT}/a" bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1
eq "再分類: fp folded から date 按分率を再計算" "$(jq -r '.runs[] | select(.tag == "fandhe-w1-r1") | .vdso_date_frac * 10 | round' "${RT}/a/summary.json")" "5"

# fail-closed
mkraw "${RT}/b"; rm -f "${RT}/b/raw/fandhe-w1-r1.folded.txt"
if PROFILE_RECLASSIFY=1 OUT_DIR="${RT}/b" bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1; then
    ng "有効 run の folded が無ければ中止する"
else ok "有効 run の folded が無ければ中止する"; fi
if [ -e "${RT}/b/summary.json" ]; then ng "中止時に summary を出さない"; else ok "中止時に summary を出さない"; fi
mkraw "${RT}/c"; rm -f "${RT}/c/raw/environment.json"
if PROFILE_RECLASSIFY=1 OUT_DIR="${RT}/c" bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1; then
    ng "environment.json が無ければ中止する"
else ok "environment.json が無ければ中止する"; fi
if PROFILE_RECLASSIFY=1 bash "${SPIKE}/profile-l1.sh" >/dev/null 2>&1; then
    ng "OUT_DIR 未指定を拒否する"
else ok "OUT_DIR 未指定を拒否する"; fi

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

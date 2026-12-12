#!/usr/bin/env bash
# benches/aa-mde.sh・benches/lib/aa_mde.py のオフライン・セルフテスト（イシュー #1073）。
# - 合成データで解析（区間・MDE・停止則・除外・決定性）と異常系を検証する
# - run/resume は偽の run-probe.sh と静穏ライブラリの差し替えで検証する（oha・Linux 非依存）
# 実行: bash scripts/tests/run-bench-aa-mde-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
AA="${ROOT}/benches/aa-mde.sh"
PY="${ROOT}/benches/lib/aa_mde.py"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
py() { python3 -E "${PY}" "$@"; }
SMALL=(--boot 300 --fp-reps 40 --fp-boot 200 --min-n 2)

# gen <dir> <n_per_arm> <sd> <shift_b> [unsat_every]
gen() {
    python3 -E - "$@" <<'PYEOF'
import json, os, random, sys
d, n, sd, shift = sys.argv[1], int(sys.argv[2]), float(sys.argv[3]), float(sys.argv[4])
unsat = int(sys.argv[5]) if len(sys.argv) > 5 else 0
os.makedirs(d, exist_ok=True)
rng = random.Random(1)
order = []
for p in range(n):
    arms = ["A", "B"]; rng.shuffle(arms); order += arms
with open(os.path.join(d, "sessions.jsonl"), "w") as f:
    for i, arm in enumerate(order):
        pts = []
        for w in (1, 2):
            base = 10.0 * w * (1 + shift if arm == "B" else 1) * rng.lognormvariate(0, sd)
            util = 0.5 if unsat and i % unsat == 0 else 0.97
            pts.append({"workers": w, "conns": 256, "valid": True, "worker_util": util,
                        "server_cpu_us_per_req": base, "rps": 1e5 / base,
                        "machine_cpu_us_per_req": base * 2, "p99_ms": base / 5})
        f.write(json.dumps({"session": i, "arm": arm, "order_index": i, "points": pts}) + "\n")
json.dump({"environment": {"ncpu": 10}, "harness": {"seed": "t"}, "schedule": {}},
          open(os.path.join(d, "meta.json"), "w"))
PYEOF
}
analyze() { py analyze --sessions "$1/sessions.jsonl" --meta "$1/meta.json" --seed t "${SMALL[@]}"; }

# --- 予定表 ---
S1="$(bash "${AA}" --dry-run --sessions-per-arm 10 --seed 5)"
S2="$(bash "${AA}" --dry-run --sessions-per-arm 10 --seed 5)"
check "dry-run はシードで再現する" [ "${S1}" = "${S2}" ]
py schedule --seed 5 --pairs 30 | python3 -E -c '
import json,sys
o=json.load(sys.stdin)["order"]; a="".join(x["arm"] for x in o)
sys.exit(1 if ("AAA" in a or "BBB" in a or a.count("A")!=30) else 0)'
check "予定表は交互順（同系統は 3 連続しない）" [ $? -eq 0 ]

# --- 解析 ---
gen "${TMP}/same" 20 0.01 0
analyze "${TMP}/same" >"${TMP}/same.json"
check "A/A は比約 1 で区間が 1 を含む" python3 -E -c '
import json,sys
d=json.load(open(sys.argv[1])); s=[x for x in d["stages"] if x["n_per_arm"]==d["chosen_stage"]][0]
p=s["points"]["w1c256"]["server_cpu_us_per_req"]
sys.exit(0 if abs(p["ratio"]-1)<0.05 and p["ci_contains_1"] and "false_positive" in p else 1)' "${TMP}/same.json"
analyze "${TMP}/same" >"${TMP}/same2.json"
check "同じ入力・シードで出力がバイト一致" cmp -s "${TMP}/same.json" "${TMP}/same2.json"

gen "${TMP}/shift" 20 0.01 0.10
analyze "${TMP}/shift" | python3 -E -c '
import json,sys
d=json.load(sys.stdin); s=[x for x in d["stages"] if x["n_per_arm"]==d["chosen_stage"]][0]
p=s["points"]["w1c256"]["server_cpu_us_per_req"]
sys.exit(0 if not p["ci_contains_1"] and p["ratio"]>1.05 else 1)'
check "B を 10% ずらすと区間が 1 を含まない" [ $? -eq 0 ]

gen "${TMP}/quiet" 20 0.002 0
analyze "${TMP}/quiet" | python3 -E -c '
import json,sys
d=json.load(sys.stdin); a=d["analysis"]
sys.exit(0 if a["target_reached"] and a["chosen_n_per_arm"]==20 else 1)'
check "低分散は早い段（N=20）で確定する" [ $? -eq 0 ]

gen "${TMP}/noisy" 40 0.15 0
analyze "${TMP}/noisy" | python3 -E -c '
import json,sys
d=json.load(sys.stdin); a=d["analysis"]
sys.exit(0 if (not a["target_reached"]) and a["chosen_n_per_arm"]==40 else 1)'
check "高分散は上限 N=40 に達して未達と出る" [ $? -eq 0 ]

gen "${TMP}/unsat" 20 0.01 0 4
analyze "${TMP}/unsat" | python3 -E -c '
import json,sys
d=json.load(sys.stdin); s=d["stages"][0]["points"]["w1c256"]["server_cpu_us_per_req"]
sys.exit(0 if s["excluded_a"].get("unsaturated",0)>0 else 1)'
check "未飽和の点が除外され件数が出る" [ $? -eq 0 ]

# --- render ---
py render --input "${TMP}/same.json" >"${TMP}/r1.md"
py render --input "${TMP}/same.json" >"${TMP}/r2.md"
check "render は決定的で同一機の限界節を含む" bash -c "cmp -s '${TMP}/r1.md' '${TMP}/r2.md' && grep -q '同一機・同一物理ノードの限界' '${TMP}/r1.md'"

# --- 異常系 ---
bad() { # <名前> <jq 風の python 変換>
    cp -R "${TMP}/same" "${TMP}/bad"
    python3 -E - "${TMP}/bad/sessions.jsonl" "$2" <<'PYEOF'
import sys
p, mode = sys.argv[1], sys.argv[2]
lines = open(p).read().splitlines()
if mode == "abs": lines[0] = lines[0].replace('"valid": true', '"valid": true, "invalid_reason": "/etc/passwd"')
if mode == "key": lines[0] = lines[0].replace('"session"', '"host": 1, "session"')
if mode == "nan": lines[0] = lines[0].replace('"rps": ', '"rps": NaN, "x": ')
if mode == "dup": lines.append(lines[0])
open(p, "w").write("\n".join(lines) + "\n")
PYEOF
    analyze "${TMP}/bad" >/dev/null 2>&1
    local rc=$?
    rm -rf "${TMP}/bad"
    [ "${rc}" -eq 1 ]
}
for m in abs key nan dup; do check "不正入力（${m}）は exit 1" bad "${m}" "${m}"; done
py analyze >/dev/null 2>&1
check "引数不足は exit 2" [ $? -eq 2 ]

# --- run / resume（偽 run-probe・静穏スタブ） ---
cat >"${TMP}/fake-probe.sh" <<'EOS'
#!/usr/bin/env bash
mkdir -p "${OUT_DIR}/raw"
echo "snapshot_loadavg1=0.10" >"${OUT_DIR}/raw/env-before.txt"
cat >"${OUT_DIR}/result.json" <<'J'
{"environment":{"commit":"abc","dirty":"false","kernel":"k","arch":"x","cpu_model":"c","ncpu":10,"virtualization":"v","governor":"g","oha":"o","jq":"j","rustc":"r","tokio":"1","ulimit_n":"1","somaxconn":"1","hostname":"secret"},
 "points":[{"workers":1,"conns":256,"valid":false,"invalid_reason":"x /home/u/..","worker_util":0.95},
 {"workers":2,"conns":256,"valid":true,"invalid_reason":"","worker_util":0.95,"rps":1000,"server_cpu_us_per_req":5.0,"machine_cpu_us_per_req":9.0,"p99_ms":2.0,
  "machine":{"busy_pct":50,"softirq_pct":5,"window_jiffies":1000,"delta_jiffies":{"steal":10}}}]}
J
EOS
cat >"${TMP}/stub-lib.sh" <<'EOS'
LOAD1_MAX=1.0
acquire_exclusive_lock() { return 0; }
release_exclusive_lock() { return 0; }
wait_for_quiescence() { [ ! -e "${AA_TEST_BUSY:-/nonexistent}" ]; }
EOS
printf '#!/bin/sh\nexit 0\n' >"${TMP}/core-bench"
chmod +x "${TMP}/core-bench"
export AA_RUN_PROBE="${TMP}/fake-probe.sh" AA_EXCLUSIVE_LIB="${TMP}/stub-lib.sh" FANDHE_BIN="${TMP}/core-bench"
RD="${TMP}/run"
bash "${AA}" run --run-dir "${RD}" --sessions-per-arm 2 --seed 3 --max-sessions 2 >/dev/null 2>&1
check "run は max-sessions 件だけ実行する" [ "$(grep -c . "${RD}/sessions.jsonl")" -eq 2 ]
touch "${TMP}/busy"
AA_TEST_BUSY="${TMP}/busy" bash "${AA}" resume --run-dir "${RD}" >/dev/null 2>&1
check "静穏未達は BLOCKED(exit 2) で記録して止まる" [ $? -eq 2 ]
bash "${AA}" resume --run-dir "${RD}" >/dev/null 2>&1
check "resume で続きから全件そろう" [ "$(grep -c . "${RD}/sessions.jsonl")" -eq 4 ]
# analyze は最低段 N=20 を要する（min_n 未満の段は評価しない）。20 件/系統の別 run で検証する。
RD2="${TMP}/run2"
bash "${AA}" run --run-dir "${RD2}" --sessions-per-arm 20 --seed 3 --max-sessions 2 >/dev/null 2>&1
AA_TEST_BUSY="${TMP}/busy" bash "${AA}" resume --run-dir "${RD2}" >/dev/null 2>&1
bash "${AA}" resume --run-dir "${RD2}" --max-sessions 100 >/dev/null 2>&1
AA_ANALYZE_ARGS="--min-n 2 --boot 200 --fp-reps 20 --fp-boot 100" bash "${AA}" analyze --run-dir "${RD2}" --out "${TMP}/an.json" >/dev/null 2>&1
check "analyze が blocked.jsonl の件数を blocked_sessions へ反映する" bash -c "jq -e '.analysis.blocked_sessions == 1' '${TMP}/an.json' >/dev/null"
check "meta に許可リスト外の環境項目を含まない" bash -c "! grep -q 'secret\|hostname' '${RD}/meta.json'"
check "記録に絶対パス・.. を含まない" bash -c "! grep -q '/home\|\\.\\.' '${RD}/sessions.jsonl'"
check "steal_pct が計算される" bash -c "grep -q '\"steal_pct\":1' '${RD}/sessions.jsonl'"
bash "${AA}" run --run-dir "${RD}" --sessions-per-arm 2 --seed 3 >/dev/null 2>&1
check "既存 run-dir への run は拒否" [ $? -eq 2 ]
bash "${AA}" resume --run-dir "${TMP}/../x" >/dev/null 2>&1
check ".. を含む run-dir は拒否" [ $? -eq 2 ]

bash "${AA}" extend --run-dir "${RD}" --sessions-per-arm 3 >/dev/null 2>&1
check "extend で予定表を延長できる" bash -c "jq -e '(.order|length) == 6' '${RD}/schedule.json' >/dev/null"
bash "${AA}" resume --run-dir "${RD}" >/dev/null 2>&1
check "延長後の resume で追加分も実行される" [ "$(grep -c . "${RD}/sessions.jsonl")" -eq 6 ]
bash "${AA}" extend --run-dir "${RD}" --sessions-per-arm 3 >/dev/null 2>&1
check "延長は現在値以下を拒否" [ $? -eq 2 ]
# symlink 経由の書き込み拒否
SD="${TMP}/sym"; mkdir -p "${SD}"
echo keep >"${TMP}/victim"; mkdir -p "${SD}/real/bin"; ln -s "${TMP}/victim" "${SD}/real/bin/arm-A"
bash "${AA}" run --run-dir "${SD}/real" --sessions-per-arm 2 --seed 3 >/dev/null 2>&1
check "既存 run-dir（bin/arm-A が symlink）への run は拒否" [ $? -eq 2 ]
check "symlink 先は無傷" [ "$(cat "${TMP}/victim")" = keep ]
ln -s "${RD}" "${SD}/link"
bash "${AA}" resume --run-dir "${SD}/link/sub" >/dev/null 2>&1
check "親が symlink の run-dir は拒否" [ $? -eq 2 ]
rm -f "${RD}/meta.merged.json"; ln -s "${TMP}/victim" "${RD}/meta.merged.json"
bash "${AA}" analyze --run-dir "${RD}" --out "${TMP}/an2.json" >/dev/null 2>&1
check "meta.merged.json が symlink なら analyze 拒否" [ $? -eq 2 ]
check "analyze 拒否後も symlink 先は無傷" [ "$(cat "${TMP}/victim")" = keep ]
rm -f "${RD}/meta.merged.json"
# sessions/ 配下の symlink（子の書き込み先）は resume 拒否
mkdir -p "${RD}/sessions/0099-A"; ln -s "${TMP}/victim" "${RD}/sessions/0099-A/result.json"
bash "${AA}" resume --run-dir "${RD}" >/dev/null 2>&1
check "sessions 配下に symlink があれば resume 拒否" [ $? -eq 2 ]
check "sessions 配下 symlink の先は無傷" [ "$(cat "${TMP}/victim")" = keep ]
rm -rf "${RD}/sessions/0099-A"
# 静穏閾値は run 時の値へ固定
LOAD1_MAX=9.9 bash "${AA}" resume --run-dir "${RD}" >/dev/null 2>&1
check "LOAD1_MAX が run 時と異なる resume は拒否" [ $? -eq 2 ]
bash "${AA}" run --run-dir "${TMP}/zero" --sessions-per-arm 0 --seed 1 >/dev/null 2>&1
check "--sessions-per-arm 0 は拒否" [ $? -eq 2 ]
check "拒否時に schedule.json が残らない" [ ! -e "${TMP}/zero/schedule.json" ]
rm -f "${RD}/meta.merged.json"

# --- 悪意ある schedule（arm / index）の拒否（パス脱出の防止） ---
EVIL="${TMP}/evil"
bash "${AA}" run --run-dir "${EVIL}" --sessions-per-arm 2 --seed 3 --max-sessions 0 >/dev/null 2>&1
mkdir -p "${TMP}/victim-dir"
jq '.order[0].arm = "A/../../../victim"' "${EVIL}/schedule.json" >"${EVIL}/s.tmp" && mv "${EVIL}/s.tmp" "${EVIL}/schedule.json"
py check-schedule --file "${EVIL}/schedule.json" >/dev/null 2>&1
check "py check-schedule は不正 arm を拒否" [ $? -eq 1 ]
bash "${AA}" resume --run-dir "${EVIL}" >/dev/null 2>&1
check "resume は不正 arm の schedule を拒否" [ $? -eq 2 ]
check "不正 arm でも run-dir 外へ書かない" [ ! -e "${TMP}/victim-dir/points.jsonl" ] 
jq '.order[0].arm = "A" | .order[1].index = 7' "${EVIL}/schedule.json" >"${EVIL}/s.tmp" && mv "${EVIL}/s.tmp" "${EVIL}/schedule.json"
py check-schedule --file "${EVIL}/schedule.json" >/dev/null 2>&1
check "py check-schedule は不正 index を拒否" [ $? -eq 1 ]

# --- --min-n は解析段の下限（該当段が無ければ fail-closed） ---
gen "${TMP}/minn" 40 0.002 0
py analyze --sessions "${TMP}/minn/sessions.jsonl" --meta "${TMP}/minn/meta.json" --seed t --boot 200 --fp-reps 20 --fp-boot 100 --min-n 40 >"${TMP}/minn.json"
check "--min-n 40 は N=40 未満の段を評価しない" python3 -E -c '
import json,sys
d=json.load(open(sys.argv[1])); sys.exit(0 if all(s["n_per_arm"]>=40 for s in d["stages"]) else 1)' "${TMP}/minn.json"
py analyze --sessions "${TMP}/minn/sessions.jsonl" --meta "${TMP}/minn/meta.json" --seed t --boot 200 --fp-reps 20 --fp-boot 100 --min-n 45 >/dev/null 2>&1
check "該当する評価段が無ければ fail-closed" [ $? -eq 1 ]

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

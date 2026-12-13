#!/usr/bin/env bash
# benches/spikes/zero-tax/s3/m5-smoke.sh（M5 だけの smoke、#1202）のオフライン・セルフテスト。
# - 偽の bench-reject.sh・静穏確認・lscpu の fixture で run / 再開 / 拒否 / summarize / render を通す
# - Linux・cargo・実サーバに依存しない
# 実行: bash scripts/tests/run-bench-s3-m5-smoke-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SM="${ROOT}/benches/spikes/zero-tax/s3/m5-smoke.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0 FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
jcheck() { if jq -e "${@:3}" "$2" >/dev/null 2>&1; then ok "$1"; else ng "$1"; fi; }
rc() { "$@" >/dev/null 2>&1; echo $?; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
ARMS="base base-aa derived-flags sync-direct s3-time"

# --- fixture: 腕（finalize 済みの形）・トポロジ・静穏確認・偽の bench-reject ---
A="${TMP}/arms"; mkdir -p "${A}/bin"
printf '#!/bin/sh\necho load\n' >"${A}/bin/reject-load"; chmod +x "${A}/bin/reject-load"
man='{"schema":"s3-arms/v1","base":"0000000000000000000000000000000000000000","reject_load_sha256":"'"$(sha_of "${A}/bin/reject-load")"'","arm_order":["base","base-aa","derived-flags","sync-direct","s3-time"],"arms":{}}'
for a in ${ARMS}; do
    mkdir -p "${A}/bin/${a}"; printf '#!/bin/sh\necho %s\n' "${a}" >"${A}/bin/${a}/reject-server"; chmod +x "${A}/bin/${a}/reject-server"
    man="$(jq --arg a "${a}" --arg s "$(sha_of "${A}/bin/${a}/reject-server")" \
        '.arms[$a] = {reject_server_sha256: $s, reject_src: {commit: "c", tree: "1111111111111111111111111111111111111111"}}' <<<"${man}")"
done
echo "${man}" >"${A}/manifest.json"
printf '# CPU,Core,Socket\n0,0,0\n1,1,0\n2,2,0\n3,3,0\n4,0,0\n5,1,0\n6,2,0\n7,3,0\n' >"${TMP}/n4"
cat >"${TMP}/excl.sh" <<'EOF'
wait_for_quiescence() { return "${FAKE_QUIET_RC:-0}"; }
acquire_exclusive_lock() { return 0; }
release_exclusive_lock() { return 0; }
EOF
# 偽の bench-reject.sh: 受け取った環境を記録し、server.log・result.json・summary.json を書く。
# FAKE_NO_WORKER=1 で worker の行を出さない。FAKE_HOT=<腕> でその腕の 400 の負荷生成 CPU を 70.1 にする。
cat >"${TMP}/reject.sh" <<'EOF'
#!/usr/bin/env bash
set -eu
mkdir -p "${OUT_DIR}"
{ echo "RUNS=${RUNS} SWEEP=${CONNECTIONS_SWEEP} DUR=${DURATION_S} WARM=${WARMUP_S} SKIP=${SKIP_BUILD} EXCL=${EXCLUSIVE} SAT=${SAT_SERVER_CPU_PCT:-unset}/${SAT_LOADGEN_CPU_PCT:-unset}/${SAT_RPS_GROWTH_PCT:-unset} SCPU=${SERVER_CPUS} LCPU=${LOADGEN_CPUS} BIN=${REJECT_SERVER_BIN##*/bin/}"; } >>"${FAKE_LOG}"
if [ "${FAKE_NO_WORKER:-0}" = 1 ]; then echo "accept loop thread: main" >"${OUT_DIR}/server.log"; else echo "accept loop thread: tokio-rt-worker" >"${OUT_DIR}/server.log"; fi
arm="$(basename "$(dirname "${REJECT_SERVER_BIN}")")"
python3 -I - "${OUT_DIR}" "${arm}" "${FAKE_HOT:-}" "${FAKE_THR:-70}" <<'PY'
import json, sys
out, arm, hot, thr = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
def sat(srv, lg):
    c = {"server_cpu": {"value": srv, "threshold": 95, "op": "ge", "met": srv >= 95},
         "rps_growth": {"value": 0.5, "threshold": 2, "op": "lt", "met": True},
         "loadgen_cpu": {"value": lg, "threshold": thr, "op": "lt", "met": lg < thr},
         "errors": {"value": 0, "threshold": 0, "op": "eq", "met": True}}
    un = [k for k, v in c.items() if not v["met"]]
    return {"status": "saturated" if not un else "unsaturated", "conditions": c, **({"unsaturated_reasons": un} if un else {})}
cases, paths = [], []
for lt in ("keep_alive", "reconnect_each"):
    s = sat(99.7, 50.0 if lt == "keep_alive" else 68.5)
    cases.append({"id": "m1-reject-bench-health-" + lt.replace("_", "-"), "metric": "M1", "saturation": s})
    paths.append({"path": "healthy", "metric": "M1", "lifetime": lt, "connections": 256, "rps": 1000.0, "cpu_per_request_us": 7.0,
                  "saturated": s["status"] == "saturated", "unsaturated_reasons": s.get("unsaturated_reasons", []), "denominator_saturated": None})
for p in ["gate_401", "gate_403", "gate_429", "not_found_404", "payload_too_large_413", "malformed_400"]:
    re = p in ("payload_too_large_413", "malformed_400")
    s = sat(98.9 if re else 99.7, (70.1 if (hot == arm and p == "malformed_400") else 69.0) if re else 49.0)
    cases.append({"id": "m5-reject-bench-" + p.replace("_", "-"), "metric": "M5", "saturation": s})
    paths.append({"path": p, "metric": "M5", "lifetime": "reconnect_each" if re else "keep_alive", "connections": 256, "rps": 900.0,
                  "cpu_per_request_us": 20.0, "saturated": s["status"] == "saturated", "unsaturated_reasons": s.get("unsaturated_reasons", []),
                  "denominator_saturated": True})
json.dump({"cases": cases}, open(out + "/result.json", "w"))
json.dump({"paths": paths}, open(out + "/summary.json", "w"))
PY
EOF
chmod +x "${TMP}/reject.sh"
export S3_BENCH_REJECT="${TMP}/reject.sh" S3_EXCLUSIVE_LIB="${TMP}/excl.sh" S3_LSCPU_FILE="${TMP}/n4" S3_SMOKE_NO_METADATA=1 FAKE_LOG="${TMP}/child.log"
run() { bash "${SM}" run --arms-dir "${A}" --rounds 3 --seed 1 --server-cpus 0,4 --loadgen-cpus 1-3,5-7 "$@"; }

# --- run ---
: >"${FAKE_LOG}"
SAT_SERVER_CPU_PCT=50 SAT_LOADGEN_CPU_PCT=99 SAT_RPS_GROWTH_PCT=50 run --out-dir "${TMP}/r1" >/dev/null 2>&1
check "run: 5 系統 x 3 ラウンド = 15 セッションを記録する" [ "$(grep -c . "${TMP}/r1/m5.jsonl")" -eq 15 ]
check "run: 子の条件が本番の M5 と同じ（RUNS=1・接続 128 256・10 秒・3 秒・SKIP_BUILD=1・EXCLUSIVE=0）" \
    bash -c '[ "$(grep -c "^RUNS=1 SWEEP=128 256 DUR=10 WARM=3 SKIP=1 EXCL=0 " "$0")" -eq 15 ]' "${FAKE_LOG}"
check "run: 呼び出し元の SAT_* を子へ渡さない（閾値は既定のまま）" bash -c '[ "$(grep -c "SAT=unset/unset/unset" "$0")" -eq 15 ]' "${FAKE_LOG}"
check "run: CPU の割り当てを子へ渡す" bash -c '[ "$(grep -c "SCPU=0,4 LCPU=1-3,5-7" "$0")" -eq 15 ]' "${FAKE_LOG}"
want="$(python3 -E "${ROOT}/benches/lib/s3_measure.py" schedule --seed 1 --rounds 3 --m5-rounds 3 --arms base,base-aa,derived-flags,sync-direct,s3-time | jq -r '.m5[].arm' | tr '\n' ' ')"
check "run: 順序が s3-measure.sh の予定表の M5 部分と同じ" [ "$(jq -r .arm "${TMP}/r1/m5.jsonl" | tr '\n' ' ')" = "${want}" ]
check "run: 子に渡すバイナリが予定の腕のもの" [ "$(sed -E 's/.*BIN=//; s#/reject-server##' "${FAKE_LOG}" | tr '\n' ' ')" = "${want}" ]
jcheck "run: 経路 6 + 分母 2 を条件の値ごと記録する" "${TMP}/r1/m5.jsonl" -s 'all(.[]; (.paths | length) == 8 and all(.paths[]; .server_cpu_pct != null and .loadgen_cpu_pct != null and .thresholds.loadgen_cpu == 70))'
jcheck "run: env.json に commit・CPU の割り当て・バイナリの sha256 を残す" "${TMP}/r1/env.json" \
    '.harness.commit != null and .cpus.server == "0,4" and (.binaries.reject_server_sha256 | length) == 5 and .harness.child_env.RUNS == 1'

# --- 再開・拒否 ---
: >"${FAKE_LOG}"
run --out-dir "${TMP}/r1" >/dev/null 2>&1
check "再開: 記録済みのセッションは測り直さない" [ ! -s "${FAKE_LOG}" ]
check "再開: シードが違う既存の out-dir は拒否（exit 1）" [ "$(rc bash "${SM}" run --arms-dir "${A}" --out-dir "${TMP}/r1" --rounds 3 --seed 2 --server-cpus 0,4 --loadgen-cpus 1-3,5-7)" -eq 1 ]
: >"${FAKE_LOG}"
check "worker の行が無いサーバは止める（exit 1）" [ "$(FAKE_NO_WORKER=1 rc run --out-dir "${TMP}/r2")" -eq 1 ]
check "worker の行が無いセッションは記録しない" [ ! -s "${TMP}/r2/m5.jsonl" ]
: >"${FAKE_LOG}"
check "SMT の兄弟がまたがる割り当ては拒否（exit 2）" [ "$(rc bash "${SM}" run --arms-dir "${A}" --out-dir "${TMP}/r3" --rounds 3 --seed 1 --server-cpus 0-3 --loadgen-cpus 4-7)" -eq 2 ]
check "トポロジ検査で拒否したら子を呼ばない" [ ! -s "${FAKE_LOG}" ]
check "静穏未達は BLOCKED（exit 2）" [ "$(FAKE_QUIET_RC=1 rc run --out-dir "${TMP}/r4")" -eq 2 ]
cp -R "${A}" "${TMP}/arms-bad"; echo x >>"${TMP}/arms-bad/bin/s3-time/reject-server"
check "manifest と sha256 が違う reject-server は拒否（exit 1）" \
    [ "$(rc bash "${SM}" run --arms-dir "${TMP}/arms-bad" --out-dir "${TMP}/r5" --rounds 3 --seed 1 --server-cpus 0,4 --loadgen-cpus 1-3,5-7)" -eq 1 ]

# --- summarize / render ---
bash "${SM}" summarize --out-dir "${TMP}/r1" --out "${TMP}/s1.json" >/dev/null 2>&1
jcheck "summarize: 全セッションが条件を満たせば all_cpu_conditions_met" "${TMP}/s1.json" \
    '.overall.all_cpu_conditions_met == true and .overall.usable == 90 and .overall.total == 90 and .overall.loadgen_cpu_pct_max == 69 and .overall.loadgen_margin_pt == 1'
FAKE_HOT=sync-direct run --out-dir "${TMP}/r6" >/dev/null 2>&1
bash "${SM}" summarize --out-dir "${TMP}/r6" --out "${TMP}/s6.json" >/dev/null 2>&1
jcheck "summarize: 70% を超えたセッションを違反として残す（分母の判定とは別に数える）" "${TMP}/s6.json" \
    '.overall.all_cpu_conditions_met == false and (.overall.violations | length) == 3 and all(.overall.violations[]; .arm == "sync-direct" and .path == "malformed_400") and .overall.loadgen_margin_pt == -0.1 and .paths.malformed_400.usable == 12'
FAKE_THR=80 run --out-dir "${TMP}/r7" --max-sessions 1 >/dev/null 2>&1
check "summarize: 閾値が既定でない記録は集計しない（exit 1）" [ "$(rc bash "${SM}" summarize --out-dir "${TMP}/r7" --out "${TMP}/s7.json")" -eq 1 ]
run --out-dir "${TMP}/r8" --max-sessions 4 >/dev/null 2>&1
bash "${SM}" summarize --out-dir "${TMP}/r8" --out "${TMP}/s8.json" >/dev/null 2>&1
jcheck "summarize: 予定に届かない記録は条件を満たしたと扱わない" "${TMP}/s8.json" '.overall.all_cpu_conditions_met == false and .sessions.recorded == 4'
echo '{"conclusion":["追記の行"],"sections":[["時間と費用",["約 1 時間"]]]}' >"${TMP}/notes.json"
bash "${SM}" summarize --out-dir "${TMP}/r6" --out "${TMP}/s9.json" --notes "${TMP}/notes.json" >/dev/null 2>&1
MD="$(bash "${SM}" render --input "${TMP}/s9.json" 2>&1)"
check "render: 判定に使える件数・余裕・違反の表・注記を出す" bash -c 'grep -q "\*\*87 / 90\*\*" <<<"$0" && grep -q "\-0.10 ポイント" <<<"$0" && grep -q "条件を外れた経路×セッション" <<<"$0" && grep -q "## 時間と費用" <<<"$0" && grep -q "追記の行" <<<"$0" && grep -q "混ぜない" <<<"$0"' "${MD}"

if command -v shellcheck >/dev/null 2>&1; then
    shellcheck -S warning "${SM}" "${BASH_SOURCE[0]}" >/dev/null 2>&1 && ok "shellcheck" || ng "shellcheck"
else
    ng "shellcheck が無い"
fi
echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

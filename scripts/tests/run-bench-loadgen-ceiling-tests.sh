#!/usr/bin/env bash
# run-bench-loadgen-ceiling-tests.sh: benches/loadgen-ceiling.sh のオフライン検査（ci.yml の unsafe-triage ジョブから呼ばれる。イシュー #1089）。
# - 合成した client.out / server.log で assemble・render の判定を確かめる。gcloud・oha・実サーバは使わない
# - 終了コード: 0 全 PASS / 1 FAIL あり
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="${ROOT}/benches/loadgen-ceiling.sh"
VAL="${ROOT}/benches/validate-result.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0; FAIL=0; SKIP=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }
skip() { SKIP=$((SKIP + 1)); echo "SKIP: $1"; }
expect_rc() { [ "$2" -eq "$1" ] && ok "$3" || ng "$3（期待 $1、実際 $2）"; }
CAN_VALIDATE=0
python3 -E -c 'import jsonschema, referencing' >/dev/null 2>&1 && CAN_VALIDATE=1

# gen <シナリオ> <dir>: saturated | loadgen | nosamples | errors | leak
gen() {
python3 -I - "$1" "$2" <<'PY'
import json, sys
sc, d = sys.argv[1], sys.argv[2]
BASE = 1_800_000_000_000
LOCK = "a" * 64
COMMIT = "b" * 40
conns = [64, 128, 256]
# シナリオごとの (サーバ busy 割合, 生成機 CPU%, RPS の列)
RPS = {64: 100000, 128: 180000, 256: 181000}
srv_busy = 0.97 if sc != "loadgen" else 0.60
lg = 40.0 if sc != "loadgen" else 85.0
pts, windows = [], []
t = BASE
for w in (1, 8):
    for c in conns:
        for run in (1, 2):
            t0, t1 = t, t + 15000
            windows.append((t0, t1, w))
            rps = RPS[c] * (w if w == 1 else 1) / (8 if w == 1 else 1) + run
            p = {"workers": w, "model": "closed", "conns": c, "rate": None, "t0_ms": t0, "t1_ms": t1, "rps": rps,
                 "non_2xx": 0, "conn_errors": 3 if (sc == "errors" and w == 8 and c == 128) else 0,
                 "lat": {"p50_us": 100, "p90_us": 200, "p99_us": 300, "p999_us": 400, "max_us": 900, "count": 1000},
                 "lg_cpu_pct": lg, "lg_max_core_pct": 90.0}
            pts.append(p)
            t += 20000
t0, t1 = t, t + 15000
windows.append((t0, t1, 8))
pts.append({"workers": 8, "model": "open", "conns": 1024, "rate": 90000, "t0_ms": t0, "t1_ms": t1, "rps": 89500,
            "non_2xx": 0, "conn_errors": 0, "lat": {"p50_us": 100, "p90_us": 200, "p99_us": 300, "p999_us": 400, "max_us": 900, "count": 1000},
            "lg_cpu_pct": lg, "lg_max_core_pct": 70.0})
end = t1 + 5000
cm = [{"kind": "client", "nproc": 8, "machine_type": "c3-standard-8", "oha_version": "oha 1.14.0", "commit": COMMIT, "dirty": False,
       "started_at": "2026-12-12T00:00:00Z", "clock_offset_s": None,
       "args": {"conns_list": "64 128 256", "duration_s": 15, "warmup_s": 3, "runs": 2, "open_connections": 1024, "workers_list": "1 8"}}]
lines = ["LGC-META " + json.dumps(m) for m in cm] + ["LGC-POINT " + json.dumps(p) for p in pts]
if sc == "leak":
    lines.append("LGC-POINT " + json.dumps(dict(pts[0], t0_ms=1)))
lines.append("LGC-META " + json.dumps({"kind": "client_done", "finished_at": "2026-12-12T01:00:00Z"}))
open(d + "/client.out", "w").write("\n".join(lines) + "\nnoise line\n")
sm = {"kind": "server", "nproc": 8, "machine_type": "c3-standard-8", "workers_list": "1 8", "port_base": 3100,
      "cargo_lock_sha256": LOCK, "profile": {"lto": "fat", "codegen_units": 16, "opt_level": "3", "panic": "unwind"},
      "rustflags": "", "target_triple": "x86_64-unknown-linux-gnu", "clock_offset_s": None, "started_at": "2026-12-12T00:00:00Z"}
srv = ["LGC-META " + json.dumps(sm), "LGC-READY"]
if sc != "nosamples":
    u = n = s = i = w_ = irq = sirq = st = 0
    ms = BASE - 5000
    while ms <= end:
        hit = [wk for a, b, wk in windows if a <= ms <= b]
        busy = (0.15 if hit[0] == 1 else srv_busy) if hit else 0.0
        tot = 800
        b = int(tot * busy)
        u += b * 6 // 10; s += b * 3 // 10; sirq += b - b * 6 // 10 - b * 3 // 10; i += tot - b
        srv.append("LGC-CPU %d %d %d %d %d %d %d %d %d" % (ms, u, n, s, i, w_, irq, sirq, st))
        ms += 1000
open(d + "/server.log", "w").write("\n".join(srv) + "\n")
mf = lambda v: {"status": "ok", "value": v}
um = lambda r: {"status": "unavailable", "reason": r}
man = {"host": {"kernel_release": mf("6.8.0-gcp"), "cpu_model": mf("Intel Xeon"), "microcode": um("cpuinfo に microcode 行なし")},
       "cpu_power": {"governor": um("存在しない"), "turbo": um("x"), "cstate_kernel_args": mf([]), "cstate_states": um("y"),
                     "smt_control": mf("on"), "smt_active": mf("1")},
       "nic": {"driver": mf("gve"), "mtu": mf("1460")}, "irq_numa": {"numa_nodes": mf([{"node": "node0", "cpulist": "0-7"}])},
       "build": {"rustc": mf("rustc 1.90.0")}, "sysctl": {"net.core.rmem_max": mf("212992")}, "limits": {"somaxconn": mf("4096")},
       "tools": {"oha": mf("oha 1.14.0"), "jq": mf("jq-1.7")}}
if sc == "leak":
    man["host"]["kernel_release"] = mf("6.8.0 on 10.128.0.5")
json.dump(man, open(d + "/env-manifest-server.json", "w"))
json.dump({"unavailable": {"reason": "env-manifest 未導入"}}, open(d + "/env-manifest-client.json", "w"))
PY
}

mk() { mkdir -p "${TMP}/$1"; gen "$1" "${TMP}/$1"; }
asm() { bash "${SCRIPT}" assemble --run-dir "${TMP}/$1" --out "${TMP}/$1.json" >"${TMP}/$1.log" 2>&1; }

# (1) 入力検証
bash "${SCRIPT}" bogus >/dev/null 2>&1; expect_rc 2 $? "未知のサブコマンドは exit 2"
for ip in 8.8.8.8 example.com "10.0.0.1;rm" "" "::1" 172.32.0.1 300.1.1.1 010.8.8.8 172.016.0.1; do
    BENCH_SERVER_IP="${ip}" bash "${SCRIPT}" client >/dev/null 2>&1; expect_rc 2 $? "client: 不正な IP を拒否 [${ip}]"
done
for v in "DURATION=0" "DURATION=abc" "RUNS=0" "CONNS_LIST=0" "CONNS_LIST=a" "PORT_BASE=80" "MAX_STAGES=11"; do
    env "${v}" BENCH_SERVER_IP=10.0.0.1 bash "${SCRIPT}" client --dry-run >/dev/null 2>&1; expect_rc 2 $? "client: 不正な設定を拒否 [${v}]"
done
bash "${SCRIPT}" client --dry-run >"${TMP}/dry.txt" 2>&1; expect_rc 0 $? "client --dry-run は IP なしで通る"
grep -q 'oha -z 15s -c 64' "${TMP}/dry.txt" && ok "dry-run: oha コマンド列が出る" || ng "dry-run: コマンド列"
grep -Eq '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+' "${TMP}/dry.txt" && ng "dry-run: IP が出ている" || ok "dry-run: IP を出さない"
bash "${SCRIPT}" server --bind 8.8.8.8 --dry-run >/dev/null 2>&1; expect_rc 2 $? "server: 公開 IP の bind を拒否"
bash "${SCRIPT}" server --bind 0.0.0.0 --dry-run >/dev/null 2>&1; expect_rc 2 $? "server: 0.0.0.0 の bind を拒否"
bash "${SCRIPT}" server --bind 010.8.8.8 --dry-run >/dev/null 2>&1; expect_rc 2 $? "server: 先頭ゼロの bind を拒否"
bash "${SCRIPT}" server --bind 127.0.0.1 --dry-run >/dev/null 2>&1; expect_rc 0 $? "server: 127.0.0.1 の dry-run は通る"

# (2) assemble の各シナリオ
mk saturated; asm saturated; expect_rc 0 $? "assemble saturated"
J="${TMP}/saturated.json"
jq -e '[.cases[] | select(.id=="epoll-w8")][0] | .saturation.status=="saturated" and .result.rps > 0 and .load.connections==128 and .saturation.conditions.rps_growth.compared_with_connections==256' "${J}" >/dev/null \
    && ok "saturated: w8 が飽和・評価点は伸びが 3% 未満の最初の点" || ng "saturated: 判定"
jq -e '[.cases[] | select(.id=="epoll-w8")][0] | (.result.cpu_per_request_us - (.saturation.conditions.server_cpu.value/100*8/.result.rps*1e6)) | fabs < 0.05' "${J}" >/dev/null \
    && ok "saturated: cpu_per_request_us が式どおり" || ng "saturated: cpu_per_request_us"
jq -e '[.cases[] | select(.id=="epoll-w1")][0].saturation.unsaturated_reasons | index("server_cpu")' "${J}" >/dev/null && ok "w1 は server_cpu 未達" || ng "w1 の理由"
jq -e '[.cases[] | select(.load.model=="open")][0] | .saturation.status=="unsaturated" and (.saturation.conditions.rps_growth.unavailable_reason|length>0) and .result==null and .latency.corrected_for_coordinated_omission' "${J}" >/dev/null \
    && ok "開ループの段は常に unsaturated で理由付き" || ng "開ループの段"
jq -e '.environment.microcode.unavailable.reason and .environment.machine_types.client=="c3-standard-8" and .environment.loadgen.kernel.unavailable and .environment.server_nproc==8' "${J}" >/dev/null \
    && ok "環境: 取得不可は理由付き、loadgen・machine_types が入る" || ng "環境の写像"
[ "$(jq '[.. | strings | select(test("^[0-9]+(\\.[0-9]+){3}$"))] | length' "${J}")" = 0 ] && ok "出力に IP がない" || ng "IP 混入"
if [ ${CAN_VALIDATE} -eq 1 ]; then bash "${VAL}" "${J}" >/dev/null 2>&1; expect_rc 0 $? "saturated: スキーマ検証"; else skip "スキーマ検証（jsonschema なし）"; fi

mk loadgen; asm loadgen; expect_rc 0 $? "assemble loadgen"
jq -e '[.cases[] | select(.id=="epoll-w8")][0] | .saturation.unsaturated_reasons | index("loadgen_cpu")' "${TMP}/loadgen.json" >/dev/null && ok "loadgen: 理由に loadgen_cpu" || ng "loadgen 理由"
if [ ${CAN_VALIDATE} -eq 1 ]; then bash "${VAL}" "${TMP}/loadgen.json" >/dev/null 2>&1; expect_rc 0 $? "loadgen: スキーマ検証"; fi

mk nosamples; asm nosamples; expect_rc 0 $? "assemble nosamples"
jq -e '[.cases[] | select(.id=="epoll-w8")][0].saturation.conditions.server_cpu | .value==null and .met==false and (.unavailable_reason|length>0)' "${TMP}/nosamples.json" >/dev/null \
    && ok "nosamples: server_cpu は null + 理由で未飽和" || ng "nosamples"
if [ ${CAN_VALIDATE} -eq 1 ]; then bash "${VAL}" "${TMP}/nosamples.json" >/dev/null 2>&1; expect_rc 0 $? "nosamples: スキーマ検証"; fi

mk errors; asm errors; expect_rc 0 $? "assemble errors"
jq -e '[.cases[] | select(.id=="epoll-w8")][0].saturation.conditions.errors | .met==false and .value==(.non_2xx+.conn_errors) and .value>0' "${TMP}/errors.json" >/dev/null \
    && ok "errors: value が non_2xx + conn_errors と一致" || ng "errors"

# (3) 機密の混入は fail-closed
mk leak; asm leak; expect_rc 1 $? "leak: IP 混入は exit 1"
[ ! -e "${TMP}/leak.json" ] && ok "leak: 出力ファイルを作らない" || ng "leak: 出力あり"
mkdir -p "${TMP}/empty"; : >"${TMP}/empty/client.out"; : >"${TMP}/empty/server.log"; asm empty; expect_rc 1 $? "マーカーなしは exit 1"

# (4) render
bash "${SCRIPT}" render --input "${J}" >"${TMP}/r1.md" 2>&1; expect_rc 0 $? "render saturated"
bash "${SCRIPT}" render --input "${J}" >"${TMP}/r2.md" 2>&1
cmp -s "${TMP}/r1.md" "${TMP}/r2.md" && ok "render は決定的" || ng "render 非決定"
grep -q '生成機に余裕あり' "${TMP}/r1.md" && ok "render: 余裕ありの文言" || ng "render: 余裕あり"
bash "${SCRIPT}" render --input "${TMP}/loadgen.json" >"${TMP}/r3.md" 2>&1
grep -q '生成機律速' "${TMP}/r3.md" && grep -q 'c3-standard-16' "${TMP}/r3.md" && ok "render: 生成機律速と提案" || ng "render: 律速"
bash "${SCRIPT}" render --input "${TMP}/nosamples.json" >"${TMP}/r4.md" 2>&1
grep -q '判定不能' "${TMP}/r4.md" && ok "render: 判定不能" || ng "render: 判定不能"

# (5) 構文
bash -n "${SCRIPT}" && ok "bash -n" || ng "bash -n"
python3 -m py_compile "${ROOT}/benches/lib/loadgen_ceiling.py" && ok "py_compile" || ng "py_compile"
if command -v shellcheck >/dev/null 2>&1; then
    shellcheck -S warning -x "${SCRIPT}" "${BASH_SOURCE[0]}" >/dev/null 2>&1 && ok "shellcheck" || ng "shellcheck"
else skip "shellcheck なし"; fi

echo "結果: PASS=${PASS} FAIL=${FAIL} SKIP=${SKIP}"
[ "${FAIL}" -eq 0 ]

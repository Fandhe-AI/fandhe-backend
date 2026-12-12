#!/usr/bin/env bash
# bench-adversarial.sh のオフライン・セルフテスト（cargo・oha・外部ネットワーク非依存）。
# - ガード（シェル・クライアント）・assemble の集約・time_to_close の計測を検証する
# - 終了コード: 0 全 PASS / 1 失敗
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1" >&2; }

export CARGO_TARGET_DIR="${TMP}/target"
# shellcheck source=../../benches/bench-adversarial.sh
source "${ROOT}/benches/bench-adversarial.sh"
set +e
CLIENT="${ROOT}/benches/lib/adversarial_client.py"
PY=(python3 -B -I -E)

# (a) シェルのガード
for h in 0.0.0.0 10.0.0.1 192.168.1.1 localhost example.com :: ::ffff:127.0.0.1 "" 127.0.0.256 8.8.8.8; do
    if assert_loopback_host "${h}" 2>/dev/null; then ng "guard: ${h:-<empty>} が通過した"; else ok "guard 拒否: ${h:-<empty>}"; fi
done
for h in 127.0.0.1 127.1.2.3 ::1; do
    if assert_loopback_host "${h}" 2>/dev/null; then ok "guard 通過: ${h}"; else ng "guard: ${h} が拒否された"; fi
done

# (b) クライアントのガード（接続前に exit 2）
for h in 10.0.0.1 localhost ::ffff:127.0.0.1 0.0.0.0; do
    "${PY[@]}" "${CLIENT}" attack --pattern connection_hold --host "${h}" --port 9 --connections 1 \
        --out "${TMP}/x.json" >/dev/null 2>&1
    rc=$?
    if [ "${rc}" -eq 2 ] && [ ! -e "${TMP}/x.json" ]; then ok "client guard: ${h}"; else ng "client guard: ${h} rc=${rc}"; fi
done

"${PY[@]}" "${CLIENT}" attack --pattern slowloris --host 127.0.0.1 --port 9 --connections 0 \
    --out "${TMP}/z.json" >/dev/null 2>&1
rc=$?
if [ "${rc}" -eq 2 ] && [ ! -e "${TMP}/z.json" ]; then ok "client: connections=0 拒否"; else ng "client: connections=0 rc=${rc}"; fi
for v in ATTACK_CONNECTIONS HOLD_CONNECTIONS; do
    env "${v}=0" QUICK=1 bash "${ROOT}/benches/bench-adversarial.sh" >/dev/null 2>&1
    rc=$?
    if [ "${rc}" -eq 2 ]; then ok "script: ${v}=0 拒否"; else ng "script: ${v}=0 rc=${rc}"; fi
done

# (d) 一定時間後に閉じるダミーサーバで time_to_close を測る
cat >"${TMP}/dummy.py" <<'PY'
import socket, sys, threading, time
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", 0)); s.listen(16)
print(s.getsockname()[1], flush=True)
def h(c):
    time.sleep(float(sys.argv[1])); c.close()
while True:
    c, _ = s.accept(); threading.Thread(target=h, args=(c,), daemon=True).start()
PY
run_dummy() { # $1=閉じるまでの秒数。ポートを PORT へ
    : >"${TMP}/port"
    python3 -B -I "${TMP}/dummy.py" "$1" >"${TMP}/port" &
    DPID=$!
    for _ in $(seq 1 50); do [ -s "${TMP}/port" ] && break; sleep 0.1; done
    PORT="$(cat "${TMP}/port")"
}
run_dummy 1
"${PY[@]}" "${CLIENT}" attack --pattern connection_hold --host 127.0.0.1 --port "${PORT}" --connections 3 \
    --close-wait-max 10 --out "${TMP}/hold.json" >/dev/null
kill "${DPID}" 2>/dev/null; wait "${DPID}" 2>/dev/null
c="$(jq -r '.closed' "${TMP}/hold.json")"; m="$(jq -r '.close_ms_max' "${TMP}/hold.json")"
if [ "${c}" = "3" ] && awk "BEGIN{exit !(${m} >= 900 && ${m} < 3000)}"; then ok "time_to_close 計測 (${m}ms)"; else ng "time_to_close: closed=${c} max=${m}"; fi

run_dummy 30
"${PY[@]}" "${CLIENT}" attack --pattern connection_hold --host 127.0.0.1 --port "${PORT}" --connections 2 \
    --close-wait-max 2 --out "${TMP}/nc.json" >/dev/null
kill "${DPID}" 2>/dev/null; wait "${DPID}" 2>/dev/null
if [ "$(jq -r '.not_closed' "${TMP}/nc.json")" = "2" ]; then ok "打ち切り経路 (not_closed=2)"; else ng "打ち切り経路"; fi

# (c) assemble: 合成した raw から 4 パターン・3 値が揃う
RD="${TMP}/run"
mkdir -p "${RD}"
patterns='[]'
for p in slowloris unread_pipelining huge_headers connection_hold; do
    cid="m4-core-${p//_/-}"
    mkdir -p "${RD}/raw/${cid}"
    nc=0; mx=120.5
    if [ "${p}" = "slowloris" ]; then nc=2; mx=null; fi
    for t in 1 2 3; do
        # finished_epoch は常に窓の後（2000）。接続が実際に開いていた区間だけを変える
        # （huge_headers 相当: 全接続が 1200 で閉じた後も再接続失敗でタスクだけ生き続ける）
        alive_end=2000; [ "${p}" = connection_hold ] && [ "${t}" = 3 ] && alive_end=1200
        jq -n --arg p "${p}" --argjson nc "${nc}" --argjson mx "${mx}" --argjson fin 2000 --argjson ae "${alive_end}" \
            '{pattern:$p,connections:4,pipeline_depth:1,closed:(4-$nc),not_closed:$nc,connect_errors:0,close_wait_max_s:15,elapsed_s:1,close_ms_max:$mx,close_ms_p50:1,first_response_status:{},ready_epoch:1000,finished_epoch:$fin,last_alive_epoch:$ae,alive_intervals:[[1000,$ae]]}' \
            >"${RD}/raw/${cid}/attack-${t}.json"
        jq -n --argjson m "$((3000 + t * 100))" '{idle_kib:2000,max_kib:$m,method:"vmhwm"}' >"${RD}/raw/${cid}/rss-${t}.json"
        jq -n '{summary:{slowest:0.002},latencyPercentiles:{p50:0.0001,p90:0.0002,p99:0.0003,"p99.9":0.0004},statusCodeDistribution:{"200":10}}' \
            >"${RD}/raw/${cid}/victim-${t}.json"
        echo '{"start_epoch":1100,"end_epoch":1500}' >"${RD}/raw/${cid}/victim-${t}.window.json"
    done
    # huge_headers の 2 試行目だけ被害者が全滅
    [ "${p}" = "huge_headers" ] && echo '{"error":"oha 失敗"}' >"${RD}/raw/${cid}/victim-2.json"
    patterns="$(jq -c --arg p "${p}" '. + [{pattern:$p,trials:[1,2,3]}]' <<<"${patterns}")"
done
U='{"unavailable":{"reason":"t"}}'
jq -n --argjson pt "${patterns}" --argjson u "${U}" '{
  schema:"fandhe-bench-result",schema_version:"1.0",target_name:"core",victim_duration_s:3,patterns:$pt,
  documented_worst_case:{connection_hold:123456},
  run:{id:"20261201T000000Z-0123456789ab-adversarial",started_at:"2026-12-01T00:00:00Z",finished_at:"2026-12-01T00:01:00Z",commit_sha:("0"*40),dirty:false},
  harness:{script:"benches/bench-adversarial.sh",load_tool:{name:"oha",version:"1"},args:{mode:"quick"}},
  environment:{kernel:"k",microcode:$u,cpu_model:$u,governor:$u,turbo:$u,cstate:$u,smt:$u,nic:$u,numa:$u,rustc:$u,sysctl:{},tool_versions:{}},
  targets:[{name:"core",kind:"fandhe",version:"w",source:"s",lockfile:{path:"Cargo.lock",sha256:("0"*64)},
    build:{profile:"release",lto:"true",codegen_units:16,opt_level:"3",panic:"unwind",rustflags:"",target_triple:"h"},
    features:[],limits:{},limits_golden:{status:"not_applicable",reason:"r"},response_headers:{date:true,content_type:"x"}}]}' >"${RD}/meta.json"
if "${PY[@]}" "${CLIENT}" assemble --run-dir "${RD}" && jq -e '
    (.cases | length) == 4
    and ([.cases[].result.pattern] | sort) == ["connection_hold","huge_headers","slowloris","unread_pipelining"]
    and (.cases[] | select(.id=="m4-core-slowloris") | .result.time_to_close_ms | has("unavailable"))
    and (.cases[] | select(.id=="m4-core-unread-pipelining") | .result.time_to_close_ms == 120.5)
    and (.cases[] | select(.id=="m4-core-unread-pipelining") | .result.rss_max_kib == 3200)
    and (.cases[] | select(.id=="m4-core-huge-headers") | .result.victim_p99_us | has("unavailable"))
    and (.cases[] | select(.id=="m4-core-connection-hold") | .result.victim_p99_us | has("unavailable"))
    and (.cases[] | select(.id=="m4-core-unread-pipelining") | .result.victim_p99_us == 300)
    and (.cases[] | select(.id=="m4-core-connection-hold") | .result.documented_worst_case_bytes == 123456)
    and ([.cases[].raw[].path] | all(test("^raw/[a-z0-9-]+/[a-z0-9.-]+$")))' "${RD}/result.json" >/dev/null; then
    ok "assemble: 4 パターン・3 値・unavailable 優先・中央値"
else
    ng "assemble"
fi
# fail-closed: last_alive_epoch / alive_intervals が無い・不正な試行は被害者計測を採用しない
for bad in missing malformed; do
    RD2="${TMP}/run-${bad}"
    cp -R "${RD}" "${RD2}"
    for t in 1 2 3; do
        f="${RD2}/raw/m4-core-unread-pipelining/attack-${t}.json"
        if [ "${bad}" = missing ]; then jq 'del(.last_alive_epoch, .alive_intervals)' "${f}" >"${f}.n"
        else jq '.alive_intervals = "x" | .last_alive_epoch = null' "${f}" >"${f}.n"; fi
        mv "${f}.n" "${f}"
    done
    if "${PY[@]}" "${CLIENT}" assemble --run-dir "${RD2}" && jq -e '
        (.cases[] | select(.id=="m4-core-unread-pipelining") | .result.victim_p99_us | has("unavailable"))' \
        "${RD2}/result.json" >/dev/null; then ok "assemble: 保持区間が ${bad} なら被害者計測を不採用"; else ng "assemble: 保持区間 ${bad}"; fi
done
if python3 -B -I -c 'import jsonschema' 2>/dev/null && [ -f "${ROOT}/benches/schema/bench-result-v1.schema.json" ]; then
    if python3 -B -I - "${ROOT}/benches/schema/bench-result-v1.schema.json" "${RD}/result.json" <<'PY'
import json, sys, jsonschema
jsonschema.Draft202012Validator(json.load(open(sys.argv[1]))).validate(json.load(open(sys.argv[2])))
PY
    then ok "assemble: スキーマ v1 検証"; else ng "assemble: スキーマ v1 検証"; fi
else
    echo "SKIP: スキーマ検証（jsonschema またはスキーマ未導入）"
fi

echo "PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

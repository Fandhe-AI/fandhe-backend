#!/usr/bin/env bash
# benches/aa-mde.sh の 2 台構成（serve/drive/assemble/build-arms）と aa_mde_v2.py のオフライン・セルフテスト（イシュー #1090）。
# - 127.0.0.1 上で serve と drive を実際に通信させる。/proc・oha・wrk・cargo・nm はスタブ（Linux・実機非依存）
# - 手動専用（CI 未配線）。実行: bash scripts/tests/run-bench-aa-mde-2host-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
AA="${ROOT}/benches/aa-mde.sh"
PY2="${ROOT}/benches/lib/aa_mde_v2.py"
TMP="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null; rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
rc() { "$@" >/dev/null 2>&1; echo $?; }

# --- 回帰: v1 の出力は不変 ---
python3 -E "${ROOT}/benches/lib/aa_mde.py" render --input "${ROOT}/benches/reports/issue1073-aa-mde.json" | cmp -s - "${ROOT}/benches/reports/issue1073-aa-mde.md"
check "v1 の render は #1073 のレポートとバイト一致" [ $? -eq 0 ]
S1="$(bash "${AA}" --dry-run --sessions-per-arm 5 --seed 7)"
check "2 系統の予定表は従来どおり A/B のみ" bash -c "! grep -q A2 <<<'${S1//\'/}'"
A3="$(python3 -E "${ROOT}/benches/lib/aa_mde.py" schedule --seed 7 --pairs 5 --arms A,A2,B)"
check "3 系統の予定表は各ブロックに全系統を含む" python3 -E -c '
import json,sys
o=json.loads(sys.argv[1])["order"]
sys.exit(0 if len(o)==15 and all(sorted(x["arm"] for x in o if x["pair"]==p)==["A","A2","B"] for p in range(5)) else 1)' "${A3}"

# --- スタブ ---
PR="${TMP}/proc"
mkdir -p "${PR}/0"
echo "0.10 0.10 0.10 1/1 1" >"${PR}/loadavg"
echo "cpu  1000 0 1000 100000 0 0 0 0 0 0" >"${PR}/stat"
echo "0 (x) S 1 1 1 0 0 0 0 0 0 0 1000 0 0 0" >"${PR}/0/stat"
mkdir -p "${PR}/sys/kernel/random" && echo "11111111-2222" >"${PR}/sys/kernel/random/boot_id"
cat >"${TMP}/oha" <<'PYEOF'
#!/usr/bin/env python3
import json, os, random, sys
pr = os.environ["FANDHE_BACKEND_AA_PROC_ROOT"]
r = random.Random(os.urandom(4))
def bump(path, fn):
    t = open(path).read(); open(path, "w").write(fn(t))
bump(pr + "/0/stat", lambda t: t.replace(" 1000 0 0 0", " %d 0 0 0" % (int(t.split(")")[1].split()[11]) + 1000 + r.randint(0, 20))) if False else
     "0 (x) S 1 1 1 0 0 0 0 0 0 0 %d 0 0 0\n" % (int(t.split(")")[1].split()[11]) + 1000 + r.randint(0, 20)))
def stat(t):
    v = t.split()[1:]; v = [int(x) for x in v]; v[0] += 2000; v[3] += 4000
    return "cpu  " + " ".join(map(str, v)) + "\n"
bump(pr + "/stat", stat)
rate = float(sys.argv[sys.argv.index("-q") + 1]) if "-q" in sys.argv else 0
print(json.dumps({"summary": {"requestsPerSec": rate * 0.99 if rate else 1e5}, "statusCodeDistribution": {"200": 1000},
                  "latencyPercentiles": {"p99": 0.002}}))
PYEOF
chmod +x "${TMP}/oha"
BIN="${TMP}/bin"
mkdir -p "${BIN}"
cat >"${BIN}/arm-A" <<'PYEOF'
#!/usr/bin/env python3
import os, socket, time
h, p = os.environ["BIND_ADDR"].split(":")
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((h, int(p))); s.listen(8)
while True:
    time.sleep(1)
PYEOF
cp "${BIN}/arm-A" "${BIN}/arm-A2"
{ cat "${BIN}/arm-A"; echo "# b"; } >"${BIN}/arm-B"
chmod +x "${BIN}"/arm-*
export FANDHE_BACKEND_AA_PROC_ROOT="${PR}" AA_OHA="${TMP}/oha"
PORT=$((20000 + RANDOM % 20000))
# shellcheck disable=SC2054  # カンマは arms の値の一部
COMMON=(--seed t --arms A,A2,B --pairs 20 --nonce 0123456789abcdef)

# --- E2E: serve / drive / assemble / analyze / render ---
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --data-port-base $((PORT + 1)) --bin-dir "${BIN}" "${COMMON[@]}" --max-seconds 300 >"${TMP}/server.log" 2>&1 &
SPID=$!
sleep 1
bash "${AA}" drive --server 127.0.0.1 --port "${PORT}" "${COMMON[@]}" --points 1x4 --duration 1 --warmup 0 >"${TMP}/client.out" 2>"${TMP}/client.err"
check "drive が完走する（60 セッション）" [ "$(grep -c '^AAR-SESSION' "${TMP}/client.out")" -eq 60 ]
wait "${SPID}"
check "serve が BYE で正常終了する" [ $? -eq 0 ]
check "server.log に同数のセッション記録" [ "$(grep -c '^AAR-SESSION' "${TMP}/server.log")" -eq 60 ]
bash "${AA}" assemble --client-out "${TMP}/client.out" --server-log "${TMP}/server.log" --run-dir "${TMP}/rd" 2>/dev/null
check "assemble が run-dir を組み立てる" [ $? -eq 0 ] 
AA_ANALYZE_ARGS="--boot 200 --fp-reps 20 --fp-boot 100 --min-n 20" bash "${AA}" analyze --run-dir "${TMP}/rd" --out "${TMP}/out.json" 2>"${TMP}/an.err"
check "2 台構成の analyze が v2 JSON を出す" [ "$(jq -r .schema "${TMP}/out.json" 2>/dev/null)" = "aa-mde/v2" ]
AA_ANALYZE_ARGS="--boot 200 --fp-reps 20 --fp-boot 100 --min-n 20" bash "${AA}" analyze --run-dir "${TMP}/rd" --out "${TMP}/out2.json" 2>/dev/null
check "解析は決定的（同じ入力から同じバイト列）" cmp -s "${TMP}/out.json" "${TMP}/out2.json"
bash "${AA}" render --input "${TMP}/out.json" >"${TMP}/out.md"
check "render が v2 の表を出す" grep -q "2 台構成 A/A" "${TMP}/out.md"
check "出力にループバック IP が混入しない" bash -c "! grep -q '127\\.0\\.0' '${TMP}/out.json'"

# --- 食い違い・異常系 ---
tamper="${TMP}/server.tampered"
python3 -E -c '
import sys
t = open(sys.argv[1]).read().replace("\"arm\": \"A\"", "\"arm\": \"B\"", 1)
open(sys.argv[2], "w").write(t)' "${TMP}/server.log" "${tamper}"
check "server.log の arm 改ざんは assemble が拒否（exit 1）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/client.out" --server-log "${tamper}" --run-dir "${TMP}/rd2")" -eq 1 ]
check "パブリック IP の bind は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 8.8.8.8 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 0.0.0.0 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 0.0.0.0 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 255.255.255.255 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 255.255.255.255 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 224.0.0.1 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 224.0.0.1 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 240.0.0.1 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 240.0.0.1 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 192.168.255.255 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 192.168.255.255 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "bind 100.64.0.1 は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 100.64.0.1 --port 9 --bin-dir "${BIN}" "${COMMON[@]}")" -eq 2 ]
check "--server 0.0.0.0 の drive は拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 0.0.0.0 --port 9 "${COMMON[@]}")" -eq 2 ]
check "許可 IP の判定（127.0.0.1・RFC1918 のみ）" python3 -I -c 'import sys; sys.path.insert(0, "'"${ROOT}"'/benches/lib"); import aa_remote as r; ok = ["127.0.0.1","10.1.2.3","172.16.0.5","172.31.0.5","192.168.1.1"]; ng = ["0.0.0.0","255.255.255.255","8.8.8.8","127.0.0.2","172.32.0.1","224.0.0.1","10.0.0.0","10.255.255.255","01.2.3.4","abc"]; sys.exit(0 if all(r.allowed_ip(x) for x in ok) and not any(r.allowed_ip(x) for x in ng) else 1)'
check "パブリック IP への接続は拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 8.8.8.8 --port 9 "${COMMON[@]}")" -eq 2 ]
check "--nonce なしの drive は拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 127.0.0.1 --port 9 --seed t --arms A,A2,B --pairs 20)" -eq 2 ]
check "--nonce なしの serve は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 127.0.0.1 --port 9 --bin-dir "${BIN}" --seed t --arms A,A2,B --pairs 20)" -eq 2 ]
check "--pairs × 系統数が 10000 以上の drive は拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 127.0.0.1 --port 9 --seed t --arms A,A2,B --pairs 3334 --nonce 0123456789abcdef)" -eq 2 ]
check "--arms 重複の serve は拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 127.0.0.1 --port 9 --bin-dir "${BIN}" --seed t --arms A,A,B --pairs 20 --nonce 0123456789abcdef)" -eq 2 ]
check "不正な --port の drive は拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 127.0.0.1 --port 99999 --seed t --arms A,A2,B --pairs 20 --nonce 0123456789abcdef)" -eq 2 ]
check "duration が上限超過なら拒否（exit 2）" [ "$(rc bash "${AA}" drive --server 127.0.0.1 --port 9 "${COMMON[@]}" --duration 301)" -eq 2 ]
mkdir -p "${TMP}/rd-existing" && touch "${TMP}/rd-existing/sessions.jsonl"
check "既存の空でない run-dir への assemble は拒否（exit 2）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/client.out" --server-log "${TMP}/server.log" --run-dir "${TMP}/rd-existing")" -eq 2 ]
ln -s "${TMP}/rd-existing" "${TMP}/rd-link"
check "symlink の run-dir への assemble は拒否（exit 2）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/client.out" --server-log "${TMP}/server.log" --run-dir "${TMP}/rd-link")" -eq 2 ]
check "開ループは --open-rate が必須（exit 2）" [ "$(rc bash "${AA}" drive --server 127.0.0.1 --port 9 "${COMMON[@]}" --tool open)" -eq 2 ]

PORT=$((PORT + 3000))
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --data-port-base $((PORT + 1)) --bin-dir "${BIN}" "${COMMON[@]}" --max-seconds 60 >/dev/null 2>&1 &
SPID=$!
sleep 1
bash "${AA}" drive --server 127.0.0.1 --port "${PORT}" --seed other --arms A,A2,B --pairs 20 --nonce 0123456789abcdef --points 1x4 --duration 1 --warmup 0 >/dev/null 2>&1
check "予定表が食い違うと drive は exit 1（desync）" [ $? -eq 1 ]
wait "${SPID}"
check "desync 時に serve も失敗する" [ $? -eq 1 ]

PORT=$((PORT + 3000))
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --bin-dir "${BIN}" "${COMMON[@]}" --max-seconds 60 >/dev/null 2>&1 &
SPID=$!
sleep 1
python3 -E -c "
import socket,sys
s=socket.create_connection(('127.0.0.1',${PORT})); s.sendall(b'rm -rf /\n'); s.recv(100)"
wait "${SPID}"
check "語彙外の制御行で serve は exit 1" [ $? -eq 1 ]

# nonce 不一致の HELLO は serve が拒否して終了する
PORT=$((PORT + 3000))
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --bin-dir "${BIN}" "${COMMON[@]}" --max-seconds 60 >/dev/null 2>&1 &
SPID=$!
sleep 1
python3 -E -c "
import socket
s=socket.create_connection(('127.0.0.1',${PORT})); s.sendall(b'HELLO ffffffffffffffff\\n'); print(s.recv(100).decode().strip())" >"${TMP}/auth.out"
wait "${SPID}"
check "nonce 不一致の HELLO で serve は exit 1" [ $? -eq 1 ]
check "nonce 不一致には ERR auth を返す" grep -q "ERR auth" "${TMP}/auth.out"

# 期限の 10 分前には新セッションを始めない
PORT=$((PORT + 3000))
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --bin-dir "${BIN}" "${COMMON[@]}" --max-seconds 60 >/dev/null 2>&1 &
SPID=$!
sleep 1
bash "${AA}" drive --server 127.0.0.1 --port "${PORT}" "${COMMON[@]}" --points 1x4 --duration 1 --warmup 0 --deadline-s 300 >"${TMP}/dl.out" 2>/dev/null
check "期限 10 分前なら新セッションを始めず正常終了" bash -c "! grep -q '^AAR-SESSION' '${TMP}/dl.out' && grep -q 'AAR-STOP deadline' '${TMP}/dl.out'"
wait "${SPID}" 2>/dev/null

# --- build-arms（cargo・nm はスタブ）---
printf '#!/usr/bin/env bash\nmkdir -p "${CARGO_TARGET_DIR}/release/examples"\necho "${RUSTFLAGS}" >"${CARGO_TARGET_DIR}/release/examples/core-bench"\n' >"${TMP}/cargo-ok"
printf '#!/usr/bin/env bash\nmkdir -p "${CARGO_TARGET_DIR}/release/examples"\necho same >"${CARGO_TARGET_DIR}/release/examples/core-bench"\n' >"${TMP}/cargo-same"
printf '#!/usr/bin/env bash\necho "0 T $(cksum <"$3" | cut -d" " -f1)"\n' >"${TMP}/nm-diff"
printf '#!/usr/bin/env bash\necho "0 T f"\n' >"${TMP}/nm-same"
printf '#!/usr/bin/env bash\nexit 1\n' >"${TMP}/cargo-fail"
chmod +x "${TMP}"/cargo-* "${TMP}"/nm-*
check "build-arms 成功: A/B が異なり A2 は A と同一" bash -c "AA_CARGO='${TMP}/cargo-ok' AA_NM='${TMP}/nm-diff' bash '${AA}' build-arms --out-dir '${TMP}/ba' --layout-seeds 1,2 2>/dev/null && jq -e '.sha256.A == .sha256.A2 and .sha256.A != .sha256.B' '${TMP}/ba/build-variant.json' >/dev/null"
check "shuffle ビルド失敗は BLOCKED（exit 2）" [ "$(AA_CARGO="${TMP}/cargo-fail" rc bash "${AA}" build-arms --out-dir "${TMP}/bb" --layout-seeds 1,2)" -eq 2 ]
check "A/B の sha256 一致は exit 1" [ "$(AA_CARGO="${TMP}/cargo-same" AA_NM="${TMP}/nm-diff" rc bash "${AA}" build-arms --out-dir "${TMP}/bc" --layout-seeds 1,2)" -eq 1 ]
check "関数並びが同一なら exit 1" [ "$(AA_CARGO="${TMP}/cargo-ok" AA_NM="${TMP}/nm-same" rc bash "${AA}" build-arms --out-dir "${TMP}/bd" --layout-seeds 1,2)" -eq 1 ]

# --- v2 解析（合成データ）---
gen() {
    python3 -E - "$@" <<'PYEOF'
import json, os, random, sys
d, shift_b, bound = sys.argv[1], float(sys.argv[2]), int(sys.argv[3])
os.makedirs(d, exist_ok=True)
rng = random.Random(3)
order = []
for p in range(20):
    arms = ["A", "A2", "B"]; rng.shuffle(arms); order += arms
with open(d + "/sessions.jsonl", "w") as f:
    for i, arm in enumerate(order):
        base = 10.0 * (1 + shift_b if arm == "B" else 1) * rng.lognormvariate(0, 0.01)
        pt = {"workers": 1, "conns": 4, "tool": "closed", "valid": True, "worker_util": 0.97,
              "loadgen_busy_pct": 95.0 if bound and i % bound == 0 else 30.0,
              "server_cpu_us_per_req": base, "rps": 1e5 / base, "machine_cpu_us_per_req": base * 2, "p99_ms": base / 5}
        f.write(json.dumps({"session": i, "arm": arm, "order_index": i, "points": [pt]}) + "\n")
json.dump({"environment": {}, "harness": {"topology": "two-host"}}, open(d + "/meta.json", "w"))
PYEOF
}
V2=(--seed t --compare A:A2 --compare A:B --boot 200 --fp-reps 40 --fp-boot 100 --min-n 20)
gen "${TMP}/g0" 0.0 0
python3 -E "${PY2}" analyze --sessions "${TMP}/g0/sessions.jsonl" --meta "${TMP}/g0/meta.json" "${V2[@]}" >"${TMP}/g0.json"
check "差が無い合成データでは別ビルド比が 1 付近" jq -e '.cells["closed:w1c4"].server_cpu_us_per_req.comparisons["A:B"].ratio | (. > 0.98 and . < 1.02)' "${TMP}/g0.json"
gen "${TMP}/g1" 0.10 0
python3 -E "${PY2}" analyze --sessions "${TMP}/g1/sessions.jsonl" --meta "${TMP}/g1/meta.json" "${V2[@]}" >"${TMP}/g1.json"
check "別ビルドの既知のずれ 10% が d として T の下限を押し上げる" jq -e '.cells["closed:w1c4"].server_cpu_us_per_req | (.verdict == "determined" and .t >= 0.28 and .d_build > 0.09)' "${TMP}/g1.json"
gen "${TMP}/g2" 0.0 4
python3 -E "${PY2}" analyze --sessions "${TMP}/g2/sessions.jsonl" --meta "${TMP}/g2/meta.json" "${V2[@]}" >"${TMP}/g2.json"
check "loadgen_bound の除外が件数付きで記録される" jq -e '.cells["closed:w1c4"].server_cpu_us_per_req.comparisons["A:A2"].excluded_a.loadgen_bound > 0' "${TMP}/g2.json"
python3 -E "${PY2}" render --input "${TMP}/g2.json" >"${TMP}/g2.md"
check "render は除外件数を両系統とも併記する" grep -q "除外(先頭系統) .*除外(後続系統)" "${TMP}/g2.md"
check "ドリフト診断（Spearman・lag-1）が記録される" jq -e '.cells["closed:w1c4"].server_cpu_us_per_req.comparisons["A:A2"].drift_A | has("spearman_vs_order") and has("lag1_autocorr")' "${TMP}/g0.json"
python3 -E "${PY2}" analyze --sessions "${TMP}/g0/sessions.jsonl" --meta "${TMP}/g0/meta.json" --seed t --compare A:A2 --compare A:Z --boot 200 --fp-reps 40 --fp-boot 100 --min-n 20 >/dev/null 2>&1
check "未知の系統を比較に指定すると exit 2（fail-closed）" [ $? -eq 2 ]
python3 -E "${PY2}" analyze --sessions "${TMP}/g0/sessions.jsonl" --meta "${TMP}/g0/meta.json" --seed t --compare A:A2 --compare B:A --boot 200 --fp-reps 40 --fp-boot 100 --min-n 20 >/dev/null 2>&1
check "A:A2 と A:B 以外の比較は exit 2" [ $? -eq 2 ]

# --- 追加（レビュー対応）---
mkdir -p "${TMP}/bs1" && echo x >"${TMP}/bs1/f"
check "build-arms: 空でない既存 out-dir は拒否（exit 2）" [ "$(AA_CARGO="${TMP}/cargo-ok" AA_NM="${TMP}/nm-diff" rc bash "${AA}" build-arms --out-dir "${TMP}/bs1" --layout-seeds 1,2)" -eq 2 ]
mkdir -p "${TMP}/bs2real" && ln -s "${TMP}/bs2real" "${TMP}/bs2"
check "build-arms: symlink の out-dir は拒否（exit 2）" [ "$(AA_CARGO="${TMP}/cargo-ok" AA_NM="${TMP}/nm-diff" rc bash "${AA}" build-arms --out-dir "${TMP}/bs2" --layout-seeds 1,2)" -eq 2 ]
mkdir -p "${TMP}/bs3" && echo keep >"${TMP}/victim" && ln -s "${TMP}/victim" "${TMP}/bs3/build-A.log"
AA_CARGO="${TMP}/cargo-ok" AA_NM="${TMP}/nm-diff" bash "${AA}" build-arms --out-dir "${TMP}/bs3" --layout-seeds 1,2 >/dev/null 2>&1
check "build-arms: 内部 symlink 経由でリンク先を壊さない" [ "$(cat "${TMP}/victim")" = keep ]
check "build-arms: --out-dir の値欠落は exit 2" [ "$(rc bash "${AA}" build-arms --out-dir)" -eq 2 ]
check "build-arms: --layout-seeds の値欠落は exit 2" [ "$(rc bash "${AA}" build-arms --layout-seeds)" -eq 2 ]
check "serve: pairs×系統数が 1000 超は exit 2" [ "$(rc bash "${AA}" serve --bind 127.0.0.1 --port 9 --bin-dir "${BIN}" --seed t --arms A,A2,B --pairs 334 --nonce 0123456789abcdef)" -eq 2 ]
BIN2="${TMP}/bin2"; mkdir -p "${BIN2}"; cp "${BIN}"/arm-A "${BIN}"/arm-A2 "${BIN2}/"; cp "${BIN}/arm-A" "${BIN2}/arm-B"
check "serve: A と B が同一バイナリなら拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 127.0.0.1 --port 9 --bin-dir "${BIN2}" "${COMMON[@]}")" -eq 2 ]
BIN3="${TMP}/bin3"; mkdir -p "${BIN3}"; cp "${BIN}"/arm-A "${BIN}"/arm-B "${BIN3}/"; { cat "${BIN}/arm-A"; echo "# c"; } >"${BIN3}/arm-A2"; chmod +x "${BIN3}"/arm-*
check "serve: A と A2 が不一致なら拒否（exit 2）" [ "$(rc bash "${AA}" serve --bind 127.0.0.1 --port 9 --bin-dir "${BIN3}" "${COMMON[@]}")" -eq 2 ]
printf '%s\n' '{"session":0,"arm":"C","points":[{"workers":1,"conns":1}]}' >"${TMP}/v1s.jsonl"
echo '{}' >"${TMP}/v1m.json"
python3 -E "${ROOT}/benches/lib/aa_mde.py" analyze --sessions "${TMP}/v1s.jsonl" --meta "${TMP}/v1m.json" --seed t >/dev/null 2>"${TMP}/v1.err"
V1RC=$?
check "v1 analyze は A/B 以外の系統を InputError（exit 1）で拒否" [ "${V1RC}" -eq 1 ]
check "v1 analyze の拒否は KeyError・Traceback を出さない" bash -c "! grep -qE 'KeyError|Traceback' '${TMP}/v1.err'"
python3 -I -c '
import sys; sys.path.insert(0, sys.argv[1] + "/benches/lib")
import aa_remote as r
ok = {"seed":"s","tool":"closed","client_boot_id_sha256":"x","points":["1x2"],"duration_s":1,"warmup_s":0,"quiesce_load1_max":1.0,"arms":["A","A2","B"],"sessions_per_arm":10}
r.check_meta(ok)
bad = [dict(ok, sessions_per_arm=10**9), dict(ok, sessions_per_arm="9"), dict(ok, sessions_per_arm=400), dict(ok, arms=["A","../x"]), dict(ok, arms="ABC"), dict(ok, arms=["A","A"]), dict(ok, seed=5)]
n = 0
for b in bad:
    try: r.check_meta(b)
    except r.Fail: n += 1
sys.exit(0 if n == len(bad) else 1)' "${ROOT}"
check "assemble の AAR-META 検証（過大・非整数・不正 arms を拒否）" [ $? -eq 0 ]

# --- 複数計測点の一対一照合（欠落・重複・条件不一致を拒否）---
PORT=$((PORT + 5000))
# shellcheck disable=SC2054  # カンマは arms の値の一部
C2=(--seed t --arms A,A2,B --pairs 2 --nonce 0123456789abcdef)
bash "${AA}" serve --bind 127.0.0.1 --port "${PORT}" --data-port-base $((PORT + 1)) --bin-dir "${BIN}" "${C2[@]}" --max-seconds 300 >"${TMP}/s2.log" 2>&1 &
SPID=$!
sleep 1
bash "${AA}" drive --server 127.0.0.1 --port "${PORT}" "${C2[@]}" --points "1x4 2x4" --duration 1 --warmup 0 >"${TMP}/c2.out" 2>/dev/null
wait "${SPID}"
check "複数点: server.log に計測点ごとの記録（6 セッション × 2 点）" [ "$(grep -c '^AAR-SESSION' "${TMP}/s2.log")" -eq 12 ]
check "複数点: server.log の記録に workers と conns が入る" bash -c "grep '^AAR-SESSION' '${TMP}/s2.log' | head -1 | grep -q '\"conns\": 4' || grep '^AAR-SESSION' '${TMP}/s2.log' | head -1 | grep -q '\"conns\":4'"
check "複数点: 正常な組は assemble が通る" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/c2.out" --server-log "${TMP}/s2.log" --run-dir "${TMP}/rd-m0")" -eq 0 ]
mut() { # $1=drop|dup|conns  出力: ${TMP}/s2.$1
    python3 -E -c '
import sys, json
mode, src, dst = sys.argv[1:4]
out, done = [], False
for ln in open(src):
    if ln.startswith("AAR-SESSION ") and not done and json.loads(ln[12:])["workers"] == 2:
        done = True
        if mode == "drop":
            continue
        if mode == "dup":
            out.append(ln)
        if mode == "conns":
            r = json.loads(ln[12:]); r["conns"] = 5; ln = "AAR-SESSION " + json.dumps(r, sort_keys=True) + "\n"
    out.append(ln)
open(dst, "w").write("".join(out))' "$1" "${TMP}/s2.log" "${TMP}/s2.$1"
}
for m in drop dup conns; do
    mut "${m}"
done
check "複数点: workers=2 の server 記録が欠けると拒否（exit 1）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/c2.out" --server-log "${TMP}/s2.drop" --run-dir "${TMP}/rd-m1")" -eq 1 ]
check "複数点: 同一計測点の server 記録の重複は拒否（exit 1）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/c2.out" --server-log "${TMP}/s2.dup" --run-dir "${TMP}/rd-m2")" -eq 1 ]
check "複数点: conns 不一致は拒否（exit 1）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/c2.out" --server-log "${TMP}/s2.conns" --run-dir "${TMP}/rd-m3")" -eq 1 ]
python3 -E -c '
import sys, json
out, done = [], False
for ln in open(sys.argv[1]):
    if ln.startswith("AAR-SESSION ") and not done:
        d = json.loads(ln[12:]); d["points"] = d["points"][:1]; done = True
        ln = "AAR-SESSION " + json.dumps(d, sort_keys=True) + "\n"
    out.append(ln)
open(sys.argv[2], "w").write("".join(out))' "${TMP}/c2.out" "${TMP}/c2.short"
check "複数点: client 側の計測点欠落（server に余り）も拒否（exit 1）" [ "$(rc bash "${AA}" assemble --client-out "${TMP}/c2.short" --server-log "${TMP}/s2.log" --run-dir "${TMP}/rd-m4")" -eq 1 ]
# render: 有効データ不足でも除外件数と理由は出る
python3 -E -c '
import sys, json
sys.path.insert(0, sys.argv[1] + "/benches/lib")
import aa_mde_v2 as v
doc = {"schema": v.SCHEMA, "harness": {}, "environment": {}, "analysis": {"chosen_n_per_arm": 0, "comparisons": ["A:A2"], "notes": []},
       "cells": {"closed:w1c4": {"rps": {"verdict": "reference_only", "comparisons": {"A:A2": {"insufficient": True, "n_a": 1, "n_b": 2, "excluded_a": {"loadgen_bound": 3}, "excluded_b": {"invalid": 4}}}}}}}
t = v.render(doc)
sys.exit(0 if "loadgen_bound=3" in t and "invalid=4" in t and "有効データ不足" in t else 1)' "${ROOT}"
check "render: 有効データ不足の比較でも除外件数と理由（両系統）を出す" [ $? -eq 0 ]

# --- schedule の件数上限（pairs × 系統数 <= MAX_SCHEDULE）---
SCH=("${ROOT}/benches/lib/aa_mde.py" schedule --seed s)
check "schedule: 3 系統 pairs=334（1002 件）は拒否し何も出力しない" bash -c "out=\$(python3 -E '${SCH[0]}' schedule --seed s --pairs 334 --arms A,A2,B 2>/dev/null); rc=\$?; [ \$rc -eq 2 ] && [ -z \"\$out\" ]"
check "schedule: 3 系統 pairs=333（999 件）は受理" bash -c "python3 -E '${SCH[0]}' schedule --seed s --pairs 333 --arms A,A2,B | jq -e '.order | length == 999' >/dev/null"
check "schedule: 2 系統 pairs=500（1000 件）は受理、501 は拒否（exit 2）" bash -c "python3 -E '${SCH[0]}' schedule --seed s --pairs 500 >/dev/null && [ \$(python3 -E '${SCH[0]}' schedule --seed s --pairs 501 >/dev/null 2>&1; echo \$?) -eq 2 ]"
check "schedule: 全角数字の pairs は拒否（exit 2）" bash -c "python3 -E '${SCH[0]}' schedule --seed s --pairs ２ >/dev/null 2>&1; [ \$? -eq 2 ]"

check "py_compile" python3 -m py_compile "${ROOT}/benches/lib/aa_remote.py" "${PY2}" "${ROOT}/benches/lib/aa_mde.py"
if command -v shellcheck >/dev/null 2>&1; then
    check "shellcheck" shellcheck -x -S warning "${AA}"
fi

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

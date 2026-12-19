#!/usr/bin/env bash
# S3 項目計測（benches/lib/s3_measure.py・benches/spikes/zero-tax/s3/s3-measure.sh）のオフライン・セルフテスト。
# - 合成データで予定表・判定・非退行・決定性・異常系を検証し、run/resume は偽の run-probe / bench-reject で通す
# - Linux・oha・cargo に依存しない。結果 JSON v1 のスキーマ検証は jsonschema がある場合だけ行う（無ければ SKIP）
# 実行: bash scripts/tests/run-bench-s3-measure-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
S3="${ROOT}/benches/spikes/zero-tax/s3/s3-measure.sh"
PY="${ROOT}/benches/lib/s3_measure.py"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0 FAIL=0 SKIP=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
skip() { echo "SKIP: $1"; SKIP=$((SKIP + 1)); }
jcheck() { if jq -e "${@:3}" "$2" >/dev/null 2>&1; then ok "$1"; else ng "$1"; fi; }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
py() { python3 -E "${PY}" "$@"; }
ARMS="base,base-aa,derived-flags,sync-direct,s3-time"

# gen <dir> <json 条件>: 合成の sessions/m5/meta/manifest/schedule を作る。
gen() {
    python3 -E - "$@" <<'PYEOF'
import json, os, random, sys
d, cond = sys.argv[1], json.loads(sys.argv[2])
os.makedirs(d, exist_ok=True)
arms = ["base", "base-aa", "derived-flags", "sync-direct", "s3-time"]
R = cond.get("rounds", 10)
sd = cond.get("sd", 0.004)
mult = cond.get("mult", {})        # 腕 -> {cpu, p99, rss, m5}
drop = cond.get("drop", {})        # 腕 -> 落とすラウンド数
rng = random.Random(7)
paths = ["gate_401", "gate_403", "gate_429", "not_found_404", "payload_too_large_413", "malformed_400"]
sat = {"status": "unsaturated", "conditions": {
    "server_cpu": {"value": 40.0, "threshold": 95, "op": "ge", "met": False},
    "rps_growth": {"value": 1.0, "threshold": 2, "op": "lt", "met": True, "compared_with_connections": 128},
    "loadgen_cpu": {"value": 30.0, "threshold": 70, "op": "lt", "met": True},
    "errors": {"value": 0, "threshold": 0, "op": "eq", "met": True, "non_2xx": 0, "conn_errors": 0}},
    "unsaturated_reasons": ["server_cpu"]}
sat_ok = {"status": "saturated", "conditions": {
    "server_cpu": {"value": 97.0, "threshold": 95, "op": "ge", "met": True},
    "rps_growth": {"value": 1.0, "threshold": 2, "op": "lt", "met": True, "compared_with_connections": 128},
    "loadgen_cpu": {"value": 30.0, "threshold": 70, "op": "lt", "met": True},
    "errors": {"value": 0, "threshold": 0, "op": "eq", "met": True, "non_2xx": 0, "conn_errors": 0}}}
m5mode = cond.get("m5", {})        # 腕 -> "unsat" | "nodenom" | "partial"（未飽和・分母欠測・一部ラウンドだけ未飽和）
sweep = [{"connections": 128, "rps": 1000.0, "server_cpu_pct": 40.0, "loadgen_cpu_pct": 30.0, "non_2xx": 0, "conn_errors": 0},
         {"connections": 256, "rps": 1005.0, "server_cpu_pct": 41.0, "loadgen_cpu_pct": 30.0, "non_2xx": 0, "conn_errors": 0}]
sessions, m5, sched13, sched5 = [], [], [], []
for kind, store, sched in (("m13", sessions, sched13), ("m5", m5, sched5)):
    for r in range(R):
        order = list(arms); rng.shuffle(order)
        for a in order:
            i = len(sched); sched.append({"index": i, "arm": a, "round": r})
            if r >= R - drop.get(a, 0):
                continue
            mu = mult.get(a, {})
            ln = lambda: rng.lognormvariate(0, sd)
            if kind == "m13":
                pts = []
                for w in (1, 2):
                    c = 10.0 * w * mu.get("cpu", 1.0) * ln()
                    pts.append({"workers": w, "conns": 256, "valid": True, "worker_util": 0.97, "oha_cores": 1.0,
                                "server_cpu_us_per_req": c, "rps": 1e5 / c, "machine_cpu_us_per_req": c * 2,
                                "p99_ms": 2.0 * mu.get("p99", 1.0) * ln(), "rss_hwm_kib": 50000 * mu.get("rss", 1.0),
                                "rss_end_kib": 49000, "machine": {"busy_pct": 40.0, "softirq_pct": 5.0, "steal_pct": 0.0}})
                sessions.append({"session": i, "arm": a, "order_index": i, "points": pts})
            else:
                mode = m5mode.get(a)
                bad = mode == "unsat" or (mode == "partial" and r == 0)
                ps = [{"path": p, "rps": 1000.0 * ln(), "cpu_per_request_us": 3.0 * mu.get("m5", 1.0) * ln(),
                       "ratio_vs_healthy_rps": 1.2, "saturated": not bad, "connections": 256,
                       "saturation": sat if bad else sat_ok, "sweep": sweep} for p in paths]
                if mode != "nodenom":
                    for q in ps: q["denominator_saturated"] = True
                m5.append({"session": i, "arm": a, "paths": ps})
def wl(name, rows):
    with open(os.path.join(d, name), "w") as f:
        for x in rows: f.write(json.dumps(x) + "\n")
wl("sessions.jsonl", sessions); wl("m5.jsonl", m5)
man = {"schema": "s3-arms/v1", "base": "0" * 39 + "1", "version": "0.6.1", "lock_sha256": "a" * 64, "arms": {}}
for a in arms:
    sh = {"core_bench_sha256": "c" * 64, "reject_server_sha256": "d" * 64}
    tested = dict(sh)
    if a in cond.get("stale", []): tested["core_bench_sha256"] = "e" * 64      # 検査後に成果物が変わった
    e = {"patches": [], "lock_sha256": "b" * 64, **sh, "build": {"rustflags": "", "target_triple": "x86_64-unknown-linux-gnu"},
         "ac18": {"status": cond.get("ac18", {}).get(a, "pass")},
         "config_dump": {"status": cond.get("cfg", {}).get(a, "matched"), "limits": {"max_body_bytes": 1048576, "keep_alive": True}}}
    if a not in cond.get("notested", []): e["tested"] = tested
    man["arms"][a] = e
json.dump(man, open(os.path.join(d, "manifest.json"), "w"))
json.dump({"schema": "s3-items/v1-schedule", "seed": "t", "arms": arms, "rounds_m13": R, "rounds_m5": R, "m13": sched13, "m5": sched5},
          open(os.path.join(d, "schedule.json"), "w"))
json.dump({"harness": {"seed": "t", "duration_s": "10", "warmup_s": "2", "m5_duration_s": "10", "m5_warmup_s": "3", "dirty": False,
                       "server_cpus": cond.get("server_cpus", "0-3"), "loadgen_cpus": cond.get("loadgen_cpus", "4-9")},
           "environment": {"ncpu": 8, "oha": "1.15.0", "jq": "jq-1.7", "rustc": "rustc 1.90.0"}, "env_manifest": {},
           "run_stamp": {"stamp": "20261213T000000Z", "started": "2026-12-13T00:00:00Z", "finished": "2026-12-13T01:00:00Z"}},
          open(os.path.join(d, "meta.json"), "w"))
PYEOF
}
analyze() { # <dir> [追加引数]: 判定 JSON を stdout へ
    local d="$1"; shift
    py analyze --sessions "${d}/sessions.jsonl" --m5 "${d}/m5.jsonl" --meta "${d}/meta.json" --manifest "${d}/manifest.json" \
        --schedule "${d}/schedule.json" --seed t --out-dir "${d}/v1" --boot 300 "$@"
}
verdict() { jq -r --arg a "$2" '.items[] | select(.id == $a) | .verdict' "$1"; }

# --- 予定表 ---
SC1="$(py schedule --seed 5 --rounds 6 --m5-rounds 4 --arms "${ARMS}")"
SC2="$(py schedule --seed 5 --rounds 6 --m5-rounds 4 --arms "${ARMS}")"
SC3="$(py schedule --seed 6 --rounds 6 --m5-rounds 4 --arms "${ARMS}")"
check "予定表はシードで再現する" [ "${SC1}" = "${SC2}" ]
check "別シードでは順序が変わる" [ "${SC1}" != "${SC3}" ]
echo "${SC1}" | jq -e '[.m13 | group_by(.round)[] | map(.arm) | sort] | all(. == ($ARGS.positional | sort))' --args base base-aa derived-flags s3-time sync-direct >/dev/null
check "各ラウンドに全腕が 1 回ずつ現れる" [ $? -eq 0 ]
py schedule --seed 5 --rounds 6 --m5-rounds 4 --arms "base,x" >/dev/null 2>&1 && ng "base-aa 無しの腕を拒否しない" || ok "base-aa 無しの腕を拒否する"
py schedule --seed 5 --rounds 6 --m5-rounds 4 --arms "base,base-aa,../x" >/dev/null 2>&1 && ng "不正な腕名を拒否しない" || ok "不正な腕名を拒否する"

# --- 判定 ---
gen "${TMP}/go" '{"mult": {"derived-flags": {"cpu": 0.90}, "sync-direct": {"cpu": 0.999}, "s3-time": {"cpu": 0.90, "p99": 1.30}}}'
analyze "${TMP}/go" >"${TMP}/go.json"; check "合成データの解析が成功" [ $? -eq 0 ]
check "改善幅が T 以上で非退行なら Go" [ "$(verdict "${TMP}/go.json" derived-flags)" = go ]
check "改善が無く T_run <= 5% なら No-Go" [ "$(verdict "${TMP}/go.json" sync-direct)" = no_go ]
check "改善しても p99 が T 以上悪化すれば No-Go（退行）" [ "$(verdict "${TMP}/go.json" s3-time)" = no_go_regression ]
jcheck "RSS が同一（MDE 0）でも 0% の変化は退行にならない" "${TMP}/go.json" '.items[] | select(.id == "derived-flags") | .checks[] | select(.name | test("RSS")) | .status == "ok"'
jcheck "T_run は最小 1 刻み（0.5%）" "${TMP}/go.json" '[.thresholds[] | select(.t_run != null) | .t_run] | min >= 0.005'
jcheck "事前直列化は実施せずと記録される" "${TMP}/go.json" '.items[] | select(.id == "preserialize") | .status == "not_performed" and (.source | test("issue1106"))'
# s3_measure.py は判断メモの割合を文字列で持つ。メモの表を直したのにコードが古いままだと落とす
pre_md="$(jq -r '.items[] | select(.id == "preserialize") | .source' "${TMP}/go.json")"
pre_json="$(jq -r '.items[] | select(.id == "preserialize") | .evidence' "${TMP}/go.json" | grep -oE '[0-9.]+%' | tr '\n' ' ')"
pre_doc="$(grep -F '| 取り分の上限 ÷ CPU/req |' "${ROOT}/${pre_md}" | grep -oE '[0-9.]+%' | tr '\n' ' ')"
check "事前直列化の根拠の割合が出典の判断メモの表と一致する（違えば s3_measure.py の PRESERIALIZE を直す）" [ -n "${pre_doc}" -a "${pre_json}" = "${pre_doc}" ]

gen "${TMP}/unsat" '{"mult": {"derived-flags": {"cpu": 0.90, "m5": 1.5}, "sync-direct": {"cpu": 0.90}, "s3-time": {"cpu": 0.90}}, "m5": {"derived-flags": "unsat", "sync-direct": "nodenom", "s3-time": "partial"}}'
analyze "${TMP}/unsat" >"${TMP}/unsat.json"
check "M5 が未飽和の腕は Go にならない（退行も飽和値なしでは認定しない）" [ "$(verdict "${TMP}/unsat.json" derived-flags)" = undeterminable ]
check "M5 の分母（正常経路）の飽和が欠測の腕は Go にならない" [ "$(verdict "${TMP}/unsat.json" sync-direct)" = undeterminable ]
check "M5 が一部ラウンドでも未飽和なら Go にならない" [ "$(verdict "${TMP}/unsat.json" s3-time)" = undeterminable ]
vrc=0; bash "${ROOT}/benches/validate-result.sh" "${TMP}/unsat/v1/"*.json >/dev/null 2>&1 || vrc=$?
if [ "${vrc}" -eq 2 ]; then echo "SKIP: jsonschema が無く未飽和 M5 の v1 を検証できない"
else check "未飽和・分母欠測・一部未飽和の M5 の v1 が結果スキーマの意味検査に適合する" [ "${vrc}" -eq 0 ]; fi
jcheck "未飽和へ倒した M5 の errors 条件は値なし・未達で理由と整合する" "${TMP}/unsat/v1/s3-time.json" \
    '[.cases[] | select(.metric == "M5" and .saturation.conditions.errors.value == null)] | length > 0 and all(.saturation.conditions.errors.met == false and (.saturation.unsaturated_reasons | index("errors") != null) and .result == null)'
jcheck "未飽和の M5 の v1 は result が null" "${TMP}/unsat/v1/derived-flags.json" '[.cases[] | select(.metric == "M5") | .result] | all(. == null)'

gen "${TMP}/basebad" '{"mult": {"derived-flags": {"cpu": 0.90}, "sync-direct": {"cpu": 0.90}, "s3-time": {"cpu": 0.90}}, "cfg": {"base": "mismatched"}, "ac18": {"base-aa": "fail"}}'
analyze "${TMP}/basebad" >"${TMP}/basebad.json"
check "基準腕 base の設定ダンプ不一致なら全項目が判定不能" [ "$(verdict "${TMP}/basebad.json" derived-flags)" = undeterminable ]
check "基準腕 base-aa の AC18 不合格なら全項目が判定不能" [ "$(verdict "${TMP}/basebad.json" sync-direct)" = undeterminable ]
gen "${TMP}/basemiss" '{"mult": {"derived-flags": {"cpu": 0.90}}}'
jq 'del(.arms["base-aa"].ac18)' "${TMP}/basemiss/manifest.json" >"${TMP}/basemiss/m.tmp" && mv "${TMP}/basemiss/m.tmp" "${TMP}/basemiss/manifest.json"
analyze "${TMP}/basemiss" >"${TMP}/basemiss.json"
check "基準腕の AC18 が欠測なら判定不能" [ "$(verdict "${TMP}/basemiss.json" derived-flags)" = undeterminable ]

mkdir -p "${TMP}/symout" "${TMP}/victim-dir"; echo keep >"${TMP}/victim-dir/victim"
ln -s "${TMP}/victim-dir/victim" "${TMP}/symout/base.json"
py analyze --sessions "${TMP}/go/sessions.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${TMP}/symout" --boot 100 >/dev/null 2>&1 && ng "出力先の symlink を拒否しない" || ok "出力ディレクトリ内の既存 symlink を拒否する"
check "symlink の宛先は書き換えられない" [ "$(cat "${TMP}/victim-dir/victim")" = keep ]
ln -sfn "${TMP}/victim-dir/nonexistent" "${TMP}/symout/base.json"
py analyze --sessions "${TMP}/go/sessions.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${TMP}/symout" --boot 100 >/dev/null 2>&1 && ng "宛先なし symlink を拒否しない" || ok "宛先のない symlink も拒否する"
check "宛先のない symlink 経由でファイルが作られない" [ ! -e "${TMP}/victim-dir/nonexistent" ]

gen "${TMP}/stale" '{"mult": {"derived-flags": {"cpu": 0.90}, "sync-direct": {"cpu": 0.90}, "s3-time": {"cpu": 0.90}}, "stale": ["derived-flags", "base-aa"], "notested": ["sync-direct"]}'
analyze "${TMP}/stale" >"${TMP}/stale.json"
check "検査後に成果物が変わった腕（ハッシュ不一致）は Go にならない" [ "$(verdict "${TMP}/stale.json" derived-flags)" = undeterminable ]
check "検査したハッシュの記録が無い腕は Go にならない" [ "$(verdict "${TMP}/stale.json" sync-direct)" = undeterminable ]
check "基準腕の検査結果が古ければ全腕が判定不能" [ "$(verdict "${TMP}/stale.json" s3-time)" = undeterminable ]
jcheck "古い検査結果の理由が記録される" "${TMP}/stale.json" '.items[] | select(.id == "derived-flags") | .reasons | map(test("再ビルド")) | any'

# --- Cargo.lock の追記のみ検査（diff の終了コード 1 を正常扱いする）---
( set -euo pipefail
  # shellcheck source=/dev/null
  source "${ROOT}/benches/spikes/zero-tax/s3/lock-check.sh"
  L="${TMP}/lock"; mkdir -p "${L}"
  printf 'a\nb\n' >"${L}/orig"
  printf 'a\nb\n' >"${L}/same"; printf 'a\nb\nc\n' >"${L}/append"; printf 'a\nB\n' >"${L}/replace"; printf 'a\n' >"${L}/delete"
  rc=0; lock_is_append_only "${L}/orig" "${L}/same" || rc=$?; [ "${rc}" -eq 0 ] || exit 11
  rc=0; lock_is_append_only "${L}/orig" "${L}/append" || rc=$?; [ "${rc}" -eq 0 ] || exit 12
  rc=0; lock_is_append_only "${L}/orig" "${L}/replace" || rc=$?; [ "${rc}" -eq 1 ] || exit 13
  rc=0; lock_is_append_only "${L}/orig" "${L}/delete" || rc=$?; [ "${rc}" -eq 1 ] || exit 14
  rc=0; lock_is_append_only "${L}/orig" "${L}/missing" 2>/dev/null || rc=$?; [ "${rc}" -eq 2 ] || exit 15
); rc=$?
check "Cargo.lock 検査: 同一・追記は通し、置換・削除は拒否し、diff のエラーは区別する（pipefail 下）" [ "${rc}" -eq 0 ]

# --- 飽和条件の境界（met は出力する丸め後の値から計算する）---
gen "${TMP}/edge" '{"mult": {"derived-flags": {"cpu": 0.90}}}'
jq -c 'if .arm == "base" then .points |= map(.machine.busy_pct = 94.999) else . end' "${TMP}/edge/sessions.jsonl" >"${TMP}/edge/s.tmp" && mv "${TMP}/edge/s.tmp" "${TMP}/edge/sessions.jsonl"
analyze "${TMP}/edge" >/dev/null
jcheck "M1: busy 94.999 は value=95 かつ met=true" "${TMP}/edge/v1/base.json" \
    '.cases[] | select(.metric == "M1") | .saturation.conditions.server_cpu | .value == 95 and .met == true'
vrc=0; bash "${ROOT}/benches/validate-result.sh" "${TMP}/edge/v1/"*.json >/dev/null 2>&1 || vrc=$?
if [ "${vrc}" -eq 2 ]; then echo "SKIP: jsonschema なし"; else check "M1 の境界値の結果 JSON が意味検査に適合する" [ "${vrc}" -eq 0 ]; fi
check "cond: 値から再計算した met が出力の met と一致する（境界値の列挙）" python3 -E - "${PY}" <<'PYEOF'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("s3m", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
for op, thr in (("ge", 95), ("lt", 70), ("lt", 2)):
    for d in (-0.011, -0.006, -0.005, -0.004, -0.001, 0.0, 0.001, 0.004, 0.005, 0.006, 0.011):
        c = m.cond(thr + d, thr, op, "r")
        want = c["value"] >= thr if op == "ge" else c["value"] < thr
        assert c["met"] == want, (op, thr, d, c)
PYEOF

# --- symlink の許可リスト（macOS 既知のルート直下リンクのみ。所有者は見ない）---
SO="${ROOT}/benches/lib/safe-out.sh"
check "許可リスト: 出力先検査に所有者（root）の判定が残っていない" bash -c "! grep -nE 'ls -ld|st_uid|owner' '${SO}' '${PY}'"
W="${TMP}/sw"; mkdir -p "${W}/private/tmp"; ln -s private/tmp "${W}/tmp"
bash -c "source '${SO}'; safe_out_path '${W}/tmp/x' t" >/dev/null 2>&1 && ng "ルート直下でない tmp -> private/tmp を拒否しない" || ok "ルート直下でない tmp -> private/tmp の symlink を拒否する"
py analyze --sessions "${TMP}/go/sessions.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${W}/tmp/o" --boot 100 >/dev/null 2>&1 && ng "py: ルート直下でない既知名の symlink を拒否しない" || ok "py: ルート直下でない既知名の symlink を拒否する"
bash -c "source '${SO}'; safe_out_path '/tmp/s3-test-x/y' t" >/dev/null 2>&1 && ok "許可リスト: /tmp 経由の正常系（シェル）" || ng "/tmp 経由の正常系（シェル）が拒否される"
check "許可リスト: /tmp 経由の正常系（Python）と規則の単体検査" python3 -E - "${PY}" <<'PYEOF'
import importlib.util, os, sys
spec = importlib.util.spec_from_file_location("s3m", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
m.check_out_path("/tmp/s3-test-x/y")
rl = {"/tmp": "private/tmp", "/var": "/private/var", "/etc": "private/etc"}
orig = os.readlink
try:
    os.readlink = lambda p: rl.get(p, "elsewhere")
    assert m.os_known_link("/tmp", "tmp") and m.os_known_link("/var", "var") and m.os_known_link("/etc", "etc")
    assert not m.os_known_link("/usr", "usr") and not m.os_known_link("/home", "home")   # 許可リスト外のルート直下
    assert not m.os_known_link("/a/tmp", "tmp")                                         # ルート直下でない
    rl["/tmp"] = "/elsewhere/tmp"
    assert not m.os_known_link("/tmp", "tmp")                                           # リンク先が不一致
    rl["/var"] = "private/tmp"
    assert not m.os_known_link("/var", "var")                                           # 同名でないリンク先
finally:
    os.readlink = orig
PYEOF

gen "${TMP}/nopin" '{"mult": {"derived-flags": {"cpu": 0.90}}, "server_cpus": "", "loadgen_cpus": ""}'
analyze "${TMP}/nopin" >"${TMP}/nopin.json"
check "S3_SERVER_CPUS / S3_LOADGEN_CPUS 未指定なら Go にならない" [ "$(verdict "${TMP}/nopin.json" derived-flags)" = undeterminable ]
jcheck "未指定時の M5 検査は unevaluable と記録される" "${TMP}/nopin.json" '.items[] | select(.id == "derived-flags") | [.checks[] | select(.name | test("^M5"))] | length == 6 and all(.status == "unevaluable")'

gen "${TMP}/sus" '{"sd": 0.002, "mult": {"derived-flags": {"cpu": 0.90, "p99": 1.004}}}'
analyze "${TMP}/sus" >"${TMP}/sus.json"
check "悪化が MDE 以上 T 未満なら保留（退行疑い）" [ "$(verdict "${TMP}/sus.json" derived-flags)" = hold_regression_suspect ]

gen "${TMP}/noisy" '{"sd": 0.15, "mult": {"derived-flags": {"cpu": 0.97}}}'
analyze "${TMP}/noisy" >"${TMP}/noisy.json"
check "T_run が 5% を超え改善が T 未満なら判定不能" [ "$(verdict "${TMP}/noisy.json" derived-flags)" = undeterminable ]

gen "${TMP}/cfg" '{"mult": {"derived-flags": {"cpu": 0.90}, "sync-direct": {"cpu": 0.90}}, "cfg": {"derived-flags": "mismatched"}, "ac18": {"sync-direct": "fail"}}'
analyze "${TMP}/cfg" >"${TMP}/cfg.json"
check "設定ダンプ不一致の腕は Go にならない" [ "$(verdict "${TMP}/cfg.json" derived-flags)" = undeterminable ]
check "AC18 不合格の腕は Go にならない" [ "$(verdict "${TMP}/cfg.json" sync-direct)" = undeterminable ]

gen "${TMP}/short" '{"mult": {"derived-flags": {"cpu": 0.90}}, "drop": {"derived-flags": 2}}'
analyze "${TMP}/short" >"${TMP}/short.json"
check "有効セッション数が予定数に満たなければ判定不能" [ "$(verdict "${TMP}/short.json" derived-flags)" = undeterminable ]

gen "${TMP}/excl" '{}'
jq -c --argjson n "$(jq -s '[.[] | select(.arm == "base-aa")][0].session' "${TMP}/excl/sessions.jsonl")" \
    'if .arm == "base-aa" and .session == $n then .points |= map(.worker_util = 0.1) else . end' "${TMP}/excl/sessions.jsonl" >"${TMP}/excl/s.tmp"
mv "${TMP}/excl/s.tmp" "${TMP}/excl/sessions.jsonl"
analyze "${TMP}/excl" >"${TMP}/excl.json"
jcheck "base-aa の除外計数は 1 セッションにつき 1 回だけ数える" "${TMP}/excl.json" \
    '[.excluded["base-aa"][] | .unsaturated] | all(. == 1)'

# --- 決定性・T_ref・出力 ---
analyze "${TMP}/go" >"${TMP}/go2.json"
check "同じ入力から同じ JSON がバイト単位で出る" cmp -s "${TMP}/go.json" "${TMP}/go2.json"
py render --input "${TMP}/go.json" >"${TMP}/go.md"; check "render が成功" [ $? -eq 0 ]
check "md に結論と実施しなかった項目がある" bash -c "grep -q '^## 1. 結論' '${TMP}/go.md' && grep -q '^## 8. 実施しなかった項目' '${TMP}/go.md' && grep -q '応答の事前直列化' '${TMP}/go.md'"
check "md に M5 の飽和の集計がある" bash -c "grep -q '^### M5 の飽和' '${TMP}/go.md' && grep -qE '^\| gate_401 \| base \| [0-9]+ \|' '${TMP}/go.md'"
check "smoke が無ければ付帯節を出さない" bash -c "! grep -q 'smoke' '${TMP}/go.md'"
jq '.smoke = {label: "smoke（参考値）", caveat: "3 ラウンドの参考値で判定ではない",
  sections: [{title: "0. 位置づけ", notes: ["n1"], tables: [{title: "時間", header: ["段", "分"], rows: [["build", 42]]}]}]}' "${TMP}/go.json" >"${TMP}/smoke.json"
py render --input "${TMP}/smoke.json" >"${TMP}/smoke.md"
check "smoke の付帯節を JSON から描く" bash -c "head -1 '${TMP}/smoke.md' | grep -q 'smoke（参考値）' && grep -q '^## 0. 位置づけ' '${TMP}/smoke.md' && grep -q '^| build | 42 |$' '${TMP}/smoke.md' && grep -q '3 ラウンドの参考値で判定ではない' '${TMP}/smoke.md'"
analyze "${TMP}/go" --t-ref "${ROOT}/benches/reports/issue1073-aa-mde.json" >"${TMP}/ref.json"
jcheck "T_ref を読むと w1c256 の主指標の T_used が T_ref 以上になる" "${TMP}/ref.json" '.thresholds["m13:w1c256:server_cpu_us_per_req"] | .t_ref == 0.05 and .t_used >= 0.05'
jcheck "T_ref の無い指標は T_ref が null" "${TMP}/ref.json" '.thresholds["m13:w1c256:rss_hwm_kib"].t_ref == null'
jcheck "M1 は単一点のため未飽和で result が null" "${TMP}/go.json" '[.m1_saturation[] | .status] | all(. == "unsaturated")'
check "結果 JSON v1 が腕ごとに出る" bash -c "ls '${TMP}/go/v1'/*.json | wc -l | grep -q 5"
jcheck "M1 の v1 は未飽和で result が null" "${TMP}/go/v1/base.json" '.cases[] | select(.metric == "M1") | .result == null'
if bash "${ROOT}/benches/validate-result.sh" "${TMP}/go/v1/"*.json >/dev/null 2>&1; then ok "腕ごとの結果 JSON がスキーマ v1 に適合する"
else
    rc=$(bash "${ROOT}/benches/validate-result.sh" "${TMP}/go/v1/"*.json >/dev/null 2>&1; echo $?)
    if [ "${rc}" -eq 2 ]; then skip "jsonschema が無くスキーマ検証できない"; else ng "腕ごとの結果 JSON がスキーマ v1 に不適合"; fi
fi

# --- 入力の異常系 ---
printf '{"session":0,"arm":"zzz","points":[]}\n' >"${TMP}/bad.jsonl"
py analyze --sessions "${TMP}/bad.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${TMP}/o" >/dev/null 2>&1 && ng "未知の腕を拒否しない" || ok "未知の腕を拒否する"
printf '{"session":0,"arm":"base","points":[{"workers":1,"conns":256,"server_cpu_us_per_req":-1}]}\n' >"${TMP}/neg.jsonl"
py analyze --sessions "${TMP}/neg.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${TMP}/o" >/dev/null 2>&1 && ng "負値を拒否しない" || ok "負値を拒否する"
printf '{"session":0,"arm":"base","points":[],"x":"/etc/passwd"}\n' >"${TMP}/abs.jsonl"
py analyze --sessions "${TMP}/abs.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "${TMP}/o" >/dev/null 2>&1 && ng "未知キー・絶対パスを拒否しない" || ok "未知キー・絶対パスを拒否する"

# --- run / resume（偽の run-probe / bench-reject / 静穏ライブラリ） ---
mkdir -p "${TMP}/arms/bin"
printf '#!/bin/sh\necho same\n' >"${TMP}/arms/bin/stub"
for a in ${ARMS//,/ }; do
    mkdir -p "${TMP}/arms/bin/${a}"
    cp "${TMP}/arms/bin/stub" "${TMP}/arms/bin/${a}/core-bench"
    cp "${TMP}/arms/bin/stub" "${TMP}/arms/bin/${a}/reject-server"
done
printf '#!/bin/sh\necho load\n' >"${TMP}/arms/bin/reject-load"
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
python3 -E - "${TMP}/arms" "${ARMS}" "$(sha "${TMP}/arms/bin/stub")" "$(sha "${TMP}/arms/bin/reject-load")" <<'PYEOF'
import json, sys
d, arms, s, rl = sys.argv[1], sys.argv[2].split(","), sys.argv[3], sys.argv[4]
m = {"schema": "s3-arms/v1", "base": "0" * 39 + "1", "version": "0.6.1", "lock_sha256": "a" * 64, "reject_load_sha256": rl,
     "arm_order": arms, "arms": {a: {"patches": [], "core_bench_sha256": s, "reject_server_sha256": s, "ac18": {"status": "pass"},
                                     "config_dump": {"status": "matched", "limits": {"max_body_bytes": 1048576}}} for a in arms}}
json.dump(m, open(d + "/manifest.json", "w"))
PYEOF
cat >"${TMP}/probe-stub.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
mkdir -p "${OUT_DIR}/raw"
echo "snapshot_loadavg1=0.10" >"${OUT_DIR}/raw/env-before.txt"
test "${PROBE_RSS:-0}" = 1 || { echo "PROBE_RSS が渡っていない" >&2; exit 1; }
jq -n '{environment: {kernel: "6.8", arch: "x86_64", cpu_model: "stub", ncpu: 8, oha: "1.15.0", jq: "jq-1.7", rustc: "rustc 1.90"},
  points: [range(1;3) as $w | {workers: $w, conns: 256, valid: true, invalid_reason: "", worker_util: 0.97, oha_cores: 1.0,
    server_cpu_us_per_req: (10 * $w), rps: 1000, machine_cpu_us_per_req: 20, p99_ms: 2, rss_kib: {hwm: 50000, end: 49000},
    machine: {busy_pct: 40, softirq_pct: 5, window_jiffies: 1000, delta_jiffies: {steal: 0}}}]}' >"${OUT_DIR}/result.json"
EOF
cat >"${TMP}/reject-stub.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
test "${SKIP_BUILD:-}" = 1 && test -x "${REJECT_SERVER_BIN}" && test -x "${REJECT_LOAD_BIN}" || { echo "外部バイナリ指定が渡っていない" >&2; exit 1; }
case "${OUT_DIR}" in /*) ;; *) echo "OUT_DIR は絶対パス必須" >&2; exit 1 ;; esac
mkdir -p "${OUT_DIR}"
sat='{"status":"unsaturated","conditions":{"server_cpu":{"value":40,"threshold":95,"op":"ge","met":false},"rps_growth":{"value":1,"threshold":2,"op":"lt","met":true,"compared_with_connections":128},"loadgen_cpu":{"value":30,"threshold":70,"op":"lt","met":true},"errors":{"value":0,"threshold":0,"op":"eq","met":true,"non_2xx":0,"conn_errors":0}},"unsaturated_reasons":["server_cpu"]}'
sweep='[{"connections":256,"rps":1000,"server_cpu_pct":40,"loadgen_cpu_pct":30,"non_2xx":0,"conn_errors":0}]'
jq -n --argjson sat "${sat}" --argjson sw "${sweep}" '{paths: ([("gate_401","gate_403","gate_429","not_found_404","payload_too_large_413","malformed_400")] | map({path: ., metric: "M5", rps: 1000, cpu_per_request_us: 3, ratio_vs_healthy_rps: 1.2, saturated: false, connections: 256})),
  cases: 0}' | jq '{paths: .paths}' >"${OUT_DIR}/summary.json"
jq -n --argjson sat "${sat}" --argjson sw "${sweep}" '{cases: ([("gate_401","gate_403","gate_429","not_found_404","payload_too_large_413","malformed_400")] | map({id: ("m5-reject-bench-" + gsub("_"; "-")), metric: "M5", saturation: $sat, sweep: $sw}))}' >"${OUT_DIR}/result.json"
EOF
cat >"${TMP}/excl.sh" <<'EOF'
acquire_exclusive_lock() { return 0; }
release_exclusive_lock() { return 0; }
wait_for_quiescence() { [ ! -f "${S3_TEST_BLOCK:-/nonexistent}" ]; }
LOAD1_MAX=1.0
EOF
export S3_RUN_PROBE="${TMP}/probe-stub.sh" S3_BENCH_REJECT="${TMP}/reject-stub.sh" S3_EXCLUSIVE_LIB="${TMP}/excl.sh" S3_BOOT_ITERS=200
export LOAD1_MAX=1.0
# VM の識別（boot_id）。テストでは fixture で与える（Linux 以外でも動かすため）。
printf 'boot-aaaa\n' >"${TMP}/boot-a"; printf 'boot-bbbb\n' >"${TMP}/boot-b"; printf 'boot-cccc\n' >"${TMP}/boot-c"
export S3_BOOT_ID_FILE="${TMP}/boot-a"
RUN="${TMP}/run"
bash "${S3}" run --run-dir "${RUN}" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 9 --max-sessions 4 >"${TMP}/run.out" 2>&1 || cat "${TMP}/run.out" >&2
check "run は --max-sessions で打ち切る" [ "$(grep -c . "${RUN}/sessions.jsonl")" -eq 4 ]
touch "${TMP}/block"
S3_TEST_BLOCK="${TMP}/block" bash "${S3}" resume --run-dir "${RUN}" >/dev/null 2>&1; rc=$?
if [ "${rc}" -eq 2 ] && [ -s "${RUN}/blocked.jsonl" ]; then ok "静穏未達は BLOCKED（exit 2）で記録される"; else ng "静穏未達は BLOCKED（exit 2）で記録される"; fi
bash "${S3}" resume --run-dir "${RUN}" --max-sessions 100 >/dev/null 2>&1
if [ "$(grep -c . "${RUN}/sessions.jsonl")" -eq 15 ] && [ "$(grep -c . "${RUN}/m5.jsonl")" -eq 15 ]; then ok "resume で全セッションが揃う"; else ng "resume で全セッションが揃う"; fi
jcheck "M1/M3 の記録に RSS が入る" "${RUN}/sessions.jsonl" -s 'all(.[]; all(.points[]; .rss_hwm_kib == 50000))'
jcheck "M5 の記録に飽和と掃引が入る" "${RUN}/m5.jsonl" -s 'all(.[]; all(.paths[]; (.saturation.status != null) and (.sweep | length) > 0))'
bash "${S3}" analyze --run-dir "${RUN}" --out "${TMP}/run.json" --v1-dir "${TMP}/run-v1" >/dev/null 2>"${TMP}/an.err"; rc=$?
check "run の成果物を analyze できる" [ "${rc}" -eq 0 ]
jcheck "analyze の出力が s3-items/v1" "${TMP}/run.json" '.schema == "s3-items/v1"'
jcheck "最小ラウンド数ではいずれの項目も Go にならない（予定数ぎりぎりの A/A）" "${TMP}/run.json" '[.items[] | select(.verdict != null) | .verdict] | all(. != "go")'
bash "${S3}" resume --run-dir "${RUN}" >/dev/null 2>&1 && ok "完了済みの resume は成功" || ng "完了済みの resume が失敗"
echo x >>"${RUN}/bin/derived-flags/core-bench"
bash "${S3}" resume --run-dir "${RUN}" >/dev/null 2>&1 && ng "バイナリ差し替えを検知しない" || ok "バイナリ差し替えを検知して resume を拒否する"

# --- 実行（VM）番号の記録と検証（#1196） ---
printf '#!/usr/bin/env bash\necho x >>"%s/rcalls"\nexec bash "%s/probe-stub.sh"\n' "${TMP}" "${TMP}" >"${TMP}/probe-cnt.sh"
printf '#!/usr/bin/env bash\necho x >>"%s/rcalls"\nexec bash "%s/reject-stub.sh"\n' "${TMP}" "${TMP}" >"${TMP}/reject-cnt.sh"
RN="${TMP}/runs"
s3r() { S3_RUN_PROBE="${TMP}/probe-cnt.sh" S3_BENCH_REJECT="${TMP}/reject-cnt.sh" bash "${S3}" "$@"; }
: >"${TMP}/rcalls"
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r run --run-dir "${RN}" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --run-sessions 6 >/dev/null 2>&1
jcheck "run: 記録に run=1 が入り、--run-sessions で 6 件で止まる" "${RN}/sessions.jsonl" -s 'length == 6 and all(.[]; .run == 1)'
jcheck "run: meta.runs に実行 1 と boot の短縮ハッシュが入る（boot_id の生値は無い）" "${RN}/meta.json" '(.runs | length) == 1 and .runs[0].run == 1 and (.runs[0].boot | test("^[0-9a-f]{16}$"))'
check "run: boot_id の生値を成果物に残さない" bash -c '! grep -rq "boot-aaaa" "$0"' "${RN}"
n0="$(grep -c . "${TMP}/rcalls")"
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${RN}" --run-sessions 6 >/dev/null 2>&1
check "resume: 同じ VM で --run-sessions が実行済みなら何も測らない" [ "$(grep -c . "${TMP}/rcalls")" -eq "${n0}" ]
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${RN}" --run-sessions 8 >/dev/null 2>&1
jcheck "resume: 同じ VM なら実行番号は 1 のまま、残りの 2 件だけ進む" "${RN}/sessions.jsonl" -s 'length == 8 and all(.[]; .run == 1)'
n1="$(grep -c . "${TMP}/rcalls")"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${RN}" --run-sessions 5 >"${TMP}/e1.out" 2>&1; rc=$?
if [ "${rc}" -ne 0 ] && [ "$(grep -c . "${TMP}/rcalls")" -eq "${n1}" ] && grep -q -- '--next-run' "${TMP}/e1.out"; then ok "resume: 別 VM で --next-run が無ければ拒否し、計測しない"; else ng "resume: 別 VM で --next-run が無ければ拒否し、計測しない"; fi
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${RN}" --next-run --run-sessions 5 >/dev/null 2>&1; rc=$?
if [ "${rc}" -ne 0 ] && [ "$(grep -c . "${TMP}/rcalls")" -eq "${n1}" ]; then ok "resume: 同じ VM に --next-run を付けると拒否する（実行番号を水増しできない）"; else ng "resume: 同じ VM に --next-run を付けると拒否する"; fi
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${RN}" --next-run --run-sessions 5 >/dev/null 2>&1
jcheck "resume --next-run: 実行 2 が meta.runs に追加される" "${RN}/meta.json" '(.runs | map(.run)) == [1, 2] and .runs[0].boot != .runs[1].boot'
jcheck "resume --next-run: 以降の記録は run=2 で、実行 2 は 5 件" "${RN}/sessions.jsonl" -s '([.[] | select(.run == 2)] | length) == 5 and ([.[] | select(.run == 1)] | length) == 8'
jcheck "resume --next-run: 実行ごとの環境（トポロジ・env）が番号に紐づく" "${RN}/meta.json" '.runs[1] | has("env_manifest") and has("topology_sha256_16") and has("started") and (.environment.kernel != null)'
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${RN}" --next-run >/dev/null 2>&1; rc=$?
check "resume --next-run: 以前の実行で使った VM に戻る（boot 重複）のを拒否する" [ "${rc}" -ne 0 ]
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${RN}" >/dev/null 2>&1; rc=$?
check "resume: 現在の実行（2）と異なる VM からの --next-run 無し resume を拒否する" [ "${rc}" -ne 0 ]
bash "${S3}" run --run-dir "${TMP}/nr" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --next-run >/dev/null 2>&1 && ng "run に --next-run を付けて通る" || ok "run に --next-run を付けると拒否する"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${RN}" --run-sessions 100 --max-sessions 100 >/dev/null 2>&1
check "resume: 実行 2 で全セッションが揃う" [ "$(grep -c . "${RN}/sessions.jsonl")" -eq 15 ] && [ "$(grep -c . "${RN}/m5.jsonl")" -eq 15 ]
S3_BOOT_ID_FILE="${TMP}/boot-b" bash "${S3}" analyze --run-dir "${RN}" --out "${TMP}/runs.json" --v1-dir "${TMP}/runs-v1" >/dev/null 2>&1; rc=$?
check "analyze: 複数の実行にまたがる記録を解析できる" [ "${rc}" -eq 0 ]
jcheck "analyze: runs の件数が出る（実行 1 = 8・0、実行 2 = 7・15）" "${TMP}/runs.json" '.runs == [{run: 1, m13_sessions: 8, m5_sessions: 0}, {run: 2, m13_sessions: 7, m5_sessions: 15}]'
check "render: 複数の実行にまたがる旨の限界を書く" bash -c 'bash "$0" render --input "$1" | grep -q "複数の実行（VM）にまたがる"' "${S3}" "${TMP}/runs.json"
check "成果物に run-id・VM 名の形（fandhe-bench-）が無い" bash -c '! grep -rq "fandhe-bench-" "$0" "$1"' "${RN}" "${TMP}/runs.json"
# 検証の異常系（check-runs）。meta.runs と記録を壊して、いずれも拒否されること。
cr() { py check-runs --meta "$1" --sessions "${RN}/sessions.jsonl" --m5 "${RN}/m5.jsonl" --schedule "${RN}/schedule.json" >/dev/null 2>&1; }
check "check-runs: 正常な記録は通る" cr "${RN}/meta.json"
jq '.runs[1].run = 3' "${RN}/meta.json" >"${TMP}/m-gap.json"; cr "${TMP}/m-gap.json" && ng "check-runs: 実行番号の欠番を拒否する" || ok "check-runs: 実行番号の欠番を拒否する"
jq '.runs[1].run = 1' "${RN}/meta.json" >"${TMP}/m-dup.json"; cr "${TMP}/m-dup.json" && ng "check-runs: 実行番号の重複を拒否する" || ok "check-runs: 実行番号の重複を拒否する"
jq '.runs[1].boot = .runs[0].boot' "${RN}/meta.json" >"${TMP}/m-boot.json"; cr "${TMP}/m-boot.json" && ng "check-runs: 同じ VM が 2 つの実行になるのを拒否する" || ok "check-runs: 同じ VM が 2 つの実行になるのを拒否する"
jq '.runs |= .[0:1]' "${RN}/meta.json" >"${TMP}/m-short.json"; cr "${TMP}/m-short.json" && ng "check-runs: meta に無い run の記録を拒否する" || ok "check-runs: meta に無い run の記録を拒否する"
jq -c 'if .session == 2 then .run = 2 elif .session == 3 then .run = 1 else . end' "${RN}/sessions.jsonl" >"${TMP}/s-back.jsonl"
py check-runs --meta "${RN}/meta.json" --sessions "${TMP}/s-back.jsonl" --m5 "${RN}/m5.jsonl" --schedule "${RN}/schedule.json" >/dev/null 2>&1 && ng "check-runs: 予定表の順で run が戻るのを拒否する" || ok "check-runs: 予定表の順で run が戻るのを拒否する"
jq -c 'if .session == 2 then del(.run) else . end' "${RN}/sessions.jsonl" >"${TMP}/s-norun.jsonl"
py check-runs --meta "${RN}/meta.json" --sessions "${TMP}/s-norun.jsonl" --m5 "${RN}/m5.jsonl" --schedule "${RN}/schedule.json" >/dev/null 2>&1 && ng "check-runs: run の欠けた記録を拒否する" || ok "check-runs: run の欠けた記録を拒否する"
jq 'del(.runs)' "${RN}/meta.json" >"${TMP}/m-legacy.json"; cr "${TMP}/m-legacy.json" && ng "check-runs: meta.runs 無しで記録に run があるのを拒否する" || ok "check-runs: meta.runs 無しで記録に run があるのを拒否する"
# 持ち越し先に空ディレクトリ（sessions/・m5/）が無くても、resume が作り直す（tar は空ディレクトリを運ばない）
rm -rf "${TMP}/runs-nodir"; cp -R "${RN}" "${TMP}/runs-nodir"; rm -rf "${TMP}/runs-nodir/m5" "${TMP}/runs-nodir/sessions"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${TMP}/runs-nodir" >/dev/null 2>&1
check "resume: sessions/・m5/ が無くても作り直して続けられる" [ -d "${TMP}/runs-nodir/m5" ] && [ -d "${TMP}/runs-nodir/sessions" ]
# 書きかけのセッションディレクトリ（記録の行が無い）は消して測り直す
rm -rf "${TMP}/runs-part"; S3_BOOT_ID_FILE="${TMP}/boot-a" s3r run --run-dir "${TMP}/runs-part" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --run-sessions 3 >/dev/null 2>&1
parm="$(jq -r '.m13[] | select(.index == 3) | .arm' "${TMP}/runs-part/schedule.json")"
mkdir -p "${TMP}/runs-part/sessions/0003-${parm}/raw"; echo junk >"${TMP}/runs-part/sessions/0003-${parm}/raw/junk"
S3_BOOT_ID_FILE="${TMP}/boot-a" s3r resume --run-dir "${TMP}/runs-part" --run-sessions 4 >/dev/null 2>&1
check "resume: 書きかけのセッションディレクトリを消して測り直し、記録は 1 行になる" bash -c "[ ! -e '${TMP}/runs-part/sessions/0003-${parm}/raw/junk' ] && [ \"\$(jq -c 'select(.session == 3)' '${TMP}/runs-part/sessions.jsonl' | grep -c .)\" -eq 1 ]"
# --next-run: ハーネスの commit が run 時と違えば拒否する（BENCH_GIT_REF が実行の間に動いた場合）
rm -rf "${TMP}/runs-cm"; cp -R "${TMP}/runs-part" "${TMP}/runs-cm"; jq '.harness.commit = "deadbeef"' "${TMP}/runs-part/meta.json" >"${TMP}/runs-cm/meta.json"
n3="$(grep -c . "${TMP}/rcalls")"
S3_BOOT_ID_FILE="${TMP}/boot-c" s3r resume --run-dir "${TMP}/runs-cm" --next-run >/dev/null 2>&1; rc=$?
check "resume --next-run: ハーネスの commit が run 時と異なれば拒否し、計測しない" bash -c "[ ${rc} -ne 0 ] && [ \"\$(grep -c . '${TMP}/rcalls')\" -eq ${n3} ]"
# 実行ごとの環境は、計測の種類によらず実行の開始時に採取する（件数 0 の実行でも、実行 N の値で environment が更新される）
mkdir -p "${TMP}/shim"
printf '#!/bin/sh\nif [ "$1" = "-r" ]; then cat "%s/uname-r"; else exec /usr/bin/uname "$@"; fi\n' "${TMP}" >"${TMP}/shim/uname"; chmod +x "${TMP}/shim/uname"
rm -rf "${TMP}/runs-env"
echo kernel-one >"${TMP}/uname-r"; PATH="${TMP}/shim:${PATH}" S3_BOOT_ID_FILE="${TMP}/boot-a" s3r run --run-dir "${TMP}/runs-env" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --run-sessions 0 >/dev/null 2>&1
jcheck "run: 実行 1 の開始時に環境が採取される（セッション 0 件でも）" "${TMP}/runs-env/meta.json" '.runs[0].environment.kernel == "kernel-one" and .environment.kernel == "kernel-one" and .runs[0].environment.ncpu != null'
echo kernel-two >"${TMP}/uname-r"; PATH="${TMP}/shim:${PATH}" S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${TMP}/runs-env" --next-run --run-sessions 0 >/dev/null 2>&1
jcheck "resume --next-run: 計測する種類によらず、実行 2 の環境が runs と environment に入る（実行 1 の値のまま残らない）" "${TMP}/runs-env/meta.json" '.runs[1].environment.kernel == "kernel-two" and .runs[0].environment.kernel == "kernel-one" and .environment.kernel == "kernel-two"'
# 欠落: sessions.jsonl / m5.jsonl が無いまま resume すると、測定済みのセッションを重複して測る。拒否する。
rm -rf "${TMP}/runs-miss"; cp -R "${RN}" "${TMP}/runs-miss"; rm "${TMP}/runs-miss/sessions.jsonl"
n2="$(grep -c . "${TMP}/rcalls")"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${TMP}/runs-miss" >/dev/null 2>&1; rc=$?
if [ "${rc}" -ne 0 ] && [ ! -e "${TMP}/runs-miss/sessions.jsonl" ] && [ "$(grep -c . "${TMP}/rcalls")" -eq "${n2}" ]; then ok "resume: sessions.jsonl の欠落を拒否する（作り直さず、計測しない）"; else ng "resume: sessions.jsonl の欠落を拒否する"; fi
rm -rf "${TMP}/runs-leg"; cp -R "${RN}" "${TMP}/runs-leg"; jq 'del(.runs)' "${RN}/meta.json" >"${TMP}/runs-leg/meta.json"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${TMP}/runs-leg" >/dev/null 2>&1 && ng "resume: runs の無い meta.json を拒否しない" || ok "resume: runs の無い meta.json を拒否する"
rm -rf "${TMP}/runs-bad"; cp -R "${RN}" "${TMP}/runs-bad"; jq '.runs[1].run = 3' "${RN}/meta.json" >"${TMP}/runs-bad/meta.json"
S3_BOOT_ID_FILE="${TMP}/boot-b" s3r resume --run-dir "${TMP}/runs-bad" >/dev/null 2>&1 && ng "resume: 実行番号の欠番を拒否しない" || ok "resume: 実行番号の欠番を拒否する"
# /proc の boot_id は stat の大きさが 0（`-s` が偽）で、中身を読まないと判定できない（#1107 の実機で踏んだ）。
# どこでも走る代用として大きさ 0 のパイプ（プロセス置換。修正前は `-f` で落ちる）を使い、実機と同じ原因は Linux でだけ走る下の /proc のケースで確かめる
rm -rf "${TMP}/runs-proc"; S3_BOOT_ID_FILE=<(printf 'boot-aaaa\n') s3r run --run-dir "${TMP}/runs-proc" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --run-sessions 0 >/dev/null 2>&1; rc=$?
if [ "${rc}" -eq 0 ] && [ "$(jq -r '.runs[0].boot' "${TMP}/runs-proc/meta.json")" = "$(jq -r '.runs[0].boot' "${RN}/meta.json")" ]; then ok "大きさ 0 と報告される boot_id（/proc 相当）を読み、ファイルと同じ短縮ハッシュになる"; else ng "大きさ 0 と報告される boot_id（/proc 相当）を読めない"; fi
if [ -r /proc/sys/kernel/random/boot_id ]; then
    rm -rf "${TMP}/runs-realproc"; (unset S3_BOOT_ID_FILE; s3r run --run-dir "${TMP}/runs-realproc" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 --run-sessions 0 >/dev/null 2>&1) && ok "実際の /proc の boot_id を読める" || ng "実際の /proc の boot_id を読めない"
fi
S3_BOOT_ID_FILE="${TMP}/nonexistent" s3r run --run-dir "${TMP}/runs-noboot" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 >/dev/null 2>&1 && ng "boot_id を読めないのに run が通る" || ok "boot_id を読めなければ run を拒否する（VM を識別できない）"

(cd "${TMP}" && bash "${S3}" run --run-dir relrun --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 2 --max-sessions 16 >"${TMP}/rel.out" 2>&1); rc=$?
if [ "${rc}" -eq 0 ] && [ -s "${TMP}/relrun/m5.jsonl" ]; then ok "相対パスの run-dir でも M5 まで進む"; else ng "相対パスの run-dir でも M5 まで進む"; fi
bash "${S3}" run --run-dir "${TMP}/run2/../x" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 1 >/dev/null 2>&1 && ng "run-dir の .. を拒否しない" || ok "run-dir の .. を拒否する"
mkdir -p "${TMP}/real"; ln -s "${TMP}/real" "${TMP}/link"
bash "${S3}" run --run-dir "${TMP}/link/r" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 1 >/dev/null 2>&1 && ng "run-dir の symlink を拒否しない" || ok "run-dir の symlink を拒否する"
cp -R "${TMP}/arms" "${TMP}/arms2"; echo y >>"${TMP}/arms2/bin/base-aa/core-bench"
bash "${S3}" run --run-dir "${TMP}/run3" --arms-dir "${TMP}/arms2" --rounds 3 --m5-rounds 3 --seed 1 >/dev/null 2>&1 && ng "base-aa の不一致を拒否しない" || ok "base-aa の sha256 不一致で止まる"
bash "${S3}" run --run-dir "${TMP}/run4" --arms-dir "${TMP}/arms" --rounds 2 --m5-rounds 3 --seed 1 >/dev/null 2>&1 && ng "ラウンド数の下限を検査しない" || ok "ラウンド数 3 未満を拒否する"
DR="$(bash "${S3}" --dry-run --rounds 30 --m5-rounds 10 --seed 1 2>&1)"
check "dry-run が見積りと環境変数を表示する" bash -c 'grep -q 見積り <<<"$0" && grep -q PROBE_RSS=1 <<<"$0"' "${DR}"

# --- 出力先の symlink 拒否（親要素・中間ディレクトリ・既存の出力ファイル）---
BA="${ROOT}/benches/spikes/zero-tax/s3/build-arms.sh"
pyan() { py analyze --sessions "${TMP}/go/sessions.jsonl" --m5 "${TMP}/go/m5.jsonl" --meta "${TMP}/go/meta.json" --manifest "${TMP}/go/manifest.json" \
    --schedule "${TMP}/go/schedule.json" --seed t --out-dir "$1" --boot 100; }
unchanged() { [ "$(cat "$1")" = keep ]; }
V="${TMP}/sv"; mkdir -p "${V}/real" "${V}/victim"; echo keep >"${V}/victim/f"
# Python 解析 CLI: 親要素が symlink
ln -s "${V}/real" "${V}/plink"
pyan "${V}/plink/results" >/dev/null 2>&1 && ng "py: 親要素の symlink を拒否しない" || ok "py: 親要素が symlink の --out-dir を拒否する"
check "py: 親要素 symlink の先に何も作られない" [ ! -e "${V}/real/results" ]
# Python: 中間ディレクトリが symlink（宛先は別の既存ディレクトリ）
mkdir -p "${V}/o1"; ln -s "${V}/victim" "${V}/o1/mid"
pyan "${V}/o1/mid/sub" >/dev/null 2>&1 && ng "py: 中間 symlink を拒否しない" || ok "py: 中間ディレクトリが symlink の --out-dir を拒否する"
check "py: 中間 symlink の先が書き換わらない" unchanged "${V}/victim/f" && check "py: 中間 symlink の先に結果が作られない" [ ! -e "${V}/victim/sub" ]
# Python: 出力ディレクトリ自身が symlink
ln -s "${V}/victim" "${V}/o2"
pyan "${V}/o2" >/dev/null 2>&1 && ng "py: 出力先自身の symlink を拒否しない" || ok "py: 出力先自身が symlink なら拒否する"
check "py: 出力先 symlink の先に結果が作られない" [ ! -e "${V}/victim/base.json" ]
# Python: 既存の出力ファイルが symlink（宛先は既存ファイル）
mkdir -p "${V}/o3"; ln -s "${V}/victim/f" "${V}/o3/base.json"
pyan "${V}/o3" >/dev/null 2>&1 && ng "py: 出力ファイルの symlink を拒否しない" || ok "py: 既存の出力ファイルが symlink なら拒否する"
check "py: 出力ファイル symlink の先が書き換わらない" unchanged "${V}/victim/f"
# build-arms.sh: 親要素・arms・bin・既存断片ファイルが symlink
bash "${BA}" finalize --out "${V}/plink/out" >/dev/null 2>&1 && ng "build-arms: 親要素の symlink を拒否しない" || ok "build-arms: --out の親要素が symlink なら拒否する"
check "build-arms: 親要素 symlink の先に何も作られない" [ ! -e "${V}/real/out" ]
for sub in arms bin; do
    rm -rf "${V}/b-${sub}"; mkdir -p "${V}/b-${sub}"; mkdir -p "${V}/b-${sub}/$([ ${sub} = arms ] && echo bin || echo arms)"
    ln -s "${V}/victim" "${V}/b-${sub}/${sub}"
    bash "${BA}" finalize --out "${V}/b-${sub}" >/dev/null 2>&1 && ng "build-arms: ${sub} の symlink を拒否しない" || ok "build-arms: OUT/${sub} が symlink なら拒否する"
    check "build-arms: ${sub} symlink の先が書き換わらない" unchanged "${V}/victim/f"
done
rm -rf "${V}/b-file"; mkdir -p "${V}/b-file/arms" "${V}/b-file/bin"; ln -s "${V}/victim/f" "${V}/b-file/arms/base.json"
bash "${BA}" finalize --out "${V}/b-file" >/dev/null 2>&1 && ng "build-arms: 既存断片の symlink を拒否しない" || ok "build-arms: OUT/arms/base.json が symlink なら拒否する"
check "build-arms: 断片 symlink の先が書き換わらない" unchanged "${V}/victim/f"
# s3-measure.sh analyze: --v1-dir 配下の既存ファイルが symlink
mkdir -p "${V}/v1d"; ln -s "${V}/victim/f" "${V}/v1d/base.json"
bash "${S3}" analyze --run-dir "${RUN}" --out "${V}/an.json" --v1-dir "${V}/v1d" >/dev/null 2>&1 && ng "s3-measure: --v1-dir の symlink を拒否しない" || ok "s3-measure: --v1-dir 配下の symlink を拒否する"
check "s3-measure: --v1-dir の symlink 先が書き換わらない" unchanged "${V}/victim/f"
# bench-reject.sh --assemble: 出力先配下の既存ファイルが symlink
mkdir -p "${V}/rj"; ln -s "${V}/victim/f" "${V}/rj/result.json"
bash "${ROOT}/benches/bench-reject.sh" --assemble "${TMP}/go/sessions.jsonl" "${V}/rj" >/dev/null 2>&1 && ng "bench-reject: 出力先の symlink を拒否しない" || ok "bench-reject: 出力先配下の symlink を拒否する"
check "bench-reject: symlink 先が書き換わらない" unchanged "${V}/victim/f"

# build-arms.sh prepare: registry のキャッシュが空の計測機でも、パッチ前に依存を取得してから
# `cargo metadata --offline` に進む（#1107。fetch 無しでは空の CARGO_HOME で prepare が必ず失敗した）。
# 偽の cargo は fetch が済むまで metadata --offline を失敗させ、空の registry を模す。
FC="${TMP}/fakecargo"; mkdir -p "${FC}/bin"
cat >"${FC}/bin/cargo" <<'FCEOF'
#!/usr/bin/env bash
echo "$*" >>"${FAKE_CARGO_LOG}"
case "$1" in
    fetch) [ "$2" = --locked ] && touch "${FAKE_CARGO_LOG}.fetched" ;;
    metadata) [ -f "${FAKE_CARGO_LOG}.fetched" ] || { echo "offline: no matching package" >&2; exit 101; } ;;
esac
exit 0
FCEOF
chmod +x "${FC}/bin/cargo"
# prepare は BASE コミットを git archive するため、BASE が無い（shallow clone 等）なら理由付きで SKIP する。
if ! git -C "${ROOT}" cat-file -e "$(tr -d '[:space:]' <"${ROOT}/benches/spikes/zero-tax/derived-flags/BASE")^{commit}" 2>/dev/null; then
    skip "build-arms: BASE コミットがローカルに無く、空の registry での prepare を検査できない"
else
    if FAKE_CARGO_LOG="${FC}/log" PATH="${FC}/bin:${PATH}" bash "${BA}" arm base --stage prepare --out "${FC}/out" >/dev/null 2>&1; then
        ok "build-arms: 空の registry でも prepare が通る"
    else
        ng "build-arms: 空の registry で prepare が失敗する（cargo fetch が無い）"
    fi
    check "build-arms: fetch --locked が metadata --offline より先に呼ばれる" \
        bash -c 'grep -n . "$0" | grep -E "^[0-9]+:fetch --locked$" -q && [ "$(grep -n "^fetch" "$0" | head -1 | cut -d: -f1)" -lt "$(grep -n "^metadata" "$0" | head -1 | cut -d: -f1)" ]' "${FC}/log"
    # #1202: 腕の M5 のハーネス（benches/reject）は BASE ではなくハーネスの commit のものを使う。
    # BASE の木のままだと accept ループを worker に載せる変更が腕の reject-server に入らない（GCP smoke の準備で発見）。
    check "build-arms: 腕の benches/reject はハーネスの commit のもの" \
        bash -c 'mkdir -p "$2" && git -C "$0" archive HEAD benches/reject | tar -x -C "$2" && diff -r "$2/benches/reject" "$1/benches/reject" >/dev/null' "${ROOT}" "${FC}/out/work" "${FC}/harness-reject"
    check "build-arms: 腕の reject-server.rs が worker で accept ループを回す版" grep -q run_on_worker "${FC}/out/work/benches/reject/src/bin/reject-server.rs"
    jcheck "build-arms: 断片に benches/reject の出どころ（commit・tree）を記録する" "${FC}/out/arms/base.json" \
        --arg c "$(git -C "${ROOT}" rev-parse HEAD)" --arg t "$(git -C "${ROOT}" rev-parse HEAD:benches/reject)" '.reject_src == {commit: $c, tree: $t}'
fi

# --- CPU トポロジ検査（#1195）: SMT の兄弟がサーバと負荷生成にまたがる割り当てを計測前に拒否する ---
# fixture は `lscpu -p=CPU,CORE,SOCKET` の出力。実物の lscpu は使わない（CI の環境に依存させない）。
TOPO="${TMP}/topo"; mkdir -p "${TOPO}"
mk_topo() { # <名前> <行...>: ヘッダコメント付きの fixture
    local f="${TOPO}/$1"; shift
    { echo "# CPU,Core,Socket"; printf '%s\n' "$@"; } >"${f}"
}
# c3-standard-8 型（cpu N と N+4 が同じ物理コア）。#1107 smoke の実トポロジ。
mk_topo n4 0,0,0 1,1,0 2,2,0 3,3,0 4,0,0 5,1,0 6,2,0 7,3,0
# 兄弟が隣接する型（0,1 が同じコア）。N+4 の決め打ちでないことの確認用。
mk_topo adj 0,0,0 1,0,0 2,1,0 3,1,0 4,2,0 5,2,0 6,3,0 7,3,0
# SMT 無効（論理 CPU = 物理コア）。
mk_topo nosmt 0,0,0 1,1,0 2,2,0 3,3,0 4,4,0 5,5,0 6,6,0 7,7,0
# 2 ソケットで CORE 番号が重複する（cpu0 と cpu2 は別ソケットの core0 で別の物理コア）。
mk_topo twosock 0,0,0 1,1,0 2,0,1 3,1,1 4,0,0 5,1,0 6,0,1 7,1,1
: >"${TOPO}/empty"
printf '0,0,0\n1,x,0\n' >"${TOPO}/garbage"
printf '0,0\n' >"${TOPO}/short"
printf '0,0,0\n0,1,0\n' >"${TOPO}/dupcpu"
topo_rc() { # <fixture> <server> <loadgen> → 終了コード
    py check-topology --server "$2" --loadgen "$3" --topology "$1" >/dev/null 2>&1
    echo $?
}
check "topo: N/N+4 型で 0-3 / 4-7 は兄弟がまたがるので拒否" [ "$(topo_rc "${TOPO}/n4" 0-3 4-7)" -eq 1 ]
check "topo: 同じ fixture で物理コア単位（0,1,4,5 / 2,3,6,7）なら通る" [ "$(topo_rc "${TOPO}/n4" 0,1,4,5 2,3,6,7)" -eq 0 ]
check "topo: 非対称（サーバ 1 物理コア 0,4・負荷生成 3 物理コア）も通る" [ "$(topo_rc "${TOPO}/n4" 0,4 1-3,5-7)" -eq 0 ]
check "topo: 兄弟が 1 つだけまたがっても拒否（0-3 / 5-7 は cpu1 と cpu5）" [ "$(topo_rc "${TOPO}/n4" 0-3 5-7)" -eq 1 ]
check "topo: 兄弟が隣接する型では 0-3 / 4-7 が通る（N+4 の決め打ちでない）" [ "$(topo_rc "${TOPO}/adj" 0-3 4-7)" -eq 0 ]
check "topo: 兄弟が隣接する型では 0-2 / 3-7 は拒否（cpu2 と cpu3）" [ "$(topo_rc "${TOPO}/adj" 0-2 3-7)" -eq 1 ]
check "topo: SMT 無効なら 0-3 / 4-7 が通る" [ "$(topo_rc "${TOPO}/nosmt" 0-3 4-7)" -eq 0 ]
check "topo: 複数ソケットで CORE が重複しても別ソケットは別の物理コア（0,1,4,5 / 2,3,6,7）" [ "$(topo_rc "${TOPO}/twosock" 0,1,4,5 2,3,6,7)" -eq 0 ]
check "topo: 複数ソケットで同ソケット同 CORE は拒否（cpu0 と cpu4）" [ "$(topo_rc "${TOPO}/twosock" 0-1 4-5)" -eq 1 ]
check "topo: CPU の重複は拒否" [ "$(topo_rc "${TOPO}/n4" 0-3 3-7)" -eq 1 ]
check "topo: トポロジに無い CPU は拒否" [ "$(topo_rc "${TOPO}/n4" 0-3 8-9)" -eq 1 ]
check "topo: 空の入力は拒否" [ "$(topo_rc "${TOPO}/empty" 0,4 1,5)" -eq 1 ]
check "topo: 数値でない行は拒否" [ "$(topo_rc "${TOPO}/garbage" 0 1)" -eq 1 ]
check "topo: 列数が足りない行は拒否" [ "$(topo_rc "${TOPO}/short" 0 1)" -eq 1 ]
check "topo: cpu の重複行は拒否" [ "$(topo_rc "${TOPO}/dupcpu" 0 1)" -eq 1 ]
check "topo: 存在しないファイルは拒否" [ "$(topo_rc "${TOPO}/none" 0 1)" -eq 1 ]
check "topo: CPU リストの形式不正は拒否" [ "$(topo_rc "${TOPO}/n4" "0-" 4)" -eq 1 ]
check "topo: 逆順の範囲は拒否" [ "$(topo_rc "${TOPO}/n4" 3-0 4)" -eq 1 ]

# 拒否したときは計測を一切始めない: 呼ばれたら記録する偽の run-probe / bench-reject で確かめる。
cat >"${TMP}/probe-mark.sh" <<EOF
#!/usr/bin/env bash
echo probe >>"${TMP}/calls"
exec bash "${TMP}/probe-stub.sh"
EOF
cat >"${TMP}/reject-mark.sh" <<EOF
#!/usr/bin/env bash
echo reject >>"${TMP}/calls"
exec bash "${TMP}/reject-stub.sh"
EOF
: >"${TMP}/calls"
s3run() { # <run-dir> <fixture> <server> <loadgen> [追加引数...]: run を fixture 注入で実行
    local rd="$1" fx="$2" sc="$3" lc="$4"; shift 4
    S3_LSCPU_FILE="${fx}" S3_SERVER_CPUS="${sc}" S3_LOADGEN_CPUS="${lc}" S3_RUN_PROBE="${TMP}/probe-mark.sh" S3_BENCH_REJECT="${TMP}/reject-mark.sh" \
        bash "${S3}" run --run-dir "${rd}" --arms-dir "${TMP}/arms" --rounds 3 --m5-rounds 3 --seed 5 "$@" >"${TMP}/topo-run.out" 2>&1
}
s3run "${TMP}/trun-bad" "${TOPO}/n4" 0-3 4-7 --max-sessions 2; rc=$?
check "run: 兄弟がまたがる割り当ては計測前に失敗する" [ "${rc}" -ne 0 ]
check "run: 拒否時は run-probe / bench-reject が一度も呼ばれない" [ ! -s "${TMP}/calls" ]
check "run: 拒否時は run-dir が作られない" [ ! -e "${TMP}/trun-bad" ]
check "run: 拒否理由に SMT の兄弟が出る" grep -q "SMT の兄弟" "${TMP}/topo-run.out"
s3run "${TMP}/trun-empty" "${TOPO}/empty" 0,4 1,5 --max-sessions 2; rc=$?
if [ "${rc}" -ne 0 ] && [ ! -s "${TMP}/calls" ]; then ok "run: トポロジを読めなければ失敗し、計測を始めない"; else ng "run: トポロジを読めなければ失敗し、計測を始めない"; fi
s3run "${TMP}/trun-ok" "${TOPO}/n4" 0,4 1-3,5-7 --max-sessions 1; rc=$?
if [ "${rc}" -eq 0 ] && [ -s "${TMP}/calls" ]; then ok "run: 物理コア単位の割り当ては通り、計測が始まる"; else ng "run: 物理コア単位の割り当ては通り、計測が始まる"; fi
n_calls="$(grep -c . "${TMP}/calls")"
# resume は別 VM で再開されうる。run 時に通った割り当ても、現在のトポロジで検査し直す。
S3_LSCPU_FILE="${TOPO}/n4" S3_RUN_PROBE="${TMP}/probe-mark.sh" S3_BENCH_REJECT="${TMP}/reject-mark.sh" bash "${S3}" resume --run-dir "${TMP}/trun-ok" >/dev/null 2>&1; rc=$?
if [ "${rc}" -eq 0 ] && [ "$(grep -c . "${TMP}/calls")" -gt "${n_calls}" ]; then ok "resume: 同じトポロジなら続きから再開できる"; else ng "resume: 同じトポロジなら続きから再開できる"; fi
s3run "${TMP}/trun-ok2" "${TOPO}/n4" 0,4 1-3,5-7 --max-sessions 1
n_calls="$(grep -c . "${TMP}/calls")"
mk_topo moved 0,0,0 1,1,0 2,2,0 3,3,0 4,1,0 5,0,0 6,2,0 7,3,0
S3_LSCPU_FILE="${TOPO}/moved" S3_RUN_PROBE="${TMP}/probe-mark.sh" S3_BENCH_REJECT="${TMP}/reject-mark.sh" bash "${S3}" resume --run-dir "${TMP}/trun-ok2" >/dev/null 2>&1; rc=$?
if [ "${rc}" -ne 0 ] && [ "$(grep -c . "${TMP}/calls")" -eq "${n_calls}" ]; then ok "resume: 再開先のトポロジで兄弟がまたがれば拒否し、計測しない"; else ng "resume: 再開先のトポロジで兄弟がまたがれば拒否し、計測しない"; fi
# CPU 未指定は従来どおり警告のまま通す（M5 が判定不能になるだけで、検査対象がない）。
s3run "${TMP}/trun-nopin" "${TOPO}/n4" "" "" --max-sessions 1; rc=$?
if [ "${rc}" -eq 0 ] && grep -q "警告" "${TMP}/topo-run.out"; then ok "run: CPU 未指定は従来どおり警告で通る"; else ng "run: CPU 未指定は従来どおり警告で通る"; fi

# 入力サイズ上限（8 MiB）が read_json など全呼び出し元で効くこと（read_text の重複定義で失われた回帰、#1197）。
python3 -E -c "import sys; sys.stdout.write(' ' * (8 * 1024 * 1024 + 1))" >"${TMP}/big.json"
py check-schedule --file "${TMP}/big.json" --arms "${ARMS}" >/dev/null 2>"${TMP}/big.err"; rc=$?
check "8 MiB 超の入力は拒否し、理由に上限が出る" grep -q "8 MiB" "${TMP}/big.err"
check "8 MiB 超の入力は終了コード 1" [ "${rc}" -eq 1 ]
check "py: read_text の重複定義がない" bash -c "[ \$(grep -c '^def read_text' '${PY}') -eq 1 ]"
check "py: usage に全サブコマンドが載る" bash -c "for c in schedule check-schedule check-topology analyze render; do python3 -E '${PY}' 2>&1 | grep -q \"s3_measure.py \$c\" || exit 1; done"

bash -n "${S3}" && ok "bash -n" || ng "bash -n"
if command -v shellcheck >/dev/null 2>&1; then
    shellcheck -S warning "${S3}" "${ROOT}/benches/spikes/zero-tax/s3/build-arms.sh" "${ROOT}/benches/spikes/zero-tax/s3/s3-carry.sh" "${ROOT}/benches/spikes/zero-tax/s3/s3-vm.sh" "${ROOT}/benches/spikes/zero-tax/s3/s3-handoff.sh" "${BASH_SOURCE[0]}" >/dev/null 2>&1 && ok "shellcheck" || ng "shellcheck"
else skip "shellcheck なし"; fi

echo "結果: PASS=${PASS} FAIL=${FAIL} SKIP=${SKIP}"
[ "${FAIL}" -eq 0 ]

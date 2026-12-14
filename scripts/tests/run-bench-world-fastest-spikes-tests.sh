#!/usr/bin/env bash
# benches/lib/world_fastest_spikes.py のオフライン・セルフテスト（手動専用、CI 未配線）。
# 実行: bash scripts/tests/run-bench-world-fastest-spikes-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PY="${ROOT}/benches/lib/world_fastest_spikes.py"
REP="${ROOT}/benches/reports"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0 FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
py() { python3 -E "${PY}" "$@"; }
rc() { "$@" >/dev/null 2>&1; echo $?; }
expect_rc() { local want="$1" name="$2"; shift 2; local got; got="$(rc "$@")"; if [ "$got" = "$want" ]; then ok "$name"; else ng "$name (rc=$got)"; fi; }

# 再現性: 出典から作った JSON・md がコミット済みとバイト一致する
py build-s3 --root "${ROOT}" >"${TMP}/s.json"
check "build-s3 がコミット済み JSON とバイト一致" cmp -s "${TMP}/s.json" "${REP}/world-fastest-spikes.json"
py render --input "${REP}/world-fastest-spikes.json" >"${TMP}/s.md"
check "render がコミット済み md とバイト一致" cmp -s "${TMP}/s.md" "${REP}/world-fastest-spikes.md"
py build-s3 --root "${ROOT}" >"${TMP}/s2.json"
check "決定性（2 回の出力が同一）" cmp -s "${TMP}/s.json" "${TMP}/s2.json"

# 出典との照合
python3 -E - "${ROOT}" <<'PYEOF' && ok "3 項目の数値・判定が出典と一致" || ng "3 項目の数値・判定が出典と一致"
import json, sys
r = sys.argv[1]
w = json.load(open(r + "/benches/reports/world-fastest-spikes.json"))["spikes"]["s3"]
p = json.load(open(r + "/benches/reports/issue1107-s3-production.json"))
src = [i for i in p["items"] if i.get("status") != "not_performed"]
assert len(w["items"]) == len(src) == 3
for a, b in zip(w["items"], src):
    pr = b["primary"]
    assert (a["improvement"], a["t_used"], a["mde_run"], a["verdict"]) == (pr["improvement"], pr["t_used"], pr["mde_run"], b["verdict"])
    assert a["m"]["n_item"] == a["m"]["expected"] == 30
PYEOF
for s in "-0.44%" "0.12%" "0.36%" "5.00%" "1.54%"; do
    check "md に ${s}" grep -qF -- "${s}" "${REP}/world-fastest-spikes.md"
done
check "#1106 が実施せずで載る" grep -q "実施せず" "${REP}/world-fastest-spikes.md"
check "md に #1106 の出典（issue1106 md のパス）が載る" grep -q "issue1106-s3-preserialize-decision.md" "${REP}/world-fastest-spikes.md"

# 未飽和の不引用
check "JSON に unsaturated / insufficient の basis がない" bash -c '! grep -E "\"saturation\": \"(unsaturated|insufficient)" "$1"' _ "${REP}/world-fastest-spikes.json"
mut() { python3 -E - "$1" "$2" <<'PYEOF'
import json, sys
d = json.load(open(sys.argv[1]))
s3 = d["spikes"]["s3"]
exec(sys.argv[2])
json.dump(d, sys.stdout)
PYEOF
}
J="${REP}/world-fastest-spikes.json"
mut "$J" 's3["items"][0]["basis"]["saturation"]="unsaturated"' >"${TMP}/m1.json"
expect_rc 1 "未飽和の数値は render が拒否" python3 -E "${PY}" render --input "${TMP}/m1.json"
mut "$J" 's3["items"][0]["id"]="m13:w1c256:rps"' >"${TMP}/m2.json"
expect_rc 1 "m13 の rps 引用は拒否" python3 -E "${PY}" render --input "${TMP}/m2.json"
mut "$J" 's3["m5_reference"]["rows"][0]["sessions"]["claimable"]=1' >"${TMP}/m3.json"
expect_rc 1 "claimable < n の M5 は拒否" python3 -E "${PY}" render --input "${TMP}/m3.json"
mut "$J" 's3["not_cited"][0]["reason"]=12.5' >"${TMP}/m4.json"
expect_rc 1 "not_cited の数値は拒否" python3 -E "${PY}" render --input "${TMP}/m4.json"
mut "$J" 'd["spikes"]["zzz"]={}' >"${TMP}/m5.json"
expect_rc 1 "未知の節は拒否" python3 -E "${PY}" render --input "${TMP}/m5.json"

# fail-closed（出典を壊した合成 root）
fx() { # fx <name> <python 変更式>: 出典を複製して prod JSON を変更
    local d="${TMP}/$1"
    mkdir -p "${d}/benches/reports" && cp -R "${REP}/data" "${d}/benches/reports/data"
    cp "${REP}"/issue1107-s3-production.json "${REP}"/issue1106-s3-preserialize-decision.md "${REP}"/issue1073-aa-mde.json "${d}/benches/reports/"
    python3 -E - "${d}/benches/reports/issue1107-s3-production.json" "$2" <<'PYEOF'
import json, os, sys
d = json.load(open(sys.argv[1]))
exec(sys.argv[2])
json.dump(d, open(sys.argv[1], "w"))
PYEOF
}
K='d["thresholds"]["m13:w1c256:server_cpu_us_per_req"]'
fx f1 "${K}"'["usable"]=False'
expect_rc 1 "usable: false は拒否" py build-s3 --root "${TMP}/f1"
fx f2 "${K}"'["m_aa"]=29'
expect_rc 1 "m_aa < expected_m は拒否" py build-s3 --root "${TMP}/f2"
fx f3 'd["arms"]["sync-direct"]["config_dump"]["status"]="mismatch"'
expect_rc 1 "設定ダンプ不一致は拒否" py build-s3 --root "${TMP}/f3"
fx f4 'd["arms"]["base"]["lock_sha256"]="0"*64'
expect_rc 1 "lock sha 不一致は拒否" py build-s3 --root "${TMP}/f4"
fx f5 'd["arms"]["base"]["ac18"]["status"]="fail"'
expect_rc 1 "AC18 不合格は拒否" py build-s3 --root "${TMP}/f5"
fx f6 'd["analysis"]["worker_util_min"]=0.5'
expect_rc 1 "worker_util_min < 0.9 は拒否" py build-s3 --root "${TMP}/f6"

M5K="$(python3 -E -c "import json,sys;print(next(iter(json.load(open(sys.argv[1]))['smoke']['data']['m5']['by_path'])))" "${REP}/issue1107-s3-production.json")"
# m5_absent <root>: build-s3 の M5 参考値に経路 ${M5K} が載っていなければ成功（値は argv で渡す）
m5_absent() {
    python3 -E "${PY}" build-s3 --root "$1" | python3 -E -c "
import json, sys
rows = json.load(sys.stdin)['spikes']['s3']['m5_reference']['rows']
sys.exit(1 if any(x['path'] == sys.argv[1] for x in rows) else 0)" "${M5K}"
}
export M5K
fx g1 'p=d["smoke"]["data"]["m5"]["by_path"][os.environ["M5K"]]; p.pop("claimable"); p.pop("n")'
check "claimable/n 両欠落の M5 経路は載らない（fail-closed）" m5_absent "${TMP}/g1"
fx g2 'p=d["smoke"]["data"]["m5"]["by_path"][os.environ["M5K"]]; p["claimable"]="x"; p["n"]="x"'
check "claimable/n 非数値の M5 経路は載らない" m5_absent "${TMP}/g2"
fx g3 'p=d["smoke"]["data"]["m5"]["by_path"][os.environ["M5K"]]; p["claimable"]=0; p["n"]=0'
check "n=0 の M5 経路は載らない" m5_absent "${TMP}/g3"
mut "$J" 's3["m5_reference"]["rows"][0]["sessions"]={}' >"${TMP}/m6.json"
expect_rc 1 "render: sessions の claimable/n 欠落は拒否" python3 -E "${PY}" render --input "${TMP}/m6.json"
mut "$J" 's3["m5_reference"]["rows"][0]["sessions"]={"claimable":0,"n":0}' >"${TMP}/m7.json"
expect_rc 1 "render: n=0 は拒否" python3 -E "${PY}" render --input "${TMP}/m7.json"
fx h1 'd["thresholds"]=[]'
expect_rc 1 "thresholds が list でもトレースバックにならず終了コード 1" py build-s3 --root "${TMP}/h1"
check "型想定外のエラーは「エラー:」形式" bash -c 'python3 -E "$1" build-s3 --root "$2" 2>&1 >/dev/null | grep -q "^エラー: "' _ "${PY}" "${TMP}/h1"
fx h2 'd["items"]=5'
expect_rc 1 "items が数値でも終了コード 1" py build-s3 --root "${TMP}/h2"
fx h3 'd["smoke"]=[]'
expect_rc 1 "smoke が list でも終了コード 1" py build-s3 --root "${TMP}/h3"

# セッション数・数値・lock ハッシュの fail-closed（欠落・0・非有限・空文字を一致扱いにしない）
SK='d["stats"]["sync-direct"]["m13:w1c256:server_cpu_us_per_req"]'
fx i1 "${K}"'.pop("m_base");'"${K}"'.pop("m_aa");'"${K}"'.pop("expected_m")'
expect_rc 1 "閾値のセッション数がすべて欠落は拒否" py build-s3 --root "${TMP}/i1"
fx i2 "${K}"'["m_base"]=0;'"${K}"'["m_aa"]=0;'"${K}"'["expected_m"]=0'
expect_rc 1 "閾値のセッション数がすべて 0 は拒否" py build-s3 --root "${TMP}/i2"
fx i3 "${K}"'["m_base"]=True;'"${K}"'["m_aa"]=True;'"${K}"'["expected_m"]=True'
expect_rc 1 "閾値のセッション数が bool は拒否" py build-s3 --root "${TMP}/i3"
fx i4 "${SK}"'.pop("n_base")'
expect_rc 1 "項目の基準側セッション数の欠落は拒否" py build-s3 --root "${TMP}/i4"
fx i5 "${SK}"'["n_base"]=29'
expect_rc 1 "項目の基準側セッション数が予定数と違うと拒否" py build-s3 --root "${TMP}/i5"
fx i6 "${SK}"'["n_item"]=0'
expect_rc 1 "項目の比較側セッション数 0 は拒否" py build-s3 --root "${TMP}/i6"
fx i7 'd["items"][0]["primary"]["t_used"]=None;'"${K}"'.pop("t_used")'
expect_rc 1 "t_used が両側欠落は拒否" py build-s3 --root "${TMP}/i7"
fx i8 'd["arms"]["base"].pop("lock_sha256")'
expect_rc 1 "出典の lock_sha256 欠落は拒否" py build-s3 --root "${TMP}/i8"
fx i9 'd["arms"]["base"]["lock_sha256"]=""'
expect_rc 1 "出典の lock_sha256 が空文字は拒否" py build-s3 --root "${TMP}/i9"
fx i10 'd["items"][0]["primary"]["improvement"]=float("nan")'
expect_rc 1 "出典の NaN は拒否" py build-s3 --root "${TMP}/i10"
fx i11 'd["items"][0]["primary"]["ratio"]=float("inf")'
expect_rc 1 "出典の inf は拒否" py build-s3 --root "${TMP}/i11"
# 両側欠落（結果ファイルの lock も出典の lock_sha256 も無い）は一致扱いにしない
fx i12 'd["arms"]["base"].pop("lock_sha256")'
python3 -E - "${TMP}/i12/benches/reports/data/issue1107-s3-production/base.json" <<'PYEOF'
import json, sys
r = json.load(open(sys.argv[1]))
for t in r["targets"]:
    t["lockfile"].pop("sha256", None)
json.dump(r, open(sys.argv[1], "w"))
PYEOF
expect_rc 1 "lock の sha256 が両側欠落は拒否" py build-s3 --root "${TMP}/i12"
mut "$J" 's3["items"][0]["improvement"]=float("nan")' >"${TMP}/n1.json"
expect_rc 1 "render: NaN は拒否" python3 -E "${PY}" render --input "${TMP}/n1.json"
mut "$J" 's3["items"][0]["ratio"]=float("inf")' >"${TMP}/n2.json"
expect_rc 1 "render: inf は拒否" python3 -E "${PY}" render --input "${TMP}/n2.json"

# #1108 との共存: --base の他の節を保持する
echo '{"schema":"world-fastest-spikes/v1","spikes":{"s1":{"x":1}}}' >"${TMP}/base.json"
py build-s3 --root "${ROOT}" --base "${TMP}/base.json" >"${TMP}/merged.json"
check "--base の s1 を保持" python3 -E -c "
import json,sys
m=json.load(open(sys.argv[1]))['spikes']
sys.exit(0 if m['s1']=={'x':1} and m['s3']==json.load(open(sys.argv[2]))['spikes']['s3'] else 1)" "${TMP}/merged.json" "${J}"

# 入力検査
echo '{' >"${TMP}/bad.json"
expect_rc 1 "不正 JSON" py render --input "${TMP}/bad.json"
head -c $((8 * 1024 * 1024 + 1)) /dev/zero | tr '\0' ' ' >"${TMP}/big.json"
expect_rc 1 "8 MiB 超" py render --input "${TMP}/big.json"
expect_rc 1 "出典が root 配下に無いと失敗" py build-s3 --root "${ROOT}/benches/lib"
expect_rc 2 "引数なしは使い方の誤り" py
expect_rc 2 "未知のオプション" py render --foo bar
check "セルの | がエスケープされる" python3 -E -c "
import importlib.util,sys
s=importlib.util.spec_from_file_location('w',sys.argv[1]);m=importlib.util.module_from_spec(s);s.loader.exec_module(m)
assert m.esc('a|b\nc\`d')=='a\\\\|b c\'d'
try: m.safe_path('/tmp','../x'); raise SystemExit(1)
except m.Fail: pass
try: m.safe_path('/tmp','/etc/passwd'); raise SystemExit(1)
except m.Fail: pass" "${PY}"

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

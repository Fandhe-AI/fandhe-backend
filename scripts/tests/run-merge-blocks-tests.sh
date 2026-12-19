#!/usr/bin/env bash
# merge-blocks.py（#1090 の臨時の連結道具）が、静穏未達（BLOCKED）件数を合算して残すことを確かめる。
# 前提: jq・python3。呼び出し元: ci.yml の unsafe-triage ジョブ。
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
D="${ROOT}/benches/reports/data/issue1090-w2-pinned"
T="$(mktemp -d)"; trap 'rm -rf "${T}"' EXIT
cp -R "${D}/p01" "${T}/a"; cp -R "${D}/p01b" "${T}/b"
printf '{"x":1}\n{"x":2}\n' >"${T}/a/blocked.jsonl"                       # a: ファイルに 2 件
jq '.harness.blocked_events=1' "${T}/b/meta.json" >"${T}/b/m" && mv "${T}/b/m" "${T}/b/meta.json"   # b: meta に 1 件
python3 -I "${D}/merge-blocks.py" "${T}/m" "${T}/a" "${T}/b" 2>/dev/null
fail=0
[ "$(jq -r '.harness.blocked_events' "${T}/m/meta.json")" = 3 ] || { echo "FAIL: meta の blocked_events が 3 でない"; fail=1; }
# 確かめるのは件数だけなので、区間推定の反復は最小限にする
AA_ANALYZE_ARGS="--boot 200 --fp-reps 20 --fp-boot 100" bash "${ROOT}/benches/aa-mde.sh" analyze --run-dir "${T}/m" --out "${T}/o.json"
[ "$(jq -r '.analysis.blocked_sessions' "${T}/o.json")" = 3 ] || { echo "FAIL: analyze 後の blocked_sessions が 3 でない"; fail=1; }
[ "${fail}" = 0 ] && echo "PASS: blocked_events の合算が保たれる"
exit "${fail}"

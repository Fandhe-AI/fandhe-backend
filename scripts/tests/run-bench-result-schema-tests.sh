#!/usr/bin/env bash
# benches/validate-result.sh と結果 JSON スキーマ v1 のセルフテスト（イシュー #1079）。
# - 陽性: examples/v1 の 3 サンプルが exit 0
# - 陰性: fixtures の各件が exit 1 かつ期待する理由を出力（別理由の失敗を合格と誤認しない）
# - 前提エラー: 引数なし・存在しないファイル・python 不在が exit 2
# 手動実行（CI 常設はしない）: bash scripts/tests/run-bench-result-schema-tests.sh

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VAL="${ROOT}/benches/validate-result.sh"
EX="${ROOT}/benches/schema/examples/v1"
FX="${ROOT}/scripts/tests/fixtures/bench-result-schema"
PASS=0
FAIL=0

ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }
# expect_rc <期待 rc> <実 rc> <名前>
expect_rc() { if [[ "$2" -eq "$1" ]]; then ok "$3"; else ng "$3 (rc=$2)"; fi; }

for f in "${EX}"/*.json; do
  if bash "${VAL}" "${f}" >/dev/null 2>&1; then ok "valid ${f##*/}"; else ng "valid ${f##*/}"; fi
done

# 形式: fixture 名|出力に含まれるべき文字列
while IFS='|' read -r name want; do
  out="$(bash "${VAL}" "${FX}/invalid-${name}.json" 2>&1)"; rc=$?
  if [[ ${rc} -eq 1 && "${out}" == *"${want}"* ]]; then ok "invalid-${name}"; else ng "invalid-${name} (rc=${rc}, want=${want})"; fi
done <<'CASES'
unsat-with-result|is not of type 'null'
sat-unmet|met
no-environment|'environment' is a required property
version-2|未知の major
version-1-9|schema_version
rawref-abs|does not match
rawref-dotdot|does not match
null-no-reason|unavailable_reason
dup-case-id|重複
met-mismatch|食い違う
m1-not-applicable|not_applicable
unknown-target|targets[].name
m1p-bad-ref|reference_case
reasons-mismatch|unsaturated_reasons
negative-value|result
typo-key|Additional properties
unsat-empty-sweep|non-empty
not-json|JSON として読めない
nan-value|JSON として読めない
trailing-newline|does not match
dup-key|重複キー
sat-with-reasons|saturated なのに
errors-sum-mismatch|non_2xx + conn_errors
m1p-target-mismatch|target・axes が一致しない
m1p-rate-mismatch|と整合しない
m2-depth-mismatch|load.pipeline_depth
CASES

bash "${VAL}" >/dev/null 2>&1; expect_rc 2 $? "no args exit 2"
bash "${VAL}" "${FX}/nonexistent.json" >/dev/null 2>&1; expect_rc 2 $? "missing file exit 2"
bash "${VAL}" --bogus >/dev/null 2>&1; expect_rc 2 $? "unknown option exit 2"
VALIDATE_RESULT_PYTHON=/nonexistent-python bash "${VAL}" "${EX}/full-saturated.json" >/dev/null 2>&1
expect_rc 2 $? "python missing exit 2"

# jsonschema の import を失敗させる偽 python（呼び出しは -E -c の検査のみ失敗させる）
FAKE="$(mktemp -d)"
printf '#!/usr/bin/env bash\nexit 1\n' >"${FAKE}/python3"; chmod +x "${FAKE}/python3"
VALIDATE_RESULT_PYTHON="${FAKE}/python3" bash "${VAL}" "${EX}/full-saturated.json" >/dev/null 2>&1
expect_rc 2 $? "jsonschema missing exit 2"
rm -rf "${FAKE}"

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[[ ${FAIL} -eq 0 ]]

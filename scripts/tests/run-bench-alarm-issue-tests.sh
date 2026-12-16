#!/usr/bin/env bash
# scripts/bench-alarm-issue.sh のオフライン・セルフテスト（偽の gh。ネットワーク・実 issue には触れない）。
# 実行: bash scripts/tests/run-bench-alarm-issue-tests.sh
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
S="${ROOT}/scripts/bench-alarm-issue.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }

cat >"${TMP}/gh" <<'STUB'
#!/usr/bin/env bash
echo "gh $*" >>"${T_LOG}"
if [[ "$1 $2" == "issue list" ]]; then
  [[ "${T_LIST_FAIL:-0}" != 1 ]] || exit 1
  cat "${T_LIST_JSON}"
  exit 0
fi
exit 0
STUB
chmod +x "${TMP}/gh"
export BENCH_ALARM_GH="${TMP}/gh" T_LOG="${TMP}/log" T_LIST_JSON="${TMP}/list.json"
echo '[]' >"${TMP}/list.json"
IND="M1 small keep-alive c256"
SHA_C="$(printf '0123456789ab%.0s' 1)0123456789abcdef0123456789ab"
SHA_B="fedcba9876543210fedcba9876543210fedcba98"
# 判定器が出す形の verdict.json（FAIL・予算超過あり）
mkv() { # <file> <verdict> <reason> <exceeded> [<追加の jq>]
  jq -n --arg v "$2" --arg r "$3" --argjson e "$4" --arg c "${SHA_C}" --arg b "${SHA_B}" '
    {schema: "fandhe-bench-verdict", version: 1, layer: 3, verdict: $v, reason: $r,
     exit_code: ({PASS: 0, FAIL: 1, BLOCKED: 2, INCONCLUSIVE: 3}[$v]),
     commits: {base: $b, cur: $c, prev: null},
     budget: {limit: 0.025, exceeded: $e},
     judged_cells: [{workers: 2, conns: 256, metrics: {
       server_cpu_us_per_req: {status: "FAIL", ratio_vs_ref: 1.1, t: 0.025, ratio_vs_base: 1.1, budget_exceeded: $e},
       rps: {status: "PASS", ratio_vs_ref: 0.99, t: 0.025, ratio_vs_base: 0.99, budget_exceeded: false}}}]}' | jq "${5:-.}" >"$1"
}
mkv "${TMP}/fail.json" FAIL none true
mkv "${TMP}/pass.json" PASS none false
mkv "${TMP}/passb.json" PASS none true

run() { : >"${TMP}/log"; bash "${S}" "$@" >"${TMP}/out" 2>"${TMP}/err"; }
t() { # 名前 期待rc ログに含む(空可) ログに含まない(空可) -- 引数...
  local name="$1" want="$2" has="$3" hasnt="$4"
  shift 5
  run "$@"
  local rc=$?
  if [[ "${rc}" == "${want}" ]] && { [[ -z "${has}" ]] || grep -Fq -- "${has}" "${TMP}/log"; } && { [[ -z "${hasnt}" ]] || ! grep -Fq -- "${hasnt}" "${TMP}/log"; }; then ok "${name}"; else ng "${name}（rc=${rc}）"; fi
}
A=(--layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/fail.json")

t "既定は dry-run で書き込まない" 0 "issue list" "issue create" -- "${A[@]}"
t "検索は指標名をフレーズ（二重引用符）で渡す" 0 "in:title \"${IND}\"" "" -- "${A[@]}"
t "--apply で新規起票（ラベル付き）" 0 "issue create --title [層3/FAIL] ${IND} --label bench-regression" "" -- "${A[@]}" --apply
check_body() { grep -Fq "$1" "${TMP}/log"; }
if check_body "| w2 c256 | server_cpu_us_per_req | FAIL | 1.1 | 0.025 | 1.1 | true |" && check_body "cur=\`${SHA_C:0:12}\`" && check_body "base=\`${SHA_B:0:12}\`"; then
  ok "本文は verdict.json の検証済みの値（セル・指標・数値・SHA 12 桁）から組み立てる"; else ng "本文の組み立て"; fi
t "履歴名を本文に入れる" 0 "regress-dedicated/20261215-101010-0123456789ab/" "" -- "${A[@]}" --entry 20261215-101010-0123456789ab --apply
t "不正な履歴名を拒否" 2 "" "issue" -- "${A[@]}" --entry "runner42.example.com" --apply
echo "[{\"number\":7,\"title\":\"[層3/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "同名の open があればコメント追記" 0 "issue comment 7" "issue create" -- "${A[@]}" --apply
echo "[{\"number\":8,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/list.json"
t "別判定の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo "[{\"number\":9,\"title\":\"[層4/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "別層の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
T_LIST_FAIL=1 t "検索失敗（環境）" 1 "" "issue create" -- "${A[@]}" --apply
echo '[]' >"${TMP}/list.json"

# 予算超過は PASS でも起票できる（BUDGET）。超過していない verdict では拒否
t "PASS でも予算超過なら [層3/BUDGET] を起票" 0 "issue create --title [層3/BUDGET] ${IND}" "" -- --layer 3 --verdict BUDGET --indicator "${IND}" --verdict-file "${TMP}/passb.json" --apply
t "予算超過でない verdict の BUDGET は拒否" 2 "" "issue" -- --layer 3 --verdict BUDGET --indicator "${IND}" --verdict-file "${TMP}/pass.json" --apply
t "タイトルの判定と verdict.json の判定の不一致を拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/pass.json" --apply

# 自由文は受け付けない: 本文ファイルの引数は無く、verdict.json の文字列欄（detail 等）は本文に出さない
echo '本文 runner42.example.com' >"${TMP}/body.md"
t "本文ファイル（--body-file）は受け付けない" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --body-file "${TMP}/body.md" --apply
mkv "${TMP}/detail.json" FAIL none false '.detail = "host runner42.example.com 10.1.2.3"'
t "verdict.json の detail 欄（自由文）は本文に出さない" 0 "issue create" "runner42" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/detail.json" --apply
mkv "${TMP}/badsha.json" FAIL none false '.commits.cur = "runner42.example.com"'
t "commit 欄が SHA でなければ拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/badsha.json" --apply
mkv "${TMP}/badnum.json" FAIL none false '.judged_cells[0].metrics.rps.ratio_vs_ref = "runner42.example.com"'
t "数値欄が数値でなければ拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/badnum.json" --apply
mkv "${TMP}/badmetric.json" FAIL none false '.judged_cells[0].metrics["runner42.example.com"] = {status: "PASS"}'
t "指標名が既知でなければ拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/badmetric.json" --apply
mkv "${TMP}/badreason.json" BLOCKED "runner42.example.com" false
t "理由コードが既知でなければ拒否" 2 "" "issue" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --verdict-file "${TMP}/badreason.json" --apply
t "既知でない指標名（タイトル）を拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "runner42 example com" --verdict-file "${TMP}/fail.json" --apply
ln -s "${TMP}/fail.json" "${TMP}/link.json"
t "symlink の verdict.json を拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/link.json" --apply

# verdict.json の無い BLOCKED（層 4 の手動起票など）は理由コードだけを載せる
t "理由コードだけの BLOCKED（層 4）" 0 "issue create --title [層4/BLOCKED] sweep M1-M5" "" -- --layer 4 --verdict BLOCKED --indicator "sweep M1-M5" --reason unavailable --apply
t "理由コードは既知のものに限る" 2 "" "issue" -- --layer 4 --verdict BLOCKED --indicator "sweep M1-M5" --reason "see runner42" --apply
echo "[{\"number\":11,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/list.json"
t "回復は BLOCKED の open にコメント" 0 "issue comment 11" "issue create" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --recover --apply
echo '[]' >"${TMP}/list.json"
t "回復の対象なしは何もしない" 0 "" "issue comment" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --recover --apply
t "回復は FAIL では使えない" 2 "" "" -- --layer 3 --verdict FAIL --indicator "${IND}" --recover
t "本文の出どころは 1 つだけ" 2 "" "" -- "${A[@]}" --recover
t "不正な層" 2 "" "" -- --layer 2 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/fail.json"
t "不正な判定" 2 "" "" -- --layer 3 --verdict PASS --indicator "${IND}" --verdict-file "${TMP}/pass.json"
t "不明な引数" 2 "" "" -- --assignee me

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

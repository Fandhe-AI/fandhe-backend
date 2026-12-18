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
# 偽 gh。`issue list`（検索索引）は常に空。REST 一覧（api ...issues?...）は open だけ、番号指定の GET（api repos/o/r/issues/N）は
# 閉じたものも返す。T_STATEFUL=1 は起票を T_STORE に足し、T_LIST_LAG=1 なら一覧には出さない（作成直後の反映遅れ）
echo "gh $*" >>"${T_LOG}"
case "$1 $2" in
  "repo view") echo "o/r"; exit 0 ;;
  "issue list") echo '[]'; exit 0 ;;
  "issue create")
    n="${T_CREATE_NUM:-100}"
    if [[ "${T_STATEFUL:-0}" == 1 ]]; then
      while [[ "$1" != "--title" ]]; do shift; done
      n=$(($(jq length "${T_STORE}") + 100))
      jq --arg t "$2" --argjson n "${n}" '. + [{number: $n, title: $t}]' "${T_STORE}" >"${T_STORE}.n" && mv "${T_STORE}.n" "${T_STORE}"
    fi
    echo "https://github.com/o/r/issues/${n}"
    exit 0 ;;
esac
if [[ "$1" == api ]]; then
  # T_HANG: ロックを持った状態で止まる（信号のテスト用）。印を置いてから sleep に置き換わる
  if [[ -n "${T_HANG:-}" ]]; then : >"${T_HANG}"; exec sleep 30; fi
  if [[ "${!#}" =~ ^repos/o/r/issues/([0-9]+)$ ]]; then
    [[ "${T_GET_FAIL:-0}" != 1 ]] || { echo '{"message":"Server Error","status":"500"}'; exit 1; }
    src="${T_ISSUES:-${T_LIST_JSON}}"
    [[ "${T_STATEFUL:-0}" != 1 ]] || src="${T_STORE}"
    it="$(jq -c --argjson n "${BASH_REMATCH[1]}" '[.[] | select(.number == $n)][0] // empty
      | {state: "open", repository_url: "https://api.github.com/repos/o/r"} + .' "${src}")"
    [[ -n "${it}" ]] || { echo '{"message":"Not Found","status":"404"}'; exit 1; }
    echo "${it}"
    exit 0
  fi
  [[ "${T_LIST_FAIL:-0}" != 1 ]] || exit 1
  [[ "${T_API_EMPTY:-0}" != 1 ]] || exit 0
  if [[ -n "${T_API_RAW:-}" ]]; then cat "${T_API_RAW}"; exit 0; fi
  src="${T_LIST_JSON}"
  if [[ "${T_STATEFUL:-0}" == 1 ]]; then
    [[ "${T_LIST_LAG:-0}" != 1 ]] || { echo '[[]]'; exit 0; }
    src="${T_STORE}"
  fi
  jq -c '[[.[] | select((.state // "open") == "open")]]' "${src}"
  exit 0
fi
exit 0
STUB
chmod +x "${TMP}/gh"
export BENCH_ALARM_GH="${TMP}/gh" T_LOG="${TMP}/log" T_LIST_JSON="${TMP}/list.json" T_STORE="${TMP}/store.json"
# 状態ファイルは必ず TMP の中へ向ける（実行者のホームに書かない）。run() ごとに消す
export BENCH_ALARM_STATE="${TMP}/st/issues.json" BENCH_ALARM_LOCK_WAIT=1
unset XDG_STATE_HOME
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

run() {
  : >"${TMP}/log"
  [[ "${T_KEEP_STATE:-0}" == 1 ]] || rm -f "${BENCH_ALARM_STATE}"
  bash "${S}" "$@" >"${TMP}/out" 2>"${TMP}/err"
}
t() { # 名前 期待rc ログに含む(空可) ログに含まない(空可) -- 引数...
  local name="$1" want="$2" has="$3" hasnt="$4"
  shift 5
  run "$@"
  local rc=$?
  if [[ "${rc}" == "${want}" ]] && { [[ -z "${has}" ]] || grep -Fq -- "${has}" "${TMP}/log"; } && { [[ -z "${hasnt}" ]] || ! grep -Fq -- "${hasnt}" "${TMP}/log"; }; then ok "${name}"; else ng "${name}（rc=${rc}）"; fi
}
A=(--layer 3 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/fail.json")

t "既定は dry-run で書き込まない" 0 "gh api" "issue create" -- "${A[@]}"
t "--apply で新規起票（ラベル付き）" 0 "issue create -R o/r --title [層3/FAIL] ${IND} --label bench-regression" "" -- "${A[@]}" --apply
check_body() { grep -Fq "$1" "${TMP}/log"; }
if check_body "| w2 c256 | server_cpu_us_per_req | FAIL | 1.1 | 0.025 | 1.1 | true |" && check_body "cur=\`${SHA_C:0:12}\`" && check_body "base=\`${SHA_B:0:12}\`"; then
  ok "本文は verdict.json の検証済みの値（セル・指標・数値・SHA 12 桁）から組み立てる"; else ng "本文の組み立て"; fi
t "履歴名を本文に入れる" 0 "regress-dedicated/20261215-101010-0123456789ab/" "" -- "${A[@]}" --entry 20261215-101010-0123456789ab --apply
t "不正な履歴名を拒否" 2 "" "issue" -- "${A[@]}" --entry "runner42.example.com" --apply
echo "[{\"number\":7,\"title\":\"[層3/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "同名の open があればコメント追記" 0 "issue comment -R o/r 7" "issue create" -- "${A[@]}" --apply
echo "[{\"number\":8,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/list.json"
t "別判定の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo "[{\"number\":9,\"title\":\"[層4/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "別層の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
T_LIST_FAIL=1 t "一覧取得失敗（環境）" 1 "" "issue create" -- "${A[@]}" --apply
echo '[]' >"${TMP}/list.json"

# 索引（検索）に出ない issue でも一覧から見つけて重複起票しない（#1291）
t "REST 一覧で取得し、検索（issue list・--search・in:title）を使わない" 0 "gh api --paginate --slurp repos/o/r/issues?state=open&labels=bench-regression&per_page=100" "--search" -- "${A[@]}"
if grep -Eq -- 'in:title|issue list' "${TMP}/log"; then ng "検索構文が残っている"; else ok "ログに in:title・issue list が無い"; fi
t "起票・追記に対象リポジトリを明示する" 0 "issue create -R o/r" "" -- "${A[@]}" --apply
echo '[]' >"${TMP}/store.json"
: >"${TMP}/log"
rm -f "${BENCH_ALARM_STATE}"
T_STATEFUL=1 bash "${S}" "${A[@]}" --apply >/dev/null 2>&1; rc1=$?
T_STATEFUL=1 bash "${S}" "${A[@]}" --apply >/dev/null 2>&1; rc2=$?
if [[ "${rc1}${rc2}" == 00 ]] && [[ "$(grep -c 'issue create' "${TMP}/log")" == 1 ]] && [[ "$(grep -c 'issue comment -R o/r 100' "${TMP}/log")" == 1 ]]; then
  ok "連続 2 回の --apply は 1 回目が起票・2 回目が同じ issue へのコメント"; else ng "連続 --apply の重複抑止（rc=${rc1}${rc2}）"; fi
echo "[{\"number\":7,\"title\":\"[層3/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "一覧にだけある #7 へコメント" 0 "issue comment -R o/r 7" "issue create" -- "${A[@]}" --apply
echo "[{\"number\":5,\"title\":\"[層3/FAIL] ${IND}\",\"pull_request\":{}}]" >"${TMP}/list.json"
t "PR だけが同タイトルなら新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo '[]' >"${TMP}/list.json"
T_API_EMPTY=1 t "rc 0 で空出力なら異常終了（起票・追記なし）" 1 "" "issue create" -- "${A[@]}" --apply
echo '{}' >"${TMP}/raw.json"
T_API_RAW="${TMP}/raw.json" t "rc 0 のオブジェクトは異常終了" 1 "" "issue create" -- "${A[@]}" --apply
echo '[]' >"${TMP}/raw.json"
T_API_RAW="${TMP}/raw.json" t "0 ページの応答は異常終了" 1 "" "issue create" -- "${A[@]}" --apply
echo '[{}]' >"${TMP}/raw.json"
T_API_RAW="${TMP}/raw.json" t "ページが配列でなければ異常終了" 1 "" "issue create" -- "${A[@]}" --apply
echo "[[{\"number\":1,\"title\":\"他\"}],[{\"number\":9,\"title\":\"[層3/FAIL] ${IND}\"}]]" >"${TMP}/raw.json"
T_API_RAW="${TMP}/raw.json" t "2 ページ目に一致があればコメント" 0 "issue comment -R o/r 9" "issue create" -- "${A[@]}" --apply

# 状態ファイル（題名 → 番号）。一覧が作成直後の issue を返さなくても、記録した番号の GET で追記にする（#1291）
TI="[層3/FAIL] ${IND}"
LIST_URL="repos/o/r/issues?state=open"
mkst() { mkdir -p "${TMP}/st"; jq -n --arg t "$1" --argjson n "$2" '{version: 1, repos: {"o/r": {($t): $n}}}' >"${BENCH_ALARM_STATE}"; }
st_num() { jq -r --arg t "${TI}" '.repos["o/r"][$t] // "none"' "${BENCH_ALARM_STATE}" 2>/dev/null; }
echo '[]' >"${TMP}/store.json"
rm -f "${BENCH_ALARM_STATE}"
: >"${TMP}/log"
T_STATEFUL=1 T_LIST_LAG=1 bash "${S}" "${A[@]}" --apply >/dev/null 2>&1; rc1=$?
c1="$(st_num)"
: >"${TMP}/log"
T_STATEFUL=1 T_LIST_LAG=1 bash "${S}" "${A[@]}" --apply >/dev/null 2>"${TMP}/err"; rc2=$?
if [[ "${rc1}${rc2}" == 00 ]] && [[ "${c1}" == 100 ]] && grep -Fq "gh api repos/o/r/issues/100" "${TMP}/log" &&
  grep -Fq "issue comment -R o/r 100" "${TMP}/log" && ! grep -Fq "issue create" "${TMP}/log" && ! grep -Fq "${LIST_URL}" "${TMP}/log" &&
  grep -Fq "記録 #100 を GET で確認した" "${TMP}/err"; then
  ok "(a) 一覧が空（反映前）でも、起票時に記録した番号の GET で 2 回目は #100 への追記になる"; else ng "(a) 状態ファイル経由の追記（rc=${rc1}${rc2} 記録=${c1}）"; fi
if [[ "$(find "${BENCH_ALARM_STATE}" -perm 600 | wc -l | tr -d ' ')" == 1 ]] && [[ ! -e "${BENCH_ALARM_STATE}.lock" ]] &&
  [[ -z "$(find "${TMP}/st" -name 'issues.json.*')" ]]; then
  ok "状態ファイルは 0600・ロックと一時ファイルを残さない"; else ng "状態ファイルの権限・後始末"; fi
rm -f "${BENCH_ALARM_STATE}"
t "dry-run は状態ファイルを書かない" 0 "" "issue create" -- "${A[@]}"
if [[ ! -e "${BENCH_ALARM_STATE}" ]]; then ok "dry-run の後に状態ファイルが無い"; else ng "dry-run が状態ファイルを書いた"; fi
echo "[{\"number\":9,\"title\":\"${TI}\"}]" >"${TMP}/list.json"
t "一覧で見つけて追記したら、その番号を記録する" 0 "issue comment -R o/r 9" "issue create" -- "${A[@]}" --apply
if [[ "$(st_num)" == 9 ]]; then ok "一覧経由の追記先 #9 を記録した"; else ng "一覧経由の記録（$(st_num)）"; fi

# (b) 記録の番号が閉じていれば一覧の照合へ戻る（一覧にあればそこへ、無ければ起票して記録を差し替える）
echo "[{\"number\":7,\"title\":\"${TI}\",\"state\":\"closed\"},{\"number\":12,\"title\":\"${TI}\"}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 t "(b) 記録 #7 が closed なら一覧の #12 へ追記" 0 "${LIST_URL}" "issue comment -R o/r 7" -- "${A[@]}" --apply
if grep -Fq "issue comment -R o/r 12" "${TMP}/log" && grep -Fq "gh api repos/o/r/issues/7" "${TMP}/log" && [[ "$(st_num)" == 12 ]]; then
  ok "(b) GET で閉じていると確かめてから一覧へ戻り、記録を #12 に差し替えた"; else ng "(b) closed の扱い（記録=$(st_num)）"; fi
echo "[{\"number\":7,\"title\":\"${TI}\",\"state\":\"closed\"}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_CREATE_NUM=300 t "(b) closed で一覧にも無ければ起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
if [[ "$(st_num)" == 300 ]]; then ok "(b) 起票した #300 で記録を差し替えた"; else ng "(b) 起票後の記録（$(st_num)）"; fi
echo "[{\"number\":7,\"title\":\"${TI}\",\"state\":\"closed\"}]" >"${TMP}/issues.json"
echo "[{\"number\":7,\"title\":\"${TI}\"}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_ISSUES="${TMP}/issues.json" t "(b) GET で閉じた #7 は、一覧がまだ open で返しても追記しない" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo '[]' >"${TMP}/list.json"
T_CREATE_NUM=abc t "起票後に番号を読めなければ警告して rc 0（記録しない）" 0 "issue create" "" -- "${A[@]}" --apply
if [[ ! -e "${BENCH_ALARM_STATE}" ]] && grep -Fq "記録しなかった" "${TMP}/err"; then ok "番号を読めない URL は記録せず警告する"; else ng "番号を読めない URL の扱い"; fi

# (c) 題名・種類・repo が違う記録は使わない
echo "[{\"number\":7,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 t "(c) 記録 #7 の題名が違えば追記せず一覧へ戻り起票" 0 "${LIST_URL}" "issue comment" -- "${A[@]}" --apply
if grep -Fq "issue create" "${TMP}/log"; then ok "(c) 題名不一致は起票"; else ng "(c) 題名不一致"; fi
echo "[{\"number\":7,\"title\":\"${TI}\",\"pull_request\":{}}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 t "(c) 記録 #7 が PR なら追記しない" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo "[{\"number\":7,\"title\":\"${TI}\",\"repository_url\":\"https://api.github.com/repos/other/r\"}]" >"${TMP}/list.json"
echo '[]' >"${TMP}/issues.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_ISSUES="${TMP}/list.json" T_LIST_JSON="${TMP}/issues.json" t "(c) 記録 #7 が別 repo の issue なら追記しない" 0 "issue create" "issue comment" -- "${A[@]}" --apply

# (d) GET の失敗。404 は「無い」と同じ。それ以外は一覧に無ければ起票しない（失敗を「無い」と読まない）
echo '[]' >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_GET_FAIL=1 t "(d) GET 失敗・一覧にも無ければ起票も追記もせず rc 1" 1 "${LIST_URL}" "issue create" -- "${A[@]}" --apply
if grep -Fq "issue comment" "${TMP}/log"; then ng "(d) GET 失敗で追記した"; else ok "(d) GET 失敗で追記もしない"; fi
echo "[{\"number\":7,\"title\":\"${TI}\"}]" >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_GET_FAIL=1 t "(d) GET 失敗でも一覧にあれば追記" 0 "issue comment -R o/r 7" "issue create" -- "${A[@]}" --apply
mkst "${TI}" 7
T_KEEP_STATE=1 T_GET_FAIL=1 T_LIST_FAIL=1 t "(d) GET 失敗・一覧取得も失敗なら rc 1（起票・追記なし）" 1 "" "issue c" -- "${A[@]}" --apply
echo '[]' >"${TMP}/list.json"
mkst "${TI}" 7
T_KEEP_STATE=1 T_CREATE_NUM=301 t "(d) 404（削除・移管済み）は記録が無いのと同じで起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
if [[ "$(st_num)" == 301 ]]; then ok "(d) 404 の後の起票で記録を差し替えた"; else ng "(d) 404 後の記録（$(st_num)）"; fi

# (e) 状態ファイルが壊れている・形が違う・symlink のときは止める（起票も追記も一覧照合もしない）
for bad in '{broken' '' '[]' '{"version":2,"repos":{}}' "{\"version\":1,\"repos\":{\"o/r\":{\"${TI}\":\"7/comments\"}}}" "{\"version\":1,\"repos\":{\"o/r\":{\"${TI}\":-1}}}"; do
  mkdir -p "${TMP}/st"
  printf '%s' "${bad}" >"${BENCH_ALARM_STATE}"
  T_KEEP_STATE=1 t "(e) 状態ファイルの破損（${bad:-空}）は rc 1" 1 "" "gh api" -- "${A[@]}" --apply
  if grep -Fq "issue c" "${TMP}/log"; then ng "(e) 破損時に起票・追記した（${bad:-空}）"; fi
done
printf '%s' '{broken' >"${BENCH_ALARM_STATE}"
T_KEEP_STATE=1 t "(e) dry-run でも破損は rc 1" 1 "" "gh api" -- "${A[@]}"
mkst "${TI}" 7
mv "${BENCH_ALARM_STATE}" "${TMP}/real-state.json"
ln -s "${TMP}/real-state.json" "${BENCH_ALARM_STATE}"
T_KEEP_STATE=1 t "(e) symlink の状態ファイルは rc 1" 1 "" "gh api" -- "${A[@]}" --apply
rm -f "${BENCH_ALARM_STATE}" "${TMP}/real-state.json"

# 並行実行: ロックが取れなければ起票しない（残ったロックは自動で消さない）
mkdir -p "${BENCH_ALARM_STATE}.lock"
t "ロックを取れなければ rc 1（起票・追記なし）" 1 "" "issue c" -- "${A[@]}" --apply
if [[ -d "${BENCH_ALARM_STATE}.lock" ]]; then ok "他の実行のロックは消さない"; else ng "他の実行のロックを消した"; fi
rmdir "${BENCH_ALARM_STATE}.lock"
echo "[{\"number\":11,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/store.json"
mkst "[層3/BLOCKED] ${IND}" 11
T_KEEP_STATE=1 T_STATEFUL=1 T_LIST_LAG=1 t "回復コメントも記録の番号へ（一覧が空でも）" 0 "issue comment -R o/r 11" "${LIST_URL}" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --recover --apply

# 中断（INT・TERM・HUP）でロックを残さない。端末の Ctrl-C と同じく、プロセスグループ全体へ送る。
# 非対話 bash の背景ジョブは INT を無視した状態で始まるため、python で新しいグループに入れて既定の動作へ戻してから起動する
spawn() { # 引数: スクリプトへの引数。$! はグループの長
  python3 -I -c 'import os, signal, sys
os.setpgrp()
for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
    signal.signal(s, signal.SIG_DFL)
os.execvp(sys.argv[1], sys.argv[1:])' bash "${S}" "$@" >/dev/null 2>&1 &
}
wait_for() { local i=0; while [[ ! -e "$1" ]] && [[ "${i}" -lt 100 ]]; do sleep 0.1; i=$((i + 1)); done; }
for sig in INT:130 TERM:143 HUP:129; do
  rm -f "${BENCH_ALARM_STATE}" "${TMP}/hang"
  : >"${TMP}/log"
  T_HANG="${TMP}/hang" spawn "${A[@]}" --apply
  pid=$!
  wait_for "${TMP}/hang"
  held=0
  [[ -d "${BENCH_ALARM_STATE}.lock" ]] && held=1
  kill -"${sig%%:*}" -- "-${pid}"
  wait "${pid}"
  rc=$?
  if [[ "${held}" == 1 ]] && [[ "${rc}" == "${sig##*:}" ]] && [[ ! -e "${BENCH_ALARM_STATE}.lock" ]] && ! grep -Fq "issue c" "${TMP}/log"; then
    ok "${sig%%:*} で中断してもロックを残さない（rc ${rc}）"; else ng "${sig%%:*} の中断（保持=${held} rc=${rc}）"; fi
done
# 呼び出し元（regress-dedicated.sh のような bash）も Ctrl-C で止まる（子が信号で終わり直すため、後続を実行しない）
rm -f "${BENCH_ALARM_STATE}" "${TMP}/hang" "${TMP}/after"
# shellcheck disable=SC2016 # 内側の bash -c が展開する
T_HANG="${TMP}/hang" T_AFTER="${TMP}/after" python3 -I -c 'import os, signal, sys
os.setpgrp()
signal.signal(signal.SIGINT, signal.SIG_DFL)
os.execvp(sys.argv[1], sys.argv[1:])' bash -c 'bash "$1" "${@:2}"; : >"${T_AFTER}"' _ "${S}" "${A[@]}" --apply >/dev/null 2>&1 &
pid=$!
wait_for "${TMP}/hang"
kill -INT -- "-${pid}"
wait "${pid}"
rc=$?
if [[ "${rc}" == 130 ]] && [[ ! -e "${TMP}/after" ]] && [[ ! -e "${BENCH_ALARM_STATE}.lock" ]]; then
  ok "Ctrl-C で呼び出し元の bash も止まる（後続を実行しない）"; else ng "呼び出し元の Ctrl-C（rc=${rc}）"; fi
mkdir -p "${BENCH_ALARM_STATE}.lock"
BENCH_ALARM_LOCK_WAIT=30 spawn "${A[@]}" --apply
pid=$!
sleep 1
kill -TERM -- "-${pid}"
wait "${pid}"
rc=$?
if [[ "${rc}" == 143 ]] && [[ -d "${BENCH_ALARM_STATE}.lock" ]]; then ok "ロック待ちの中断では他の実行のロックを消さない"; else ng "ロック待ちの中断（rc=${rc}）"; fi
rmdir "${BENCH_ALARM_STATE}.lock"
rm -f "${TMP}/hang"
echo '[]' >"${TMP}/list.json"

# 予算超過は PASS でも起票できる（BUDGET）。超過していない verdict では拒否
t "PASS でも予算超過なら [層3/BUDGET] を起票" 0 "issue create -R o/r --title [層3/BUDGET] ${IND}" "" -- --layer 3 --verdict BUDGET --indicator "${IND}" --verdict-file "${TMP}/passb.json" --apply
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
t "理由コードだけの BLOCKED（層 4）" 0 "issue create -R o/r --title [層4/BLOCKED] sweep M1-M5" "" -- --layer 4 --verdict BLOCKED --indicator "sweep M1-M5" --reason unavailable --apply
t "理由コードは既知のものに限る" 2 "" "issue" -- --layer 4 --verdict BLOCKED --indicator "sweep M1-M5" --reason "see runner42" --apply
echo "[{\"number\":11,\"title\":\"[層3/BLOCKED] ${IND}\"}]" >"${TMP}/list.json"
t "回復は BLOCKED の open にコメント" 0 "issue comment -R o/r 11" "issue create" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --recover --apply
echo '[]' >"${TMP}/list.json"
t "回復の対象なしは何もしない" 0 "" "issue comment" -- --layer 3 --verdict BLOCKED --indicator "${IND}" --recover --apply
t "回復は FAIL では使えない" 2 "" "" -- --layer 3 --verdict FAIL --indicator "${IND}" --recover
t "本文の出どころは 1 つだけ" 2 "" "" -- "${A[@]}" --recover
t "不正な層" 2 "" "" -- --layer 2 --verdict FAIL --indicator "${IND}" --verdict-file "${TMP}/fail.json"
t "不正な判定" 2 "" "" -- --layer 3 --verdict PASS --indicator "${IND}" --verdict-file "${TMP}/pass.json"
t "不明な引数" 2 "" "" -- --assignee me

# 変化点（履歴から）。FAIL（変化点あり）の changepoint.json だけを、検証した値から本文にする
E1=20261216-175902-1b70ae50cb19
E2=20261217-101010-0123456789ab
mkc() { # <file> [<追加の jq>]
  jq -n --arg c "${SHA_C}" --arg e1 "${E1}" --arg e2 "${E2}" '
    {schema: "fandhe-bench-changepoint", version: 1, layer: 3, verdict: "FAIL", exit_code: 1, reason: "none",
     phase_base_entry: $e1, base_sha: $c, cell: "1:256",
     points: [{entry: $e2, cur: $c, x: {server_cpu_us_per_req: 0.031, rps: 0.029}, sigma: {server_cpu_us_per_req: 0.004, rps: 0.004}}],
     detections: [{metric: "server_cpu_us_per_req", rule: "C", at_entry: $e2, stat: 4.5, threshold: 4}],
     improvements: [], excluded: [], params: {}}' | jq "${2:-.}" >"$1"
}
mkc "${TMP}/cp.json"
CP=(--layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp.json")
t "CHANGEPOINT は既定で dry-run" 0 "gh api" "issue create" -- "${CP[@]}"
t "CHANGEPOINT を [層3/CHANGEPOINT] で起票（ラベル付き）" 0 "issue create -R o/r --title [層3/CHANGEPOINT] ${IND} --label bench-regression" "" -- "${CP[@]}" --apply
if check_body "| server_cpu_us_per_req | C | \`${E2}\` | 4.5 | 4 |" && check_body "自動では止めません"; then ok "本文は検証済みの値と固定の文面"; else ng "変化点の本文"; fi
t "メンション・assignee は付けない" 0 "" "--assignee" -- "${CP[@]}" --apply
echo "[{\"number\":21,\"title\":\"[層3/CHANGEPOINT] ${IND}\"}]" >"${TMP}/list.json"
t "同名の open があればコメント追記" 0 "issue comment -R o/r 21" "issue create" -- "${CP[@]}" --apply
echo "[{\"number\":22,\"title\":\"[層3/FAIL] ${IND}\"}]" >"${TMP}/list.json"
t "FAIL の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${CP[@]}" --apply
echo '[]' >"${TMP}/list.json"
mkc "${TMP}/cp-pass.json" '.verdict = "PASS" | .exit_code = 0 | .detections = []'
t "FAIL でない changepoint.json を拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-pass.json" --apply
mkc "${TMP}/cp-schema.json" '.schema = "fandhe-bench-verdict"'
t "スキーマ違いを拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-schema.json" --apply
mkc "${TMP}/cp-sha.json" '.base_sha = "runner42.example.com"'
t "SHA が 40 桁 16 進でなければ拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-sha.json" --apply
mkc "${TMP}/cp-ent.json" '.points[0].entry = "runner42.example.com"'
t "entry 名が形式外なら拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-ent.json" --apply
mkc "${TMP}/cp-rule.json" '.detections[0].rule = "runner42"'
t "規則名が列挙外なら拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-rule.json" --apply
mkc "${TMP}/cp-num.json" '.detections[0].stat = "10.1.2.3"'
t "数値が文字列なら拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --changepoint-file "${TMP}/cp-num.json" --apply
t "層 4 の CHANGEPOINT を拒否" 2 "" "issue" -- --layer 4 --verdict CHANGEPOINT --indicator "sweep M1-M5" --changepoint-file "${TMP}/cp.json" --apply
t "CHANGEPOINT に --changepoint-file が無ければ拒否" 2 "" "issue" -- --layer 3 --verdict CHANGEPOINT --indicator "${IND}" --reason unavailable
t "他の出どころとの併用を拒否" 2 "" "issue" -- "${CP[@]}" --verdict-file "${TMP}/fail.json" --apply
t "FAIL に --changepoint-file は使えない" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "${IND}" --changepoint-file "${TMP}/cp.json" --apply

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

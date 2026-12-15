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
echo '本文です。' >"${TMP}/body.md"
echo '[]' >"${TMP}/list.json"

run() { : >"${TMP}/log"; bash "${S}" "$@" >"${TMP}/out" 2>"${TMP}/err"; }
t() { # 名前 期待rc ログに含む(空可) ログに含まない(空可) -- 引数...
  local name="$1" want="$2" has="$3" hasnt="$4"
  shift 5
  run "$@"
  local rc=$?
  if [[ "${rc}" == "${want}" ]] && { [[ -z "${has}" ]] || grep -Fq -- "${has}" "${TMP}/log"; } && { [[ -z "${hasnt}" ]] || ! grep -Fq -- "${hasnt}" "${TMP}/log"; }; then ok "${name}"; else ng "${name}（rc=${rc}）"; fi
}
A=(--layer 3 --verdict FAIL --indicator "M1 small c256" --body-file "${TMP}/body.md")

t "既定は dry-run で書き込まない" 0 "issue list" "issue create" -- "${A[@]}"
t "検索は指標名をフレーズ（二重引用符）で渡す" 0 'in:title "M1 small c256"' "" -- "${A[@]}"
t "指標名の二重引用符を拒否（フレーズを壊さない）" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator 'M1 "x' --body-file "${TMP}/body.md"
t "--apply で新規起票（ラベル付き）" 0 "issue create --title [層3/FAIL] M1 small c256 --label bench-regression" "" -- "${A[@]}" --apply
echo '[{"number":7,"title":"[層3/FAIL] M1 small c256"}]' >"${TMP}/list.json"
t "同名の open があればコメント追記" 0 "issue comment 7" "issue create" -- "${A[@]}" --apply
echo '[{"number":8,"title":"[層3/BLOCKED] M1 small c256"}]' >"${TMP}/list.json"
t "別判定の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
echo '[{"number":9,"title":"[層4/FAIL] M1 small c256"}]' >"${TMP}/list.json"
t "別層の警報は隠さず新規起票" 0 "issue create" "issue comment" -- "${A[@]}" --apply
T_LIST_FAIL=1 t "検索失敗（環境）" 1 "" "issue create" -- "${A[@]}" --apply
echo '[{"number":11,"title":"[層3/BLOCKED] M1 small c256"}]' >"${TMP}/list.json"
t "回復は BLOCKED の open にコメント" 0 "issue comment 11" "issue create" -- --layer 3 --verdict BLOCKED --indicator "M1 small c256" --recover --apply
echo '[]' >"${TMP}/list.json"
t "回復の対象なしは何もしない" 0 "" "issue comment" -- --layer 3 --verdict BLOCKED --indicator "M1 small c256" --recover --apply
t "回復は FAIL では使えない" 2 "" "" -- "${A[@]}" --recover

for bad in "host /home/user/x" "ip 10.1.2.3 です" "公開 IP 203.0.113.7 です" "v6 2001:db8:0:1::5" "v6 fe80::1" "v6 2001:db8::1 です" "v6 [2001:db8::1]:443" "v6 ::1" \
    "vm fandhe-bench-r20261215-server" "run r20261215-101010-abcd" "dns srv.c.proj.internal" "mail a@example.com" "cc @someone お願い"; do
  echo "${bad}" >"${TMP}/b2.md"
  t "本文の秘密情報・メンションを拒否: ${bad}" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator x --body-file "${TMP}/b2.md" --apply
done
t "指標名（タイトル）の IP も拒否" 2 "" "issue" -- --layer 3 --verdict FAIL --indicator "M1 10.1.2.3" --body-file "${TMP}/body.md" --apply
echo '判定: FAIL（理由: none）。cur=0123456789ab base=fedcba987654。累積予算超過: false。時刻 07:50:52 版 1.15.0。関数 std::fs::read と Vec::new' >"${TMP}/b3.md"
t "通常の本文（SHA・時刻・版・Rust のパス）は誤検知しない" 0 "issue create" "" -- --layer 3 --verdict FAIL --indicator "M1 small keep-alive c256" --body-file "${TMP}/b3.md" --apply
t "不正な層" 2 "" "" -- --layer 9 --verdict FAIL --indicator x --body-file "${TMP}/body.md"
t "不正な判定" 2 "" "" -- --layer 3 --verdict PASS --indicator x --body-file "${TMP}/body.md"
t "不正な指標名" 2 "" "" -- --layer 3 --verdict FAIL --indicator 'x;rm' --body-file "${TMP}/body.md"
ln -s "${TMP}/body.md" "${TMP}/link.md"
t "symlink の本文を拒否" 2 "" "" -- --layer 3 --verdict FAIL --indicator x --body-file "${TMP}/link.md"
t "不明な引数" 2 "" "" -- --assignee me

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

#!/usr/bin/env bash
# benches/infra/compare-gcp.sh のオフライン・セルフテスト（イシュー #1171）。
# gcloud と run.sh は偽物に差し替え、本物の GCP には一切触れない。手動実行専用（CI 非配線）。
# 検査: 成功・VM 上の失敗・SIGINT・期限切れの 4 経路で destroy と残存確認が呼ばれること、確認の失敗で非 0 になること、
#       識別子らしき文字列を含む履歴はリポジトリへ置かないこと、リポジトリ内を回収先にできないこと。
# 実行: bash scripts/tests/run-bench-compare-gcp-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WRAP="${ROOT}/benches/infra/compare-gcp.sh"
TMP="${TEST_TMP:-$(mktemp -d)}" # TEST_TMP 指定時は消さずに残す（調査用）
[[ -n "${TEST_TMP:-}" ]] || trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }

BIN="${TMP}/bin"
mkdir -p "${BIN}"
FIX="${TMP}/fix/compare-out"
mkdir -p "${FIX}/results"
echo '{"endpoints":[]}' >"${FIX}/results/axum-http.json"
echo '{"target_bin":"/home/someuser/fandhe-backend/target/bench-compare/axum-ref"}' >"${FIX}/results/axum-footprint.json"
echo '{}' >"${FIX}/env-manifest.json"
echo '{"git":{"commit":"0123456789abcdef0123456789abcdef01234567"},"binaries":[{"name":"axum-ref","path":"target/bench-compare/axum-ref"}]}' >"${FIX}/build-profile.json"
echo '{"oha":"oha 1.15.0"}' >"${FIX}/job-config.json"
echo '# 比較表' >"${FIX}/compare.md"
echo '{"schema":"bench-compare-gcp/v1","date_utc":"20260101","git_sha":"0123456789abcdef0123456789abcdef01234567","machine":"c3-standard-8"}' >"${FIX}/run-config.json"

cat >"${BIN}/gcloud" <<'STUB'
#!/usr/bin/env bash
echo "gcloud $*" >>"${T_LOG}"
[[ -z "${T_GC_FAIL_ON:-}" || "$*" != *"${T_GC_FAIL_ON}"* ]] || exit 1
case "$*" in
  *" list "*) [[ -e "${T_LISTFAIL}" ]] && exit 1; exit 0 ;;
esac
exit 0
STUB
cat >"${TMP}/run.sh" <<'STUB'
#!/usr/bin/env bash
echo "run.sh $*" >>"${T_LOG}"
case "$1" in
  create) : >"${T_STATE}"; echo "single_vm=${BENCH_GCP_SINGLE_VM:-}" >>"${T_LOG}"; echo "$BENCH_RUN_ID" ;;
  status)
    [[ "${T_STATUS:-}" != hang ]] || sleep 300
    case "${T_STATUS:-done}" in
      done) echo state=exited; echo rc=0 ;;
      fail) echo state=exited; echo rc=1; exit 1 ;;
      running) echo state=running; exit 3 ;;
    esac ;;
  get)
    cp -R "${T_FIX}" "${T_TARDIR}/" 2>/dev/null
    [[ "${T_TAINT:-0}" != 1 ]] || echo "/home/someone/x" >>"${T_TARDIR}/compare-out/compare.md"
    tar -C "${T_TARDIR}" -cf "$4" compare-out ;;
  destroy) [[ "${T_DESTROY_HANG:-0}" != 1 ]] || sleep 300; rm -f "${T_STATE}"; [[ "${T_FAIL_AFTER_DESTROY:-0}" != 1 ]] || : >"${T_LISTFAIL}" ;;
  verify-clean) [[ ! -e "${T_STATE}" ]] || exit 1 ;;
esac
exit 0
STUB
chmod +x "${BIN}/gcloud" "${TMP}/run.sh"

# 本物の gcloud・ssh へ届かないことの保証: gcloud はスタブに解決され、ssh・scp は呼ばれたら記録して失敗する
for c in ssh scp; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/real-ssh"\nexit 99\n' "${c}" "${TMP}" >"${BIN}/${c}"
  chmod +x "${BIN}/${c}"
done
export PATH="${BIN}:${PATH}"
check "gcloud はスタブに解決される" test "$(command -v gcloud)" = "${BIN}/gcloud"
export BENCH_GCP_PROJECT=testproj-12345 BENCH_GCP_ZONE=asia-northeast1-b BENCH_GCP_EXTERNAL_IP=none
export BENCH_COMPARE_RUN_SH="${TMP}/run.sh" BENCH_COMPARE_TEST_SKIP_PUSH_CHECK=1
BENCH_GIT_REF="$(git -C "${ROOT}" rev-parse HEAD)"
export BENCH_COMPARE_BOOT_SEC=0 BENCH_COMPARE_POLL_SEC=1 BENCH_GIT_REF
# VM の実際の回収物には run-config.json が無い（ラッパーが回収後に未加工側へ書く）ため、tar 用はそれを除いた複製を使う
rm -rf "${TMP}/fixvm" && cp -R "${TMP}/fix" "${TMP}/fixvm" && rm -f "${TMP}/fixvm/compare-out/run-config.json"
jq --arg c "${BENCH_GIT_REF}" '.git.commit = $c' "${TMP}/fixvm/compare-out/build-profile.json" >"${TMP}/bp.tmp" && mv "${TMP}/bp.tmp" "${TMP}/fixvm/compare-out/build-profile.json"
export T_FIX="${TMP}/fixvm/compare-out" T_TARDIR="${TMP}/tardir"

# 1 試行を実行する。引数: <名前> [環境変数 ...]。rc は ${TMP}/rc、ログは ${TMP}/calls.log
run_case() {
  local name="$1"
  shift
  export T_LOG="${TMP}/${name}.log" T_STATE="${TMP}/${name}.state" T_LISTFAIL="${TMP}/${name}.listfail"
  rm -rf "${TMP}/tardir" "${TMP}/${name}.raw" "${TMP}/${name}.hist"
  mkdir -p "${TMP}/tardir"
  env "$@" BENCH_COMPARE_RAW_DIR="${TMP}/${name}.raw" BENCH_COMPARE_HISTORY_DIR="${TMP}/${name}.hist" \
    bash "${WRAP}" >"${TMP}/${name}.out" 2>&1
  echo $? >"${TMP}/${name}.rc"
}
rc_of() { cat "${TMP}/$1.rc"; }
called() { grep -q "$2" "${TMP}/$1.log"; }
order() { # <name> <先> <後>: 先のパターンが後より前に現れる
  local a b
  a="$(grep -n "$2" "${TMP}/$1.log" | head -1 | cut -d: -f1)"
  b="$(grep -n "$3" "${TMP}/$1.log" | tail -1 | cut -d: -f1)"
  [[ -n "$a" && -n "$b" && "$a" -lt "$b" ]]
}

run_case ok T_STATUS=done
check "成功: 終了コード 0" test "$(rc_of ok)" = 0
check "成功: destroy -> verify-clean の順に呼ぶ" order ok "run.sh destroy" "run.sh verify-clean"
check "成功: クライアント VM を作らない（BENCH_GCP_SINGLE_VM=1 を run.sh へ渡す）" grep -q "single_vm=1" "${TMP}/ok.log"
check "成功: NAT・Router を作り、消す" bash -c "grep -q 'routers nats create bench-nat' '${TMP}/ok.log' && grep -q 'routers delete bench-router' '${TMP}/ok.log'"
check "成功: NAT 削除 -> Router 削除の順" order ok "nats delete bench-nat" "routers delete bench-router"
check "成功: 5 種（instances/disks/addresses/resource-policies/routers）を list で確認する" bash -c "for k in instances disks addresses resource-policies routers; do grep -q \"compute \$k list\" '${TMP}/ok.log' || exit 1; done"
check "成功: 未加工をリポジトリ外へ保存する" bash -c "ls '${TMP}/ok.raw'/*/results/axum-http.json"
check "成功: 匿名化した履歴を置く" bash -c "ls '${TMP}/ok.hist'/*/run-config.json '${TMP}/ok.hist'/*/results/axum-http.json"
check "成功: 履歴にホームのパスやプロジェクト ID を含まない" bash -c "! grep -rEq '/home/|testproj' '${TMP}/ok.hist'"

run_case rf T_STATUS=fail
check "VM 上の失敗: 非 0" test "$(rc_of rf)" != 0
check "VM 上の失敗: destroy と verify-clean を呼ぶ" bash -c "grep -q 'run.sh destroy' '${TMP}/rf.log' && grep -q 'run.sh verify-clean' '${TMP}/rf.log'"
check "VM 上の失敗: 履歴を置かない" bash -c "[ ! -e '${TMP}/rf.hist' ]"

# SIGINT: 計測中（running）に INT を送る
export T_LOG="${TMP}/int.log" T_STATE="${TMP}/int.state" T_LISTFAIL="${TMP}/int.listfail"
mkdir -p "${TMP}/tardir"
# 非対話シェルの背景ジョブは SIGINT を無視するため、python で既定動作に戻してから起動する
T_STATUS=running BENCH_COMPARE_RAW_DIR="${TMP}/int.raw" BENCH_COMPARE_HISTORY_DIR="${TMP}/int.hist" \
  python3 -I -c 'import os,signal,sys; signal.signal(signal.SIGINT, signal.SIG_DFL); os.execvp("bash", ["bash", sys.argv[1]])' "${WRAP}" >"${TMP}/int.out" 2>&1 &
pid=$!
for _ in $(seq 1 50); do grep -q 'run.sh detach' "${TMP}/int.log" 2>/dev/null && break; sleep 0.2; done
kill -INT "${pid}" 2>/dev/null
wait "${pid}"
echo $? >"${TMP}/int.rc"
check "SIGINT: 非 0" test "$(rc_of int)" != 0
check "SIGINT: destroy と verify-clean を呼ぶ" bash -c "grep -q 'run.sh destroy' '${TMP}/int.log' && grep -q 'run.sh verify-clean' '${TMP}/int.log'"
check "SIGINT: NAT・Router も消す" bash -c "grep -q 'routers delete bench-router' '${TMP}/int.log'"

run_case dl T_STATUS=running BENCH_COMPARE_DEADLINE_SEC=3
check "期限切れ: 非 0" test "$(rc_of dl)" != 0
check "期限切れ: destroy と verify-clean を呼ぶ" bash -c "grep -q 'run.sh destroy' '${TMP}/dl.log' && grep -q 'run.sh verify-clean' '${TMP}/dl.log'"

run_case ch T_STATUS=done T_DESTROY_HANG=1 BENCH_COMPARE_CLEANUP_TIMEOUT_SEC=2
check "destroy が停止: 上限で打ち切り、NAT・Router 削除と残存確認へ進み、非 0" bash -c "[ \"\$(cat '${TMP}/ch.rc')\" != 0 ] && grep -q 'routers delete bench-router' '${TMP}/ch.log' && grep -q 'run.sh verify-clean' '${TMP}/ch.log'"

run_case rc2 T_STATUS=done T_GC_FAIL_ON="routers create"
check "Router 作成が失敗（結果不明）でも削除を試みる" bash -c "[ \"\$(cat '${TMP}/rc2.rc')\" != 0 ] && grep -q 'routers delete bench-router' '${TMP}/rc2.log'"

run_case lf T_STATUS=done T_FAIL_AFTER_DESTROY=1
run_case hg T_STATUS=hang BENCH_COMPARE_DEADLINE_SEC=4
check "ssh 停止中の期限切れ: 期限で中断し、destroy と verify-clean を呼ぶ" bash -c "[ \"\$(cat '${TMP}/hg.rc')\" != 0 ] && grep -q 'run.sh destroy' '${TMP}/hg.log' && grep -q 'run.sh verify-clean' '${TMP}/hg.log'"
check "確認（list）の失敗: 計測が成功でも非 0" test "$(rc_of lf)" != 0
check "確認（list）の失敗: 残存ありと表示する" grep -q "残存" "${TMP}/lf.out"

# --- 後始末・本体の途中の異常終了（bash の版によらない）。複製した benches/infra に差し込む ---
inject() { # <名前> <差し込む先の行の正規表現> <差し込む行>
  local d="${TMP}/inj-$1/benches"
  mkdir -p "${d}" && cp -R "${ROOT}/benches/infra" "${d}/infra"
  awk -v re="$2" -v ins="$3" '{ print } $0 ~ re { print ins; n++ } END { exit n != 1 }' "${ROOT}/benches/infra/compare-gcp.sh" >"${d}/infra/compare-gcp.sh"
}
run_injected() { # <名前> [環境変数 ...]
  local saved="${WRAP}"
  WRAP="${TMP}/inj-$1/benches/infra/compare-gcp.sh"
  run_case "$@"
  WRAP="${saved}"
}
failed_with() { [[ "$(rc_of "$1")" != 0 ]] && grep -q "$2" "${TMP}/$1.out"; }
check "差し込み: 複製を作れる（なし）" inject none '^NAT_MINE=0$' ':'
run_injected none T_STATUS=done
check "差し込みなしの複製: rc 0" test "$(rc_of none)" = 0
# shellcheck disable=SC2016 # 差し込んだ先で展開させる
check "差し込み: 複製を作れる（後始末の未定義変数）" inject cgc '^cgc\(\)' 'cgc() { : "${__bi_injected_unset}"; }'
run_injected cgc T_STATUS=done BENCH_GCP_EXTERNAL_IP=ephemeral
check "開始前の確認が異常終了: 成功と扱わず、create しない" bash -c "[ \"\$(cat '${TMP}/cgc.rc')\" != 0 ] && ! grep -q 'run.sh create' '${TMP}/cgc.log'"
check "差し込み: 複製を作れる（本体の途中の exit 0）" inject main0 '^log "VM の起動を待ちます' 'exit 0'
run_injected main0 T_STATUS=done
check "本体の途中で exit 0: 非 0 で、destroy と残存確認を呼ぶ" bash -c "[ \"\$(cat '${TMP}/main0.rc')\" != 0 ] && grep -q 'run.sh destroy' '${TMP}/main0.log' && grep -q 'run.sh verify-clean' '${TMP}/main0.log'"
# shellcheck disable=SC2016 # 差し込んだ先で展開させる
check "差し込み: 複製を作れる（Router 削除の途中の未定義変数）" inject del '^  trap - EXIT' '  cgc() { case "$*" in *delete*) : "${__bi_injected_unset}" ;; esac; command gcloud "$@"; }'
run_injected del T_STATUS=done
check "後始末の途中で未定義変数: 非 0 と警告" failed_with del "後始末が完走していません"
check "後始末の途中で未定義変数: 残存確認へ進む" order del "run.sh destroy" "run.sh verify-clean"

# --- bash 3.2（macOS 標準の /bin/bash）: 資源を作る前に拒否する ---
# shellcheck disable=SC2016 # 起動先の bash で展開させる
if [[ -x /bin/bash && "$(/bin/bash -c 'echo "${BASH_VERSINFO[0]}"')" == 3 ]]; then
  export T_LOG="${TMP}/old.log" T_STATE="${TMP}/old.state" T_LISTFAIL="${TMP}/old.listfail"
  for a in "" --dry-run; do
    BENCH_COMPARE_RAW_DIR="${TMP}/old.raw" BENCH_COMPARE_HISTORY_DIR="${TMP}/old.hist" /bin/bash "${WRAP}" ${a:+"$a"} >"${TMP}/old.out" 2>&1
    echo $? >"${TMP}/old.rc"
    check "bash 3.2${a:+ ${a}}: exit 2" test "$(rc_of old)" = 2
    check "bash 3.2${a:+ ${a}}: 版を示すエラーを出す" grep -q 'bash 4.4 以上が必要です' "${TMP}/old.out"
    check "bash 3.2${a:+ ${a}}: gcloud も run.sh も呼ばず、保存先も作らない" test ! -e "${T_LOG}" -a ! -e "${TMP}/old.raw"
  done
else
  echo "SKIP: bash 3.2 の検査（/bin/bash が 3.x ではない）"
fi

run_case tt T_STATUS=done T_TAINT=1
check "識別子らしき文字列: 非 0・履歴を置かない" bash -c "[ \"\$(cat '${TMP}/tt.rc')\" != 0 ] && [ ! -e '${TMP}/tt.hist' ]"
check "識別子らしき文字列: 未加工は残す" bash -c "ls '${TMP}/tt.raw'/*/compare.md"

# 開始前に資源が残っていれば、create せず止まる
export T_LOG="${TMP}/pre.log" T_STATE="${TMP}/pre.state" T_LISTFAIL="${TMP}/pre.listfail"
: >"${TMP}/pre.state"
env BENCH_COMPARE_RAW_DIR="${TMP}/pre.raw" BENCH_COMPARE_HISTORY_DIR="${TMP}/pre.hist" bash "${WRAP}" >"${TMP}/pre.out" 2>&1
pre_rc=$?
check "開始前の残存: 非 0 で create しない" bash -c "[ ${pre_rc} -ne 0 ] && ! grep -q 'run.sh create' '${TMP}/pre.log'"

check "リポジトリ内の回収先は拒否" bash -c "BENCH_COMPARE_RAW_DIR='${ROOT}/benches/x' bash '${WRAP}' --dry-run >/dev/null 2>&1; [ \$? -eq 2 ]"
check "成功: 履歴の footprint はバイナリの絶対パスをリポジトリ相対へ置き換える" bash -c "grep -q '\"target/bench-compare/axum-ref\"' '${TMP}'/ok.hist/*/results/axum-footprint.json"
check "--publish-from: 回収済みの未加工から履歴だけを置く（gcloud を呼ばない）" bash -c "rm -f '${TMP}/pf.log'; T_LOG='${TMP}/pf.log' BENCH_COMPARE_HISTORY_DIR='${TMP}/pf.hist' bash '${WRAP}' --publish-from='${FIX}' >/dev/null 2>&1 && ls '${TMP}'/pf.hist/*/run-config.json >/dev/null && [ ! -e '${TMP}/pf.log' ]"
ln -s "${ROOT}/benches" "${TMP}/linkout"
check "シンボリックリンク経由でリポジトリ内を指す回収先は拒否" bash -c "BENCH_COMPARE_RAW_DIR='${TMP}/linkout' bash '${WRAP}' --dry-run >/dev/null 2>&1; [ \$? -eq 2 ]"
check "--publish-from: 保存先と run-config は回収物のメタデータ（日付・SHA）を使う" bash -c "[ -f '${TMP}'/pf.hist/20260101-0123456789ab/run-config.json ]"
check "リポジトリのルート自体の回収先は拒否" bash -c "BENCH_COMPARE_RAW_DIR='${ROOT}' bash '${WRAP}' --dry-run >/dev/null 2>&1; [ \$? -eq 2 ]"
check "拒否した回収先ディレクトリを残さない" bash -c "[ ! -e '${ROOT}/benches/x' ]"
# 匿名化の grep が実行エラー（終了コード 2）になったら、履歴を置かず失敗する（fail-closed）
mkdir -p "${TMP}/grepbin"
REAL_GREP="$(command -v grep)"
printf '#!/usr/bin/env bash\ncase " $* " in *" -rEq "*) exit 2 ;; esac\nexec %s "$@"\n' "${REAL_GREP}" >"${TMP}/grepbin/grep"
chmod +x "${TMP}/grepbin/grep"
check "検査 grep の実行エラー: 履歴を置かず非 0" bash -c "PATH='${TMP}/grepbin':\$PATH BENCH_COMPARE_HISTORY_DIR='${TMP}/ge.hist' bash '${WRAP}' --publish-from='${FIX}' >/dev/null 2>&1; rc=\$?; [ \$rc -ne 0 ] && [ ! -e '${TMP}/ge.hist' ]"
mkdir -p "${TMP}/mis" && cp -R "${FIX}/." "${TMP}/mis/" && echo '{"git_sha":"ffffffffffffffffffffffffffffffffffffffff","date_utc":"20260101"}' >"${TMP}/mis/run-config.json"
check "--publish-from: build-profile の commit と食い違う run-config は拒否" bash -c "BENCH_COMPARE_HISTORY_DIR='${TMP}/mis.hist' bash '${WRAP}' --publish-from='${TMP}/mis' >/dev/null 2>&1; [ \$? -ne 0 ] && [ ! -e '${TMP}/mis.hist' ]"
check "不正なプロジェクト ID は拒否" bash -c "BENCH_GCP_PROJECT='a.*' bash '${WRAP}' --dry-run >/dev/null 2>&1; [ \$? -eq 2 ]"
check "dry-run は gcloud を呼ばない" bash -c "T_LOG='${TMP}/dry.log' T_LISTFAIL=x bash '${WRAP}' --dry-run >/dev/null 2>&1; [ ! -e '${TMP}/dry.log' ]"

check "ssh・scp を直接呼んでいない" test ! -e "${TMP}/real-ssh"

echo "合計: PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

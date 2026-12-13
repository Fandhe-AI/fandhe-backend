#!/usr/bin/env bash
# S3 の本番を複数の VM 実行に分ける道具（#1196）のオフライン・セルフテスト。GCP には一切触れない。
# - 偽の gcloud が ssh を「VM ごとの偽 HOME で bash -c」、scp を「VM ごとのディレクトリ間コピー」に置き換える。
#   ssh は実物と同じく、標準出力のパイプが閉じるまで戻らない（背景ジョブが出力を握ると待たされる）
# - 偽の run-probe / bench-reject / 静穏ライブラリで、持ち越し -> 再開 -> 回収 -> 照合を 3 つの VM で通す
# - 対象: benches/infra/run.sh（detach / status / exec / put / get）、remote/detach*.sh、s3-carry.sh、s3-vm.sh、s3-handoff.sh、s3-measure.sh（--next-run）
# 実行: bash scripts/tests/run-bench-s3-handoff-tests.sh（手動実行専用。CI 非配線）
# bash -c '...' に検査式を単一引用で渡す箇所が多い（展開は子シェル側で行う）
# shellcheck disable=SC2016
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
S3DIR="${ROOT}/benches/spikes/zero-tax/s3"
RUN_SH="${ROOT}/benches/infra/run.sh"
CARRY="${S3DIR}/s3-carry.sh"
HANDOFF="${S3DIR}/s3-handoff.sh"
S3="${S3DIR}/s3-measure.sh"
TMP="$(mktemp -d)"
[ -n "${TMP}" ] && [ -d "${TMP}" ] || { echo "一時ディレクトリを作れない" >&2; exit 2; }
PASS=0 FAIL=0
cleanup() {
    local f
    for f in "${TMP}"/fake/*/detached/*/pid; do [ -s "${f}" ] && kill "$(cat "${f}")" 2>/dev/null; done
    rm -rf "${TMP}"
}
trap cleanup EXIT
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }

# --- 偽の gcloud ---
BIN="${TMP}/bin"; FAKE="${TMP}/fake"; LOG="${TMP}/gcloud.log"
mkdir -p "${BIN}" "${FAKE}"
: >"${LOG}"
cat >"${BIN}/gcloud" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"${STUB_LOG}"
args=("$@")
case "$*" in *"${STUB_FAIL_ON:-__none__}"*) exit 1 ;; esac
# 1 回だけ失敗する（認証切れ・切断の再現）。印のファイルがあれば 2 回目以降は通す
if [[ -n "${STUB_FAIL_ONCE:-}" && "$*" == *"${STUB_FAIL_ONCE}"* && ! -e "${STUB_FAIL_ONCE_MARK}" ]]; then : >"${STUB_FAIL_ONCE_MARK}"; exit 1; fi
sub=""
for ((i = 0; i < ${#args[@]}; i++)); do
  case "${args[$i]}" in ssh | scp | describe) sub="${args[$i]}"; idx=$i; break ;; esac
done
case "${sub}" in
  describe)
    if [[ "$*" == *creationTimestamp* ]]; then printf "%s\t%s\n" $(($(date +%s) - ${STUB_CREATED_AGO:-60})) "${STUB_MAX_RUN_SEC:-14400}"; else echo 10.0.0.2; fi ;;
  ssh)
    vm="${args[$((idx + 1))]}"; cmd=""
    for a in "${args[@]}"; do case "$a" in --command=*) cmd="${a#--command=}" ;; esac; done
    home="${FAKE_ROOT}/${vm}"; mkdir -p "${home}"
    # 実機の ~/fandhe-backend は実ディレクトリ（その親が HOME）。benches だけをリポジトリへの symlink にして同じ配置にする
    [[ -e "${home}/fandhe-backend/benches" ]] || { mkdir -p "${home}/fandhe-backend"; ln -s "${REPO_ROOT}/benches" "${home}/fandhe-backend/benches"; }
    # detach.sh は bash -lc で走る。ログインシェルが PATH を並べ替えても偽の oha・cargo が先頭に残るようにする
    printf 'export PATH="%s:$PATH"\n' "$(dirname "$0")" >"${home}/.bash_profile"
    [[ -s "${home}/boot_id" ]] || echo "boot-${vm}" >"${home}/boot_id"
    errf="$(mktemp)"
    # 実物の ssh と同じく、標準出力のパイプを握った背景ジョブがあれば閉じるまで戻らない
    (cd "${home}" && HOME="${home}" S3_BOOT_ID_FILE="${home}/boot_id" bash -c "${cmd}" 2>"${errf}") | { if [[ -n "${STUB_SED:-}" ]]; then sed -E "${STUB_SED}"; else cat; fi; }
    rc=${PIPESTATUS[0]}
    cat "${errf}" >&2; rm -f "${errf}"
    exit "${rc}" ;;
  scp)
    pos=()
    for ((i = idx + 1; i < ${#args[@]}; i++)); do case "${args[$i]}" in --*) ;; *) pos+=("${args[$i]}") ;; esac; done
    map() { if [[ "$1" == fandhe-bench-* && "$1" == *:* ]]; then printf '%s/%s/%s' "${FAKE_ROOT}" "${1%%:*}" "${1#*:}"; else printf '%s' "$1"; fi; }
    src="$(map "${pos[0]}")"; dst="$(map "${pos[1]}")"
    cp "${src}" "${dst}" || exit 1
    if [[ -n "${STUB_CORRUPT_GET:-}" && "${dst}" == *"${STUB_CORRUPT_GET}" ]]; then printf 'X' | dd of="${dst}" bs=1 seek=100 conv=notrunc 2>/dev/null; fi
    exit 0 ;;
esac
exit 0
STUB
chmod +x "${BIN}/gcloud"
# coreutils の timeout が無い mac でも動かす（detach.sh が使う。--kill-after は無視し、期限は alarm で代用）
if ! command -v timeout >/dev/null 2>&1; then
    printf '#!/usr/bin/env bash\nwhile [[ "$1" == --* ]]; do shift; done\nsecs="${1%%s}"; shift\nexec perl -e '"'"'alarm shift; exec @ARGV'"'"' "$secs" "$@"\n' >"${BIN}/timeout"
    chmod +x "${BIN}/timeout"
fi
# 偽の oha / cargo。oha の版は ${TMP}/oha-version に持つ（空・別の版なら「無い」と同じ）。cargo install --locked oha は版を入れ直す
printf '#!/usr/bin/env bash\n[[ "$1" == --version ]] && cat "%s/oha-version" 2>/dev/null\nexit 0\n' "${TMP}" >"${BIN}/oha"
printf '#!/usr/bin/env bash\necho "$*" >>"%s/cargo.log"\n[[ "$*" == "install --locked oha --version 1.15.0" ]] && echo "oha 1.15.0" >"%s/oha-version"\nexit 0\n' "${TMP}" "${TMP}" >"${BIN}/cargo"
chmod +x "${BIN}/oha" "${BIN}/cargo"
echo "oha 1.15.0" >"${TMP}/oha-version"
export STUB_LOG="${LOG}" FAKE_ROOT="${FAKE}" REPO_ROOT="${ROOT}" STUB_FAIL_ONCE_MARK="${TMP}/fail-once.mark"
export PATH="${BIN}:${PATH}"
export BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b
export BENCH_INFRA_OUT_BASE="${TMP}/infra-out"

vm_of() { printf '%s/fandhe-bench-%s-server' "${FAKE}" "$1"; }
reset_log() { : >"${LOG}"; }

# --- 計測側の偽物（s3-measure のテストと同じ構成）---
ARMS="base,base-aa,derived-flags,sync-direct,s3-time"
mkdir -p "${TMP}/arms/bin"
printf '#!/bin/sh\necho same\n' >"${TMP}/arms/bin/stub"
for a in ${ARMS//,/ }; do
    mkdir -p "${TMP}/arms/bin/${a}"
    cp "${TMP}/arms/bin/stub" "${TMP}/arms/bin/${a}/core-bench"
    cp "${TMP}/arms/bin/stub" "${TMP}/arms/bin/${a}/reject-server"
done
printf '#!/bin/sh\necho load\n' >"${TMP}/arms/bin/reject-load"
python3 -E - "${TMP}/arms" "${ARMS}" "$(sha "${TMP}/arms/bin/stub")" "$(sha "${TMP}/arms/bin/reject-load")" <<'PYEND'
import json, sys
d, arms, s, rl = sys.argv[1], sys.argv[2].split(","), sys.argv[3], sys.argv[4]
m = {"schema": "s3-arms/v1", "base": "0" * 39 + "1", "version": "0.6.1", "lock_sha256": "a" * 64, "reject_load_sha256": rl,
     "arm_order": arms, "arms": {a: {"patches": [], "core_bench_sha256": s, "reject_server_sha256": s, "ac18": {"status": "pass"},
                                     "config_dump": {"status": "matched", "limits": {"max_body_bytes": 1048576}}} for a in arms}}
json.dump(m, open(d + "/manifest.json", "w"))
PYEND
printf '#!/usr/bin/env bash\nmkdir -p "$1" && cp -R "%s/." "$1/"\n' "${TMP}/arms" >"${TMP}/build-fake.sh"
chmod +x "${TMP}/build-fake.sh"
cat >"${TMP}/probe-stub.sh" <<'PROBEEND'
#!/usr/bin/env bash
set -euo pipefail
echo x >>"${S3_TEST_CALLS}"
mkdir -p "${OUT_DIR}/raw"
echo "snapshot_loadavg1=0.10" >"${OUT_DIR}/raw/env-before.txt"
jq -n '{environment: {kernel: "6.8", arch: "x86_64", cpu_model: "stub", ncpu: 8, oha: "1.15.0", jq: "jq-1.7", rustc: "rustc 1.90"},
  points: [range(1;3) as $w | {workers: $w, conns: 256, valid: true, invalid_reason: "", worker_util: 0.97, oha_cores: 1.0,
    server_cpu_us_per_req: (10 * $w), rps: 1000, machine_cpu_us_per_req: 20, p99_ms: 2, rss_kib: {hwm: 50000, end: 49000},
    machine: {busy_pct: 40, softirq_pct: 5, window_jiffies: 1000, delta_jiffies: {steal: 0}}}]}' >"${OUT_DIR}/result.json"
PROBEEND
cat >"${TMP}/reject-stub.sh" <<'REJEND'
#!/usr/bin/env bash
set -euo pipefail
echo x >>"${S3_TEST_CALLS}"
mkdir -p "${OUT_DIR}"
P='"gate_401","gate_403","gate_429","not_found_404","payload_too_large_413","malformed_400"'
sat='{"status":"unsaturated","conditions":{"server_cpu":{"value":40,"threshold":95,"op":"ge","met":false},"rps_growth":{"value":1,"threshold":2,"op":"lt","met":true,"compared_with_connections":128},"loadgen_cpu":{"value":30,"threshold":70,"op":"lt","met":true},"errors":{"value":0,"threshold":0,"op":"eq","met":true,"non_2xx":0,"conn_errors":0}},"unsaturated_reasons":["server_cpu"]}'
sweep='[{"connections":256,"rps":1000,"server_cpu_pct":40,"loadgen_cpu_pct":30,"non_2xx":0,"conn_errors":0}]'
jq -n "{paths: ([${P}] | map({path: ., metric: \"M5\", rps: 1000, cpu_per_request_us: 3, ratio_vs_healthy_rps: 1.2, saturated: false, connections: 256}))}" >"${OUT_DIR}/summary.json"
jq -n --argjson sat "${sat}" --argjson sw "${sweep}" "{cases: ([${P}] | map({id: (\"m5-reject-bench-\" + gsub(\"_\"; \"-\")), metric: \"M5\", saturation: \$sat, sweep: \$sw}))}" >"${OUT_DIR}/result.json"
REJEND
cat >"${TMP}/excl.sh" <<'EXCLEND'
acquire_exclusive_lock() { return 0; }
release_exclusive_lock() { return 0; }
wait_for_quiescence() { return 0; }
LOAD1_MAX=1.0
EXCLEND
export S3_RUN_PROBE="${TMP}/probe-stub.sh" S3_BENCH_REJECT="${TMP}/reject-stub.sh" S3_EXCLUSIVE_LIB="${TMP}/excl.sh" S3_VM_BUILD_ARMS="${TMP}/build-fake.sh"
export S3_TEST_CALLS="${TMP}/calls" S3_BOOT_ITERS=200 LOAD1_MAX=1.0
: >"${S3_TEST_CALLS}"

rs() { bash "${RUN_SH}" "$@"; }
# <run-id> <秒>: ジョブ s3 が終了（exited）するまで待つ。終了なら 0、実行中のまま期限なら 1、異常なら 2
waitfor() {
    local i st
    for ((i = 0; i < $2; i++)); do
        st="$(rs status "$1" s3 2>/dev/null | sed -n 's/^state=//p')"
        case "${st}" in exited) return 0 ;; running) sleep 1 ;; *) return 2 ;; esac
    done
    return 1
}

# === 1. 切り離しの回帰: ssh を計測の終了まで握らない ===
reset_log
t0=$SECONDS
rs detach t1 sl -- sleep 6 >/dev/null 2>&1; rc=$?
el=$((SECONDS - t0))
check "detach: 6 秒のジョブでも ssh は即座に戻る（${el} 秒）" bash -c "[ ${rc} -eq 0 ] && [ ${el} -lt 4 ]"
rs status t1 sl >"${TMP}/st.out" 2>&1; rc=$?
check "status: 実行中は exit 3 と state=running" bash -c "[ ${rc} -eq 3 ] && grep -q '^state=running' '${TMP}/st.out'"
rs detach t1 sl -- true >/dev/null 2>&1; rc=$?
check "detach: 同じ名前のジョブが残っていれば拒否する" test "${rc}" -ne 0
sleep 7
rs status t1 sl >"${TMP}/st.out" 2>&1; rc=$?
check "status: 終了後は exit 0 と state=exited rc=0" bash -c "[ ${rc} -eq 0 ] && grep -q '^state=exited' '${TMP}/st.out' && grep -q '^rc=0' '${TMP}/st.out'"
rs detach t1 fl -- bash -c 'exit 7' >/dev/null 2>&1; sleep 2
rs status t1 fl >"${TMP}/st.out" 2>&1; rc=$?
check "status: rc 非 0 で終了したジョブは exit 1 と rc を表示" bash -c "[ ${rc} -eq 1 ] && grep -q '^rc=7' '${TMP}/st.out'"
rs status t1 nothing >"${TMP}/st.out" 2>&1; rc=$?
check "status: ジョブが無ければ state=none で exit 1" bash -c "[ ${rc} -eq 1 ] && grep -q '^state=none' '${TMP}/st.out'"
mkdir -p "$(vm_of t1)/detached/lost"; echo 99999 >"$(vm_of t1)/detached/lost/pid"
rs status t1 lost >"${TMP}/st.out" 2>&1; rc=$?
check "status: rc が無くプロセスも無ければ state=lost で exit 1" bash -c "[ ${rc} -eq 1 ] && grep -q '^state=lost' '${TMP}/st.out'"
check "起動文字列: && と nohup を 1 行に並べない" bash -c '! grep -E "&&.*nohup|nohup.*&&" "$0"' "${LOG}"
check "起動文字列: nohup の行は nohup で始まり、行末の & だけが背景化（直前は cd || exit 1）" bash -c '
  n="$(grep -n "^nohup bash benches/infra/remote/detach.sh sl " "$0" | head -1 | cut -d: -f1)"; [ -n "$n" ] || exit 1
  line="$(sed -n "${n}p" "$0")"; prev="$(sed -n "$((n - 1))p" "$0")"
  [[ "$line" == *"< /dev/null &" ]] && [[ "$prev" == "cd ~/fandhe-backend || exit 1" ]] && [ "$(grep -c "&\$" <<<"$line")" -eq 1 ]' "${LOG}"
# 対照: 同じ ssh スタブで `cd && nohup ... &` と書くと実際に待たされる（テストが回帰を検出できることの確認）
t0=$SECONDS
gcloud --project p --quiet compute ssh fandhe-bench-ctl-server --zone z --tunnel-through-iap \
    --command='cd ~ && nohup sleep 5 > /dev/null 2>&1 < /dev/null &' >/dev/null 2>&1
check "対照: cd && nohup ... & は ssh が計測の終了まで戻らない（スタブが実物と同じ挙動）" test $((SECONDS - t0)) -ge 4

# detach の期限: VM の残り寿命から回収の余裕を引く
reset_log
STUB_CREATED_AGO=13800 rs detach t1 late -- true >/dev/null 2>&1; rc=$?
check "detach: VM の残り寿命が足りなければ起動しない" test "${rc}" -ne 0
BENCH_RUN_TIMEOUT=10m BENCH_GCP_MAX_RUN_DURATION=4h rs detach t1 tmo -- sleep 1 >/dev/null 2>&1
check "detach: timeout は BENCH_RUN_TIMEOUT（600 秒）に従う" grep -q 'detach.sh tmo 600 --' "${LOG}"
rs --dry-run detach t1 dd -- echo hi >"${TMP}/dry.out" 2>&1
check "detach の dry-run は gcloud を呼ばず nohup 行を表示する" grep -q nohup "${TMP}/dry.out"

# === 2. 3 つの VM に分けた実行: 持ち越し -> 再開 -> 回収 -> 照合 ===
OUT="${TMP}/collected"
mkdir -p "${OUT}"
rs detach r1 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh first --rounds 3 --m5-rounds 3 --seed 7 --run-sessions 10 >/dev/null 2>&1
check "実行 1: 切り離して起動できる" test $? -eq 0
waitfor r1 60
check "実行 1: ジョブが終了する" test $? -eq 0
bash "${HANDOFF}" status r1 >"${TMP}/hs.out" 2>&1; rc=$?
check "handoff status: 終了 rc 0 と run-dir の件数" bash -c "[ ${rc} -eq 0 ] && grep -q '\"m13\":10' '${TMP}/hs.out'"
# 計測が timeout 等で止まると、記録（jsonl の行）の無い書きかけのセッションディレクトリが残る。持ち越しても次の VM が消して測り直す
PARTIAL_ARM="$(jq -r '.m13[] | select(.index == 11) | .arm' "$(vm_of r1)/s3-run/schedule.json")"
mkdir -p "$(vm_of r1)/s3-run/sessions/0011-${PARTIAL_ARM}/raw"; echo junk >"$(vm_of r1)/s3-run/sessions/0011-${PARTIAL_ARM}/raw/junk"
rs detach r1 busy -- sleep 5 >/dev/null 2>&1
bash "${HANDOFF}" collect r1 --out-dir "${TMP}/c-busy" busy >/dev/null 2>&1; rc=$?
check "collect: 実行中のジョブは回収しない" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/c-busy/s3-run-1.tar' ]"
bash "${HANDOFF}" collect r1 --out-dir "${OUT}" >"${TMP}/col1.out" 2>&1; rc=$?
check "実行 1: collect が成功する" test "${rc}" -eq 0
check "実行 1: tar・記録・要約が回収される" bash -c "[ -s '${OUT}/s3-run-1.tar' ] && [ -s '${OUT}/s3-run-1.manifest' ] && [ -s '${OUT}/s3-run-1.summary.json' ]"
check "実行 1: 要約の件数（M1/M3 10 件、M5 0 件）" jq -e '.run == 1 and .m13 == 10 and .m5 == 0' "${OUT}/s3-run-1.summary.json"
bash "${HANDOFF}" collect r1 --out-dir "${OUT}" >/dev/null 2>&1; rc=$?
check "collect: 既に回収済みの出力先には上書きしない" test "${rc}" -ne 0

# 実行 2: 別の VM（r2）へ持ち越す
mkdir -p "$(vm_of r2)"
bash "${HANDOFF}" push r2 --tar "${OUT}/s3-run-1.tar" --manifest "${OUT}/s3-run-1.manifest" --summary "${OUT}/s3-run-1.summary.json" >/dev/null 2>&1
check "実行 2: push（手元と VM の両方で照合）が成功する" test $? -eq 0
check "実行 2: VM の ~/s3-carry に tar と記録がある" bash -c "[ -s '$(vm_of r2)/s3-carry/s3-run-1.tar' ] && [ -s '$(vm_of r2)/s3-carry/s3-run-1.manifest' ]"
want1="$(jq -r .tar_sha256 "${OUT}/s3-run-1.summary.json")"
rs detach r2 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh next --tar ../s3-carry/s3-run-1.tar --manifest ../s3-carry/s3-run-1.manifest --expect-tar-sha256 "${want1}" --run-sessions 10 >/dev/null 2>&1
waitfor r2 60
check "実行 2: 再開が成功する" test $? -eq 0
bash "${HANDOFF}" collect r2 --out-dir "${OUT}" >/dev/null 2>&1
check "実行 2: collect が成功する" test $? -eq 0
check "実行 2: 要約の件数（累計 M1/M3 15 件・M5 5 件）" jq -e '.run == 2 and .m13 == 15 and .m5 == 5' "${OUT}/s3-run-2.summary.json"

# 実行 3
mkdir -p "$(vm_of r3)"
bash "${HANDOFF}" push r3 --tar "${OUT}/s3-run-2.tar" --manifest "${OUT}/s3-run-2.manifest" --summary "${OUT}/s3-run-2.summary.json" >/dev/null 2>&1
want2="$(jq -r .tar_sha256 "${OUT}/s3-run-2.summary.json")"
rs detach r3 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh next --tar ../s3-carry/s3-run-2.tar --manifest ../s3-carry/s3-run-2.manifest --expect-tar-sha256 "${want2}" --run-sessions 10 >/dev/null 2>&1
waitfor r3 60
bash "${HANDOFF}" collect r3 --out-dir "${OUT}" >/dev/null 2>&1
check "実行 3: collect が成功し、累計が全セッション（M1/M3 15・M5 15）になる" jq -e '.run == 3 and .m13 == 15 and .m5 == 15' "${OUT}/s3-run-3.summary.json"

# 回収物から run-dir を復元して analyze する（最終の照合）
bash "${CARRY}" unpack --tar "${OUT}/s3-run-3.tar" --manifest "${OUT}/s3-run-3.manifest" --expect-tar-sha256 "$(jq -r .tar_sha256 "${OUT}/s3-run-3.summary.json")" --run-dir "${TMP}/final" >/dev/null 2>&1
check "最終: 回収物から run-dir を復元できる" test $? -eq 0
bash "${S3}" analyze --run-dir "${TMP}/final" --out "${TMP}/final.json" --v1-dir "${TMP}/final-v1" >/dev/null 2>&1
check "最終: analyze が通り、実行ごとの件数が 10・0 / 5・5 / 0・10 になる" jq -e '.runs == [{run:1,m13_sessions:10,m5_sessions:0},{run:2,m13_sessions:5,m5_sessions:5},{run:3,m13_sessions:0,m5_sessions:10}]' "${TMP}/final.json"
check "書きかけのセッションディレクトリは持ち越し先で消され、測り直される（junk が残らず、記録は 1 行）" bash -c "[ ! -e '${TMP}/final/sessions/0011-${PARTIAL_ARM}/raw/junk' ] && [ -s '${TMP}/final/sessions/0011-${PARTIAL_ARM}/result.json' ] && [ \"\$(jq -c 'select(.session == 11)' '${TMP}/final/sessions.jsonl' | grep -c .)\" -eq 1 ]"
check "最終: 計測の種類によらず、全実行（M5 だけの実行 3 を含む）に環境が採取され、最新の実行の値が environment に入る" jq -e '(.runs | all(.environment.kernel != null and .environment.ncpu != null and .environment.rustc != null or .environment.kernel != null)) and .environment.kernel == .runs[-1].environment.kernel' "${TMP}/final/meta.json"
check "最終: 3 つの VM の boot が互いに異なる" jq -e '[.runs[].boot] | unique | length == 3' "${TMP}/final/meta.json"
check "成果物に run-id・VM 名・boot_id の生値が無い" bash -c '! grep -rIE "fandhe-bench-r[0-9]|boot-fandhe" "$0" "$1" "$2"' "${TMP}/final" "${TMP}/final.json" "${TMP}/final-v1"
check "全 30 セッションが重複なく 1 回ずつ測られた（偽の計測の呼び出し回数）" test "$(grep -c . "${S3_TEST_CALLS}")" -eq 30

# 同じ VM での続き（BLOCKED の後など）: 実行番号は進まず、--run-sessions の残りだけを測る
rs detach r5 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh first --rounds 3 --m5-rounds 3 --seed 7 --run-sessions 5 >/dev/null 2>&1
waitfor r5 60
rs detach r5 s3b -- bash benches/spikes/zero-tax/s3/s3-vm.sh again --run-sessions 10 >/dev/null 2>&1
sleep 1
for _ in $(seq 1 60); do st="$(rs status r5 s3b 2>/dev/null | sed -n 's/^state=//p')"; [ "${st}" = exited ] && break; sleep 1; done
check "again: 同じ VM の続きは実行番号 1 のまま 10 件になる" bash -c "jq -e '.runs | length == 1' '$(vm_of r5)/s3-run/meta.json' >/dev/null && [ \"\$(grep -c . '$(vm_of r5)/s3-run/sessions.jsonl')\" -eq 10 ] && jq -es 'all(.[]; .run == 1)' '$(vm_of r5)/s3-run/sessions.jsonl' >/dev/null"
rs detach r5 s3c -- bash benches/spikes/zero-tax/s3/s3-vm.sh again --run-sessions 10 >/dev/null 2>&1; sleep 4
check "again: --run-sessions を満たしていれば何も測らず、件数は 10 のまま" test "$(grep -c . "$(vm_of r5)/s3-run/sessions.jsonl")" -eq 10
# 別の VM（r6）では、持ち越さずに again しても run-dir が無いので拒否される
rs detach r6 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh again --run-sessions 10 >/dev/null 2>&1; sleep 3
rs status r6 s3 >"${TMP}/st.out" 2>&1; rc=$?
check "again: run-dir の無い VM では rc 非 0（持ち越しなしに再開しない）" bash -c "[ ${rc} -eq 1 ] && ! grep -q '^rc=0' '${TMP}/st.out'"

# === 3. 持ち越しの fail-closed ===
reset_log
cp "${OUT}/s3-run-1.tar" "${TMP}/bad.tar"; printf 'X' | dd of="${TMP}/bad.tar" bs=1 seek=2000 conv=notrunc 2>/dev/null
bash "${CARRY}" verify --tar "${TMP}/bad.tar" --manifest "${OUT}/s3-run-1.manifest" >/dev/null 2>&1
check "verify: tar の 1 バイト破損を拒否する" test $? -ne 0
bash "${HANDOFF}" push r2 --tar "${TMP}/bad.tar" --manifest "${OUT}/s3-run-1.manifest" --summary "${OUT}/s3-run-1.summary.json" >/dev/null 2>&1; rc=$?
check "push: 手元の照合に失敗したら VM へ送らない" bash -c "[ ${rc} -ne 0 ] && ! grep -q 'scp' '${LOG}'"

# bin が欠落した tar（記録は整合させて作り直す）
python3 -E - "${OUT}/s3-run-1.tar" "${TMP}/nobin.tar" <<'PYEND'
import sys, tarfile
src, dst = sys.argv[1:3]
with tarfile.open(src) as s, tarfile.open(dst, "w") as d:
    for m in s.getmembers():
        if m.name == "bin/derived-flags/core-bench":
            continue
        d.addfile(m, s.extractfile(m))
PYEND
mk_manifest() { # <tar> <out>: tar の中身から記録を作り直す（改変した tar に整合した記録を付ける）
    python3 -E - "$1" "$2" <<'PYEND'
import hashlib, sys, tarfile
t, out = sys.argv[1:3]
rows = []
with tarfile.open(t) as f:
    for m in f.getmembers():
        if m.isfile():
            rows.append((hashlib.sha256(f.extractfile(m).read()).hexdigest(), m.name))
rows.sort(key=lambda r: r[1])
h = hashlib.sha256(open(t, "rb").read()).hexdigest()
with open(out, "w") as o:
    o.write("s3-carry/v1\nrun=1\nfiles=%d\nm13=10\nm5=0\ntar_sha256=%s\n---\n" % (len(rows), h))
    for sh, n in rows:
        o.write("%s  %s\n" % (sh, n))
PYEND
}
mk_manifest "${TMP}/nobin.tar" "${TMP}/nobin.manifest"
bash "${CARRY}" unpack --tar "${TMP}/nobin.tar" --manifest "${TMP}/nobin.manifest" --run-dir "${TMP}/u-nobin" >/dev/null 2>&1; rc=$?
check "unpack: bin が欠落した tar は（記録が整合していても）拒否し、run-dir を空に戻す" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/u-nobin' 2>/dev/null)\" ]"

# bin と run-dir の manifest.json を揃えて差し替える
rm -rf "${TMP}/tamper"; mkdir -p "${TMP}/tamper"; tar -xf "${OUT}/s3-run-1.tar" -C "${TMP}/tamper"
echo "evil" >>"${TMP}/tamper/bin/derived-flags/core-bench"
newsha="$(sha "${TMP}/tamper/bin/derived-flags/core-bench")"
jq --arg s "${newsha}" '.arms["derived-flags"].core_bench_sha256 = $s' "${TMP}/tamper/manifest.json" >"${TMP}/tamper/m.tmp" && mv "${TMP}/tamper/m.tmp" "${TMP}/tamper/manifest.json"
(cd "${TMP}/tamper" && find . -type f | sed 's|^\./||' | LC_ALL=C sort >"${TMP}/tamper.files" && COPYFILE_DISABLE=1 tar -cf "${TMP}/tamper.tar" -T "${TMP}/tamper.files")
mk_manifest "${TMP}/tamper.tar" "${TMP}/tamper.manifest"
mkdir -p "${TMP}/bootx"; echo boot-other >"${TMP}/bootx/id"
S3_BOOT_ID_FILE="${TMP}/bootx/id" bash "${S3}" resume --run-dir "${TMP}/tamper" --next-run >/dev/null 2>&1
check "（参考）bin と manifest.json を揃えた差し替えは、run-dir 内だけを基準にする resume では検知できない" test $? -eq 0
bash "${CARRY}" unpack --tar "${TMP}/tamper.tar" --manifest "${TMP}/tamper.manifest" --run-dir "${TMP}/u-tamper0" >/dev/null 2>&1
check "（参考）別経路の sha256 を使わない unpack も、整合した差し替えは通る" test $? -eq 0
bash "${CARRY}" unpack --tar "${TMP}/tamper.tar" --manifest "${TMP}/tamper.manifest" --expect-tar-sha256 "${want1}" --run-dir "${TMP}/u-tamper" >/dev/null 2>&1; rc=$?
check "unpack: 別経路の tar_sha256 と一致しなければ（整合した差し替えでも）拒否する" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/u-tamper/bin' ]"

# 記録に無い余分なファイル・symlink・.. のパスを含む tar
python3 -E - "${OUT}/s3-run-1.tar" "${TMP}/extra.tar" "${TMP}/link.tar" "${TMP}/dotdot.tar" <<'PYEND'
import io, sys, tarfile
src, extra, link, dotdot = sys.argv[1:5]
def mk(dst, add):
    with tarfile.open(src) as s, tarfile.open(dst, "w") as d:
        for m in s.getmembers():
            d.addfile(m, s.extractfile(m))
        add(d)
def a_extra(d):
    i = tarfile.TarInfo("extra.txt"); i.size = 1; d.addfile(i, io.BytesIO(b"x"))
def a_link(d):
    i = tarfile.TarInfo("evil"); i.type = tarfile.SYMTYPE; i.linkname = "/etc/passwd"; d.addfile(i)
def a_dd(d):
    i = tarfile.TarInfo("../escape.txt"); i.size = 1; d.addfile(i, io.BytesIO(b"x"))
mk(extra, a_extra); mk(link, a_link); mk(dotdot, a_dd)
PYEND
for k in extra link dotdot; do
    # 記録は元のまま、tar_sha256 だけを改変後の tar に合わせる（一覧・種別の検査だけを試す）
    sed "s/^tar_sha256=.*/tar_sha256=$(sha "${TMP}/${k}.tar")/" "${OUT}/s3-run-1.manifest" >"${TMP}/${k}.manifest"
    bash "${CARRY}" verify --tar "${TMP}/${k}.tar" --manifest "${TMP}/${k}.manifest" >/dev/null 2>&1
    check "verify: ${k} を含む tar を展開前に拒否する（一覧・種別の検査）" test $? -ne 0
    bash "${CARRY}" unpack --tar "${TMP}/${k}.tar" --manifest "${TMP}/${k}.manifest" --run-dir "${TMP}/u-${k}" >/dev/null 2>&1; rc=$?
    check "unpack: ${k} を含む tar を拒否する（展開しない）" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/escape.txt' ] && [ ! -e '${TMP}/u-${k}/extra.txt' ] && [ ! -e '${TMP}/u-${k}/evil' ]"
done
# 記録に載っている名前でも、通常ファイルでない（symlink に差し替え）・パスが不正（..）なら verify で拒否する
python3 -E - "${OUT}/s3-run-1.tar" "${TMP}/swap.tar" "${TMP}/ddin.tar" <<'PYEND'
import io, sys, tarfile
src, swap, ddin = sys.argv[1:4]
with tarfile.open(src) as s, tarfile.open(swap, "w") as d:
    for m in s.getmembers():
        if m.name == "last.log":
            i = tarfile.TarInfo("last.log"); i.type = tarfile.SYMTYPE; i.linkname = "/etc/passwd"; d.addfile(i)
        else:
            d.addfile(m, s.extractfile(m))
with tarfile.open(src) as s, tarfile.open(ddin, "w") as d:
    for m in s.getmembers():
        d.addfile(m, s.extractfile(m))
    i = tarfile.TarInfo("../in-manifest.txt"); i.size = 1; d.addfile(i, io.BytesIO(b"x"))
PYEND
sed "s/^tar_sha256=.*/tar_sha256=$(sha "${TMP}/swap.tar")/" "${OUT}/s3-run-1.manifest" >"${TMP}/swap.manifest"
bash "${CARRY}" verify --tar "${TMP}/swap.tar" --manifest "${TMP}/swap.manifest" >/dev/null 2>&1
check "verify: 記録にある名前の symlink 差し替え（種別）を拒否する" test $? -ne 0
mk_manifest "${TMP}/ddin.tar" "${TMP}/ddin.manifest"
bash "${CARRY}" verify --tar "${TMP}/ddin.tar" --manifest "${TMP}/ddin.manifest" >/dev/null 2>&1
check "verify: 記録にある名前でも .. を含むパスを拒否する" test $? -ne 0
# 記録との不一致: 行の欠落・sha の違い
sed '$d' "${OUT}/s3-run-1.manifest" >"${TMP}/short.manifest"
bash "${CARRY}" verify --tar "${OUT}/s3-run-1.tar" --manifest "${TMP}/short.manifest" >/dev/null 2>&1
check "verify: 記録の行が欠けている（件数・一覧の不一致）を拒否する" test $? -ne 0
python3 -E - "${OUT}/s3-run-1.manifest" "${TMP}/wrong.manifest" <<'PYEND'
import sys
L = open(sys.argv[1]).read().split("\n")
i = L.index("---") + 1
L[i] = "0" * 64 + L[i][64:]
open(sys.argv[2], "w").write("\n".join(L))
PYEND
bash "${CARRY}" unpack --tar "${OUT}/s3-run-1.tar" --manifest "${TMP}/wrong.manifest" --run-dir "${TMP}/u-wrong" >/dev/null 2>&1; rc=$?
check "unpack: ファイルの sha256 が記録と違えば拒否し、run-dir を空に戻す" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/u-wrong' 2>/dev/null)\" ]"
mkdir -p "${TMP}/u-full"; echo keep >"${TMP}/u-full/keep"
bash "${CARRY}" unpack --tar "${OUT}/s3-run-1.tar" --manifest "${OUT}/s3-run-1.manifest" --run-dir "${TMP}/u-full" >/dev/null 2>&1; rc=$?
check "unpack: 空でない run-dir には展開しない（既存を消さない）" bash -c "[ ${rc} -ne 0 ] && [ -f '${TMP}/u-full/keep' ]"
# pack: 欠けた run-dir は梱包しない
rm -rf "${TMP}/pk" "${TMP}/pk-out"; cp -R "${TMP}/final" "${TMP}/pk"; rm "${TMP}/pk/bin/base/core-bench"
bash "${CARRY}" pack --run-dir "${TMP}/pk" --out-dir "${TMP}/pk-out" >/dev/null 2>&1; rc=$?
check "pack: bin が欠けた run-dir は梱包しない" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/pk-out' 2>/dev/null)\" ]"
rm -rf "${TMP}/pk"; cp -R "${TMP}/final" "${TMP}/pk"; rm "${TMP}/pk/m5.jsonl"
bash "${CARRY}" pack --run-dir "${TMP}/pk" --out-dir "${TMP}/pk-out" >/dev/null 2>&1
check "pack: m5.jsonl が欠けた run-dir は梱包しない" test $? -ne 0
# VM 上のジョブ: 照合に失敗した持ち越しは計測を始めない
mkdir -p "$(vm_of r4)/s3-carry"; cp "${TMP}/bad.tar" "$(vm_of r4)/s3-carry/s3-run-1.tar"; cp "${OUT}/s3-run-1.manifest" "$(vm_of r4)/s3-carry/"
n_before="$(grep -c . "${S3_TEST_CALLS}")"
rs detach r4 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh next --tar ../s3-carry/s3-run-1.tar --manifest ../s3-carry/s3-run-1.manifest --expect-tar-sha256 "${want1}" >/dev/null 2>&1
sleep 3
rs status r4 s3 >"${TMP}/st.out" 2>&1; rc=$?
check "s3-vm next: 破損した持ち越しでは rc 非 0 で終わり、計測を 1 件も始めない" bash -c "[ ${rc} -eq 1 ] && ! grep -q '^rc=0' '${TMP}/st.out' && [ \"\$(grep -c . '${S3_TEST_CALLS}')\" -eq ${n_before} ]"

# oha: bootstrap は入れないので、新しい VM の next も first と同じく版を確認し、無ければ止まる／--install-oha で導入する
mkdir -p "$(vm_of r7)/s3-carry"; cp "${OUT}/s3-run-1.tar" "${OUT}/s3-run-1.manifest" "$(vm_of r7)/s3-carry/"
NEXT=(bash benches/spikes/zero-tax/s3/s3-vm.sh next --tar ../s3-carry/s3-run-1.tar --manifest ../s3-carry/s3-run-1.manifest --expect-tar-sha256 "${want1}" --run-sessions 5)
: >"${TMP}/cargo.log"; echo "oha 1.14.0" >"${TMP}/oha-version"; n_before="$(grep -c . "${S3_TEST_CALLS}")"
rs detach r7 s3 -- "${NEXT[@]}" >/dev/null 2>&1; sleep 3
rs status r7 s3 >"${TMP}/st.out" 2>&1; rc=$?
check "next: oha が無い・版が違う VM では --install-oha なしで止まり、計測も展開もしない" bash -c "[ ${rc} -eq 1 ] && grep -q 'oha 1.15.0' '${TMP}/st.out' && [ ! -s '${TMP}/cargo.log' ] && [ ! -e '$(vm_of r7)/s3-run' ] && [ \"\$(grep -c . '${S3_TEST_CALLS}')\" -eq ${n_before} ]"
rs detach r7 s3i -- "${NEXT[@]}" --install-oha >/dev/null 2>&1
for _ in $(seq 1 60); do st="$(rs status r7 s3i 2>/dev/null | sed -n 's/^state=//p')"; [ "${st}" = exited ] && break; sleep 1; done
check "next --install-oha: 版が違えば cargo で 1.15.0 を導入してから再開する" bash -c "grep -q 'install --locked oha --version 1.15.0' '${TMP}/cargo.log' && [ \"\$(cat '${TMP}/oha-version')\" = 'oha 1.15.0' ] && [ \"\$(grep -c . '$(vm_of r7)/s3-run/sessions.jsonl')\" -eq 15 ]"
echo "oha 1.15.0" >"${TMP}/oha-version"
echo "oha 1.14.0" >"${TMP}/oha-version"; rm -rf "$(vm_of r8)"
rs detach r8 s3 -- bash benches/spikes/zero-tax/s3/s3-vm.sh first --rounds 3 --m5-rounds 3 --seed 7 --run-sessions 1 >/dev/null 2>&1; sleep 3
rs status r8 s3 >"${TMP}/st.out" 2>&1; rc=$?
check "first: oha の版が違えば --install-oha なしで止まる（既存の挙動）" bash -c "[ ${rc} -eq 1 ] && [ ! -e '$(vm_of r8)/s3-run' ]"
echo "oha 1.15.0" >"${TMP}/oha-version"

# 回収先（--out-dir）の検査: symlink・既存ファイルの上書きを拒否する。要約の run は正の整数だけ
mkdir -p "${TMP}/real-out"; ln -s "${TMP}/real-out" "${TMP}/link-out"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/link-out" >/dev/null 2>&1; rc=$?
check "collect: --out-dir が symlink なら拒否し、リンク先に書かない" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/real-out')\" ]"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/link-out/sub" >/dev/null 2>&1; rc=$?
check "collect: --out-dir の親が symlink でも拒否する" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/real-out')\" ]"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/a/../b" >/dev/null 2>&1
check "collect: --out-dir の .. を拒否する" test $? -ne 0
mkdir -p "${TMP}/c-sum"; echo precious >"${TMP}/c-sum/s3-run-3.summary.json"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c-sum" >/dev/null 2>&1; rc=$?
check "collect: 既存の summary.json は上書きしない（tar を先に回収もしない）" bash -c "[ ${rc} -ne 0 ] && [ \"\$(cat '${TMP}/c-sum/s3-run-3.summary.json')\" = precious ] && [ ! -e '${TMP}/c-sum/s3-run-3.tar' ]"
mkdir -p "${TMP}/c-dang"; ln -s "${TMP}/dangling-target" "${TMP}/c-dang/s3-run-3.tar"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c-dang" >/dev/null 2>&1; rc=$?
check "collect: 出力名の symlink（リンク切れ）を拒否し、リンク先を作らない" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/dangling-target' ]"
for bad in '"run":0' '"run":-1' '"run":1.5' '"run":"..\/x"'; do
    rm -rf "${TMP}/c-run"
    STUB_SED="s/\"run\":[0-9]+/${bad}/" bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c-run" >/dev/null 2>&1; rc=$?
    check "collect: VM の要約の run が正の整数でなければ拒否する（${bad}）" bash -c "[ ${rc} -ne 0 ] && [ -z \"\$(ls -A '${TMP}/c-run' 2>/dev/null)\" ]"
done

# 回収の失敗（回収できなかったときは非 0）
bash "${HANDOFF}" collect r4 --out-dir "${TMP}/c4" >/dev/null 2>&1
check "collect: 計測が rc 非 0 で終わり run-dir が無い VM（梱包できない）は非 0" test $? -ne 0
rm -rf "${TMP}/c5"
STUB_FAIL_ONCE="scp fandhe-bench-r3-server:s3-out/s3-run-3.tar" bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c5" >/dev/null 2>&1; rc=$?
check "collect: tar の scp が失敗したら非 0 で、最終名のファイルを残さない" bash -c "[ ${rc} -ne 0 ] && ! ls '${TMP}/c5' | grep -q 's3-run-3'"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c5" >/dev/null 2>&1
check "collect: 手作業なしで同じコマンドを再実行すれば成功する（VM 側の梱包は作り直さず再利用）" bash -c "[ -s '${TMP}/c5/s3-run-3.tar' ] && [ -s '${TMP}/c5/s3-run-3.summary.json' ] && [ -z \"\$(ls '${TMP}/c5' | grep partial)\" ]"
rm -f "${STUB_FAIL_ONCE_MARK}"; rm -rf "${TMP}/c5b"
STUB_FAIL_ONCE="scp fandhe-bench-r3-server:s3-out/s3-run-3.manifest" bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c5b" >/dev/null 2>&1; rc=$?
check "collect: tar だけ届いて記録の回収が失敗しても非 0 で、最終名を残さない" bash -c "[ ${rc} -ne 0 ] && ! ls '${TMP}/c5b' | grep -q 's3-run-3'"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c5b" >/dev/null 2>&1
check "collect: 再実行で成功する" test $? -eq 0
STUB_CORRUPT_GET=".tar.partial" bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c6" >/dev/null 2>&1; rc=$?
check "collect: 回収した tar が壊れていたら（sha256 不一致）非 0 で、最終名を残さない" bash -c "[ ${rc} -ne 0 ] && ! ls '${TMP}/c6' | grep -q 's3-run-3'"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c6" >/dev/null 2>&1
check "collect: 壊れた回収の後の再実行で成功する" test $? -eq 0
# 古い梱包（run-dir が梱包後に変わった）は上書きも再利用もしない
echo late >>"$(vm_of r3)/s3-run/last.log"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c9" >/dev/null 2>&1; rc=$?
check "collect: VM 側の既存の梱包が現在の run-dir と一致しなければ非 0（古い梱包を回収しない）" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/c9/s3-run-3.tar' ]"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c7" nojob >/dev/null 2>&1; rc=$?
check "collect: ジョブが無い（state=none）なら回収しない" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/c7/s3-run-3.tar' ]"
rm -f "${FAKE}/fandhe-bench-r3-server/detached/s3/rc"
bash "${HANDOFF}" collect r3 --out-dir "${TMP}/c8" >/dev/null 2>&1; rc=$?
check "collect: 異常終了（rc が無くプロセスも無い）は回収しない" bash -c "[ ${rc} -ne 0 ] && [ ! -e '${TMP}/c8/s3-run-3.tar' ]"

# === 4. 入力検証 ===
rs put r1 "${OUT}/s3-run-1.tar" ../etc/x >/dev/null 2>&1
check "put: VM 上のパスの .. を拒否する" test $? -ne 0
rs get r1 s3-out/s3-run-1.tar "${OUT}/s3-run-1.tar" >/dev/null 2>&1
check "get: 既存の手元ファイルを上書きしない" test $? -ne 0
rs detach r1 'bad;name' -- true >/dev/null 2>&1
check "detach: 不正なジョブ名を拒否する" test $? -ne 0

# === 5. 静的検査 ===
if command -v shellcheck >/dev/null 2>&1; then
    shellcheck -x "${RUN_SH}" "${ROOT}/benches/infra/remote/detach.sh" "${ROOT}/benches/infra/remote/detach-status.sh" \
        "${CARRY}" "${S3DIR}/s3-vm.sh" "${HANDOFF}" "${BASH_SOURCE[0]}" >"${TMP}/sc.out" 2>&1; rc=$?
    check "shellcheck 警告 0（run.sh・remote・s3-carry・s3-vm・s3-handoff・本テスト）" bash -c "[ ${rc} -eq 0 ] || { cat '${TMP}/sc.out' >&2; false; }"
else
    echo "SKIP: shellcheck 未導入"
fi
echo "== PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

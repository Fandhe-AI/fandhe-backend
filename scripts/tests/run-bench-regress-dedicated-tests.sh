#!/usr/bin/env bash
# benches/regress-dedicated.sh・aa-mde.sh build-arms-commits のオフライン・セルフテスト（イシュー #1130）。
# gcloud・run.sh・cargo は偽物に差し替え、本物の GCP には一切触れない。
# 実行: bash scripts/tests/run-bench-regress-dedicated-tests.sh
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RD="${ROOT}/benches/regress-dedicated.sh"
AA="${ROOT}/benches/aa-mde.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }

HEAD_SHA="$(git -C "${ROOT}" rev-parse HEAD)"
BASE_SHA="$(git -C "${ROOT}" rev-parse HEAD~1 2>/dev/null || echo "${HEAD_SHA}")"
[ "${BASE_SHA}" != "${HEAD_SHA}" ] || BASE_SHA="$(printf 'a%.0s' $(seq 40))"

cat >"${TMP}/gcloud" <<'STUB'
#!/usr/bin/env bash
echo "gcloud $*" >>"${T_LOG}"
case "$*" in *"auth list"*) echo "someone-test"; exit 0 ;; esac
exit 0
STUB
cat >"${TMP}/alarm.sh" <<'STUB'
#!/usr/bin/env bash
echo "alarm $*" >>"${T_LOG}"
exit 0
STUB
cat >"${TMP}/run.sh" <<'STUB'
#!/usr/bin/env bash
echo "run.sh $*" >>"${T_LOG}"
d="${BENCH_INFRA_OUT_BASE}/${BENCH_RUN_ID}"
mkdir -p "${d}"
[[ -z "${T_SERVER_LOG:-}" ]] || echo "${T_SERVER_LOG}" >"${d}/server.log"
[[ -z "${T_ENV:-}" ]] || echo "${T_ENV}" >"${d}/env-manifest-server.json"
: >"${d}/client.out"
exit "${T_RUN_RC:-1}"
STUB
cat >"${TMP}/cp.py" <<'STUB'
#!/usr/bin/env python3
# 偽の変化点検知器。引数と allowed の件数をログへ書き、T_CP_RC で終了する（1 なら最小の出力を書く）
import os, sys
a = sys.argv[1:]
allowed = open(a[a.index("--allowed-commits") + 1]).read().split()
with open(os.environ["T_LOG"], "a") as f:
    f.write("cp-detect allowed=%d\n" % len(allowed))
rc = int(os.environ.get("T_CP_RC", "0"))
if rc == 1:
    open(a[a.index("--out") + 1], "w").write("{}")
sys.exit(rc)
STUB
chmod +x "${TMP}/gcloud" "${TMP}/alarm.sh" "${TMP}/run.sh" "${TMP}/cp.py"

export REGRESS_GCLOUD="${TMP}/gcloud" REGRESS_RUN_SH="${TMP}/run.sh" REGRESS_ALARM_SH="${TMP}/alarm.sh"
export REGRESS_CHANGEPOINT_PY="${TMP}/cp.py" REGRESS_MAIN_REF=HEAD
# 本物の警報スクリプトを呼ぶ箇所が実行者のホームの状態ファイルを読まないよう、TMP の中へ向ける
export BENCH_ALARM_STATE="${TMP}/alarm-state/issues.json"
export BENCH_GCP_PROJECT=testproj-12345 BENCH_GCP_ZONE=asia-northeast1-b REGRESS_TEST_SKIP_PUSH_CHECK=1 BENCH_GIT_REF="${HEAD_SHA}"

# 名前ごとに新しい履歴・回収先を使う（名前は重複させない）
case_run() { # <name> [env...]（引数は CASE_ARGS）
    local name="$1"
    shift
    export T_LOG="${TMP}/${name}.log"
    : >"${T_LOG}"
    # shellcheck disable=SC2086
    env "$@" REGRESS_HISTORY_DIR="${TMP}/${name}.hist" REGRESS_RAW_DIR="${TMP}/${name}.raw" "${CASE_BASH:-bash}" "${RD}" ${CASE_ARGS} >"${TMP}/${name}.out" 2>"${TMP}/${name}.err"
    echo $? >"${TMP}/${name}.rc"
}
reason_is() { [ "$(jq -r .reason "${TMP}/$1".hist/*/verdict.json)" = "$2" ]; }
rc_is() { [ "$(cat "${TMP}/$1.rc")" = "$2" ]; }

CASE_ARGS="run --dry-run --base-sha ${BASE_SHA}" case_run dry
check "dry-run は rc=0 で gcloud・run.sh を呼ばない" bash -c "[ \"\$(cat '${TMP}/dry.rc')\" = 0 ] && ! grep -Eq 'gcloud|run.sh' '${TMP}/dry.log'"

# bash 3.2（macOS 標準）: 何も測らないので、BLOCKED の履歴も残さずに止まる
if [[ -x /bin/bash && "$(/bin/bash -c 'echo "${BASH_VERSINFO[0]}"')" == 3 ]]; then
    for i in 1 2; do
        CASE_ARGS="run --base-sha ${BASE_SHA}"
        [ "$i" = 1 ] || CASE_ARGS="run" # 基準なしの BLOCKED より先に止まる
        CASE_BASH=/bin/bash case_run "old${i}"
        check "bash 3.2（${i}）: exit 2 で版を示す" bash -c "[ \"\$(cat '${TMP}/old${i}.rc')\" = 2 ] && grep -q 'bash 4.4 以上が必要です' '${TMP}/old${i}.err'"
        check "bash 3.2（${i}）: 履歴を残さず、gcloud・run.sh・警報を呼ばない" test ! -e "${TMP}/old${i}.hist" -a ! -s "${TMP}/old${i}.log"
    done
    # PATH の先頭が古い bash でも、検査を通った bash で run.sh を起動する
    mkdir "${TMP}/oldpath"
    ln -s /bin/bash "${TMP}/oldpath/bash"
    # shellcheck disable=SC2016 # 偽の run.sh の中で展開させる
    printf '#!/usr/bin/env bash\necho "run-bash ${BASH_VERSINFO[0]}" >>"${T_LOG}"\nexit 1\n' >"${TMP}/run-ver.sh"
    CASE_ARGS="run --base-sha ${BASE_SHA}" CASE_BASH="${BASH}" case_run mixed PATH="${TMP}/oldpath:${PATH}" REGRESS_RUN_SH="${TMP}/run-ver.sh"
    check "PATH の bash が古くても run.sh は新しい bash で動く" grep -q "^run-bash ${BASH_VERSINFO[0]}\$" "${TMP}/mixed.log"
else
    echo "SKIP: bash 3.2 の検査（/bin/bash が 3.x ではない）"
fi

CASE_ARGS="run" case_run nobase
check "基準なしは exit 2 で BLOCKED insufficient_history を履歴へ残す" bash -c "$(declare -f rc_is reason_is); TMP='${TMP}'; rc_is nobase 2 && reason_is nobase insufficient_history"

CASE_ARGS="run --base-sha ${BASE_SHA}" case_run nogc REGRESS_GCLOUD=/nonexistent/gcloud
check "gcloud なしは BLOCKED unavailable（計測しない）" bash -c "$(declare -f rc_is reason_is); TMP='${TMP}'; rc_is nogc 2 && reason_is nogc unavailable && ! grep -q 'run.sh' '${TMP}/nogc.log'"

CASE_ARGS="run --base-sha ${BASE_SHA}" case_run fail T_RUN_RC=1
check "run.sh 失敗は BLOCKED unavailable" bash -c "$(declare -f rc_is reason_is); TMP='${TMP}'; rc_is fail 2 && reason_is fail unavailable"
CASE_ARGS="run --base-sha ${BASE_SHA}" case_run bf T_RUN_RC=1 T_SERVER_LOG=REGRESS-BUILD-FAILED
check "ビルド失敗は BLOCKED build_failed" bash -c "$(declare -f rc_is reason_is); TMP='${TMP}'; rc_is bf 2 && reason_is bf build_failed"
CASE_ARGS="run --base-sha ${BASE_SHA}" case_run ident T_RUN_RC=3 T_SERVER_LOG=REGRESS-IDENTICAL-BINARY
check "同一バイナリは INCONCLUSIVE exit 3" bash -c "$(declare -f rc_is reason_is); TMP='${TMP}'; rc_is ident 3 && reason_is ident identical_binary"
check "run.sh を run サブコマンドで呼び、回収先はリポジトリ外" bash -c "grep -q 'run.sh run' '${TMP}/fail.log' && [ -d '${TMP}/fail.raw' ]"
check "1 回目の BLOCKED では警報を出さない" bash -c "! grep -q '^alarm' '${TMP}/fail.log'"
check "run が BLOCKED で終わる経路では変化点の検知器を呼ばない" bash -c "! grep -q 'cp-detect' '${TMP}/fail.log' '${TMP}/nogc.log' '${TMP}/bf.log'"

# 連続 BLOCKED が N 回に達したら警報（--alarm は --apply を渡す）
mkdir -p "${TMP}/seed.hist"
for i in 1 2; do
    mkdir -p "${TMP}/seed.hist/2026010${i}-aaaaaaaaaaaa"
    cp "${TMP}"/fail.hist/*/verdict.json "${TMP}/seed.hist/2026010${i}-aaaaaaaaaaaa/verdict.json"
done
export T_LOG="${TMP}/streak.log"
: >"${T_LOG}"
REGRESS_HISTORY_DIR="${TMP}/seed.hist" REGRESS_RAW_DIR="${TMP}/streak.raw" T_RUN_RC=1 bash "${RD}" run --base-sha "${BASE_SHA}" --alarm >/dev/null 2>&1
check "連続 BLOCKED が 3 回に達したら警報（--apply）を出し、本文は verdict.json から作らせる" grep -Eq 'alarm --layer 3 --indicator .* --verdict BLOCKED --verdict-file [^ ]+ --entry [0-9]{8}-[0-9]{6}-[0-9a-f]{12}.* --apply' "${TMP}/streak.log"

export T_LOG="${TMP}/misc.log"
: >"${T_LOG}"
check "リポジトリ内の回収先を拒否" bash -c "REGRESS_HISTORY_DIR='${TMP}/m.hist' REGRESS_RAW_DIR='${ROOT}/benches/out-x' T_RUN_RC=1 bash '${RD}' run --base-sha '${BASE_SHA}' >/dev/null 2>&1; [ \$? = 2 ]"
check "リポジトリ内に回収先を作らない" bash -c "[ ! -e '${ROOT}/benches/out-x' ]"
check "ペア数が小さすぎる設定を拒否" bash -c "REGRESS_PAIRS=10 REGRESS_HISTORY_DIR='${TMP}/m.hist' bash '${RD}' run --dry-run --base-sha '${BASE_SHA}' >/dev/null 2>&1; [ \$? = 2 ]"
check "見積もりが VM の上限寿命を超える設定を拒否" bash -c "REGRESS_PAIRS=400 REGRESS_HISTORY_DIR='${TMP}/m.hist' REGRESS_RAW_DIR='${TMP}/m.raw' bash '${RD}' run --base-sha '${BASE_SHA}' >/dev/null 2>&1; [ \$? = 2 ]"
check "不正な base SHA を拒否" bash -c "REGRESS_HISTORY_DIR='${TMP}/m.hist' bash '${RD}' run --base-sha zz >/dev/null 2>&1; [ \$? = 2 ]"
check "不明なサブコマンドを拒否" bash -c "bash '${RD}' nope >/dev/null 2>&1; [ \$? = 2 ]"

# 履歴に識別子が混ざる場合は置かない
mkdir -p "${TMP}/leak.hist"
check "履歴の検査: プロジェクト ID が混ざったら置かず exit 2（FAIL の 1 と区別する）" bash -c "
  log() { :; }; die() { exit \$1; }
  eval \"\$(sed -n '/^publish_history()/,/^}/p' '${RD}')\"
  echo '{\"p\":\"testproj-12345\"}' >'${TMP}/j.json'; echo '{}' >'${TMP}/v.json'
  ( BENCH_GCP_PROJECT=testproj-12345 HIST='${TMP}/leak.hist' publish_history '${TMP}/v.json' ${HEAD_SHA} '' '' '${TMP}/j.json' ) 2>/dev/null; rc=\$?
  [ \$rc = 2 ] && [ -z \"\$(ls '${TMP}/leak.hist')\" ]"

# 履歴の名前は時刻（秒）を含み、verdict に created_utc が入る
mkdir -p "${TMP}/stamp.hist"
check "履歴の名前に時刻が入り created_utc が付く" bash -c "
  log() { :; }; die() { exit \$1; }
  eval \"\$(sed -n '/^publish_history()/,/^}/p' '${RD}')\"
  echo '{}' >'${TMP}/j2.json'; echo '{\"verdict\":\"PASS\"}' >'${TMP}/v2.json'
  ( BENCH_GCP_PROJECT=testproj-12345 HIST='${TMP}/stamp.hist' publish_history '${TMP}/v2.json' ${HEAD_SHA} '' '' '${TMP}/j2.json' ) 2>/dev/null
  n=\$(ls '${TMP}/stamp.hist'); [[ \"\$n\" =~ ^[0-9]{8}-[0-9]{6}-${HEAD_SHA:0:12}\$ ]] && jq -e '.created_utc' '${TMP}/stamp.hist'/*/verdict.json >/dev/null"

# 回復コメントは直前が BLOCKED のときだけ
check "PASS の回復コメントは直前が BLOCKED のときだけ" bash -c "
  log() { :; }; ALARM='${TMP}/alarm.sh'; INDICATOR=x; BLOCKED_N=3; T_LOG='${TMP}/rec.log'; export T_LOG; : >\"\$T_LOG\"
  eval \"\$(sed -n '/^raise_alarm()/,/^}/p' '${RD}')\"
  echo '{\"budget\":{\"exceeded\":false}}' >'${TMP}/vp.json'
  raise_alarm PASS 0 '${TMP}/vp.json' 0; ! grep -q -- '--recover\\|--verdict' \"\$T_LOG\" || exit 1
  raise_alarm PASS 0 '${TMP}/vp.json' 2; grep -q -- --recover \"\$T_LOG\""

# 累積予算の超過は PASS でも起票する（判定とは独立）
check "PASS でも budget.exceeded なら [層3/BUDGET] を起票する" bash -c "
  log() { :; }; ALARM='${TMP}/alarm.sh'; INDICATOR=x; BLOCKED_N=3; T_LOG='${TMP}/bud.log'; export T_LOG; : >\"\$T_LOG\"
  eval \"\$(sed -n '/^raise_alarm()/,/^}/p' '${RD}')\"
  echo '{\"budget\":{\"exceeded\":true}}' >'${TMP}/vb.json'
  raise_alarm PASS 1 '${TMP}/vb.json' 0
  grep -q -- '--verdict BUDGET --verdict-file ${TMP}/vb.json .*--apply' \"\$T_LOG\" && ! grep -q -- '--verdict FAIL' \"\$T_LOG\""

# サーバ失敗の印: vm_drive が待ち続けず即終了する
FP=33011
check "サーバの失敗の印を受けた vm_drive は待たずに終了する" bash -c "
  log() { :; }; die() { exit \$1; }; AA=/nonexistent; FAIL_PORT=${FP}
  eval \"\$(sed -n '/^fail_notify()/,/^}/p' '${RD}')\"
  eval \"\$(sed -n '/^vm_drive()/,/^}/p' '${RD}')\"
  ( REGRESS_FAIL_NOTIFY_S=60 fail_notify 127.0.0.1 REGRESS-BUILD-FAILED ) >/dev/null 2>&1 & fp=\$!
  for _ in \$(seq 50); do (exec 3<>/dev/tcp/127.0.0.1/${FP}) 2>/dev/null && break; sleep 0.2; done  # 待ち受けの開始を待つ
  mkdir -p '${TMP}/fakebin'; printf '#!/bin/sh\necho oha 1.15.0\n' >'${TMP}/fakebin/oha'; chmod +x '${TMP}/fakebin/oha'
  out=\$(PATH='${TMP}/fakebin':\$PATH BENCH_SERVER_IP=127.0.0.1 HOME='${TMP}' vm_drive --seed s --arms A --pairs 1 --nonce n --points 1 --duration 1 --warmup 1 --wait-s 600 --deadline-s 10 2>/dev/null); rc=\$?
  # 子の python だけを止める（pkill -f の名前一致はこの検査自身の bash も殺す）。止め損ねても 60 秒で自分で終わる
  pkill -P \$fp 2>/dev/null; kill \$fp 2>/dev/null; wait \$fp 2>/dev/null
  [ \$rc = 1 ] && [ \"\$out\" = REGRESS-BUILD-FAILED ]"

# judge サブコマンド（合成データ）
RDIR="${TMP}/rundir"
mkdir -p "${RDIR}"
python3 -I - "${RDIR}" <<'PY'
import json, random, sys
rng = random.Random(1)
with open(sys.argv[1] + "/sessions.jsonl", "w") as f:
    i = 0
    for k in range(24):
        for arm in ("A", "A2", "B"):
            fct = 1.10 if arm == "B" else 1.0
            f.write(json.dumps({"session": i, "arm": arm, "order_index": i, "points": [{"workers": 2, "conns": 256, "tool": "closed",
                "valid": True, "worker_util": 0.95, "loadgen_busy_pct": 20.0,
                "server_cpu_us_per_req": 8.0 * fct * (1 + rng.uniform(-0.005, 0.005)),
                "rps": 245000 / fct * (1 + rng.uniform(-0.005, 0.005))}]}) + "\n")
            i += 1
with open(sys.argv[1] + "/meta.json", "w") as f:
    json.dump({"harness": {}, "environment": {}}, f)
PY
bash "${RD}" judge --run-dir "${RDIR}" --base-sha "${BASE_SHA}" --cur-sha "${HEAD_SHA}" >"${TMP}/j.out" 2>/dev/null
JRC=$?
check "judge は +10% 退行で exit 1 と FAIL" bash -c "[ ${JRC} = 1 ] && [ \"\$(jq -r .verdict '${TMP}/j.out')\" = FAIL ]"

# 判定器の出力をそのまま本物の警報スクリプト（dry-run・偽 gh）へ渡せること（形の食い違いを防ぐ）
# shellcheck disable=SC2016 # 偽 gh の本文で、展開しない
printf '#!/bin/sh\ncase "$1" in repo) echo o/r ;; *) echo "[[]]" ;; esac\n' >"${TMP}/gh-empty"
chmod +x "${TMP}/gh-empty"
python3 -I "${ROOT}/benches/lib/regression_judge.py" blocked --reason unavailable --cur-sha "${HEAD_SHA}" --detail "x" --out "${TMP}/jb.json" 2>/dev/null
check "判定器の verdict（FAIL・BLOCKED）から警報の本文を組み立てられる" bash -c "
  BENCH_ALARM_GH='${TMP}/gh-empty' bash '${ROOT}/scripts/bench-alarm-issue.sh' --layer 3 --verdict FAIL --indicator 'M1 small keep-alive c256' --verdict-file '${TMP}/j.out' >'${TMP}/ab.out' 2>/dev/null &&
  grep -q '| w2 c256 | server_cpu_us_per_req | FAIL |' '${TMP}/ab.out' &&
  BENCH_ALARM_GH='${TMP}/gh-empty' bash '${ROOT}/scripts/bench-alarm-issue.sh' --layer 3 --verdict BUDGET --indicator 'M1 small keep-alive c256' --verdict-file '${TMP}/j.out' >/dev/null 2>&1 &&
  BENCH_ALARM_GH='${TMP}/gh-empty' bash '${ROOT}/scripts/bench-alarm-issue.sh' --layer 3 --verdict BLOCKED --indicator 'M1 small keep-alive c256' --verdict-file '${TMP}/jb.json' >/dev/null 2>&1"

# mark-phase-base は publish_history が作る実名（秒入り）のエントリを受け付ける
mkdir -p "${TMP}/mark.hist"
jq '.verdict="PASS" | .exit_code=0 | .reason="none" | (.judged_cells[].metrics[]).status="PASS"' "${TMP}/j.out" >"${TMP}/jp.json" 2>/dev/null
echo '{}' >"${TMP}/jm.json"
check "mark-phase-base: publish_history の実エントリ名を受け付ける" bash -c "
  log() { :; }; die() { exit \$1; }
  eval \"\$(sed -n '/^publish_history()/,/^}/p' '${RD}')\"
  ( HIST='${TMP}/mark.hist' publish_history '${TMP}/jp.json' ${HEAD_SHA} '' '' '${TMP}/jm.json' ) 2>/dev/null || exit 1
  n=\$(ls '${TMP}/mark.hist')
  REGRESS_HISTORY_DIR='${TMP}/mark.hist' bash '${RD}' mark-phase-base \"\$n\" >/dev/null 2>&1 &&
  [ \"\$(jq -r .phase_base '${TMP}/mark.hist'/*/verdict.json)\" = true ]"

# run の計測後の経路（偽 run.sh・偽 assemble）: Phase 基準と環境マニフェストの照合、判定、履歴への保存
cat >"${TMP}/aa.sh" <<'STUB'
#!/usr/bin/env bash
# assemble --client-out F --server-log F --run-dir D だけを受ける偽物。合成の run-dir を写す
[ "$1" = assemble ] || exit 2
mkdir -p "$7"
cp "${T_RUNDIR}/sessions.jsonl" "${T_RUNDIR}/meta.json" "$7/"
STUB
chmod +x "${TMP}/aa.sh"
mk_phase_hist() { # <dir> [<env-manifest の中身>]
    local e="$1/20260101-000000-${BASE_SHA:0:12}"
    mkdir -p "${e}"
    jq --arg b "${BASE_SHA}" '.commits = {base: $b, cur: $b, prev: null} | .phase_base = true' "${TMP}/jp.json" >"${e}/verdict.json"
    [ -z "${2:-}" ] || echo "$2" >"${e}/env-manifest.json"
}
# shellcheck disable=SC2012 # 履歴エントリ名は英数字と - だけ
latest_reason() { jq -r .reason "$(ls -d "${TMP}/$1.hist"/* | sort | tail -1)/verdict.json"; }
ENVJ='{"cpu_power":{"status":"ok","value":"performance"},"sysctl":{"x":1},"limits":{"n":65536}}'
ENVK='{"cpu_power":{"status":"ok","value":"powersave"},"sysctl":{"x":1},"limits":{"n":65536}}'
export REGRESS_AA_SH="${TMP}/aa.sh" T_RUNDIR="${RDIR}"

mk_phase_hist "${TMP}/envmiss.hist" "${ENVJ}"
CASE_ARGS="run" case_run envmiss T_RUN_RC=0
check "Phase 基準にマニフェストがあり今回が無ければ BLOCKED env_drift（一致扱いにしない）" bash -c "$(declare -f rc_is latest_reason); TMP='${TMP}'; rc_is envmiss 2 && [ \"\$(latest_reason envmiss)\" = env_drift ]"

mk_phase_hist "${TMP}/envdiff.hist" "${ENVJ}"
CASE_ARGS="run" case_run envdiff T_RUN_RC=0 T_ENV="${ENVK}"
check "環境マニフェストが基準と違えば BLOCKED env_drift" bash -c "$(declare -f rc_is latest_reason); TMP='${TMP}'; rc_is envdiff 2 && [ \"\$(latest_reason envdiff)\" = env_drift ]"

mk_phase_hist "${TMP}/full.hist" "${ENVJ}"
CASE_ARGS="run --alarm" case_run full T_RUN_RC=0 T_ENV="${ENVJ}"
check "計測後の経路: 履歴の基準と比べて FAIL（exit 1）を出し、sessions 付きで履歴へ置いて FAIL と予算超過を警報する" bash -c "
  $(declare -f rc_is); TMP='${TMP}'; rc_is full 1 || exit 1
  e=\$(ls -d '${TMP}/full.hist'/* | sort | tail -1)
  [ \"\$(jq -r .verdict \"\$e/verdict.json\")\" = FAIL ] && [ -s \"\$e/sessions.jsonl\" ] && [ -f \"\$e/env-manifest.json\" ] &&
  [ \"\$(jq -r .commits.base \"\$e/verdict.json\")\" = '${BASE_SHA}' ] &&
  grep -q 'alarm --layer 3 --indicator .* --verdict FAIL --verdict-file .*--apply' '${TMP}/full.log' &&
  grep -q 'alarm --layer 3 --indicator .* --verdict BUDGET --verdict-file .*--apply' '${TMP}/full.log'"
check "run の後段で変化点検知を呼ぶ（--alarm なしなら起票しない・判定の exit 1 は変わらない）" bash -c "grep -q 'cp-detect' '${TMP}/full.log'"
mk_phase_hist "${TMP}/cp9.hist" "${ENVJ}"
CASE_ARGS="run" case_run cp9 T_RUN_RC=0 T_ENV="${ENVJ}" T_CP_RC=9
check "検知器が想定外に失敗しても、ログを出し run の終了コードは変えない" bash -c "$(declare -f rc_is); TMP='${TMP}'; rc_is cp9 1 && grep -q '想定外の終了コード 9' '${TMP}/cp9.err'"
mk_phase_hist "${TMP}/cp1.hist" "${ENVJ}"
CASE_ARGS="run --alarm" case_run cp1 T_RUN_RC=0 T_ENV="${ENVJ}" T_CP_RC=1
check "変化点ありの run は --alarm で CHANGEPOINT を --apply 起票し、run の終了コードは変えない" bash -c "$(declare -f rc_is); TMP='${TMP}'; rc_is cp1 1 && grep -q 'alarm --layer 3 --indicator .* --verdict CHANGEPOINT --changepoint-file .* --apply' '${TMP}/cp1.log'"
unset REGRESS_AA_SH T_RUNDIR

# changepoint サブコマンド: 履歴だけで動く（gcloud・run.sh に触れない）
mk_phase_hist "${TMP}/cps.hist" "${ENVJ}"
cps() { # <name> <rc> [args...]
    local name="$1"
    shift
    export T_LOG="${TMP}/${name}.log"
    : >"${T_LOG}"
    # shellcheck disable=SC2086
    env "$@" REGRESS_HISTORY_DIR="${TMP}/cps.hist" bash "${RD}" ${CPS_ARGS} >"${TMP}/${name}.out" 2>"${TMP}/${name}.err"
    echo $? >"${TMP}/${name}.rc"
}
CPS_ARGS="changepoint" cps cpd T_CP_RC=1
check "changepoint は検知器の rc（1）を返し、gcloud・run.sh を呼ばず、dry-run で警報する" bash -c "[ \"\$(cat '${TMP}/cpd.rc')\" = 1 ] && grep -q 'alarm --layer 3 --indicator .* --verdict CHANGEPOINT' '${TMP}/cpd.log' && ! grep -Eq 'gcloud|run.sh|--apply' '${TMP}/cpd.log'"
check "main の祖先の commit だけを検知器へ渡す（HEAD を基準にした履歴の cur は 1 件）" grep -q 'cp-detect allowed=1' "${TMP}/cpd.log"
CPS_ARGS="changepoint --alarm" cps cpa T_CP_RC=1
check "changepoint --alarm は --apply を警報へ伝える" grep -Eq 'alarm .* --verdict CHANGEPOINT .* --apply' "${TMP}/cpa.log"
CPS_ARGS="changepoint --alarm" cps cpb T_CP_RC=2
check "BLOCKED（rc=2）は警報せず rc=2 を返す" bash -c "[ \"\$(cat '${TMP}/cpb.rc')\" = 2 ] && ! grep -q '^alarm' '${TMP}/cpb.log'"
CPS_ARGS="changepoint" cps cpg T_CP_RC=1 REGRESS_MAIN_REF=refs/heads/no-such-ref
check "main の祖先を判定できなければ exit 2 で検知器を呼ばない" bash -c "[ \"\$(cat '${TMP}/cpg.rc')\" = 2 ] && ! grep -q 'cp-detect' '${TMP}/cpg.log'"
CPS_ARGS="changepoint --bad" cps cpx
check "不明な引数を拒否" bash -c "[ \"\$(cat '${TMP}/cpx.rc')\" = 2 ]"

# build-arms-commits（偽 cargo・一時 git リポジトリ）
G="${TMP}/g"
mkdir -p "${G}/benches/lib"
cp "${AA}" "${G}/benches/aa-mde.sh"
cp "${ROOT}"/benches/lib/*.py "${G}/benches/lib/"
(cd "${G}" && git init -q . && git config user.email t@example.invalid && git config user.name t &&
    echo one >f.txt && git add -A && git commit -qm one && echo two >f.txt && git commit -qam two &&
    echo same >g.txt && git add -A && git commit -qm three) >/dev/null 2>&1
S1="$(git -C "${G}" rev-parse HEAD~2)"
S2="$(git -C "${G}" rev-parse HEAD~1)"
S3="$(git -C "${G}" rev-parse HEAD)"
cat >"${TMP}/cargo" <<'STUB'
#!/usr/bin/env bash
[[ ! -f fail.txt ]] || exit 1
mkdir -p "${CARGO_TARGET_DIR}/release/examples"
cp f.txt "${CARGO_TARGET_DIR}/release/examples/core-bench"
STUB
chmod +x "${TMP}/cargo"
export AA_CARGO="${TMP}/cargo"
GAA="${G}/benches/aa-mde.sh"
bash "${GAA}" build-arms-commits --out-dir "${TMP}/o1" --base "${S1}" --cur "${S2}" >/dev/null 2>&1
check "build-arms-commits: A/A2/B を作る（A2 は A と同一、B は別）" bash -c "[ -x '${TMP}/o1/bin/arm-B' ] && cmp -s '${TMP}/o1/bin/arm-A' '${TMP}/o1/bin/arm-A2' && ! cmp -s '${TMP}/o1/bin/arm-A' '${TMP}/o1/bin/arm-B'"
check "build-arms-commits: worktree を後始末する" bash -c "[ \"\$(git -C '${G}' worktree list | grep -c 'wt-')\" = 0 ]"
bash "${GAA}" build-arms-commits --out-dir "${TMP}/o2" --base "${S2}" --cur "${S3}" >/dev/null 2>&1
ZRC=$?
check "build-arms-commits: cur が base と同一バイナリなら exit 3" [ "${ZRC}" -eq 3 ]
bash "${GAA}" build-arms-commits --out-dir "${TMP}/o3" --base "${S1}" --cur "${S2}" --prev "${S1}" >/dev/null 2>&1
check "build-arms-commits: prev が base と同じなら C を作らない" bash -c "[ ! -e '${TMP}/o3/bin/arm-C' ]"
bash "${GAA}" build-arms-commits --out-dir "${TMP}/o4" --base "${S1}" --cur "${S2}" --prev "${S3}" >/dev/null 2>&1
check "build-arms-commits: prev があれば C を作る" bash -c "[ -x '${TMP}/o4/bin/arm-C' ]"
check "build-arms-commits: 不正な SHA は exit 2" bash -c "bash '${GAA}' build-arms-commits --out-dir '${TMP}/o5' --base zz --cur '${S2}' >/dev/null 2>&1; [ \$? = 2 ]"
check "build-arms-commits: 存在しない commit は exit 2" bash -c "bash '${GAA}' build-arms-commits --out-dir '${TMP}/o6' --base '$(printf 'c%.0s' $(seq 40))' --cur '${S2}' >/dev/null 2>&1; [ \$? = 2 ]"
echo fail >"${G}/fail.txt"
(cd "${G}" && git add -A && git commit -qm fail) >/dev/null 2>&1
S4="$(git -C "${G}" rev-parse HEAD)"
check "build-arms-commits: ビルド失敗は exit 4" bash -c "bash '${GAA}' build-arms-commits --out-dir '${TMP}/o7' --base '${S1}' --cur '${S4}' >/dev/null 2>&1; [ \$? = 4 ]"
(cd "${TMP}" && bash "${GAA}" build-arms-commits --out-dir o9 --base "${S1}" --cur "${S2}" >/dev/null 2>&1)
check "build-arms-commits: 相対パスの出力先でも呼び出し時の場所を基準に作る" bash -c "[ -x '${TMP}/o9/bin/arm-B' ] && [ -x '${TMP}/o9/bin/arm-A2' ]"
mkdir -p "${TMP}/o8"
echo x >"${TMP}/o8/x"
check "build-arms-commits: 空でない出力先を拒否" bash -c "bash '${GAA}' build-arms-commits --out-dir '${TMP}/o8' --base '${S1}' --cur '${S2}' >/dev/null 2>&1; [ \$? = 2 ]"

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

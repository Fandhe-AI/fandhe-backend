#!/usr/bin/env bash
# benches/infra/run.sh のオフライン・セルフテスト（イシュー #1077）。
# gcloud はスタブに差し替え、本物の GCP には一切触れない。手動実行専用（CI 非配線）。
# 実行: bash scripts/tests/run-bench-infra-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RUN="${ROOT}/benches/infra/run.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }

# 資源を作る経路は bash 4.4 以上でしか動かない。PATH を絞るケースでも macOS の /bin/bash 3.2 を拾わないよう絶対パスで持つ
BASH_NEW="$(command -v bash)"
"${BASH_NEW}" -c '((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4)))' ||
  { echo "エラー: PATH の先頭に bash 4.4 以上が必要です" >&2; exit 2; }
# bash 3.2（macOS 標準）。無い環境では該当ケースを SKIP する
BASH_OLD=""
# shellcheck disable=SC2016 # 起動先の bash で展開させる
if [[ -x /bin/bash && "$(/bin/bash -c 'echo "${BASH_VERSINFO[0]}"')" == 3 ]]; then BASH_OLD=/bin/bash; fi

BIN="${TMP}/bin"
LOG="${TMP}/calls.log"
mkdir -p "${BIN}"
# スタブ: 呼び出しを記録。VM は create/delete で状態を持つ。STUB_LEFTOVER=1 なら list が 1 件返す。STUB_FAIL_ON=<語> でその呼び出しを失敗、
# STUB_SLEEP_ON=<語> でその呼び出しを 8 秒ブロックする。
cat >"${BIN}/gcloud" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"${STUB_LOG}"
case "$*" in *"${STUB_SLEEP_ON:-__none__}"*) sleep 8 ;; esac
case "$*" in *"${STUB_FAIL_ON:-__none__}"*) exit 1 ;; esac
# STUB_SSH_FAIL_FIRST=<n>: 最初の n 回の compute ssh だけ 255 で失敗する（作成直後の IAP 未伝播の模擬）
case "$*" in *"compute ssh"*)
  if [[ -n "${STUB_SSH_FAIL_FIRST:-}" ]]; then
    c="$(cat "${STUB_LOG}.sshn" 2>/dev/null || echo 0)"
    echo $((c + 1)) >"${STUB_LOG}.sshn"
    [[ "${c}" -ge "${STUB_SSH_FAIL_FIRST}" ]] || exit 255
  fi ;;
esac
STATE="${STUB_LOG}.vms"
case "$*" in
  *"instances create"*) : >"${STATE}" ;;
  *"instances delete"*) rm -f "${STATE}" ;;
  *"instances describe"*creationTimestamp*) printf "%s%s\t%s\n" $(($(date +%s) - ${STUB_CREATED_AGO:-60})) "${STUB_CREATED_FRAC:-}" "${STUB_MAX_RUN_SEC:-14400}" ;;
  *"instances describe"*machineType*) printf "%s\n" "${STUB_MACHINE_OBSERVED:-c3-standard-8}" ;;
  *"instances describe"*performanceMonitoringUnit*) printf "%s\n" "${STUB_PMU_OBSERVED:-}" ;;
  *"instances describe"*) echo 10.0.0.2 ;;
  *" list "*)
    # 実 gcloud 同様、AND と OR を括弧なしで混在させたフィルタは失敗させる
    if [[ "$*" == *" AND "* && "$*" == *" OR "* ]]; then
      f="${*#*--filter=}"
      if [[ "$f" != *"("*") OR "* ]]; then echo "Parenthesis grouping is required when AND and OR are combined" >&2; exit 1; fi
    fi
    if [[ "${STUB_LEFTOVER:-0}" == 1 ]]; then echo "fandhe-bench-x-server"; fi
    if [[ -e "${STATE}" && "$*" == *"instances list"* ]]; then echo "fandhe-bench-rtest-server asia-northeast1-b"; fi
    ;;
esac
exit 0
STUB
chmod +x "${BIN}/gcloud"
# 偽の taskset: 引数を記録して後続コマンドを実行する（macOS には無い）
cat >"${BIN}/taskset" <<'STUB'
#!/usr/bin/env bash
echo "taskset $*" >>"${STUB_LOG}.taskset"
shift 2
exec "$@"
STUB
chmod +x "${BIN}/taskset"

# 共通環境。PATH 先頭にスタブを置く（本物の gcloud より優先）。
# 実際の計測の回収先。全テストの前後で一致することを最後に確かめる（作成・上書き・削除の検知）
REAL="${ROOT}/benches/out/infra/rtest"
snap_real() { if [[ -e "${REAL}" ]]; then find "${REAL}" -exec cksum {} + 2>/dev/null | sort; find "${REAL}" -type d | sort; else echo absent; fi; }
REAL_BEFORE="$(snap_real)"
# 回収先は一時ディレクトリへ隔離する（実際の計測の benches/out/infra/<run-id> に書き込まない・消さない）
OUTB="${TMP}/out"
runner() { # runner <env...> -- <args...>
  env PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" BENCH_INFRA_OUT_BASE="${OUTB}" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b \
    BENCH_RUN_ID=rtest BENCH_IAP_WAIT_SEC=0 "$@"
}
# バックグラウンド起動（$! が bash 本体の PID になる。bash 起動時に無視される SIGINT は perl で既定へ戻す）
runner_bg() {
  env PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" BENCH_INFRA_OUT_BASE="${OUTB}" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b \
    BENCH_RUN_ID=rtest BENCH_IAP_WAIT_SEC=0 "$@" >/dev/null 2>&1 &
}
# 本物の gcloud・ssh へ届かないことの保証: gcloud はスタブに解決され、ssh・scp は呼ばれたら記録して失敗する
for c in ssh scp; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/real-ssh"\nexit 99\n' "${c}" "${TMP}" >"${BIN}/${c}"
  chmod +x "${BIN}/${c}"
done
check "gcloud はスタブに解決される" test "$(runner bash -c 'command -v gcloud')" = "${BIN}/gcloud"
reset() { : >"${LOG}"; rm -f "${LOG}.vms" "${LOG}.sshn"; }

# --- dry-run ---
out="$(PATH="/usr/bin:/bin" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b BENCH_RUN_ID=rtest \
  "${BASH_NEW}" "${RUN}" --dry-run run -- echo hi 2>&1)"
check "dry-run は gcloud が PATH に無くても成功" test $? -eq 0
check "dry-run: 両 VM に max-run-duration=4h" test "$(grep -c -- '--max-run-duration 4h' <<<"${out}")" -eq 2
check "dry-run: 両 VM に termination-action DELETE" test "$(grep -c -- '--instance-termination-action DELETE' <<<"${out}")" -eq 2
check "dry-run: ラベル bench-run が両 VM に付く" test "$(grep -c 'bench-run=rtest' <<<"${out}")" -ge 2
check "dry-run: zone が単一" test "$(grep -o -- '--zone [a-z0-9-]*' <<<"${out}" | sort -u | wc -l | tr -d ' ')" -eq 1
check "dry-run: 費用見積もりを表示" grep -q '費用見積もり: 5.28 USD' <<<"${out}"
check "dry-run: 後始末（delete と verify）を表示" grep -q 'instances delete fandhe-bench-rtest-server' <<<"${out}"

# --- 入力検証（exit 2） ---
rej() { # rej <label> <env-assignments...>
  local label="$1"
  shift
  reset
  runner "$@" bash "${RUN}" create >/dev/null 2>&1
  local rc=$?
  check "拒否(exit 2): ${label}" test "${rc}" -eq 2
  check "拒否時は gcloud を呼ばない: ${label}" test ! -s "${LOG}"
}
env -i PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" bash "${RUN}" create >/dev/null 2>&1
check "拒否(exit 2): 必須環境変数なし" test $? -eq 2
rej "c3/c4 以外" BENCH_GCP_SERVER_MACHINE=n2-standard-8
rej "サーバが 8 vCPU でない" BENCH_GCP_SERVER_MACHINE=c3-standard-4
rej "クライアントが 16 vCPU 超" BENCH_GCP_CLIENT_MACHINE=c3-standard-22
rej "クライアントが 8 未満" BENCH_GCP_CLIENT_MACHINE=c3-standard-4
rej "費用が上限超過" BENCH_GCP_MAX_RUN_DURATION=12h BENCH_RUN_TIMEOUT=11h
rej "予算 10 USD 超の指定" BENCH_GCP_RUN_BUDGET_USD=11
rej "timeout が max-run 以上" BENCH_RUN_TIMEOUT=4h
rej "不正な run-id" BENCH_RUN_ID='r;rm'
rej "大文字の run-id" BENCH_RUN_ID=RTEST
rej "不正ポート abc" BENCH_SERVER_PORT=abc
rej "ポート 0" BENCH_SERVER_PORT=0
rej "ポート 65536" BENCH_SERVER_PORT=65536
rej "単価 0" BENCH_GCP_USD_PER_VCPU_HOUR=0
rej "単価が下限未満" BENCH_GCP_USD_PER_VCPU_HOUR=0.01
rej "ディスク 100GB 超" BENCH_GCP_BOOT_DISK_SIZE=500GB
rej "ディスク種別が許可外" BENCH_GCP_BOOT_DISK_TYPE=pd-extreme
rej "先頭 0 の時間（8 進数）" BENCH_GCP_MAX_RUN_DURATION=010h
rej "watchdog 0 秒" BENCH_WATCHDOG_SECONDS=0
rej "不正なプロジェクト" BENCH_GCP_PROJECT='a;b'

# --- 正常な create ---
reset
runner bash "${RUN}" create >/dev/null 2>&1
check "create 成功" test $? -eq 0
check "create: instances create が 2 回" test "$(grep -c 'instances create' "${LOG}")" -eq 2

reset
runner BENCH_GCP_SINGLE_VM=1 bash "${RUN}" create >/dev/null 2>&1
check "BENCH_GCP_SINGLE_VM=1: instances create は 1 回（server のみ）" bash -c "[ \"\$(grep -c 'instances create' '${LOG}')\" -eq 1 ] && grep -q 'instances create fandhe-bench-rtest-server' '${LOG}'"
rej "SINGLE_VM と近接配置の併用" BENCH_GCP_SINGLE_VM=1 BENCH_GCP_COMPACT_PLACEMENT=1

# --- 単独 create の失敗時後始末・run-id の事前出力 ---
reset
out="$(runner STUB_FAIL_ON="instances create fandhe-bench-rtest-client" bash "${RUN}" create 2>/dev/null)"
check "create 2 台目失敗: 非 0" test $? -ne 0
check "create 2 台目失敗: 作成済み VM を削除" grep -q 'instances delete fandhe-bench-rtest-server' "${LOG}"
check "create 2 台目失敗: run-id を出力" test "${out}" = rtest
reset
out="$(env PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b \
  STUB_FAIL_ON="instances create" bash "${RUN}" create 2>/dev/null)"
check "自動生成 run-id は作成失敗でも出力される" test -n "$(grep -E '^r[0-9]{8}-[0-9]{6}-[0-9a-f]{4}$' <<<"${out}")"
reset
runner bash "${RUN}" create >/dev/null 2>&1
check "create 成功時は削除しない" bash -c "! grep -q 'instances delete' '${LOG}'"

# --- 所有ラベル（同時実行で他の実行の資源を消さない）・ポリシーの削除先リージョン ---
reset
runner STUB_FAIL_ON="instances create fandhe-bench-rtest-client" bash "${RUN}" create >/dev/null 2>&1
check "所有ラベル: 作成時に bench-owner を付ける" grep -q 'instances create fandhe-bench-rtest-server.*bench-owner=o[0-9a-f]\{16\}' "${LOG}"
check "所有ラベル: 後始末の検索は自分の bench-owner に限定" grep -q 'instances list --filter=labels.bench-run=rtest AND labels.purpose=fandhe-bench AND labels.bench-owner=o[0-9a-f]\{16\}' "${LOG}"
check "所有ラベル: 後始末は名前接頭辞でのディスク・ポリシー一括削除をしない" bash -c "! grep -q 'name~' '${LOG}' || ! grep -q 'disks delete' '${LOG}'"
check "所有ラベル: ディスク検索は所有 VM のゾーンに限定" grep -q 'disks list --zones=asia-northeast1-b --filter=name="fandhe-bench-rtest-server"' "${LOG}"
reset
runner BENCH_GCP_COMPACT_PLACEMENT=1 STUB_FAIL_ON="instances create fandhe-bench-rtest-server" bash "${RUN}" create >/dev/null 2>&1
check "ポリシー作成に成功した実行は自分のポリシーを削除" grep -q 'resource-policies delete fandhe-bench-rtest-place' "${LOG}"
reset
runner BENCH_GCP_COMPACT_PLACEMENT=1 STUB_FAIL_ON="resource-policies create" bash "${RUN}" create >/dev/null 2>&1
check "ポリシー作成に失敗（他の実行と衝突）した実行はポリシーを削除しない" bash -c "! grep -q 'resource-policies delete' '${LOG}'"
reset
runner bash "${RUN}" destroy rtest >/dev/null 2>&1
check "destroy: ポリシー検索結果に region を含める" grep -q "resource-policies list .*value(name,region.basename())" "${LOG}"

# --- 既存 run-id との衝突・検索失敗 ---
reset
: >"${LOG}.vms"
runner bash "${RUN}" create >/dev/null 2>&1
check "既存 run-id の資源がある: create は exit 2" test $? -eq 2
check "既存 run-id: 既存資源を削除しない" bash -c "! grep -q 'instances delete' '${LOG}'"
check "既存 run-id: 作成しない" bash -c "! grep -q 'instances create' '${LOG}'"
reset
: >"${LOG}.vms"
runner STUB_FAIL_ON="instances list" bash "${RUN}" destroy rtest >/dev/null 2>&1
check "destroy: 検索失敗は非 0（fail-closed）" test $? -ne 0
reset
runner BENCH_WATCHDOG_SECONDS=3 bash "${RUN}" --dry-run run -- true >/dev/null 2>&1
check "dry-run は watchdog を起動しない（孤児 sleep なし）" test $? -eq 0

# --- measure は VM の残り寿命を上限にする ---
reset
runner STUB_CREATED_AGO=14300 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "残り寿命不足: measure は非 0" test $? -ne 0
check "残り寿命不足: bootstrap を始めない" bash -c "! grep -q 'bootstrap.sh' '${LOG}'"
reset
runner STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "残り寿命 1000 秒: 成功" test $? -eq 0
check "残り寿命から計測の timeout を算出" grep -Eq 'kill-after=30s 8[5-8][0-9]s' "${LOG}"

reset
runner STUB_CREATED_FRAC=.898 STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "作成時刻が小数秒付き（実 gcloud の %s 出力）でも期限判定できる" test $? -eq 0

for bad in .invalid .898x . .8.9; do
  reset
  runner STUB_CREATED_FRAC="$bad" STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
  check "作成時刻の不正な小数部 '${bad}' を拒否" test $? -ne 0
  check "作成時刻の不正な小数部 '${bad}' では bootstrap を始めない" bash -c "! grep -q 'bootstrap.sh' '${LOG}'"
done

reset
runner STUB_MAX_RUN_SEC=3600 STUB_CREATED_AGO=3500 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "実際の max-run-duration（1h）で期限判定: 既定 4h の環境でも拒否" test $? -ne 0
check "実際の max-run-duration: 拒否時は bootstrap を始めない" bash -c "! grep -q 'bootstrap.sh' '${LOG}'"
reset
runner STUB_MAX_RUN_SEC=none bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "稼働上限を取得できなければ fail-closed" test $? -ne 0

# --- BENCH_SERVER_CMD の背景起動は ssh の出力を握らない（#1090 の実機で ssh が戻らなかった回帰） ---
reset
runner STUB_CREATED_AGO=13400 BENCH_SERVER_CMD='sleep 6' bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "BENCH_SERVER_CMD あり: measure 成功" test $? -eq 0
srv_cmd="$(grep -- '--command=cd ~/fandhe-backend' "${LOG}" | grep nohup | head -1)"
srv_cmd="${srv_cmd#*--command=}"
check "BENCH_SERVER_CMD の起動コマンドを記録" test -n "${srv_cmd}"
mkdir -p "${TMP}/home/fandhe-backend"
t0=$SECONDS
# ssh と同じく標準出力をパイプで受け、パイプが閉じるまで待つ。背景のサーバが出力を握れば 6 秒待たされる
HOME="${TMP}/home" bash -c "${srv_cmd}" | cat >/dev/null
check "サーバの背景起動は即座に戻る（出力を握らない）" test $((SECONDS - t0)) -lt 4

# --- trap: 失敗・シグナル・期限切れでも必ず削除される ---
cleanup_seen() { grep -q 'instances delete fandhe-bench-rtest-server' "${LOG}"; }
cleanup_once() { test "$(grep -c 'instances delete fandhe-bench-rtest-server' "${LOG}")" -eq 1; }

reset
runner bash "${RUN}" run -- true >/dev/null 2>&1
check "run 成功時に削除と確認が走る" cleanup_seen
check "run 成功時 cleanup は 1 回" cleanup_once

reset
runner STUB_FAIL_ON="instances create fandhe-bench-rtest-client" bash "${RUN}" run -- true >/dev/null 2>&1
check "2 台目の作成失敗: 非 0 かつ削除が走る" test $? -ne 0
check "2 台目の作成失敗: 削除記録" cleanup_seen

# 作成直後の IAP 未伝播（最初の ssh が数回失敗）は待って成功する。待機上限 0 なら失敗する（#1130）
reset
runner STUB_SSH_FAIL_FIRST=2 BENCH_IAP_WAIT_SEC=30 BENCH_IAP_POLL_SEC=0 bash "${RUN}" run -- true >/dev/null 2>&1
check "IAP 未伝播: 待機すれば成功する" test $? -eq 0
reset
runner STUB_SSH_FAIL_FIRST=2 bash "${RUN}" run -- true >/dev/null 2>&1
check "IAP 未伝播: 待機上限 0 なら失敗し削除が走る" test $? -ne 0
check "IAP 未伝播: 失敗時の削除記録" cleanup_seen
# 待機の設定値は非負整数だけ許す（算術展開へ渡す前に拒否し、VM も作らない）
reset
inj="a[\$(touch ${TMP}/iap-inj)]"
runner BENCH_IAP_WAIT_SEC="${inj}" bash "${RUN}" run -- true >/dev/null 2>&1
check "IAP 待機: 不正値は拒否される" test $? -ne 0
check "IAP 待機: 不正値では VM を作らない" test "$(grep -c 'instances create' "${LOG}")" -eq 0
check "IAP 待機: 注入文字列は実行されない" test ! -e "${TMP}/iap-inj"
reset
runner BENCH_IAP_WAIT_SEC=99999 bash "${RUN}" run -- true >/dev/null 2>&1
check "IAP 待機: 上限超過は拒否される" test $? -ne 0

reset
runner STUB_FAIL_ON="compute ssh" bash "${RUN}" run -- true >/dev/null 2>&1
rc=$?
check "measure 失敗: 非 0" test "${rc}" -ne 0
check "measure 失敗: 削除記録" cleanup_seen

reset
runner STUB_FAIL_ON="--command=cd ~/fandhe-backend && BENCH_SERVER_IP" bash "${RUN}" run -- true >/dev/null 2>&1
check "計測コマンド失敗: 非 0" test $? -ne 0
check "計測コマンド失敗でも client.out を回収する" grep -q 'compute scp fandhe-bench-rtest-client:client.out' "${LOG}"

reset
runner BENCH_SERVER_PORT=8080 bash "${RUN}" run -- true >/dev/null 2>&1
check "BENCH_SERVER_PORT: 到達待ちが走る" grep -q '/dev/tcp/' "${LOG}"

reset
runner BENCH_SERVER_PORT=8080 STUB_FAIL_ON="/dev/tcp/" bash "${RUN}" run -- true >/dev/null 2>&1
check "サーバ未到達: 非 0" test $? -ne 0
check "サーバ未到達: クライアントのコマンドは走らない" bash -c "! grep -q 'BENCH_SERVER_IP=' '${LOG}'"
check "サーバ未到達: 削除記録" cleanup_seen

reset
runner_bg STUB_SLEEP_ON="compute ssh" bash "${RUN}" run -- true
pid=$!
sleep 2
kill -TERM "${pid}"
wait "${pid}"
check "SIGTERM: 143 で終了" test $? -eq 143
check "SIGTERM: 削除記録" cleanup_seen

reset
# shellcheck disable=SC2016
runner_bg STUB_SLEEP_ON="compute ssh" perl -e '$SIG{INT}="DEFAULT"; exec @ARGV' bash "${RUN}" run -- true
pid=$!
sleep 2
kill -INT "${pid}"
wait "${pid}"
check "SIGINT: 130 で終了" test $? -eq 130
check "SIGINT: 削除記録" cleanup_seen

reset
runner STUB_SLEEP_ON="compute ssh" BENCH_WATCHDOG_SECONDS=2 bash "${RUN}" run -- true >/dev/null 2>&1
check "watchdog 期限切れ: 143 で終了" test $? -eq 143
check "watchdog 期限切れ: 削除記録" cleanup_seen

# --- 後始末の途中失敗（bash の版によらない）: 完走しなければ非 0 と警告。1 段が異常終了しても残存確認へ進む ---
# 複製した benches/infra に異常終了を差し込む。本番のコードにはテスト用の抜け道を置かない
inject() { # <名前> <ファイル> <差し込む先の行の正規表現> <差し込む行>
  local d="${TMP}/inj-$1"
  mkdir -p "${d}/benches/lib"
  cp -R "${ROOT}/benches/infra" "${d}/benches/infra"
  cp "${ROOT}/benches/lib/safe-out.sh" "${d}/benches/lib/"
  awk -v re="$3" -v ins="$4" '{ print } $0 ~ re { print ins; n++ } END { exit n != 1 }' "${ROOT}/benches/infra/$2" >"${d}/benches/infra/$2"
}
run_injected() { # <名前> [env...]
  local d="${TMP}/inj-$1"
  shift
  reset
  err="$(runner BENCH_GIT_REF=0123456789abcdef0123456789abcdef01234567 "$@" bash "${d}/benches/infra/run.sh" run -- true 2>&1 >/dev/null)"
  rc=$?
}
nonzero_and_warned() { [[ "${rc}" -ne 0 && "${err}" == *"後始末が完走していません（$1"* ]]; }
nonzero_and_deleted() { [[ "${rc}" -ne 0 ]] && grep -q 'instances delete' "${LOG}"; }
# 差し込みなしの複製は成功する（下の非 0 が複製の不備によるものでないことの確認）。複製は git の外なので origin を渡す
export GIT_DIR
GIT_DIR="$(git -C "${ROOT}" rev-parse --absolute-git-dir)"
check "差し込み: 複製を作れる（なし）" inject none lib/gcp.sh '^bi_destroy_run\(\)' '  :'
run_injected none
check "差し込みなしの複製: rc 0" test "${rc}" -eq 0
# shellcheck disable=SC2016 # 差し込んだ先で展開させる
check "差し込み: 複製を作れる（削除の途中の未定義変数）" inject unbound lib/gcp.sh '^bi_destroy_run\(\)' '  : "${__bi_injected_unset}"'
run_injected unbound
check "後始末の途中で未定義変数: VM は作られている" grep -q 'instances create' "${LOG}"
check "後始末の途中で未定義変数: 非 0" test "${rc}" -ne 0
check "後始末の途中で未定義変数: 完走していないと警告する" grep -q '後始末が完走していません（資源の削除' <<<"${err}"
check "後始末の途中で未定義変数: 残存確認へ進む（作成前と後の 2 回）" test "$(grep -c 'instances list' "${LOG}")" -eq 2
check "差し込み: 複製を作れる（削除の途中の exit 0）" inject exit0 lib/gcp.sh '^bi_destroy_run\(\)' '  exit 0'
run_injected exit0
check "後始末の途中で exit 0: 非 0 と警告" nonzero_and_warned "資源の削除"
check "差し込み: 複製を作れる（残存確認の途中の exit 0）" inject verify0 run.sh '^cmd_verify\(\)' '  exit 0'
run_injected verify0
check "残存確認の途中で exit 0: 非 0 と警告" nonzero_and_warned "残存確認"
check "差し込み: 複製を作れる（計測の途中の exit 0）" inject main0 run.sh '^cmd_measure\(\)' '  exit 0'
run_injected main0
check "計測の途中で exit 0: 成功と扱わず、削除もする" nonzero_and_deleted
unset GIT_DIR

reset
env PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" BENCH_INFRA_OUT_BASE="${OUTB}" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b \
  BENCH_RUN_ID=rtest BENCH_IAP_WAIT_SEC=0 STUB_SLEEP_ON="instances delete" bash "${RUN}" run -- true >/dev/null 2>"${TMP}/intr.err" &
pid=$!
for _ in $(seq 1 100); do grep -q 'instances delete' "${LOG}" && break; sleep 0.1; done
kill -TERM "${pid}"
wait "${pid}"
check "後始末の最中の SIGTERM: 143 で終了" test $? -eq 143
check "後始末の最中の SIGTERM: 中断を警告する" grep -q '後始末が中断されました' "${TMP}/intr.err"

# --- bash 3.2（macOS 標準の /bin/bash）: 資源を作る前に拒否し、削除と残存確認は完走する ---
if [[ -n "${BASH_OLD}" ]]; then
  for sub in create "run -- true" "--dry-run run -- true"; do
    reset
    # shellcheck disable=SC2086 # サブコマンドを語に分けて渡す
    err="$(runner "${BASH_OLD}" "${RUN}" ${sub} 2>&1 >/dev/null)"
    rc=$?
    check "bash 3.2: ${sub} は exit 2" test "${rc}" -eq 2
    check "bash 3.2: ${sub} は版を示すエラーを出す" grep -q 'bash 4.4 以上が必要です' <<<"${err}"
    check "bash 3.2: ${sub} は gcloud を呼ばない" test ! -s "${LOG}"
  done
  reset
  : >"${LOG}.vms"
  runner "${BASH_OLD}" "${RUN}" destroy rtest >/dev/null 2>&1
  check "bash 3.2: destroy は rc 0" test $? -eq 0
  check "bash 3.2: destroy は VM を zone 付きで削除する" grep -q 'instances delete fandhe-bench-rtest-server --zone asia-northeast1-b' "${LOG}"
  runner "${BASH_OLD}" "${RUN}" verify-clean rtest >/dev/null 2>&1
  check "bash 3.2: 削除後の verify-clean は rc 0" test $? -eq 0
  reset
  runner "${BASH_OLD}" "${RUN}" destroy rtest >/dev/null 2>&1
  check "bash 3.2: destroy は対象 0 件でも完走する" test $? -eq 0
  reset
  runner "${BASH_OLD}" "${RUN}" --dry-run detach rtest job -- echo "a'b 日本" >"${TMP}/old-detach.out" 2>/dev/null
  check "bash 3.2: --dry-run detach は rc 0" test $? -eq 0
  check "bash 3.2: --dry-run detach の日本語が化けない" grep -q 'ジョブ job の状態が既にあります' "${TMP}/old-detach.out"
  iconv -f UTF-8 -t UTF-8 "${TMP}/old-detach.out" >/dev/null 2>&1
  check "bash 3.2: --dry-run detach の出力は正しい UTF-8" test $? -eq 0
  # shellcheck disable=SC2016 # 起動先の bash で展開させる
  check "bash 3.2: 引用した引数をシェルへ戻すと元の引数になる" "${BASH_OLD}" -c 'source "$1"; shift
    out="$(bi_quote "$@")"; eval "set -- \"\$#\" \"\$@\" $out"; n=$1; shift
    (($# == 2 * n)) || exit 1; for ((i = 1; i <= n; i++)); do j=$((n + i)); [[ "${!i}" == "${!j}" ]] || exit 1; done' \
    _ "${ROOT}/benches/infra/lib/gcp.sh" plain "a'b" 'a\b $x "q" &' "" $'日本\n語'
  # 所有者指定（create・run の後始末）の経路は入口が拒否するため、lib を直接呼ぶ
  # shellcheck disable=SC2016 # 起動先の bash で展開させる
  owned_destroy() {
    runner "${BASH_OLD}" -c 'set -euo pipefail; source "$1/gcp.sh"; source "$1/safety.sh"; bi_load_config
      bi_cleanup_step t d bi_destroy_run rtest o1 && bi_cleanup_step t v bi_count_leftovers rtest && echo finished' _ "${ROOT}/benches/infra/lib" 2>/dev/null
  }
  reset
  : >"${LOG}.vms"
  check "bash 3.2: 所有者指定の削除と残存確認が完走する" test "$(owned_destroy)" = finished
  check "bash 3.2: 所有者指定の削除は VM を削除する" grep -q 'instances delete fandhe-bench-rtest-server --zone asia-northeast1-b' "${LOG}"
  check "bash 3.2: 所有者指定のディスク検索は VM のゾーンに限る" grep -q 'disks list --zones=asia-northeast1-b --filter=name="fandhe-bench-rtest-server"' "${LOG}"
  reset
  check "bash 3.2: 所有者指定で VM が 0 件でも完走する" test "$(owned_destroy)" = finished
  # 3.2 では異常終了したサブシェルの終了コードが 0 になりうる。それでも完走と見なさない
  # shellcheck disable=SC2016 # 起動先の bash で展開させる
  out="$("${BASH_OLD}" -c 'source "$1"; f() { : "$nope_unset"; }; bi_cleanup_step t s f 2>/dev/null; echo "rc=$?"' _ "${ROOT}/benches/infra/lib/safety.sh")"
  check "bash 3.2: 段の異常終了を失敗と扱う" test "${out}" = "rc=1"
else
  echo "SKIP: bash 3.2 の検査（/bin/bash が 3.x ではない）"
fi

# --- verify-clean / destroy ---
reset
runner STUB_LEFTOVER=1 bash "${RUN}" verify-clean rtest >/dev/null 2>&1
check "verify-clean: 残存ありで exit 1" test $? -eq 1
reset
runner bash "${RUN}" verify-clean rtest >/dev/null 2>&1
check "verify-clean: 0 件で exit 0" test $? -eq 0
reset
runner bash "${RUN}" verify-clean --all >/dev/null 2>&1
check "verify-clean --all: 0 件で exit 0" test $? -eq 0
# 一覧の取得失敗（認証切れ等）を 0 件として扱わない（#1090 の実機で認証が切れた）
for kind in "instances list" "disks list" "addresses list" "resource-policies list"; do
  reset
  runner STUB_FAIL_ON="${kind}" bash "${RUN}" verify-clean rtest >/dev/null 2>&1
  check "verify-clean: ${kind} の失敗は非 0（fail-closed）" test $? -ne 0
  reset
  runner STUB_FAIL_ON="${kind}" bash "${RUN}" verify-clean --all >/dev/null 2>&1
  check "verify-clean --all: ${kind} の失敗は非 0（fail-closed）" test $? -ne 0
done
reset
err="$(runner STUB_FAIL_ON="instances list" bash "${RUN}" destroy rtest 2>&1 >/dev/null)"
check "destroy: 検索失敗時に「VM はありません」と言わない" bash -c "! grep -q 'VM はありません' <<<\"\${1}\"" _ "${err}"

# --- measure の出力回収の失敗を成功扱いしない・前回の出力を残さない ---
OUTD="${OUTB}/rtest"
reset
mkdir -p "${OUTD}" && echo stale >"${OUTD}/client.out" && echo stale >"${OUTD}/server.log"
runner STUB_CREATED_AGO=13400 STUB_FAIL_ON="compute scp fandhe-bench-rtest-client:client.out" bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "measure: client.out を回収できなければ非 0" test $? -ne 0
check "measure: 前回の client.out を残さない" test ! -e "${OUTD}/client.out"
reset
runner STUB_CREATED_AGO=13400 BENCH_SERVER_CMD='true' STUB_FAIL_ON="compute scp fandhe-bench-rtest-server:server.log" bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "measure: サーバコマンドありで server.log を回収できなければ非 0" test $? -ne 0
reset
runner STUB_CREATED_AGO=13400 STUB_FAIL_ON="compute scp fandhe-bench-rtest-server:server.log" bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "measure: サーバコマンドなしなら server.log が無くても成功" test $? -eq 0
rm -rf "${OUTD}"

# --- 回収先の隔離: 既定の benches/out/infra/<run-id> に触れない（PR #1192 のレビュー指摘） ---
reset
runner STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "BENCH_INFRA_OUT_BASE: 指定先へ回収する" test -d "${OUTB}/rtest"
check "既定の回収先（benches/out/infra/rtest）を作成・変更・削除しない（全テスト通し）" test "$(snap_real)" = "${REAL_BEFORE}"
reset
runner BENCH_INFRA_OUT_BASE="relative/out" STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "BENCH_INFRA_OUT_BASE: 相対パスは exit 2" test $? -eq 2
reset
runner BENCH_INFRA_OUT_BASE="${TMP}/../x" STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "BENCH_INFRA_OUT_BASE: .. を含むパスは exit 2" test $? -eq 2
reset
: >"${LOG}.vms"
runner bash "${RUN}" destroy rtest >/dev/null 2>&1
check "destroy: 見つけた VM を zone 付きで削除" grep -q 'instances delete fandhe-bench-rtest-server --zone asia-northeast1-b' "${LOG}"
reset
runner bash "${RUN}" destroy rtest >/dev/null 2>&1
check "destroy は対象 0 件でも成功（冪等）" test $? -eq 0

# --- PMU（#1214）---
out="$(PATH="/usr/bin:/bin" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b BENCH_RUN_ID=rtest \
  BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=standard "${BASH_NEW}" "${RUN}" --dry-run create 2>&1)"
check "PMU: サーバの作成にだけフラグが付く" test "$(grep -c -- '--performance-monitoring-unit standard' <<<"${out}")" -eq 1
check "PMU: フラグはサーバの create 行" grep -q 'instances create fandhe-bench-rtest-server.*--performance-monitoring-unit standard' <<<"${out}"
out="$(PATH="/usr/bin:/bin" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b BENCH_RUN_ID=rtest \
  BENCH_GCP_CLIENT_MACHINE=c4-standard-16 BENCH_GCP_CLIENT_PMU=architectural "${BASH_NEW}" "${RUN}" --dry-run create 2>&1)"
check "PMU: クライアント側の指定は client の create 行" grep -q 'instances create fandhe-bench-rtest-client.*--performance-monitoring-unit architectural' <<<"${out}"
check "PMU: 未指定ならサーバ行に付かない" bash -c "! grep 'instances create fandhe-bench-rtest-server' <<<\"\${1}\" | grep -q performance" _ "${out}"
out="$(PATH="/usr/bin:/bin" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b BENCH_RUN_ID=rtest "${BASH_NEW}" "${RUN}" --dry-run run -- echo hi 2>&1)"
check "既定: PMU フラグも taskset も出ない" bash -c "! grep -qE 'performance-monitoring|taskset' <<<\"\${1}\"" _ "${out}"
rej "PMU: C3 との組み合わせ" BENCH_GCP_SERVER_PMU=standard
rej "PMU: enhanced" BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=enhanced
rej "PMU: 大文字" BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=STANDARD
rej "PMU: 注入" BENCH_GCP_SERVER_MACHINE=c4-standard-8 'BENCH_GCP_SERVER_PMU=standard;rm'
rej "PMU: クライアントが C3" BENCH_GCP_CLIENT_PMU=standard

# --- CPU 固定（#1214）---
rej "CPU: サーバ 8（範囲外）" BENCH_SERVER_CPUS=8
rej "CPU: 逆順の範囲" BENCH_SERVER_CPUS=3-1
rej "CPU: 空要素" BENCH_SERVER_CPUS=0,,1
rej "CPU: 負数" BENCH_SERVER_CPUS=-1
rej "CPU: 文字" BENCH_SERVER_CPUS=a
rej "CPU: 注入" 'BENCH_SERVER_CPUS=0-1;rm'
rej "CPU: 先頭 0 の範囲外（08-09）" BENCH_SERVER_CPUS=08-09
rej "CPU: C3 クライアントで 8" BENCH_CLIENT_CPUS=8
reset
runner BENCH_CLIENT_CPUS=15 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 bash "${RUN}" create >/dev/null 2>&1
check "CPU: C4 16 vCPU のクライアントで 15 は受理" test $? -eq 0
reset
runner BENCH_SERVER_CPUS=00-07 bash "${RUN}" create >/dev/null 2>&1
check "CPU: 先頭 0 付きでも範囲内なら受理" test $? -eq 0

reset
rm -f "${LOG}.taskset"
runner STUB_CREATED_AGO=13400 BENCH_SERVER_CPUS=0-1 BENCH_CLIENT_CPUS=2,3 BENCH_SERVER_CMD='sleep 6' STUB_PMU_OBSERVED= \
  bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "CPU 固定: measure 成功" test $? -eq 0
check "CPU 固定: サーバ起動が taskset 付き" grep -q 'nohup taskset -c 0-1 bash -lc' "${LOG}"
check "CPU 固定: クライアントが timeout の内側で taskset 付き" grep -Eq 'timeout --kill-after=30s [0-9]+s taskset -c 2,3 bash -lc' "${LOG}"
check "CPU 固定: env-manifest もサーバ側で固定" grep -q 'taskset -c 0-1 bash benches/lib/env-manifest.sh' "${LOG}"
check "CPU 固定: env-manifest もクライアント側で固定" grep -q 'taskset -c 2,3 bash benches/lib/env-manifest.sh' "${LOG}"
srv_cmd="$(grep -- '--command=cd ~/fandhe-backend' "${LOG}" | grep nohup | head -1)"
srv_cmd="${srv_cmd#*--command=}"
t0=$SECONDS
HOME="${TMP}/home" PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" bash -c "${srv_cmd}" | cat >/dev/null
check "CPU 固定: サーバの背景起動は即座に戻る" test $((SECONDS - t0)) -lt 4
sleep 1
check "CPU 固定: 偽 taskset が -c 0-1 を受けた" grep -q 'taskset -c 0-1 bash' "${LOG}.taskset"

# --- 設定ダンプ（#1214）---
reset
rm -rf "${OUTB}/rtest"
runner STUB_CREATED_AGO=13400 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
cfg="${OUTB}/rtest/infra-config.json"
check "設定ダンプが書かれる" test -f "${cfg}"
cfgq() { python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "${cfg}" "$1"; }
check "設定ダンプ: 既定では pinning が null" test "$(cfgq 'd["cpu_pinning"]["server"]')" = None
check "設定ダンプ: 既定では PMU 要求が null・実測は none" test "$(cfgq 'd["pmu"]["server"]["requested"], d["pmu"]["server"]["observed"]')" = "(None, 'none')"
check "設定ダンプ: プロジェクト ID と IP を含まない" bash -c "! grep -qE 'example-proj|10\.0\.0\.2' '${cfg}'"
reset
runner STUB_CREATED_AGO=13400 BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=standard STUB_PMU_OBSERVED=STANDARD \
  BENCH_SERVER_CPUS=0-3 bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "PMU 実測が一致すれば成功" test $? -eq 0
check "設定ダンプ: マシン種は VM の実測値" test "$(cfgq 'd["server_machine"]')" = c3-standard-8
check "設定ダンプ: 指定が反映される" test "$(cfgq 'd["pmu"]["server"]["observed"], d["cpu_pinning"]["server"], d["cpu_pinning"]["scope"]')" = "('standard', '0-3', 'measure')"
reset
runner STUB_CREATED_AGO=13400 BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=standard STUB_PMU_OBSERVED= \
  bash "${RUN}" measure rtest -- true >/dev/null 2>&1
check "PMU 実測が一致しなければ非 0" test $? -ne 0
check "PMU 不一致: bootstrap より前に失敗する" bash -c "! grep -q 'bootstrap.sh' '${LOG}'"
check "PMU 不一致: クライアントのコマンドを実行しない" bash -c "! grep -q 'BENCH_SERVER_IP=' '${LOG}'"
rm -rf "${OUTB}/rtest"
out="$(runner STUB_CREATED_AGO=13400 bash "${RUN}" --dry-run measure rtest -- true 2>&1)"
check "dry-run は設定ダンプを作らない" test ! -e "${OUTB}/rtest/infra-config.json"

# --- 未知サブコマンド・budget-alert ---
runner bash "${RUN}" bogus >/dev/null 2>&1
check "未知サブコマンドは exit 2" test $? -eq 2
reset
out="$(runner BENCH_GCP_BILLING_ACCOUNT=ABCDEF-123456-ABCDEF bash "${RUN}" budget-alert 2>&1)"
check "budget-alert は既定で表示のみ" grep -q 'budget-amount=50USD' <<<"${out}"
check "budget-alert は既定で gcloud を呼ばない" test ! -s "${LOG}"
runner BENCH_GCP_BILLING_ACCOUNT=ABCDEF-123456-ABCDEF bash "${RUN}" budget-alert --aply >/dev/null 2>&1
check "budget-alert の未知引数は exit 2" test $? -eq 2

# --- 秘密情報・静的検査 ---
check "秘密のパターンがリポジトリにない" test -z "$(grep -rEn -e '-----BEGIN [A-Z ]*PRIVATE KEY-----' -e '"type": *"service_account"' -e 'AIza[0-9A-Za-z_-]{35}' -e 'ya29\.' -e 'ghp_[A-Za-z0-9]{20}' "${ROOT}/benches/infra" || true)"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck 警告 0" shellcheck -x "${RUN}" "${ROOT}/benches/infra/lib/gcp.sh" "${ROOT}/benches/infra/lib/safety.sh" "${ROOT}/benches/infra/remote/bootstrap.sh" "${ROOT}/benches/infra/remote/detach.sh" "${ROOT}/benches/infra/remote/detach-status.sh" "${BASH_SOURCE[0]}"
else
  echo "SKIP: shellcheck 未導入（brew install shellcheck 等で導入）"
fi

check "ssh・scp を直接呼んでいない" test ! -e "${TMP}/real-ssh"

echo "== PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

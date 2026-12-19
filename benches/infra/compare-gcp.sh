#!/usr/bin/env bash
# bench-compare.sh を手元から GCP の使い捨て VM で 1 回回し、結果の履歴を保存する（イシュー #1171）。
# 手動実行専用。GitHub Actions・定期実行には配線しない。使い方・費用・保存先は benches/infra/README.md。
#
# 使い方: compare-gcp.sh [--dry-run] [--smoke]
#   --smoke  2 対象・RUNS=3・DURATION=5s で短く通す（oha・ポート・パス・保存経路の確認用。履歴には保存しない）
# 必須環境変数: BENCH_GCP_PROJECT / BENCH_GCP_ZONE（run.sh と同じ。既定値なし）
# 任意:
#   BENCH_GIT_REF            計測する push 済みの 40 桁 SHA（既定: HEAD）
#   BENCH_COMPARE_RAW_DIR    未加工の回収物の保存先（リポジトリ外の絶対パス。既定: ~/.local/share/fandhe-bench-compare）
#   BENCH_COMPARE_HISTORY    1（既定）なら匿名化した JSON を benches/reports/data/compare-gcp/ へ置く。0 で置かない
#   BENCH_COMPARE_NAT        1（既定）なら Cloud Router + NAT をこの実行用に作り、終了時に消す
#                            （BENCH_GCP_EXTERNAL_IP=none の VM が apt・GitHub・crates.io へ出るため）。0 なら作らない
#   BENCH_COMPARE_DEADLINE_MIN  手元の期限（分、既定 170。VM の上限寿命 BENCH_GCP_MAX_RUN_DURATION より短くする）
#   RUNS / DURATION / CONNECTIONS  bench-compare.sh の既定（5 / 15s / 128）を継承
# 終了コード: 0 成功 / 1 計測失敗・保存失敗・資源が残存 / 2 入力・前提エラー
#
# 確実な停止: 作成より前に trap を張り、成功・失敗・Ctrl-C・期限切れのいずれでも
# 回収 -> VM 削除 -> NAT・Router 削除 -> 残存 0 件の確認を行う。確認に失敗した場合（list の失敗を含む）は非 0 で終了する。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/safety.sh
source "$SCRIPT_DIR/lib/safety.sh"
bi_require_bash compare-gcp
RUN_SH="${BENCH_COMPARE_RUN_SH:-$SCRIPT_DIR/run.sh}" # セルフテストが差し替える
JOB="compare"

log() { printf '[compare-gcp] %s\n' "$*" >&2; }
die() {
  local code="$1"
  shift
  printf '[compare-gcp] エラー: %s\n' "$*" >&2
  exit "$code"
}

DRY=0
SMOKE=0
PUBLISH_FROM=""
for a in "$@"; do
  case "$a" in
    --dry-run) DRY=1 ;;
    --smoke) SMOKE=1 ;;
    --publish-from=*) PUBLISH_FROM="${a#*=}" ;;
    -h | --help) sed -n '2,20p' "$0" >&2; exit 2 ;;
    *) die 2 "不明な引数: $a" ;;
  esac
done

: "${BENCH_GCP_PROJECT:?BENCH_GCP_PROJECT が未設定です}"
: "${BENCH_GCP_ZONE:?BENCH_GCP_ZONE が未設定です}"
# 検査用の正規表現へそのまま展開されるため、run.sh（lib/gcp.sh）と同じ許可リストで先に検証する
[[ "$BENCH_GCP_PROJECT" =~ ^[a-z][a-z0-9-]{4,28}[a-z0-9]$ ]] || die 2 "BENCH_GCP_PROJECT の形式が不正です"
[[ "$BENCH_GCP_ZONE" =~ ^[a-z]+-[a-z]+[0-9]+-[a-z]$ ]] || die 2 "BENCH_GCP_ZONE の形式が不正です"
[[ "${BENCH_GCP_NETWORK:-default}" =~ ^[a-z]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die 2 "BENCH_GCP_NETWORK の形式が不正です"
REGION="${BENCH_GCP_ZONE%-*}"
NAT="${BENCH_COMPARE_NAT:-1}"
HISTORY="${BENCH_COMPARE_HISTORY:-1}"
RAW_BASE="${BENCH_COMPARE_RAW_DIR:-$HOME/.local/share/fandhe-bench-compare}"
DEADLINE_MIN="${BENCH_COMPARE_DEADLINE_MIN:-170}"
HIST_BASE="${BENCH_COMPARE_HISTORY_DIR:-$REPO_ROOT/benches/reports/data/compare-gcp}" # 後者の上書きはセルフテスト用
NET="${BENCH_GCP_NETWORK:-default}"
export BENCH_GCP_MAX_RUN_DURATION="${BENCH_GCP_MAX_RUN_DURATION:-3h}" # 必ず短い上限寿命を付ける（run.sh の既定 4h より短く）
export BENCH_GCP_SINGLE_VM=1 # server と oha を同一 VM で動かすため、クライアント VM は作らない
export BENCH_RUN_TIMEOUT="${BENCH_RUN_TIMEOUT:-165m}"
[[ "$RAW_BASE" == /* && "$RAW_BASE" != *..* ]] || die 2 "BENCH_COMPARE_RAW_DIR は .. を含まない絶対パスにしてください"
# シンボリックリンク経由の脱出を防ぐため、実パスへ正規化してから、リポジトリ自体・配下の両方を拒否する
RAW_CREATED=0
[[ -d "$RAW_BASE" ]] || RAW_CREATED=1
mkdir -p "$RAW_BASE" || die 2 "BENCH_COMPARE_RAW_DIR を作れません"
RAW_REAL="$(cd "$RAW_BASE" && pwd -P)" || die 2 "BENCH_COMPARE_RAW_DIR を解決できません"
REPO_REAL="$(cd "$REPO_ROOT" && pwd -P)"
if [[ "$RAW_REAL" == "$REPO_REAL" || "$RAW_REAL" == "$REPO_REAL"/* ]]; then
  ((!RAW_CREATED)) || rmdir "$RAW_BASE" 2>/dev/null || true
  die 2 "BENCH_COMPARE_RAW_DIR はリポジトリの外にしてください"
fi
RAW_BASE="$RAW_REAL"
[[ "$DEADLINE_MIN" =~ ^[1-9][0-9]{0,3}$ ]] || die 2 "BENCH_COMPARE_DEADLINE_MIN が不正です"
# 待ち秒数（BENCH_COMPARE_{BOOT,POLL}_SEC はセルフテスト専用の上書き。通常は設定しない）
BOOT_SEC="${BENCH_COMPARE_BOOT_SEC:-90}"
POLL_SEC="${BENCH_COMPARE_POLL_SEC:-120}"
[[ "$BOOT_SEC" =~ ^[0-9]{1,4}$ && "$POLL_SEC" =~ ^[1-9][0-9]{0,3}$ ]] || die 2 "待ち秒数が不正です"
DEADLINE_SEC="${BENCH_COMPARE_DEADLINE_SEC:-$((DEADLINE_MIN * 60))}" # BENCH_COMPARE_DEADLINE_SEC はセルフテスト専用
[[ "$DEADLINE_SEC" =~ ^[1-9][0-9]{0,6}$ ]] || die 2 "期限が不正です"
[[ "$NAT" =~ ^[01]$ && "$HISTORY" =~ ^[01]$ ]] || die 2 "BENCH_COMPARE_NAT / BENCH_COMPARE_HISTORY は 0 か 1 です"

SHA="${BENCH_GIT_REF:-$(git -C "$REPO_ROOT" rev-parse HEAD)}"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || die 2 "BENCH_GIT_REF は 40 桁の SHA にしてください"
export BENCH_GIT_REF="$SHA"
if ((!DRY)) && [[ "${BENCH_COMPARE_TEST_SKIP_PUSH_CHECK:-0}" != 1 ]]; then # 後者はセルフテスト専用
  # VM は GitHub から clone する。push 済みでなければ別の木を測ってしまうため拒否する
  [[ -n "$(git -C "$REPO_ROOT" branch -r --contains "$SHA" 2>/dev/null)" ]] ||
    die 2 "commit ${SHA} は origin に push されていません。push してから実行してください"
fi

if ((SMOKE)); then
  export RUNS="${RUNS:-3}" DURATION="${DURATION:-5s}" COMPARE_ONLY="${COMPARE_ONLY:-axum fandhe-backend}"
  HISTORY=0
fi

RUN_ID="r$(date +%Y%m%d-%H%M%S)-$(LC_ALL=C od -An -N2 -tx1 /dev/urandom | tr -d ' \n')"
export BENCH_RUN_ID="$RUN_ID"
DAY="$(date -u +%Y%m%d)"
STAMP="${DAY}-${SHA:0:12}"
WORK="$(mktemp -d)"
NAT_MINE=0
ROUTER_MINE=0
DONE=0
COMPLETED=0 # 最後まで進んだら 1。途中で異常終了したのに rc=0 になる場合を成功と扱わない

# 時間上限（強制終了つき）を付ける外部コマンドの実行。後始末の 1 つが止まっても、後続の削除と確認へ進むため。
# timeout が無ければ作成前に拒否する（後始末に上限を付けられない環境では始めない）
if command -v timeout >/dev/null 2>&1; then TMO=timeout; elif command -v gtimeout >/dev/null 2>&1; then TMO=gtimeout; else TMO=""; fi
[[ -n "$TMO" || "${BENCH_COMPARE_TEST_NO_TIMEOUT_OK:-0}" == 1 ]] || die 2 "timeout（coreutils）が必要です"
CLEAN_TMO="${BENCH_COMPARE_CLEANUP_TIMEOUT_SEC:-600}" # 後始末の各コマンドの上限（セルフテストは短く上書き）
[[ "$CLEAN_TMO" =~ ^[1-9][0-9]{0,4}$ ]] || die 2 "後始末の上限秒が不正です"
gc() { gcloud --project "$BENCH_GCP_PROJECT" --quiet "$@"; }
infra() { bash "$RUN_SH" "$@"; }
# 後始末用: 上限（30 秒の猶予後に KILL）つきで実行する
cgc() { "$TMO" --kill-after=30 "$CLEAN_TMO" gcloud --project "$BENCH_GCP_PROJECT" --quiet "$@"; }
cinfra() { "$TMO" --kill-after=30 "$CLEAN_TMO" bash "$RUN_SH" "$@"; }

# 匿名化した履歴（リポジトリ内）を置く。許可リストの JSON・Markdown だけを、秘密情報の検査を通ってから置く
# 引数: <回収物のディレクトリ（compare-out の中身）>
publish_history() {
  local src="$1" dest stage pat f stamp
  [[ -f "$src/run-config.json" ]] || die 2 "回収物に run-config.json がありません: ${src}"
  stamp="$(jq -r '"\(.date_utc)-\(.git_sha[0:12])"' "$src/run-config.json")"
  [[ "$stamp" =~ ^[0-9]{8}-[0-9a-f]{12}$ ]] || die 2 "run-config.json の日付・SHA が不正です"
  dest="$HIST_BASE/$stamp"
  [[ ! -e "$dest" ]] || dest="${dest}-$$"
  # 回収物の build-profile.json に記録された commit と run-config.json の SHA が一致しなければ拒否する
  [[ "$(jq -r '.git_sha' "$src/run-config.json")" == "$(jq -r '.git.commit' "$src/build-profile.json")" ]] ||
    die 2 "run-config.json の SHA が build-profile.json の commit と一致しません"
  stage="$WORK/stage"
  mkdir -p "$stage/results"
  cp "$src"/results/*.json "$stage/results/"
  for f in env-manifest.json build-profile.json job-config.json compare.md; do cp "$src/$f" "$stage/$f"; done
  # 計測時のメタデータは未加工の回収物に保存済みのものを使う（再公開時も実データと一致させる）
  [[ -f "$src/run-config.json" ]] || die 2 "回収物に run-config.json がありません: ${src}"
  cp "$src/run-config.json" "$stage/run-config.json"
  # footprint の JSON は計測したバイナリの絶対パスを持つ。VM のユーザー名を含むため、リポジトリ相対へ置き換える
  find "$stage" -name '*.json' -exec sed -E -i.bak 's#/home/[^/"]+/fandhe-backend/##g' {} +
  find "$stage" -name '*.bak' -delete
  # fail-closed の検査: 識別子・内部アドレス・ホームのパスが 1 つでもあれば置かない
  pat="/home/|/Users/|fandhe-bench-r[0-9]{8}|r[0-9]{8}-[0-9]{6}-[0-9a-f]{4}|${BENCH_GCP_PROJECT}|(^|[^0-9.])10\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}|192\.168\.|@[A-Za-z0-9.-]+\.[a-z]{2,}"
  # grep の終了コード 1（一致なし）だけを許可する。0（一致）も 2（実行エラー）も置かずに失敗する
  local grc=0
  grep -rEq -- "$pat" "$stage" >/dev/null 2>&1 || grc=$?
  if ((grc != 1)); then
    ((grc != 0)) || grep -rEl -- "$pat" "$stage" | sed "s#^$stage/##" >&2
    die 1 "履歴に識別子らしき文字列が含まれる、または検査が実行できないため、リポジトリへは置きません（grep rc=${grc}）"
  fi
  mkdir -p "$(dirname "$dest")"
  cp -R "$stage" "$dest"
  log "匿名化した履歴を置きました: ${dest}（コミットは手動）"
}

# 既に回収済みの未加工ディレクトリから、履歴の置き直しだけを行う（GCP には触れない）
if [[ -n "$PUBLISH_FROM" ]]; then
  [[ -d "$PUBLISH_FROM/results" ]] || die 2 "回収物のディレクトリではありません: ${PUBLISH_FROM}"
  publish_history "$PUBLISH_FROM"
  rm -rf "$WORK"
  exit 0
fi

if ((DRY)); then
  log "dry-run: 実行内容だけ表示します（gcloud は呼びません）"
  log "run-id=${RUN_ID} sha=${SHA} smoke=${SMOKE} nat=${NAT} history=${HISTORY} 上限寿命=${BENCH_GCP_MAX_RUN_DURATION}"
  for s in "create" "prepare ${RUN_ID}" "detach ${RUN_ID} ${JOB} -- bash benches/infra/remote/compare-job.sh" \
    "status ${RUN_ID} ${JOB}（完了まで定期確認）" "get ${RUN_ID} compare-out.tar <手元>" "destroy ${RUN_ID}" "verify-clean ${RUN_ID}"; do
    log "  run.sh ${s}"
  done
  rm -rf "$WORK"
  exit 0
fi

# 残存の確認。run-id の資源・purpose ラベルの資源に加え、プロジェクト内の VM・ディスク・外部 IP（NAT 自動割当を除く）・
# ルータ・近接配置ポリシーが 0 件であることを確かめる。list の失敗は「残っている」として扱う。
verify_zero() {
  local bad=0 out kind
  cinfra verify-clean "$RUN_ID" || bad=1
  cinfra verify-clean --all || bad=1
  for kind in instances disks addresses resource-policies routers; do
    if [[ "$kind" == addresses ]]; then
      out="$(cgc compute addresses list --filter='NOT purpose=NAT_AUTO' --format='value(name)' 2>/dev/null)" || {
        log "確認に失敗しました（${kind}）。残存ありとして扱います"
        bad=1
        continue
      }
    else
      out="$(cgc compute "$kind" list --format='value(name)' 2>/dev/null)" || {
        log "確認に失敗しました（${kind}）。残存ありとして扱います"
        bad=1
        continue
      }
    fi
    if [[ -n "$out" ]]; then
      log "残存 ${kind}: $(printf '%s' "$out" | grep -c .) 件"
      bad=1
    fi
  done
  return "$bad"
}

# 失敗時に、VM を消す前に VM 上のログを時間上限付きで回収する
save_failed_log() {
  "$TMO" --kill-after=30 120 bash "$RUN_SH" exec "$RUN_ID" -- bash -c 'tail -n 300 ~/detached/compare/out.log' >"$WORK/out.log" 2>/dev/null
  [[ -s "$WORK/out.log" ]] || return 0
  mkdir -p "$RAW_BASE/failed-$STAMP-$$" && cp "$WORK/out.log" "$RAW_BASE/failed-$STAMP-$$/out.log"
  log "失敗時の out.log を保存しました: $RAW_BASE/failed-$STAMP-$$/out.log"
}

# 作成に至らなかった場合は「見つからない」で失敗しうるため、削除の失敗では失敗を返さず、残存確認（verify_zero）で判定する
delete_nat() {
  ((!NAT_MINE)) || cgc compute routers nats delete bench-nat --router bench-router --region "$REGION" ||
    log "NAT の削除は失敗または対象なし（残存確認で判定します）"
  ((!ROUTER_MINE)) || cgc compute routers delete bench-router --region "$REGION" ||
    log "Router の削除は失敗または対象なし（残存確認で判定します）"
}

cleanup() {
  local rc=$?
  # EXIT trap の中で未定義変数を参照すると bash は rc=0 のまま終わるため、ここでは -u も外す（各段は bi_cleanup_step が -u を戻す）
  set +eu
  ((DONE)) && exit "$rc"
  DONE=1
  trap - EXIT
  trap 'bi_cleanup_interrupted compare-gcp 130' INT
  trap 'bi_cleanup_interrupted compare-gcp 143' TERM
  trap 'bi_cleanup_interrupted compare-gcp 129' HUP
  if ((rc == 0 && !COMPLETED)); then
    log "警告: 処理が途中で異常終了しました"
    rc=1
  fi
  kill "${WATCHDOG_PID:-}" 2>/dev/null
  log "後始末を実行します"
  if [[ -n "${CREATED:-}" ]]; then
    if ((rc != 0)) && [[ ! -s "$WORK/out.log" ]]; then
      bi_cleanup_step compare-gcp "失敗時のログ回収" save_failed_log
    fi
    bi_cleanup_step compare-gcp "VM の削除" cinfra destroy "$RUN_ID" || rc=$((rc == 0 ? 1 : rc))
  fi
  bi_cleanup_step compare-gcp "NAT・Router の削除" delete_nat || rc=$((rc == 0 ? 1 : rc))
  if bi_cleanup_step compare-gcp "残存確認" verify_zero; then
    log "残存資源 0 件を確認しました"
  else
    log "残存資源があります。手動で確認・削除してください"
    rc=$((rc == 0 ? 1 : rc))
  fi
  rm -rf "$WORK"
  exit "$rc"
}
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
trap cleanup EXIT

# 手元の期限を処理全体に適用する監視。prepare 内の apt・clone や status の ssh が止まっても、
# 期限で親へ TERM を送り、実行中の子プロセスも止めて後始末（cleanup）へ移す。
(
  sleep "$DEADLINE_SEC" &
  spid=$!
  trap 'kill "$spid" 2>/dev/null; exit 0' TERM
  wait "$spid"
  printf '[compare-gcp] 手元の期限（%s 秒）に達しました。中断して後始末へ移ります\n' "$DEADLINE_SEC" >&2
  # bash は前面の子プロセスが終わるまで trap を実行しないため、止まっている子孫（ssh 等。自分自身を除く）を先に止める
  me=$BASHPID # コマンド置換の外で保持する（置換内の BASHPID は別の値になる）
  tree() {
    local c
    for c in $(pgrep -P "$1" 2>/dev/null); do
      [[ "$c" == "$me" ]] && continue
      tree "$c"
      echo "$c"
    done
  }
  for c in $(tree "$$"); do kill -TERM "$c" 2>/dev/null; done
  kill -TERM "$$" 2>/dev/null
) &
WATCHDOG_PID=$!

# 開始前: 既存の資源があれば他の実行のものに触れず止まる（NAT・Router を含む）
CREATED=""
verify_zero || die 1 "開始前にプロジェクトへ資源が残っています。触れずに止めます"
if [[ "${BENCH_GCP_EXTERNAL_IP:-ephemeral}" == none && "$NAT" == 1 ]]; then
  # 作成結果が不明になりうる（通信断・期限切れ）ため、作成を試みる前に後始末の対象として記録する。
  # 開始前に 0 件を確認済みなので、同名の他者の資源を消すことはない
  ROUTER_MINE=1
  NAT_MINE=1
  gc compute routers create bench-router --network "$NET" --region "$REGION"
  gc compute routers nats create bench-nat --router bench-router --region "$REGION" \
    --auto-allocate-nat-external-ips --nat-all-subnet-ip-ranges
fi

START=$SECONDS
CREATED=1
infra create >/dev/null
log "VM の起動を待ちます（${BOOT_SEC} 秒）"
sleep "$BOOT_SEC"
# 作成直後は ssh が 255 で落ちることがあるため prepare は数回再試行する
ok=0
for i in 1 2 3 4; do
  if infra prepare "$RUN_ID"; then ok=1; break; fi
  log "prepare 失敗（${i}/4）。しばらく待って再試行"
  sleep "$BOOT_SEC"
done
((ok)) || die 1 "prepare に失敗しました"

env_args=()
for v in RUNS DURATION CONNECTIONS COMPARE_ONLY; do
  [[ -z "${!v:-}" ]] || env_args+=("$v=${!v}")
done
infra detach "$RUN_ID" "$JOB" -- env "${env_args[@]+"${env_args[@]}"}" bash benches/infra/remote/compare-job.sh

bad_ssh=0
while true; do
  ((SECONDS - START < DEADLINE_SEC)) || die 1 "手元の期限（${DEADLINE_MIN} 分）に達しました"
  sleep "$POLL_SEC"
  rc=0
  out="$(infra status "$RUN_ID" "$JOB" 2>&1)" || rc=$?
  if ((rc == 3)); then bad_ssh=0; continue; fi
  if grep -q '^state=' <<<"$out"; then
    bad_ssh=0
    if ((rc == 0)); then break; fi
    die 1 "VM 上の計測が失敗しました（$(grep -E '^(state|rc)=' <<<"$out" | tr '\n' ' ')）"
  fi
  bad_ssh=$((bad_ssh + 1))
  ((bad_ssh < 6)) || die 1 "状態を取得できません（6 回連続）"
done

infra get "$RUN_ID" compare-out.tar "$WORK/compare-out.tar"
# 回収物の検査: 通常ファイルとディレクトリのみ・許可パターンのみ・.. なし
listing="$(tar -tvf "$WORK/compare-out.tar")" || die 1 "回収した tar を読めません"
[[ -z "$(grep -Ev '^[-d]' <<<"$listing" || true)" ]] || die 1 "tar に通常ファイル・ディレクトリ以外が含まれます"
names="$(tar -tf "$WORK/compare-out.tar")" || die 1 "回収した tar を読めません"
bad="$(grep -Ev '^compare-out/?$|^compare-out/results/?$|^compare-out/(results/)?[A-Za-z0-9][A-Za-z0-9._-]*\.(json|md|txt)$' <<<"$names" || true)"
[[ -z "$bad" && "$names" != *..* ]] || die 1 "tar に許可外のパスが含まれます"
mkdir "$WORK/x" && tar -xf "$WORK/compare-out.tar" -C "$WORK/x" --no-same-owner

# 未加工のまま、リポジトリ外へ保存する
RAW="$RAW_BASE/$STAMP"
[[ ! -e "$RAW" ]] || RAW="$RAW_BASE/$STAMP-$$"
mkdir -p "$RAW"
cp -R "$WORK/x/compare-out/." "$RAW/"
jq -n --arg sm "${BENCH_GCP_SERVER_MACHINE:-c3-standard-8}" --arg img "${BENCH_GCP_IMAGE_FAMILY:-ubuntu-2404-lts-amd64}" \
  --arg max "$BENCH_GCP_MAX_RUN_DURATION" --arg sha "$SHA" --arg day "$DAY" \
  '{schema:"bench-compare-gcp/v1", date_utc:$day, git_sha:$sha, machine:$sm, image_family:$img, max_run_duration:$max,
    note:"単発。同一 VM・逐次実行。同日・同 VM の相対比較としてだけ読む"}' >"$RAW/run-config.json"
log "未加工の回収物を保存しました: $RAW"
# VM 上の実行ログも未加工側にだけ残す（ホームのパスを含むためリポジトリには置かない）
infra exec "$RUN_ID" -- bash -c 'cat ~/detached/compare/out.log' >"$RAW/job.log" 2>/dev/null || log "警告: 実行ログを回収できません"

if ((HISTORY)); then publish_history "$RAW"; fi
COMPLETED=1
log "計測は成功しました。後始末へ進みます"

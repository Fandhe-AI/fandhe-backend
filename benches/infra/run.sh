#!/usr/bin/env bash
# gcloud で計測用の 2 台構成（サーバ + 負荷生成機）を作り、測り、消す（イシュー #1077）。
# 手動実行専用。使い方・費用・前提は benches/infra/README.md。
# 終了コード: 0 成功 / 1 計測失敗または資源が残存 / 2 入力・前提エラー（status のみ 3 = 実行中）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/gcp.sh
source "$SCRIPT_DIR/lib/gcp.sh"

usage() {
  cat >&2 <<'USAGE'
使い方: run.sh [--dry-run] <サブコマンド> [引数]
  create                 近接配置（任意）と VM 2 台を作る
  measure <run-id> [-- <クライアントで実行するコマンド>]
  destroy <run-id>       ラベルで探して削除（冪等）
  verify-clean [<run-id>|--all]  残存資源が 0 件か確認（残れば exit 1）
  run [-- <クライアントで実行するコマンド>]  create -> measure -> destroy -> verify-clean（trap で必ず後始末）
  --- サーバ VM を 1 台だけ使い、数時間の計測を切り離して走らせる（S3 の本番。benches/spikes/zero-tax/s3/README.md）---
  prepare <run-id>                      サーバ VM に BENCH_GIT_REF を clone して導入する（measure の準備部分のみ）
  detach <run-id> <名前> -- <コマンド>  サーバ VM で切り離して起動し、起動確認だけして戻る（ssh は計測の終了を待たない）
  status <run-id> <名前>                状態を短い ssh で表示。exit 0=終了（rc 0）/ 3=実行中 / 1=異常終了・rc 非 0・ジョブ無し
  exec <run-id> -- <コマンド>           サーバ VM で短いコマンドを同期実行し標準出力を返す
  put <run-id> <手元のファイル> <VM 上のパス>  手元のファイルを VM のホームへ送る
  get <run-id> <VM 上のパス> <手元のファイル>  VM のファイルを手元へ回収する（既存ファイルは上書きしない）
  budget-alert [--apply] 月 50 USD の予算アラートを組み立てる（既定は表示のみ）
必須環境変数: BENCH_GCP_PROJECT, BENCH_GCP_ZONE（既定値なし）。詳細は README。
USAGE
  exit 2
}

MIN_LIFE_SEC=150 # 計測開始に要する VM の最小残り寿命（回収の余裕 120 秒 + 実行 30 秒）
# 回収先。セルフテストは一時ディレクトリを指定し、実際の計測の成果物（同じ run-id）を上書き・削除しない
OUT_BASE="${BENCH_INFRA_OUT_BASE:-$REPO_ROOT/benches/out/infra}"
[[ "$OUT_BASE" == /* && "$OUT_BASE" != *..* ]] || bi_die 2 "BENCH_INFRA_OUT_BASE は .. を含まない絶対パスにしてください: ${OUT_BASE}"
CLEANUP_DONE=0
KEEP_ON_SUCCESS=0 # 1 なら正常終了時は資源を残す（単独 create 用。失敗・中断時は常に削除）
WATCHDOG_PID=""
BI_OWNER="" # 実行ごとの所有識別子。空なら destroy は run-id 全体が対象、非空なら今回の実行が作った資源のみ

gc_ssh() { # <vm> <remote-command>
  bi_exec gcloud --project "$BENCH_GCP_PROJECT" --quiet compute ssh "$1" --zone "$BENCH_GCP_ZONE" \
    --tunnel-through-iap --command="$2"
}
gc_scp_to() { # <local> <vm> <remote-path>
  bi_exec gcloud --project "$BENCH_GCP_PROJECT" --quiet compute scp "$1" "$2:$3" --zone "$BENCH_GCP_ZONE" --tunnel-through-iap
}
gc_scp_from() { # <vm> <remote-path> <local>
  bi_exec gcloud --project "$BENCH_GCP_PROJECT" --quiet compute scp "$1:$2" "$3" --zone "$BENCH_GCP_ZONE" --tunnel-through-iap
}

instance_create_cmd() { # <run-id> <role> <machine>
  local id="$1" role="$2" machine="$3"
  local args=(compute instances create "$(bi_vm_name "$id" "$role")"
    --zone "$BENCH_GCP_ZONE" --machine-type "$machine"
    --image-family "$BI_IMAGE_FAMILY" --image-project "$BI_IMAGE_PROJECT"
    --boot-disk-size "$BI_DISK_SIZE" --boot-disk-type "$BI_DISK_TYPE" --boot-disk-auto-delete
    --network "$BI_NETWORK" --subnet "$BI_SUBNET"
    --labels "purpose=fandhe-bench,bench-run=${id},bench-owner=${BI_OWNER},role=${role}"
    --max-run-duration "$BI_MAX_RUN" --instance-termination-action DELETE
    --provisioning-model STANDARD
    --metadata enable-oslogin=TRUE
    --shielded-secure-boot)
  [[ "$BI_EXTERNAL_IP" == none ]] && args+=(--no-address)
  if [[ "$BI_PLACEMENT" == 1 ]]; then
    args+=(--resource-policies "$(bi_place_name "$id")" --maintenance-policy TERMINATE)
  fi
  bi_gc "${args[@]}"
}

# 資源を作る前の検査（費用上限・予算アラート）。失敗しても作成済み資源は無いので後始末は不要
preflight() {
  bi_check_cost
  bi_warn_budget
  # 同じ run-id の資源が既にあれば拒否する。確認と作成の間の競合は、後始末を所有ラベル
  # （bench-owner）で今回の実行の資源に限定することで防ぐ（trap 有効化前に判定）
  if ! bi_count_leftovers "$RUN_ID"; then
    bi_die 2 "run-id=${RUN_ID} の資源が既に存在する（または確認できない）ため作成しません。別の run-id を指定してください"
  fi
}

cmd_create() {
  local id="$1"
  if [[ "$BI_PLACEMENT" == 1 ]]; then
    bi_gc compute resource-policies create group-placement "$(bi_place_name "$id")" \
      --region "$BI_REGION" --collocation collocated --vm-count 2
    BI_POLICY_OWNED=1 # 作成に成功した場合のみ（名前衝突で失敗したポリシーは他の実行のもの）
  fi
  instance_create_cmd "$id" server "$BI_SERVER_MACHINE"
  instance_create_cmd "$id" client "$BI_CLIENT_MACHINE"
}

bi_warn_budget() {
  [[ -n "${BENCH_GCP_BILLING_ACCOUNT:-}" ]] || return 0
  bi_require_match BENCH_GCP_BILLING_ACCOUNT "$BENCH_GCP_BILLING_ACCOUNT" '^[A-Z0-9]{6}-[A-Z0-9]{6}-[A-Z0-9]{6}$'
  ((BI_DRY_RUN)) && return 0
  local out
  out="$(gcloud billing budgets list --billing-account="$BENCH_GCP_BILLING_ACCOUNT" --format='value(displayName)' 2>/dev/null || true)"
  [[ "$out" == *fandhe-bench* ]] || bi_log "警告: 予算アラート fandhe-bench-monthly が見つかりません。'budget-alert' で設定してください"
}

standalone_warning() {
  local id="$1"
  bi_log "VM は ${BI_MAX_RUN} 後に自動削除されます（--max-run-duration）。不要になったら即削除してください:"
  bi_log "  BENCH_GCP_PROJECT=... BENCH_GCP_ZONE=${BENCH_GCP_ZONE} $0 destroy ${id}"
}

repo_url() {
  local url
  url="$(git -C "$REPO_ROOT" remote get-url origin 2>/dev/null || true)"
  url="${url/#git@github.com:/https://github.com/}"
  url="${url%.git}"
  [[ "$url" =~ ^https://github\.com/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] ||
    bi_die 2 "origin の URL から https の clone URL を作れません: ${url}"
  printf '%s' "$url"
}

# クライアントコマンドの timeout 秒数を標準出力へ。手元の watchdog の残り時間と VM の残り寿命の
# 小さい方から 120 秒（timeout --kill-after の 30 秒 + 出力回収 scp 2 回ぶんの余裕 90 秒）を引く。
# VM の残り寿命が足りなければ非 0 を返す。<deadline> は VM の自動削除時刻（epoch 秒、dry-run は空）
compute_remain() {
  local deadline="$1" remain=$((BI_WATCHDOG_SEC - SECONDS - 120))
  if [[ -n "$deadline" ]]; then
    local life=$((deadline - $(date +%s) - 120))
    ((life >= 30)) || return 1
    ((remain <= life)) || remain=$life
  fi
  ((remain >= 30)) || remain=30
  printf '%d' "$remain"
}

cmd_measure() {
  local id="$1"
  shift
  local client_cmd=("$@")
  local sha="${BENCH_GIT_REF:-}"
  [[ -n "$sha" ]] || sha="$(git -C "$REPO_ROOT" rev-parse HEAD)"
  bi_require_match BENCH_GIT_REF "$sha" '^[0-9a-f]{40}$'
  local url srv cli
  url="$(repo_url)"
  srv="$(bi_vm_name "$id" server)"
  cli="$(bi_vm_name "$id" client)"
  local out="$OUT_BASE/$id"
  # 同じ run-id で measure を繰り返すとき、回収に失敗した前回の出力を今回のものと取り違えないよう先に消す
  ((BI_DRY_RUN)) || { mkdir -p "$out" && rm -f "$out/client.out" "$out/server.log"; }

  local server_ip
  server_ip="$(bi_gc_out compute instances describe "$srv" --zone "$BENCH_GCP_ZONE" \
    --format='value(networkInterfaces[0].networkIP)')"
  if ((BI_DRY_RUN)); then server_ip="<server-internal-ip>"; else
    bi_require_match "サーバの内部 IP" "$server_ip" '^[0-9]{1,3}(\.[0-9]{1,3}){3}$'
  fi

  # VM は作成から max-run-duration で自動削除される。早い方の削除時刻を計測の上限にする
  local dl_srv dl_cli deadline=""
  dl_srv="$(bi_vm_deadline "$srv")"
  dl_cli="$(bi_vm_deadline "$cli")"
  if ((!BI_DRY_RUN)); then
    deadline=$((dl_srv < dl_cli ? dl_srv : dl_cli))
    # bootstrap・出力回収の余裕を含め、最低限の寿命が無ければ計測を始めない
    ((deadline - $(date +%s) >= MIN_LIFE_SEC)) ||
      bi_die 1 "VM の残り寿命が ${MIN_LIFE_SEC} 秒未満のため計測を開始しません（max-run-duration=${BI_MAX_RUN}）。新しい run-id で作り直してください"
  fi

  local vm
  for vm in "$srv" "$cli"; do
    gc_scp_to "$SCRIPT_DIR/remote/bootstrap.sh" "$vm" bootstrap.sh
    gc_ssh "$vm" "bash ~/bootstrap.sh $sha $url"
    gc_ssh "$vm" "cd ~/fandhe-backend && if [ -f benches/lib/env-manifest.sh ]; then bash benches/lib/env-manifest.sh; else echo '{\"unavailable\":{\"reason\":\"env-manifest（#1078）未導入\"}}'; fi > ~/env-manifest.json"
  done
  gc_scp_from "$srv" env-manifest.json "$out/env-manifest-server.json"
  gc_scp_from "$cli" env-manifest.json "$out/env-manifest-client.json"

  if [[ -n "${BENCH_SERVER_CMD:-}" ]]; then
    # 背景化するのは nohup だけにする。`cd && nohup ... &` だとリスト全体がサブシェルで背景化され、
    # そのサブシェルが ssh の標準出力を握ったままになり、ssh がサーバの終了まで戻らない（#1090 の実機で判明）
    gc_ssh "$srv" "cd ~/fandhe-backend || exit 1; nohup bash -lc $(printf '%q' "$BENCH_SERVER_CMD") > ~/server.log 2>&1 < /dev/null &"
  fi
  if ((${#client_cmd[@]} > 0)); then
    local joined
    joined="$(printf '%q ' "${client_cmd[@]}")"
    local rc=0
    if [[ -n "${BENCH_SERVER_PORT:-}" ]]; then
      # サーバの起動（ビルド等）待ち。接続試行 1 回 3 秒・全体 300 秒の実時間で打ち切り、届かなければ失敗扱い
      # （ポートは設定読み込み時、IP は取得直後に形式検証済み）
      gc_ssh "$cli" "timeout 300 bash -c 'while :; do timeout 3 bash -c \"exec 3<>/dev/tcp/${server_ip}/${BENCH_SERVER_PORT}\" 2>/dev/null && exit 0; sleep 2; done' || { echo 'サーバ ${server_ip}:${BENCH_SERVER_PORT} に到達できません' >&2; exit 1; }" || rc=$?
    fi
    if ((rc == 0)); then
      # 待機・bootstrap の経過を反映するため、ここで残り時間を計算する
      local remain_s
      remain_s="$(compute_remain "$deadline")" || {
        gc_scp_from "$srv" server.log "$out/server.log" || true
        bi_die 1 "VM の残り寿命が足りないため計測しません（max-run-duration=${BI_MAX_RUN}）"
      }
      gc_ssh "$cli" "cd ~/fandhe-backend && BENCH_SERVER_IP=${server_ip} timeout --kill-after=30s ${remain_s}s bash -lc $(printf '%q' "$joined") > ~/client.out 2>&1" || rc=$?
    fi
    # 失敗しても VM が消える前に出力を回収する（失敗原因の調査用）。回収の失敗は計測成功として扱わない
    # （#1090 の実機で、認証切れで回収できないまま rc=0 になり、前回の出力が残って取り違えかけた）
    gc_scp_from "$cli" client.out "$out/client.out" ||
      { bi_log "client.out を回収できません（VM 上の ~/client.out は VM の削除まで残る）"; ((rc != 0)) || rc=1; }
    # server.log はサーバコマンドを起動したときだけ存在する。無ければ回収の失敗は問わない
    if ! gc_scp_from "$srv" server.log "$out/server.log" && [[ -n "${BENCH_SERVER_CMD:-}" ]]; then
      bi_log "server.log を回収できません"
      ((rc != 0)) || rc=1
    fi
    return "$rc"
  fi
  gc_scp_from "$srv" server.log "$out/server.log" || true
}

# --- サーバ VM 1 台を使う切り離し計測（S3 の本番、#1196） ---

# VM の自動削除の前に、回収（梱包 + scp 2 回）へ充てる余裕（秒）。IAP 越しの転送時間は実機で未確認のため大きめに取る
COLLECT_MARGIN_SEC=900
MIN_DETACH_SEC=600

# <name> を検証して名前を返す
detach_name() { bi_require_match "ジョブ名" "$1" '^[a-z0-9][a-z0-9-]{0,31}$'; }
# VM 上のパス: ホーム直下の相対パス（英数字・._/-、.. なし、先頭は . でも / でもない英数字または _）
vm_path() { # <名前> <値>
  bi_require_match "$1" "$2" '^[A-Za-z0-9_][A-Za-z0-9._/-]*$'
  [[ "$2" != *..* ]] || bi_die 2 "$1 に .. を含められません"
}

cmd_prepare() {
  local id="$1" sha="${BENCH_GIT_REF:-}" url srv
  [[ -n "$sha" ]] || sha="$(git -C "$REPO_ROOT" rev-parse HEAD)"
  bi_require_match BENCH_GIT_REF "$sha" '^[0-9a-f]{40}$'
  url="$(repo_url)"
  srv="$(bi_vm_name "$id" server)"
  gc_scp_to "$SCRIPT_DIR/remote/bootstrap.sh" "$srv" bootstrap.sh
  gc_ssh "$srv" "bash ~/bootstrap.sh $sha $url"
}

# 切り離して起動する。背景化するのは nohup だけで、`cd ... && nohup ... &` とは書かない
# （&& のリスト全体が背景化され、ssh の標準出力を握ったまま ssh が計測の終了まで戻らなくなる。#1090・#1107 の実機で 2 回踏んだ）
cmd_detach() {
  local id="$1" name="$2"
  shift 2
  detach_name "$name"
  local srv deadline="" remain=$((BI_TIMEOUT_MIN * 60)) joined
  srv="$(bi_vm_name "$id" server)"
  if ((!BI_DRY_RUN)); then
    deadline="$(bi_vm_deadline "$srv")"
    local life=$((deadline - $(date +%s) - COLLECT_MARGIN_SEC))
    ((life >= MIN_DETACH_SEC)) ||
      bi_die 1 "VM の残り寿命が回収の余裕（${COLLECT_MARGIN_SEC} 秒）を引くと ${MIN_DETACH_SEC} 秒未満のため起動しません（max-run-duration=${BI_MAX_RUN}）"
    ((remain <= life)) || remain=$life
  fi
  joined="$(printf '%q ' "$@")"
  local start="mkdir -p ~/detached; mkdir ~/detached/${name} || { echo 'ジョブ ${name} の状態が既にあります（回収済みなら別の名前を使う）' >&2; exit 1; }
cd ~/fandhe-backend || exit 1
nohup bash benches/infra/remote/detach.sh ${name} ${remain} -- ${joined} > ~/detached/${name}/launch.log 2>&1 < /dev/null &
for i in 1 2 3 4 5 6 7 8 9 10; do [ -s ~/detached/${name}/pid ] && exit 0; sleep 1; done
echo '切り離したジョブが起動しませんでした（~/detached/${name}/launch.log を確認）' >&2
exit 1"
  gc_ssh "$srv" "$start"
  bi_log "切り離して起動しました（名前=${name}、timeout ${remain} 秒）。状態: bash benches/infra/run.sh status ${id} ${name}"
}

cmd_status() {
  local id="$1" name="$2" out rc=0 state
  detach_name "$name"
  ((BI_DRY_RUN)) && {
    gc_ssh "$(bi_vm_name "$id" server)" "bash ~/fandhe-backend/benches/infra/remote/detach-status.sh ${name}"
    return 0
  }
  out="$(gc_ssh "$(bi_vm_name "$id" server)" "bash ~/fandhe-backend/benches/infra/remote/detach-status.sh ${name}")" || rc=$?
  ((rc == 0)) || bi_die 1 "状態を取得できません（ssh の終了コード ${rc}）"
  printf '%s\n' "$out"
  state="$(sed -n 's/^state=//p' <<<"$out" | head -1)"
  case "$state" in
    running) return 3 ;;
    exited) [[ "$(sed -n 's/^rc=//p' <<<"$out" | head -1)" == 0 ]] || return 1 ;;
    *) return 1 ;;
  esac
}

cmd_exec() {
  local id="$1" joined
  shift
  (($# > 0)) || usage
  joined="$(printf '%q ' "$@")"
  gc_ssh "$(bi_vm_name "$id" server)" "cd ~/fandhe-backend || exit 1; bash -lc $(printf '%q' "$joined")"
}

cmd_put() {
  local id="$1" src="$2" dst="$3"
  vm_path "VM 上のパス" "$dst"
  ((BI_DRY_RUN)) || [[ -f "$src" && ! -L "$src" ]] || bi_die 2 "手元のファイルが無い（または symlink）: ${src}"
  gc_scp_to "$src" "$(bi_vm_name "$id" server)" "$dst"
}

cmd_get() {
  local id="$1" src="$2" dst="$3"
  vm_path "VM 上のパス" "$src"
  ((BI_DRY_RUN)) || [[ ! -e "$dst" && ! -L "$dst" ]] || bi_die 2 "回収先に既にファイルがあります（上書きしない）: ${dst}"
  gc_scp_from "$(bi_vm_name "$id" server)" "$src" "$dst"
}

cmd_destroy() { bi_destroy_run "$1"; }

cmd_verify() {
  local target="${1:-}" rc=0
  [[ "$target" == "--all" ]] && target=""
  bi_count_leftovers "$target" || rc=$?
  if ((rc == 0)); then
    bi_log "残存資源 0 件を確認しました"
  else
    bi_log "残存資源があります。'destroy' で削除してください"
    return 1
  fi
}

cleanup() {
  local rc=$?
  ((CLEANUP_DONE)) && exit "$rc"
  ((KEEP_ON_SUCCESS && rc == 0)) && exit 0
  CLEANUP_DONE=1
  trap - EXIT INT TERM HUP
  set +e
  if [[ -n "$WATCHDOG_PID" ]]; then
    {
      kill "$WATCHDOG_PID"
      wait "$WATCHDOG_PID"
    } 2>/dev/null
  fi
  # shellcheck disable=SC2046
  kill $(jobs -p) 2>/dev/null
  bi_log "後始末を実行します（run-id=${RUN_ID}）"
  bi_destroy_run "$RUN_ID" "$BI_OWNER" || rc=$((rc == 0 ? 1 : rc))
  cmd_verify "$RUN_ID" || rc=$((rc == 0 ? 1 : rc))
  exit "$rc"
}

start_watchdog() {
  ((BI_DRY_RUN)) && return 0
  local parent=$$
  (
    sleep "$BI_WATCHDOG_SEC" &
    local spid=$!
    trap 'kill "$spid" 2>/dev/null; exit 0' TERM
    wait "$spid"
    printf '[bench-infra] 計測期限（%s 秒）に達しました。中断します\n' "$BI_WATCHDOG_SEC" >&2
    kill -TERM "$parent"
  ) &
  WATCHDOG_PID=$!
}

cmd_run() {
  BI_OWNER="$(bi_new_owner)"
  preflight
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
  trap cleanup EXIT
  start_watchdog
  cmd_create "$RUN_ID"
  cmd_measure "$RUN_ID" "$@"
}

cmd_budget_alert() {
  local apply=0
  case "${1:-}" in
    "") ;;
    --apply) apply=1 ;;
    *) usage ;;
  esac
  [[ -n "${BENCH_GCP_BILLING_ACCOUNT:-}" ]] || bi_die 2 "BENCH_GCP_BILLING_ACCOUNT が未設定です"
  bi_require_match BENCH_GCP_BILLING_ACCOUNT "$BENCH_GCP_BILLING_ACCOUNT" '^[A-Z0-9]{6}-[A-Z0-9]{6}-[A-Z0-9]{6}$'
  bi_log "請求先アカウントの権限を持つ人が 1 回だけ実行する作業です（既定は表示のみ、実行は --apply）"
  local saved=$BI_DRY_RUN
  ((apply)) || BI_DRY_RUN=1
  bi_exec gcloud billing budgets create --billing-account="$BENCH_GCP_BILLING_ACCOUNT" \
    --display-name=fandhe-bench-monthly --budget-amount=50USD \
    --threshold-rule=percent=0.5 --threshold-rule=percent=0.9 --threshold-rule=percent=1.0
  BI_DRY_RUN=$saved
}

main() {
  while [[ "${1:-}" == --dry-run ]]; do
    BI_DRY_RUN=1
    shift
  done
  local sub="${1:-}"
  [[ -n "$sub" ]] || usage
  shift
  case "$sub" in
    create | measure | destroy | verify-clean | run | budget-alert | prepare | detach | status | exec | put | get) ;;
    *) usage ;;
  esac

  bi_need_gcloud
  bi_load_config
  RUN_ID="${BENCH_RUN_ID:-}"

  local client_args=()
  case "$sub" in
    create)
      [[ $# -eq 0 ]] || usage
      [[ -n "$RUN_ID" ]] || RUN_ID="$(bi_new_run_id)"
      bi_validate_run_id "$RUN_ID"
      # 作成前に run-id を出す（途中で失敗しても destroy の対象を特定できる）。
      # 失敗・中断時は作成済みの資源をラベルで削除する（成功時のみ残す）
      BI_OWNER="$(bi_new_owner)"
      preflight
      printf '%s\n' "$RUN_ID"
      bi_log "run-id=${RUN_ID}"
      KEEP_ON_SUCCESS=1
      trap 'exit 130' INT
      trap 'exit 143' TERM
      trap 'exit 129' HUP
      trap cleanup EXIT
      cmd_create "$RUN_ID"
      standalone_warning "$RUN_ID"
      ;;
    measure)
      [[ $# -ge 1 ]] || usage
      RUN_ID="$1"
      shift
      bi_validate_run_id "$RUN_ID"
      if [[ $# -gt 0 ]]; then
        [[ "$1" == -- ]] || usage
        shift
        client_args=("$@")
      fi
      cmd_measure "$RUN_ID" "${client_args[@]}"
      ;;
    destroy)
      [[ $# -eq 1 ]] || usage
      bi_validate_run_id "$1"
      cmd_destroy "$1"
      ;;
    verify-clean)
      [[ $# -le 1 ]] || usage
      if [[ -n "${1:-}" && "$1" != --all ]]; then bi_validate_run_id "$1"; fi
      cmd_verify "${1:-}" || exit 1
      ;;
    run)
      if [[ $# -gt 0 ]]; then
        [[ "$1" == -- ]] || usage
        shift
        client_args=("$@")
      fi
      [[ -n "$RUN_ID" ]] || RUN_ID="$(bi_new_run_id)"
      bi_validate_run_id "$RUN_ID"
      cmd_run "${client_args[@]}"
      ;;
    budget-alert)
      [[ $# -le 1 ]] || usage
      cmd_budget_alert "${1:-}"
      ;;
    prepare)
      [[ $# -eq 1 ]] || usage
      bi_validate_run_id "$1"
      cmd_prepare "$1"
      ;;
    detach)
      [[ $# -ge 4 && "$3" == -- ]] || usage
      bi_validate_run_id "$1"
      cmd_detach "$1" "$2" "${@:4}"
      ;;
    status)
      [[ $# -eq 2 ]] || usage
      bi_validate_run_id "$1"
      cmd_status "$1" "$2" || exit $?
      ;;
    exec)
      [[ $# -ge 3 && "$2" == -- ]] || usage
      bi_validate_run_id "$1"
      cmd_exec "$1" "${@:3}"
      ;;
    put | get)
      [[ $# -eq 3 ]] || usage
      bi_validate_run_id "$1"
      "cmd_${sub}" "$1" "$2" "$3"
      ;;
  esac
}

main "$@"

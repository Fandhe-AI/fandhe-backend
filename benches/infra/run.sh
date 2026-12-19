#!/usr/bin/env bash
# gcloud で計測用の 2 台構成（サーバ + 負荷生成機）を作り、測り、消す（イシュー #1077）。
# 手動実行専用。使い方・費用・前提は benches/infra/README.md。
# 終了コード: 0 成功 / 1 計測失敗または資源が残存 / 2 入力・前提エラー（status のみ 3 = 実行中）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/gcp.sh
source "$SCRIPT_DIR/lib/gcp.sh"
# shellcheck source-path=SCRIPTDIR source=lib/safety.sh
source "$SCRIPT_DIR/lib/safety.sh"
# shellcheck source-path=SCRIPTDIR/../.. source=benches/lib/safe-out.sh
source "$REPO_ROOT/benches/lib/safe-out.sh"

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
  collect-profile <run-id> <VM 上の OUT_DIR> [server|client]  profile-l1.sh の raw/ と summary を梱包・照合して回収する
任意の環境変数: BENCH_GCP_{SERVER,CLIENT}_PMU（architectural|standard。C4 のみ）、
  BENCH_{SERVER,CLIENT}_CPUS（measure の taskset 固定。例 0-3,6）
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
COMPLETED=0 # create・run が最後まで進んだら 1。途中で異常終了したのに rc=0 になる場合を成功と扱わない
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
# 作成直後の VM は IAP がインスタンスを引けず ssh・scp が即座に失敗することがある
# （'Failed to lookup instance'、実機で 2 回連続して確認、#1130）。最初の転送の前に疎通を待つ
wait_iap_ready() { # <vm>
  ((BI_DRY_RUN)) && { gc_ssh "$1" true; return 0; }
  local end=$((SECONDS + BI_IAP_WAIT_SEC))
  until gc_ssh "$1" true >/dev/null 2>&1; do
    ((SECONDS < end)) || bi_die 1 "$1 へ IAP 経由で接続できないまま待機上限に達した"
    sleep "${BI_IAP_POLL_SEC}"
  done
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
  local pmu="$BI_SERVER_PMU"
  [[ "$role" == client ]] && pmu="$BI_CLIENT_PMU"
  [[ -z "$pmu" ]] || args+=(--performance-monitoring-unit "$pmu")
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
  if [[ "$BI_SINGLE_VM" == 1 ]]; then
    bi_log "BENCH_GCP_SINGLE_VM=1: クライアント VM は作りません"
  else
    instance_create_cmd "$id" client "$BI_CLIENT_MACHINE"
  fi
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

# JSON の文字列または null（値は検証済みの安全文字のみ）
json_str_or_null() { if [[ -n "$1" ]]; then printf '"%s"' "$1"; else printf 'null'; fi; }

# 手元に設計の設定ダンプを書く。<path> <git-ref> <server の PMU 実測> <client の PMU 実測> <cpu_pinning の適用範囲>
# プロジェクト ID・IP は含めない。PMU は describe で実測した値
# マシン種・PMU は VM の実測値を書く。ディスク種別・配置・稼働上限・イメージは VM から取れないため、
# 今回の呼び出しの環境変数（作成時と同じとは限らない）を書く measure でだけ記録し、collect-profile では null にする
write_infra_config() {
  local path="$1" ref="$2" ps="$3" pc="$4" scope="$5" ms="$6" mc="$7" tmp
  [[ ! -L "$path" ]] || bi_die 2 "設定ダンプの書き込み先が symlink です: ${path}"
  tmp="$(mktemp "${path}.XXXXXX")"
  {
    printf '{\n  "schema": "bench-infra-config/v1",\n  "run_id": "%s",\n  "git_ref": %s,\n' "$RUN_ID" "$(json_str_or_null "$ref")"
    printf '  "server_machine": %s,\n  "client_machine": %s,\n' "$(json_str_or_null "$ms")" "$(json_str_or_null "$mc")"
    if [[ "$scope" == none ]]; then
      printf '  "boot_disk_type": null,\n  "image_family": null,\n  "compact_placement": null,\n  "max_run_duration": null,\n'
    else
      printf '  "boot_disk_type": "%s",\n  "image_family": "%s",\n' "$BI_DISK_TYPE" "$BI_IMAGE_FAMILY"
      printf '  "compact_placement": %s,\n  "max_run_duration": "%s",\n' "$BI_PLACEMENT" "$BI_MAX_RUN"
    fi
    printf '  "pmu": {\n    "server": {"requested": %s, "observed": "%s"},\n    "client": {"requested": %s, "observed": "%s"}\n  },\n' \
      "$(json_str_or_null "$([[ "$scope" == none ]] || printf '%s' "$BI_SERVER_PMU")")" "$ps" \
      "$(json_str_or_null "$([[ "$scope" == none ]] || printf '%s' "$BI_CLIENT_PMU")")" "$pc"
    printf '  "cpu_pinning": {"scope": "%s", "server": %s, "client": %s}\n}\n' "$scope" \
      "$(json_str_or_null "$BI_SERVER_CPUS")" "$(json_str_or_null "$BI_CLIENT_CPUS")"
  } >"$tmp"
  mv "$tmp" "$path" || {
    rm -f "$tmp"
    bi_die 1 "設定ダンプを書けません: ${path}"
  }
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

  # PMU は作成時の指定ではなく VM の実測値で照合する（create と measure は別の呼び出しになりうる）。
  # 不一致なら clone・導入の前に失敗させる
  local pmu_srv pmu_cli
  pmu_srv="$(bi_vm_pmu "$srv")"
  pmu_cli="$(bi_vm_pmu "$cli")"
  if ((!BI_DRY_RUN)); then
    [[ -z "$BI_SERVER_PMU" || "$pmu_srv" == "$BI_SERVER_PMU" ]] ||
      bi_die 1 "サーバ VM が PMU=${BI_SERVER_PMU} で作られていません（実測: ${pmu_srv}）"
    [[ -z "$BI_CLIENT_PMU" || "$pmu_cli" == "$BI_CLIENT_PMU" ]] ||
      bi_die 1 "クライアント VM が PMU=${BI_CLIENT_PMU} で作られていません（実測: ${pmu_cli}）"
  fi

  local vm pin
  for vm in "$srv" "$cli"; do
    pin=""
    if [[ "$vm" == "$srv" && -n "$BI_SERVER_CPUS" ]]; then pin="taskset -c ${BI_SERVER_CPUS} "; fi
    if [[ "$vm" == "$cli" && -n "$BI_CLIENT_CPUS" ]]; then pin="taskset -c ${BI_CLIENT_CPUS} "; fi
    wait_iap_ready "$vm"
    gc_scp_to "$SCRIPT_DIR/remote/bootstrap.sh" "$vm" bootstrap.sh
    gc_ssh "$vm" "bash ~/bootstrap.sh $sha $url"
    gc_ssh "$vm" "cd ~/fandhe-backend && if [ -f benches/lib/env-manifest.sh ]; then ${pin}bash benches/lib/env-manifest.sh; else echo '{\"unavailable\":{\"reason\":\"env-manifest（#1078）未導入\"}}'; fi > ~/env-manifest.json"
  done
  gc_scp_from "$srv" env-manifest.json "$out/env-manifest-server.json"
  gc_scp_from "$cli" env-manifest.json "$out/env-manifest-client.json"

  if ((!BI_DRY_RUN)); then
    write_infra_config "$out/infra-config.json" "$sha" "$pmu_srv" "$pmu_cli" measure \
      "$(bi_vm_machine "$srv")" "$(bi_vm_machine "$cli")"
  fi

  if [[ -n "${BENCH_SERVER_CMD:-}" ]]; then
    # 背景化するのは nohup だけにする。`cd && nohup ... &` だとリスト全体がサブシェルで背景化され、
    # そのサブシェルが ssh の標準出力を握ったままになり、ssh がサーバの終了まで戻らない（#1090 の実機で判明）
    gc_ssh "$srv" "cd ~/fandhe-backend || exit 1; nohup ${BI_SERVER_CPUS:+taskset -c ${BI_SERVER_CPUS} }bash -lc $(printf '%q' "$BENCH_SERVER_CMD") > ~/server.log 2>&1 < /dev/null &"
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
      gc_ssh "$cli" "cd ~/fandhe-backend && BENCH_SERVER_IP=${server_ip} timeout --kill-after=30s ${remain_s}s ${BI_CLIENT_CPUS:+taskset -c ${BI_CLIENT_CPUS} }bash -lc $(printf '%q' "$joined") > ~/client.out 2>&1" || rc=$?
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
  wait_iap_ready "$srv"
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

# collect-profile の本体: 受信・sha256・tar の種別と名前・件数を照合してから展開し、<dest> へ移す
fetch_and_verify() { # <vm> <tmpd> <件数> <sha256> <dest>
  local vm="$1" tmpd="$2" want_n="$3" want_h="$4" dest="$5" got_h names bad listing
  gc_scp_from "$vm" profile-collect.tar "$tmpd/p.tar" || { bi_log "tar を回収できません"; return 1; }
  if command -v sha256sum >/dev/null 2>&1; then got_h="$(sha256sum "$tmpd/p.tar" | cut -d' ' -f1)"; else got_h="$(shasum -a 256 "$tmpd/p.tar" | cut -d' ' -f1)"; fi
  [[ "$got_h" == "$want_h" ]] || { bi_log "sha256 が一致しません"; return 1; }
  # 通常ファイル以外（ディレクトリ・symlink・ハードリンク・デバイス）と許可外の名前を拒否する
  listing="$(tar -tvzf "$tmpd/p.tar")" || return 1
  if grep -qv '^-' <<<"$listing"; then bi_log "tar に通常ファイル以外が含まれます"; return 1; fi
  names="$(tar -tzf "$tmpd/p.tar")" || return 1
  [[ "$(printf '%s\n' "$names" | grep -c .)" == "$want_n" ]] || { bi_log "件数が一致しません"; return 1; }
  bad="$(printf '%s\n' "$names" | grep -Ev '^(raw/[A-Za-z0-9._][A-Za-z0-9._/-]*|summary\.(json|md))$' || true)"
  [[ -z "$bad" && "$names" != *..* ]] || { bi_log "tar に許可外のパスが含まれます"; return 1; }
  mkdir "$tmpd/x" && tar -xzf "$tmpd/p.tar" -C "$tmpd/x" --no-same-owner || return 1
  safe_out_tree "$tmpd/x" "展開結果" || return 1
  # mkdir は排他的（既にあれば失敗）。mv で dest/x へ入れてしまう競合（TOCTOU）を避けるため中身を移す
  mkdir "$dest" || { bi_log "回収先が直前に作られました（上書きしない）"; return 1; }
  if ! mv "$tmpd"/x/* "$dest"/; then rm -rf "$dest"; return 1; fi
}

# profile-l1.sh の OUT_DIR（raw/ と summary.*）を VM 上で gzip 圧縮の tar に梱包し（folded は数 GB になり、無圧縮では IAP 越しの転送が終わらない）、件数と sha256 を照合して手元へ回収する。
# - 前提: <VM 上の OUT_DIR> はホーム直下の相対パス。回収先 OUT_BASE/<run-id>/profile-l1 が既にあれば拒否する
# - 終了コード: 0 成功 / 1 回収・照合失敗（回収先は作らない） / 2 入力エラー
cmd_collect_profile() {
  local id="$1" dir="$2" role="${3:-server}" vm dest tmpd report rc=0
  vm_path "VM 上の OUT_DIR" "$dir"
  [[ "$role" == server || "$role" == client ]] || bi_die 2 "役割は server か client です: ${role}"
  vm="$(bi_vm_name "$id" "$role")"
  dest="$OUT_BASE/$id/profile-l1"
  local pack="d=\$HOME/${dir}
rm -f \$HOME/profile-collect.tar
[ -d \"\$d\" ] && [ ! -L \"\$d\" ] && [ -d \"\$d/raw\" ] && [ ! -L \"\$d/raw\" ] || { echo 'raw/ がありません' >&2; exit 1; }
cd \"\$d\" || exit 1
{ find raw -type f -print0; for f in summary.json summary.md; do [ -f \"\$f\" ] && [ ! -L \"\$f\" ] && printf '%s\\0' \"\$f\"; done; } | LC_ALL=C sort -z > \$HOME/profile-collect.list
tar --null -czf \$HOME/profile-collect.tar -T \$HOME/profile-collect.list || exit 1
n=\$(tr -cd '\\0' < \$HOME/profile-collect.list | wc -c | tr -d ' ')
if command -v sha256sum >/dev/null 2>&1; then h=\$(sha256sum \$HOME/profile-collect.tar | cut -d' ' -f1); else h=\$(shasum -a 256 \$HOME/profile-collect.tar | cut -d' ' -f1); fi
echo \"files=\$n sha256=\$h\""
  if ((BI_DRY_RUN)); then
    gc_ssh "$vm" "$pack"
    gc_scp_from "$vm" profile-collect.tar "$OUT_BASE/$id/profile-collect.tar"
    return 0
  fi
  safe_mkdir "$OUT_BASE/$id" "回収先" || bi_die 2 "回収先の検査に失敗しました"
  [[ ! -e "$dest" && ! -L "$dest" ]] || bi_die 2 "回収先が既にあります（上書きしない）: ${dest}"
  report="$(gc_ssh "$vm" "$pack")" || bi_die 1 "VM 上の梱包に失敗しました（raw/ が無い可能性）"
  report="$(printf '%s\n' "$report" | tail -1)"
  [[ "$report" =~ ^files=([1-9][0-9]{0,5})\ sha256=([0-9a-f]{64})$ ]] || bi_die 1 "梱包の報告が不正です"
  local want_n="${BASH_REMATCH[1]}" want_h="${BASH_REMATCH[2]}"
  tmpd="$(mktemp -d "$OUT_BASE/$id/.profile-l1.XXXXXX")" || bi_die 1 "一時ディレクトリを作れません"
  fetch_and_verify "$vm" "$tmpd" "$want_n" "$want_h" "$dest" || rc=1
  rm -rf "$tmpd"
  ((rc == 0)) || bi_die 1 "回収・照合に失敗しました（回収先は作っていません。同じコマンドを再実行できます）"
  [[ -f "$dest/raw/environment.json" ]] || bi_log "警告: raw/environment.json がありません（途中終了の可能性）"
  compgen -G "$dest/raw/*-r[0-9]*.json" >/dev/null || bi_log "警告: raw/*-r<N>.json が 0 件です"
  local pmu_obs mach_obs ps=unknown pc=unknown ms="" mc=""
  pmu_obs="$(bi_vm_pmu "$vm")"
  mach_obs="$(bi_vm_machine "$vm")"
  if [[ "$role" == server ]]; then ps="$pmu_obs" ms="$mach_obs"; else pc="$pmu_obs" mc="$mach_obs"; fi
  BI_SERVER_CPUS="" BI_CLIENT_CPUS=""
  write_infra_config "$dest/infra-config.json" "" "$ps" "$pc" none "$ms" "$mc"
  gc_ssh "$vm" "rm -f ~/profile-collect.tar ~/profile-collect.list" || bi_log "警告: VM 上の tar を削除できません"
  bi_log "回収しました: ${dest}"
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
  # EXIT trap の中で未定義変数を参照すると bash は rc=0 のまま終わるため、ここでは -u も外す（各段は bi_cleanup_step が -u を戻す）
  set +eu
  ((CLEANUP_DONE)) && exit "$rc"
  if ((rc == 0 && !COMPLETED)); then
    bi_log "警告: 処理が途中で異常終了しました"
    rc=1
  fi
  ((KEEP_ON_SUCCESS && rc == 0)) && exit 0
  CLEANUP_DONE=1
  trap - EXIT
  trap 'bi_cleanup_interrupted bench-infra 130' INT
  trap 'bi_cleanup_interrupted bench-infra 143' TERM
  trap 'bi_cleanup_interrupted bench-infra 129' HUP
  if [[ -n "$WATCHDOG_PID" ]]; then
    {
      kill "$WATCHDOG_PID"
      wait "$WATCHDOG_PID"
    } 2>/dev/null
  fi
  # shellcheck disable=SC2046
  kill $(jobs -p) 2>/dev/null
  bi_log "後始末を実行します（run-id=${RUN_ID}）"
  bi_cleanup_step bench-infra "資源の削除" bi_destroy_run "$RUN_ID" "$BI_OWNER" || rc=$((rc == 0 ? 1 : rc))
  bi_cleanup_step bench-infra "残存確認" cmd_verify "$RUN_ID" || rc=$((rc == 0 ? 1 : rc))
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
  COMPLETED=1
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
    create | measure | destroy | verify-clean | run | budget-alert | prepare | detach | status | exec | put | get | collect-profile) ;;
    *) usage ;;
  esac
  # 資源を作るサブコマンドだけ拒否する。destroy・verify-clean は古い bash でも使えるようにしておく
  case "$sub" in create | run) bi_require_bash bench-infra ;; esac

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
      COMPLETED=1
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
      cmd_measure "$RUN_ID" ${client_args[@]+"${client_args[@]}"}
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
      cmd_run ${client_args[@]+"${client_args[@]}"}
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
    collect-profile)
      [[ $# -ge 2 && $# -le 3 ]] || usage
      RUN_ID="$1"
      bi_validate_run_id "$RUN_ID"
      cmd_collect_profile "$1" "$2" "${3:-server}"
      ;;
    put | get)
      [[ $# -eq 3 ]] || usage
      bi_validate_run_id "$1"
      "cmd_${sub}" "$1" "$2" "$3"
      ;;
  esac
}

main "$@"

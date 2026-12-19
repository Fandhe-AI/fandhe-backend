#!/usr/bin/env bash
# benches/infra/run.sh から source される共通関数（直接実行しない）。
# 入力はすべて許可リスト正規表現で検証してから gcloud へ渡す（eval は使わない）。

bi_log() { printf '[bench-infra] %s\n' "$*" >&2; }
bi_die() { local code="$1"; shift; printf '[bench-infra] エラー: %s\n' "$*" >&2; exit "$code"; }

# 検証済みの値だけを後段へ渡すための共通ヘルパ。引数は <名前> <値> <許可正規表現> の 3 つ。
# 値が正規表現に一致しなければ名前付きで exit 2 する。
bi_require_match() {
  local name="$1" value="$2" regex="$3"
  [[ "$value" =~ $regex ]] || bi_die 2 "${name} の形式が不正です（許可: ${regex}）"
}

bi_vcpus_of() { # machine type -> vCPU 数（末尾の数値）
  printf '%s' "${1##*-}"
}

bi_duration_minutes() { # 例 4h / 210m -> 分
  local d="$1"
  [[ "$d" =~ ^([1-9][0-9]*)([hm])$ ]] || return 1
  if [[ "${BASH_REMATCH[2]}" == h ]]; then
    printf '%d' $((BASH_REMATCH[1] * 60))
  else
    printf '%d' "${BASH_REMATCH[1]}"
  fi
}

# 環境変数の検証と既定値の確定。必須変数に既定値は置かない（誤プロジェクト防止）。
bi_load_config() {
  : "${BENCH_GCP_PROJECT:=}"
  : "${BENCH_GCP_ZONE:=}"
  [[ -n "$BENCH_GCP_PROJECT" ]] || bi_die 2 "BENCH_GCP_PROJECT が未設定です（既定値なし）"
  [[ -n "$BENCH_GCP_ZONE" ]] || bi_die 2 "BENCH_GCP_ZONE が未設定です（既定値なし）"
  bi_require_match BENCH_GCP_PROJECT "$BENCH_GCP_PROJECT" '^[a-z][a-z0-9-]{4,28}[a-z0-9]$'
  bi_require_match BENCH_GCP_ZONE "$BENCH_GCP_ZONE" '^[a-z]+-[a-z]+[0-9]+-[a-z]$'
  BI_REGION="${BENCH_GCP_ZONE%-*}"

  BI_SERVER_MACHINE="${BENCH_GCP_SERVER_MACHINE:-c3-standard-8}"
  BI_CLIENT_MACHINE="${BENCH_GCP_CLIENT_MACHINE:-c3-standard-8}"
  local mt='^(c3|c4)-(standard|highcpu|highmem)-[0-9]+$'
  bi_require_match BENCH_GCP_SERVER_MACHINE "$BI_SERVER_MACHINE" "$mt"
  bi_require_match BENCH_GCP_CLIENT_MACHINE "$BI_CLIENT_MACHINE" "$mt"
  BI_SERVER_VCPUS="$(bi_vcpus_of "$BI_SERVER_MACHINE")"
  BI_CLIENT_VCPUS="$(bi_vcpus_of "$BI_CLIENT_MACHINE")"
  ((BI_SERVER_VCPUS == 8)) || bi_die 2 "サーバは 8 vCPU 固定です（#1076 の承認範囲）: ${BI_SERVER_MACHINE}"
  ((BI_CLIENT_VCPUS >= 8 && BI_CLIENT_VCPUS <= 16)) ||
    bi_die 2 "クライアントは 8〜16 vCPU です（#1076 の承認範囲）: ${BI_CLIENT_MACHINE}"
  ((BI_CLIENT_VCPUS >= BI_SERVER_VCPUS)) || bi_die 2 "クライアントの vCPU がサーバ未満です"

  # PMU（perf の HW カウンタ）は C4 のみ（C3 は非対応）。enhanced は 144/288 vCPU 型等に限られ承認範囲では使えない
  BI_SERVER_PMU="${BENCH_GCP_SERVER_PMU:-}"
  BI_CLIENT_PMU="${BENCH_GCP_CLIENT_PMU:-}"
  bi_validate_pmu BENCH_GCP_SERVER_PMU "$BI_SERVER_PMU" "$BI_SERVER_MACHINE"
  bi_validate_pmu BENCH_GCP_CLIENT_PMU "$BI_CLIENT_PMU" "$BI_CLIENT_MACHINE"
  # CPU 固定の一覧（measure の taskset 用）。範囲外の番号は VM 上で失敗させず、手元で拒否する
  BI_SERVER_CPUS="${BENCH_SERVER_CPUS:-}"
  BI_CLIENT_CPUS="${BENCH_CLIENT_CPUS:-}"
  bi_validate_cpus BENCH_SERVER_CPUS "$BI_SERVER_CPUS" "$BI_SERVER_VCPUS"
  bi_validate_cpus BENCH_CLIENT_CPUS "$BI_CLIENT_CPUS" "$BI_CLIENT_VCPUS"

  local default_disk=pd-balanced
  [[ "$BI_SERVER_MACHINE" == c4-* || "$BI_CLIENT_MACHINE" == c4-* ]] && default_disk=hyperdisk-balanced
  BI_DISK_TYPE="${BENCH_GCP_BOOT_DISK_TYPE:-$default_disk}"
  BI_DISK_SIZE="${BENCH_GCP_BOOT_DISK_SIZE:-50GB}"
  BI_IMAGE_FAMILY="${BENCH_GCP_IMAGE_FAMILY:-ubuntu-2404-lts-amd64}"
  BI_IMAGE_PROJECT="${BENCH_GCP_IMAGE_PROJECT:-ubuntu-os-cloud}"
  BI_NETWORK="${BENCH_GCP_NETWORK:-default}"
  BI_SUBNET="${BENCH_GCP_SUBNET:-default}"
  BI_EXTERNAL_IP="${BENCH_GCP_EXTERNAL_IP:-ephemeral}"
  BI_PLACEMENT="${BENCH_GCP_COMPACT_PLACEMENT:-0}"
  # ディスクは費用見積もりに含めるため、種別とサイズを許可リスト・上限で縛る
  bi_require_match BENCH_GCP_BOOT_DISK_TYPE "$BI_DISK_TYPE" '^(pd-balanced|hyperdisk-balanced)$'
  bi_require_match BENCH_GCP_BOOT_DISK_SIZE "$BI_DISK_SIZE" '^[1-9][0-9]{1,2}GB$'
  BI_DISK_GB="${BI_DISK_SIZE%GB}"
  ((BI_DISK_GB >= 10 && BI_DISK_GB <= 100)) || bi_die 2 "BENCH_GCP_BOOT_DISK_SIZE は 10GB〜100GB です: ${BI_DISK_SIZE}"
  if [[ -n "${BENCH_SERVER_PORT:-}" ]]; then
    bi_require_match BENCH_SERVER_PORT "$BENCH_SERVER_PORT" '^[1-9][0-9]{0,4}$'
    ((BENCH_SERVER_PORT <= 65535)) || bi_die 2 "BENCH_SERVER_PORT は 1〜65535 です: ${BENCH_SERVER_PORT}"
  fi
  bi_require_match BENCH_GCP_IMAGE_FAMILY "$BI_IMAGE_FAMILY" '^[a-z0-9-]{3,63}$'
  bi_require_match BENCH_GCP_IMAGE_PROJECT "$BI_IMAGE_PROJECT" '^[a-z][a-z0-9-]{4,28}[a-z0-9]$'
  bi_require_match BENCH_GCP_NETWORK "$BI_NETWORK" '^[a-z][a-z0-9-]{0,62}$'
  bi_require_match BENCH_GCP_SUBNET "$BI_SUBNET" '^[a-z][a-z0-9-]{0,62}$'
  bi_require_match BENCH_GCP_EXTERNAL_IP "$BI_EXTERNAL_IP" '^(ephemeral|none)$'
  bi_require_match BENCH_GCP_COMPACT_PLACEMENT "$BI_PLACEMENT" '^[01]$'
  # 1 なら create はサーバ VM だけを作る（bench-compare のようにサーバ 1 台で完結する用途。費用見積もりもサーバ分のみ）
  BI_SINGLE_VM="${BENCH_GCP_SINGLE_VM:-0}"
  bi_require_match BENCH_GCP_SINGLE_VM "$BI_SINGLE_VM" '^[01]$'
  [[ "$BI_SINGLE_VM" == 0 || "$BI_PLACEMENT" == 0 ]] || bi_die 2 "BENCH_GCP_SINGLE_VM=1 は近接配置と併用できません"

  BI_MAX_RUN="${BENCH_GCP_MAX_RUN_DURATION:-4h}"
  BI_TIMEOUT="${BENCH_RUN_TIMEOUT:-210m}"
  bi_require_match BENCH_GCP_MAX_RUN_DURATION "$BI_MAX_RUN" '^[1-9][0-9]*[hm]$'
  bi_require_match BENCH_RUN_TIMEOUT "$BI_TIMEOUT" '^[1-9][0-9]*[hm]$'
  # IAP 疎通の待機（#1130）。算術展開・sleep へ渡す前に非負整数へ限る（待機は最大 1 時間、間隔は最大 10 分）
  BI_IAP_WAIT_SEC="${BENCH_IAP_WAIT_SEC:-600}"
  BI_IAP_POLL_SEC="${BENCH_IAP_POLL_SEC:-15}"
  bi_require_match BENCH_IAP_WAIT_SEC "$BI_IAP_WAIT_SEC" '^(0|[1-9][0-9]{0,3})$'
  bi_require_match BENCH_IAP_POLL_SEC "$BI_IAP_POLL_SEC" '^(0|[1-9][0-9]{0,2})$'
  ((BI_IAP_WAIT_SEC <= 3600)) || bi_die 2 "BENCH_IAP_WAIT_SEC は 3600 以下にしてください"
  ((BI_IAP_POLL_SEC <= 600)) || bi_die 2 "BENCH_IAP_POLL_SEC は 600 以下にしてください"
  BI_MAX_RUN_MIN="$(bi_duration_minutes "$BI_MAX_RUN")"
  BI_TIMEOUT_MIN="$(bi_duration_minutes "$BI_TIMEOUT")"
  ((BI_MAX_RUN_MIN > 0 && BI_TIMEOUT_MIN > 0)) || bi_die 2 "時間は 1 分以上で指定してください"
  ((BI_TIMEOUT_MIN < BI_MAX_RUN_MIN)) ||
    bi_die 2 "BENCH_RUN_TIMEOUT は BENCH_GCP_MAX_RUN_DURATION より短くしてください"

  BI_BUDGET="${BENCH_GCP_RUN_BUDGET_USD:-10}"
  BI_PRICE="${BENCH_GCP_USD_PER_VCPU_HOUR:-0.08}"
  bi_require_match BENCH_GCP_RUN_BUDGET_USD "$BI_BUDGET" '^[0-9]+(\.[0-9]+)?$'
  bi_require_match BENCH_GCP_USD_PER_VCPU_HOUR "$BI_PRICE" '^[0-9]+(\.[0-9]+)?$'
  # 単価は既定（0.08）未満にできない。下げると費用上限の検査を無効化できてしまうため
  awk -v p="$BI_PRICE" 'BEGIN{exit !(p>=0.08)}' ||
    bi_die 2 "BENCH_GCP_USD_PER_VCPU_HOUR は 0.08 以上です（費用上限の検査を弱めないため）: ${BI_PRICE}"
  awk -v b="$BI_BUDGET" 'BEGIN{exit !(b>0 && b<=10)}' ||
    bi_die 2 "BENCH_GCP_RUN_BUDGET_USD は 0 超 10 以下（#1076 の上限）です: ${BI_BUDGET}"

  BI_WATCHDOG_SEC="${BENCH_WATCHDOG_SECONDS:-$((BI_TIMEOUT_MIN * 60))}" # テスト専用の上書き
  # 0 だと即時に自プロセスを中断するため 1 以上のみ許可する
  bi_require_match BENCH_WATCHDOG_SECONDS "$BI_WATCHDOG_SEC" '^[1-9][0-9]{0,5}$'
}

# <名前> <値> <マシン種>。空は未指定として許可
bi_validate_pmu() {
  local name="$1" value="$2" machine="$3"
  [[ -n "$value" ]] || return 0
  bi_require_match "$name" "$value" '^(architectural|standard|enhanced)$'
  [[ "$value" != enhanced ]] ||
    bi_die 2 "${name}=enhanced は C4 の 144/288 vCPU 型等に限られ、承認範囲（8〜16 vCPU）では使えません"
  [[ "$machine" == c4-* ]] || bi_die 2 "${name} は C4 系のマシン種のみ対応です（C3 は非対応）: ${machine}"
}

# <名前> <値> <vCPU 数>。例 0-3,6。空は未指定として許可
bi_validate_cpus() {
  local name="$1" value="$2" vcpus="$3" part lo hi
  [[ -n "$value" ]] || return 0
  bi_require_match "$name" "$value" '^[0-9]{1,3}(-[0-9]{1,3})?(,[0-9]{1,3}(-[0-9]{1,3})?){0,63}$'
  local -a parts
  IFS=, read -r -a parts <<<"$value"
  for part in "${parts[@]}"; do
    lo=$((10#${part%-*}))
    hi=$((10#${part#*-}))
    ((lo <= hi)) || bi_die 2 "${name} の範囲が逆順です: ${part}"
    ((hi < vcpus)) || bi_die 2 "${name} の CPU 番号が範囲外です（0〜$((vcpus - 1))）: ${part}"
  done
}

# VM に設定された PMU を小文字で返す（none / unknown を含む）。取得できなければ unknown（dry-run も）
bi_vm_pmu() { # <vm>
  local out
  ((BI_DRY_RUN)) && {
    printf 'unknown'
    return 0
  }
  out="$(bi_gc_out compute instances describe "$1" --zone "$BENCH_GCP_ZONE" \
    --format='value(advancedMachineFeatures.performanceMonitoringUnit)' 2>/dev/null)" || {
    printf 'unknown'
    return 0
  }
  if [[ "$out" =~ ^(ARCHITECTURAL|STANDARD|ENHANCED)?$ ]]; then
    out="$(printf '%s' "$out" | tr '[:upper:]' '[:lower:]')"
    printf '%s' "${out:-none}"
  else
    printf 'unknown'
  fi
}

# VM の実際のマシン種を返す。取得できない・形が不正なら unknown（dry-run も）
bi_vm_machine() { # <vm>
  local out
  ((BI_DRY_RUN)) && {
    printf 'unknown'
    return 0
  }
  out="$(bi_gc_out compute instances describe "$1" --zone "$BENCH_GCP_ZONE" \
    --format='value(machineType.basename())' 2>/dev/null)" || out=""
  if [[ "$out" =~ ^[a-z0-9][a-z0-9-]{0,62}$ ]]; then printf '%s' "$out"; else printf 'unknown'; fi
}

bi_new_run_id() {
  local suffix
  suffix="$(LC_ALL=C od -An -N2 -tx1 /dev/urandom | tr -d ' \n')"
  printf 'r%s-%s' "$(date +%Y%m%d-%H%M%S)" "$suffix"
}

bi_validate_run_id() {
  bi_require_match BENCH_RUN_ID "$1" '^[a-z][a-z0-9-]{0,30}[a-z0-9]$'
}

bi_vm_name() { printf 'fandhe-bench-%s-%s' "$1" "$2"; } # run-id role
bi_place_name() { printf 'fandhe-bench-%s-place' "$1"; }
bi_run_name_regex() { printf '^fandhe-bench-%s-(server|client|place)$' "$1"; }

# 1 回の費用見積もり（USD）。VM が max-run-duration で自己削除するため、これが上限の根拠になる。
bi_estimate_cost() {
  # VM 2 台ぶんの vCPU 費用 + ブートディスク 2 本（安全側の 0.30 USD/GB-月、730 時間/月）
  local n=2 v=$((BI_SERVER_VCPUS + BI_CLIENT_VCPUS))
  [[ "${BI_SINGLE_VM:-0}" == 0 ]] || { n=1; v=$BI_SERVER_VCPUS; }
  awk -v v="$v" -v n="$n" -v p="$BI_PRICE" -v m="$BI_MAX_RUN_MIN" -v g="$BI_DISK_GB" \
    'BEGIN{printf "%.2f", v*p*m/60 + n*g*0.30*(m/60)/730}'
}

bi_check_cost() {
  local est
  est="$(bi_estimate_cost)"
  bi_log "費用見積もり: ${est} USD（上限 ${BI_BUDGET} USD。(${BI_SERVER_VCPUS}+${BI_CLIENT_VCPUS}) vCPU x ${BI_PRICE} USD/vCPU-h x ${BI_MAX_RUN} + ディスク ${BI_DISK_SIZE} x 2）"
  if awk -v e="$est" -v b="$BI_BUDGET" 'BEGIN{exit !(e>b)}'; then
    local maxmin
    maxmin="$(awk -v b="$BI_BUDGET" -v v="$((BI_SERVER_VCPUS + BI_CLIENT_VCPUS))" -v p="$BI_PRICE" -v g="$BI_DISK_GB" \
      'BEGIN{printf "%d", b/(v*p + 2*g*0.30/730)*60}')" # 2 台前提の安全側（単一 VM では実際はもっと長く許される）
    bi_die 2 "見積もりが上限を超えるため作成しません。許容される最大は約 ${maxmin} 分です"
  fi
}

# --- gcloud 呼び出し ---
BI_DRY_RUN=0

bi_need_gcloud() {
  ((BI_DRY_RUN)) && return 0
  command -v gcloud >/dev/null 2>&1 ||
    bi_die 2 "gcloud が見つかりません。https://cloud.google.com/sdk/docs/install を参照してください"
}

# 引数を、シェルへ戻せる形に引用して出力する（printf '%q ' と同じ用途）。
# bash 3.2 の printf %q は日本語を途中のバイトで切って表示を壊すため、3.2 では引用が要る引数を単引用符で囲む
bi_quote() {
  if ((BASH_VERSINFO[0] >= 4)); then
    printf '%q ' "$@"
    return 0
  fi
  local a q="'\\''"
  for a in "$@"; do
    if [[ "$(printf '%q' "$a")" == "$a" ]]; then printf '%s ' "$a"; else printf "'%s' " "${a//\'/$q}"; fi
  done
}

# 実行（dry-run では表示のみ）。子プロセスを wait するため、待機中でも trap が即座に動く。
bi_exec() {
  if ((BI_DRY_RUN)); then
    printf '+ '
    bi_quote "$@"
    printf '\n'
    return 0
  fi
  "$@" &
  wait $!
}

# 標準出力を取得する（dry-run では空）。
bi_capture() {
  ((BI_DRY_RUN)) && return 0
  "$@"
}

bi_gc() { bi_exec gcloud --project "$BENCH_GCP_PROJECT" --quiet "$@"; }
bi_gc_out() { bi_capture gcloud --project "$BENCH_GCP_PROJECT" --quiet "$@"; }

# VM の自動削除時刻（epoch 秒）。作成時刻 + VM に設定された実際の max-run-duration（今回の環境変数ではなく
# describe の値を使う。別の設定で作られた VM でも正しい期限になる）。dry-run では空。取得できなければ失敗
bi_vm_deadline() { # <vm>
  local out created secs
  ((BI_DRY_RUN)) && return 0
  out="$(bi_gc_out compute instances describe "$1" --zone "$BENCH_GCP_ZONE" \
    --format='value(creationTimestamp.date("%s"),scheduling.maxRunDuration.seconds)')" ||
    bi_die 1 "${1} の稼働上限を取得できません"
  read -r created secs <<<"$out"
  # 実機の gcloud は %s を小数秒付き（例 1797089433.898）で返す。形を検証してから整数秒へ切り詰める（検証前に整形しない）
  bi_require_match "${1} の作成時刻" "$created" '^[0-9]{9,11}(\.[0-9]+)?$'
  created="${created%%.*}"
  bi_require_match "${1} の max-run-duration（秒）" "${secs:-}" '^[1-9][0-9]{0,6}$'
  printf '%d' $((created + secs))
}

# 実行ごとの所有識別子（ラベル bench-owner）。同じ run-id の同時実行でも、後始末が他の実行の資源を消さないために使う
bi_new_owner() { printf 'o%s' "$(LC_ALL=C od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"; }
BI_POLICY_OWNED=0  # 今回の実行が近接配置ポリシーの作成に成功したら 1

# <run-id> [owner]。owner 指定時は今回の実行が所有する資源だけを削除する（他の実行の資源は触らない）
# bash 3.2 でも完走させる（連想配列と、空配列の素の展開を使わない）。owned_names と owned_zones は同じ添字で対応する
bi_destroy_run() {
  local id="$1" owner="${2:-}" name zone role i rc=0 found=0
  local -a owned_names owned_zones
  owned_names=()
  owned_zones=()
  if ((BI_DRY_RUN)); then
    for role in server client; do
      bi_gc compute instances delete "$(bi_vm_name "$id" "$role")" --zone "$BENCH_GCP_ZONE" --delete-disks=all
    done
  else
    local listed filter="labels.bench-run=$id AND labels.purpose=fandhe-bench"
    [[ -z "$owner" ]] || filter="$filter AND labels.bench-owner=$owner"
    listed="$(bi_gc_out compute instances list --filter="$filter" --format='value(name,zone.basename())')" || {
      bi_log "VM の検索に失敗しました。削除できていない可能性があります"
      rc=1
      listed=""
    }
    while read -r name zone; do
      [[ -n "$name" ]] || continue
      found=1
      owned_names+=("$name")
      owned_zones+=("$zone")
      bi_gc compute instances delete "$name" --zone "$zone" --delete-disks=all || rc=1
    done <<<"$listed"
    # 検索に失敗した場合は「無い」と言わない（確認できていないため）
    ((found || rc)) || bi_log "ラベル bench-run=${id} の VM はありません"
  fi
  # 残りのディスク・近接配置ポリシーも片付ける
  if ((BI_DRY_RUN)); then
    bi_gc compute resource-policies delete "$(bi_place_name "$id")" --region "$BI_REGION"
  else
    local pol preg pols d dz disks
    if [[ -n "$owner" ]]; then
      # 所有 VM 名と同名のディスク、今回作成に成功したポリシーのみ（名前の接頭辞では他の実行と区別できない）
      if ((BI_POLICY_OWNED)); then
        bi_gc compute resource-policies delete "$(bi_place_name "$id")" --region "$BI_REGION" || rc=1
      fi
      for ((i = 0; i < ${#owned_names[@]}; i++)); do
        name="${owned_names[i]}"
        # 検索は所有 VM のゾーンに限定する（VM 名はゾーン内で一意のため、同名ディスクはその VM の起動ディスク）
        disks="$(bi_gc_out compute disks list --zones="${owned_zones[i]}" --filter="name=\"$name\"" --format='value(name,zone.basename())')" || {
          bi_log "ディスクの検索に失敗しました"
          rc=1
          continue
        }
        while read -r d dz; do
          [[ -n "$d" ]] || continue
          bi_gc compute disks delete "$d" --zone "$dz" || rc=1
        done <<<"$disks"
      done
    else
      # ポリシーはプロジェクト全体から探すため、削除先リージョンも検索結果から取る
      pols="$(bi_gc_out compute resource-policies list --filter="name~\"$(bi_run_name_regex "$id")\"" --format='value(name,region.basename())')" || {
        bi_log "近接配置ポリシーの検索に失敗しました"
        rc=1
        pols=""
      }
      while read -r pol preg; do
        [[ -n "$pol" ]] || continue
        bi_gc compute resource-policies delete "$pol" --region "${preg:-$BI_REGION}" || rc=1
      done <<<"$pols"
      disks="$(bi_gc_out compute disks list --filter="name~\"$(bi_run_name_regex "$id")\"" --format='value(name,zone.basename())')" || {
        bi_log "ディスクの検索に失敗しました"
        rc=1
        disks=""
      }
      while read -r d dz; do
        [[ -n "$d" ]] || continue
        bi_gc compute disks delete "$d" --zone "$dz" || rc=1
      done <<<"$disks"
    fi
  fi
  ((rc == 0)) || bi_log "警告: 削除に失敗した資源があります。'verify-clean' で確認し手動で削除してください"
  return "$rc"
}

# 残存資源を数える。run-id 指定なら当該ランのみ、空なら purpose=fandhe-bench 全体。
bi_count_leftovers() {
  local id="${1:-}" lbl nre total=0 out
  if [[ -n "$id" ]]; then
    lbl="labels.bench-run=$id AND labels.purpose=fandhe-bench"
    nre="$(bi_run_name_regex "$id")"
  else
    lbl="labels.purpose=fandhe-bench"
    nre='^fandhe-bench-'
  fi
  if ((BI_DRY_RUN)); then
    bi_gc compute instances list --filter="$lbl"
    bi_gc compute disks list --filter="name~\"$nre\""
    bi_gc compute addresses list --filter="name~\"$nre\""
    bi_gc compute resource-policies list --filter="name~\"$nre\""
    return 0
  fi
  local kind filter
  for kind in "instances|$lbl" "disks|($lbl) OR name~\"$nre\"" "addresses|($lbl) OR name~\"$nre\"" "resource-policies|name~\"$nre\""; do
    filter="${kind#*|}"
    out="$(bi_gc_out compute "${kind%%|*}" list --filter="$filter" --format='value(name)')" || {
      bi_log "確認に失敗しました（${kind%%|*}）。残存ありとして扱います"
      return 99
    }
    if [[ -n "$out" ]]; then
      printf '[bench-infra] 残存 %s:\n%s\n' "${kind%%|*}" "$out" >&2
      total=$((total + $(printf '%s\n' "$out" | grep -c .)))
    fi
  done
  return $((total > 0 ? 1 : 0))
}

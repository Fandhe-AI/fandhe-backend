#!/usr/bin/env bash
# noise-controls.sh: 計測ノイズ源（CPU 電力管理・割込み配置・カーネル上限）を固定し、元へ戻す。
# - 既定は dry-run（何も書かない）。--apply / --restore は Linux かつ root のときだけ書く
# - 変更は揮発性の実行時設定のみ（再起動で戻る。/etc は触らない）
# - NUMA 固定・fd 上限はプロセス単位のため適用せず --print-exec-prefix で起動接頭辞を出す
# - 状態ファイル: 変更前の値を保存。親ディレクトリは実行ユーザー所有・group/other 書込不可必須。
#   symlink・既存ファイルは拒否。作成・復元とも 1 回開いた fd を使い回す。復元は許可パスの行のみ受理
# - 終了コード: 0 成功 / 1 適用・復元の途中失敗 / 2 引数誤り・前提不足
# - テスト用差し替え: FANDHE_BACKEND_NOISE_{SYS_ROOT,PROC_ROOT,OS,UID,SYSTEMCTL}
set -euo pipefail

SYS_ROOT="${FANDHE_BACKEND_NOISE_SYS_ROOT:-/sys}"
PROC_ROOT="${FANDHE_BACKEND_NOISE_PROC_ROOT:-/proc}"
OS_NAME="${FANDHE_BACKEND_NOISE_OS:-$(uname -s)}"
EUID_VALUE="${FANDHE_BACKEND_NOISE_UID:-$(id -u)}"
SYSTEMCTL="${FANDHE_BACKEND_NOISE_SYSTEMCTL:-systemctl}"

DRY=0 MODE=dry-run STATE_FILE="" IRQ_CORES="" NIC="" SMT=keep NUMA_NODE="" PRINT_PREFIX=0
SOMAXCONN=65535 PORT_RANGE="1024 65535" NOFILE=1048576

usage() {
  cat <<'USAGE'
usage: noise-controls.sh [--dry-run | --apply --state-file PATH | --restore --state-file PATH]
         [--irq-cores LIST --nic IFACE] [--smt keep|off] [--somaxconn N] [--nofile N]
         [--numa-node N --print-exec-prefix]
USAGE
}
die() { echo "noise-controls.sh: $1" >&2; usage >&2; exit 2; }

is_uint() { [[ "$1" =~ ^[0-9]{1,10}$ ]] && [ "$1" -gt 0 ]; }

# 許可する書き込み先（正規形 /sys・/proc 始まり）。状態ファイルの検証にも使う。
ALLOW_RE='^(/sys/devices/system/cpu/(cpu[0-9]+/cpufreq/scaling_governor|cpu[0-9]+/cpuidle/state[0-9]+/disable|intel_pstate/no_turbo|cpufreq/boost|smt/control)|/proc/irq/[0-9]+/smp_affinity_list|/proc/sys/(net/core/somaxconn|net/ipv4/ip_local_port_range|net/netfilter/nf_conntrack_max|fs/nr_open|fs/file-max))$'
# 復元値の許可形式（英数・空白・カンマ・ハイフン・アンダースコアのみ、長さ上限あり）
VALUE_RE=$'^[A-Za-z0-9_, \t-]{1,64}$'
# IRQ affinity は CPU リスト形式（多数 CPU のホストでは 64 文字を超えうるため別上限）
CPULIST_RE='^[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*$'
CPULIST_MAX=8192
NIC_RE='^[A-Za-z0-9_:][A-Za-z0-9_.:-]{0,14}$'

# 状態ファイルへ保存する値が、復元時の検証を通る形式か（apply 前の保存可否検査と restore で共用）
valid_state_value() {
  local p="$1" v="$2"
  case "${p}" in
    /proc/irq/*/smp_affinity_list)
      [ "${#v}" -le "${CPULIST_MAX}" ] && [[ "${v}" =~ ${CPULIST_RE} ]] ;;
    *) [[ "${v}" =~ ${VALUE_RE} ]] ;;
  esac
}

real_path() {
  case "$1" in
    /sys/*) printf '%s' "${SYS_ROOT}${1#/sys}" ;;
    /proc/*) printf '%s' "${PROC_ROOT}${1#/proc}" ;;
  esac
}

PLAN=()   # "正規パス<TAB>目標値"
plan_add() { [ -e "$(real_path "$1")" ] && PLAN+=("$1"$'\t'"$2") || echo "skip（未対応）: $1" >&2; }

# 現在値が目標以上なら変更しない（値を下げない）
plan_add_raise_only() {
  local cur
  cur="$(current_of "$1" 2>/dev/null || true)"
  if [[ "${cur}" =~ ^[0-9]+$ ]] && [ "${cur}" -ge "$2" ]; then
    echo "skip（現在値 ${cur} が目標以上）: $1" >&2
    return 0
  fi
  plan_add "$1" "$2"
}

# ポート範囲は現在の範囲が目標を包含するなら変更しない（範囲を狭めない）
plan_add_range_widen() {
  local cur lo hi
  cur="$(current_of "$1" 2>/dev/null || true)"
  if [[ "${cur}" =~ ^([0-9]+)[[:space:]]+([0-9]+)$ ]]; then
    lo="${BASH_REMATCH[1]}"; hi="${BASH_REMATCH[2]}"
    local tlo="${2%% *}" thi="${2##* }"
    if [ "${lo}" -le "${tlo}" ] && [ "${hi}" -ge "${thi}" ]; then
      echo "skip（現在の範囲 ${cur} が目標を包含）: $1" >&2
      return 0
    fi
    # 既存範囲との和集合にする（どちらの端点も狭めない）
    [ "${tlo}" -le "${lo}" ] || tlo="${lo}"
    [ "${thi}" -ge "${hi}" ] || thi="${hi}"
    plan_add "$1" "${tlo} ${thi}"
    return 0
  fi
  plan_add "$1" "$2"
}

build_plan() {
  local f cpu_base=/sys/devices/system/cpu n d
  for f in "${SYS_ROOT}"/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_governor; do
    [ -e "${f}" ] || continue
    plan_add "/sys${f#"${SYS_ROOT}"}" performance
  done
  if [ -e "${SYS_ROOT}/devices/system/cpu/intel_pstate/no_turbo" ]; then
    plan_add "${cpu_base}/intel_pstate/no_turbo" 1
  elif [ -e "${SYS_ROOT}/devices/system/cpu/cpufreq/boost" ]; then
    plan_add "${cpu_base}/cpufreq/boost" 0
  else echo "skip（turbo 制御なし）" >&2; fi
  for d in "${SYS_ROOT}"/devices/system/cpu/cpu[0-9]*/cpuidle/state[0-9]*; do
    [ -e "${d}/disable" ] || continue
    n="${d##*state}"
    [ "${n}" -ge 2 ] && plan_add "/sys${d#"${SYS_ROOT}"}/disable" 1
  done
  [ "${SMT}" = off ] && plan_add "${cpu_base}/smt/control" off
  if [ -n "${IRQ_CORES}" ] && [ -n "${NIC}" ] && [ -r "${PROC_ROOT}/interrupts" ]; then
    for n in $(awk -v nic="${NIC}" '{ for (i = 2; i <= NF; i++) { t = $i; if (t !~ /^[0-9]+$/ && (t == nic || (substr(t, 1, length(nic) + 1) == nic "-") || (substr(t, 1, length(nic) + 1) == nic "_"))) { print; break } } }' "${PROC_ROOT}/interrupts" | sed -E 's/^[[:space:]]*([0-9]+):.*/\1/' | grep -E '^[0-9]+$' || true); do
      plan_add "/proc/irq/${n}/smp_affinity_list" "${IRQ_CORES}"
    done
  fi
  plan_add_raise_only /proc/sys/net/core/somaxconn "${SOMAXCONN}"
  plan_add_range_widen /proc/sys/net/ipv4/ip_local_port_range "${PORT_RANGE}"
  plan_add_raise_only /proc/sys/fs/nr_open "${NOFILE}"
  plan_add_raise_only /proc/sys/fs/file-max "${NOFILE}"
  [ -e "${PROC_ROOT}/sys/net/netfilter/nf_conntrack_max" ] && plan_add_raise_only /proc/sys/net/netfilter/nf_conntrack_max 1048576
  return 0
}

current_of() { tr '\n' ' ' <"$(real_path "$1")" | sed -E 's/[[:space:]]+$//'; }

irqbalance_active() {
  command -v "${SYSTEMCTL}" >/dev/null 2>&1 && "${SYSTEMCTL}" is-active --quiet irqbalance 2>/dev/null
}

print_plan() {
  local e p t
  for e in "${PLAN[@]+"${PLAN[@]}"}"; do
    p="${e%%$'\t'*}"; t="${e#*$'\t'}"
    printf '%s: %s -> %s\n' "${p}" "$(current_of "${p}" 2>/dev/null || echo '?')" "${t}"
  done
  echo "irqbalance: 停止予定（systemctl stop irqbalance。現在 active なら）"
}

require_root_linux() {
  [ "${OS_NAME}" = Linux ] || die "${MODE} は Linux のみ"
  [ "${EUID_VALUE}" = 0 ] || die "${MODE} は root が必要"
  [ -n "${STATE_FILE}" ] || die "--state-file が必要"
}

check_state_path_new() {
  [ ! -L "${STATE_FILE}" ] || die "状態ファイルが symlink"
  [ ! -e "${STATE_FILE}" ] || die "状態ファイルが既に存在する（上書きしない）"
}

# 対象（パスまたは /dev/fd/N）が実行ユーザー所有かつ group/other 書き込み不可でなければ拒否する
# （fail-closed）。stat は symlink を辿る（-L）ため、fd 指定なら開いた実体そのものを検査する。
check_owner_mode() {
  local target="$1" what="$2" owner mode
  if stat -L -c '%u %a' "${target}" >/dev/null 2>&1; then
    read -r owner mode < <(stat -L -c '%u %a' "${target}")
  else
    read -r owner mode < <(stat -L -f '%u %Lp' "${target}")
  fi
  [[ "${owner}" =~ ^[0-9]+$ && "${mode}" =~ ^[0-7]{3,4}$ ]] || die "${what}の所有者・権限を取得できない"
  [ "${owner}" = "$(id -u)" ] || die "${what}の所有者が実行ユーザーでない"
  # 8 進の下 2 桁（group・other）に書き込みビット（2）があれば拒否
  local gm="${mode: -2}"
  [[ "${gm}" =~ [2367] ]] && die "${what}が group/other 書き込み可"
  return 0
}

# 祖先ディレクトリ（/ まで全て）が第三者に差し替えられないことを要求する。各祖先は所有者が
# root か実行ユーザーで、group/other 書き込み不可（sticky 付きは可。他者は他人所有のエントリを
# 改名・削除できない）でなければ拒否する（fail-closed）。symlink を含まない物理パスで検査する。
check_ancestors_safe() {
  local cur="$1" owner mode gm
  while :; do
    if stat -L -c '%u %a' "${cur}" >/dev/null 2>&1; then
      read -r owner mode < <(stat -L -c '%u %a' "${cur}")
    else
      read -r owner mode < <(stat -L -f '%u %Lp' "${cur}")
    fi
    [[ "${owner}" =~ ^[0-9]+$ && "${mode}" =~ ^[0-7]{3,4}$ ]] || die "祖先ディレクトリの所有者・権限を取得できない: ${cur}"
    [ "${owner}" = 0 ] || [ "${owner}" = "$(id -u)" ] || die "祖先ディレクトリの所有者が root でも実行ユーザーでもない: ${cur}"
    gm="${mode: -2}"
    if [[ "${gm}" =~ [2367] ]]; then
      # sticky（1000 ビット）付きのみ許容
      [ "${#mode}" = 4 ] && [[ "${mode:0:1}" =~ [1357] ]] || die "祖先ディレクトリが group/other 書き込み可: ${cur}"
    fi
    [ "${cur}" = / ] && break
    cur="$(dirname -- "${cur}")"
  done
}

# 状態ファイルの親ディレクトリは信頼できるものに限る。第三者が書けるディレクトリでは、
# 作成後にファイルや親を差し替えられ root が別ファイルへ追記・別ファイルから復元しうるため拒否する。
# 検査した物理パスへ STATE_FILE を置き換え、検証先と作成先を一致させる。
check_state_parent() {
  local dir phys
  dir="$(dirname -- "${STATE_FILE}")"
  [ -d "${dir}" ] && [ ! -L "${dir}" ] || die "状態ファイルの親ディレクトリが通常ディレクトリでない"
  phys="$(cd -P -- "${dir}" 2>/dev/null && pwd -P)" || die "状態ファイルの親ディレクトリを解決できない"
  check_owner_mode "${phys}" "状態ファイルの親ディレクトリ"
  check_ancestors_safe "${phys}"
  STATE_FILE="${phys%/}/$(basename -- "${STATE_FILE}")"
}

# 状態ファイルの 1 行を検証する（apply の保存前と restore で共用。不正なら 1 を返し理由を LINE_ERR へ）。
IRQB_LINE=$'service\tirqbalance\tactive'
valid_state_line() {
  local line="$1" p v
  LINE_ERR=""
  [ "${line}" = "${IRQB_LINE}" ] && return 0
  [[ "${line}" == *$'\t'* ]] || { LINE_ERR="形式が不正"; return 1; }
  p="${line%%$'\t'*}"; v="${line#*$'\t'}"
  [[ "${p}" =~ ${ALLOW_RE} ]] || { LINE_ERR="許可外の行: ${p}"; return 1; }
  valid_state_value "${p}" "${v}" || { LINE_ERR="値が不正: ${p}"; return 1; }
}

# 不変条件: 現在値を 1 回だけ読む → 保存行をメモリ上で確定・検証 → fd へ書いて成否を確認 →
# そこで初めて irqbalance 停止と書き換えに進む。変更前の失敗はすべて何も変えずに exit 2。
do_apply() {
  local e p t cur rc=0 stop_irqb=0
  local -a save=()
  require_root_linux; check_state_parent; check_state_path_new
  build_plan
  for e in "${PLAN[@]+"${PLAN[@]}"}"; do
    p="${e%%$'\t'*}"
    cur="$(current_of "${p}" 2>/dev/null)" || die "現在値を読めない（変更せず中止）: ${p}"
    save+=("${p}"$'\t'"${cur}")
  done
  if irqbalance_active; then save+=("${IRQB_LINE}"); stop_irqb=1; fi
  for e in "${save[@]+"${save[@]}"}"; do
    valid_state_line "${e}" || die "保存する行が復元時の検証を通らない（変更せず中止）: ${LINE_ERR}"
  done
  # 排他作成（noclobber = O_EXCL）したファイルの fd を保存完了まで保持し、以後はパスを開き直さない。
  local old_umask; old_umask="$(umask)"; umask 077
  set -o noclobber
  { exec 9>"${STATE_FILE}"; } 2>/dev/null || { set +o noclobber; umask "${old_umask}"; die "状態ファイルを作れない"; }
  set +o noclobber; umask "${old_umask}"
  if [ "${#save[@]}" -gt 0 ]; then
    printf '%s\n' "${save[@]}" >&9 || die "状態ファイルへ書けない（変更せず中止）"
  fi
  exec 9>&-
  if [ "${stop_irqb}" = 1 ]; then
    "${SYSTEMCTL}" stop irqbalance || { echo "irqbalance 停止に失敗" >&2; rc=1; }
  fi
  for e in "${PLAN[@]+"${PLAN[@]}"}"; do
    p="${e%%$'\t'*}"; t="${e#*$'\t'}"
    printf '%s' "${t}" >"$(real_path "${p}")" 2>/dev/null || { echo "書き込み失敗: ${p}" >&2; rc=1; }
  done
  return "${rc}"
}

# 状態ファイルを全行検証してから書き戻す（不正行が 1 行でもあれば何も書かない）。
do_restore() {
  local line p v rc=0
  [ "${MODE}" = restore-dry ] || require_root_linux
  [ -n "${STATE_FILE}" ] || die "--state-file が必要"
  check_state_parent
  [ ! -L "${STATE_FILE}" ] || die "状態ファイルが通常ファイルでない"
  # 1 回だけ開いた fd に対して種別・所有者・権限の検査と読み込みを行う（パスの開き直しをしない）。
  { exec 8<"${STATE_FILE}"; } 2>/dev/null || die "状態ファイルを開けない"
  # Linux の /dev/fd/N は開いた実体を指す。fstat 相当を持たない BSD 系（macOS）では /dev/fd が
  # 別実体の属性を返すためパスで検査する（書き込みを伴う --restore は Linux のみのため影響しない）。
  local ftarget=/dev/fd/8
  [ "$(uname -s)" = Linux ] || ftarget="${STATE_FILE}"
  [ -f "${ftarget}" ] || die "状態ファイルが通常ファイルでない"
  check_owner_mode "${ftarget}" "状態ファイル"
  local -a lines=()
  while IFS= read -r line || [ -n "${line}" ]; do
    [ -n "${line}" ] || continue
    lines+=("${line}")
  done <&8
  exec 8<&-
  for line in "${lines[@]+"${lines[@]}"}"; do
    valid_state_line "${line}" || die "状態ファイルの${LINE_ERR}"
  done
  [ "${MODE}" = restore-dry ] && { echo "状態ファイル検証 OK"; return 0; }
  # smt/control を先に戻す。SMT 無効化で offline のままの兄弟 CPU のパスは、
  # smt/control を戻して online 化するまで存在せず、先に書くと失敗するため。
  local pass
  for pass in smt rest; do
    for line in "${lines[@]+"${lines[@]}"}"; do
      p="${line%%$'\t'*}"
      if [ "${pass}" = smt ]; then
        [ "${p}" = /sys/devices/system/cpu/smt/control ] || continue
      elif [ "${p}" = /sys/devices/system/cpu/smt/control ]; then
        continue
      fi
      if [ "${line}" = "${IRQB_LINE}" ]; then
        "${SYSTEMCTL}" start irqbalance || { echo "irqbalance 起動に失敗" >&2; rc=1; }
        continue
      fi
      v="${line#*$'\t'}"
      printf '%s' "${v}" >"$(real_path "${p}")" 2>/dev/null || { echo "書き戻し失敗: ${p}" >&2; rc=1; }
    done
  done
  return "${rc}"
}

print_exec_prefix() {
  [ -n "${NUMA_NODE}" ] || die "--numa-node が必要"
  echo "ulimit -n ${NOFILE} && numactl --cpunodebind=${NUMA_NODE} --membind=${NUMA_NODE} --"
}

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) DRY=1; shift ;;
      --apply) MODE=apply; shift ;;
      --restore) MODE=restore; shift ;;
      --state-file) [ $# -ge 2 ] || die "値がない: $1"; STATE_FILE="$2"; shift 2 ;;
      --irq-cores) [ $# -ge 2 ] || die "値がない: $1"
        [[ "$2" =~ ^[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*$ ]] || die "--irq-cores の形式が不正"
        IRQ_CORES="$2"; shift 2 ;;
      --nic) [ $# -ge 2 ] || die "値がない: $1"
        [[ "$2" =~ ${NIC_RE} ]] || die "--nic の形式が不正"
        NIC="$2"; shift 2 ;;
      --smt) [ $# -ge 2 ] || die "値がない: $1"
        case "$2" in keep|off) SMT="$2" ;; *) die "--smt は keep か off" ;; esac; shift 2 ;;
      --somaxconn) [ $# -ge 2 ] || die "値がない: $1"; is_uint "$2" || die "--somaxconn は正の整数"; SOMAXCONN="$2"; shift 2 ;;
      --nofile) [ $# -ge 2 ] || die "値がない: $1"; is_uint "$2" || die "--nofile は正の整数"; NOFILE="$2"; shift 2 ;;
      --numa-node) [ $# -ge 2 ] || die "値がない: $1"; [[ "$2" =~ ^[0-9]{1,3}$ ]] || die "--numa-node は整数"; NUMA_NODE="$2"; shift 2 ;;
      --print-exec-prefix) PRINT_PREFIX=1; shift ;;
      -h|--help) usage; exit 0 ;;
      *) die "未知の引数: $1" ;;
    esac
  done
  if [ "${PRINT_PREFIX}" = 1 ]; then print_exec_prefix; exit 0; fi
  if [ -n "${IRQ_CORES}" ] && [ -z "${NIC}" ]; then die "--irq-cores には --nic が必要"; fi
  if [ -n "${IRQ_CORES}" ] && [ "${OS_NAME}" = Linux ] && [ ! -e "${SYS_ROOT}/class/net/${NIC}" ]; then die "NIC が存在しない"; fi
  if [ "${DRY}" = 1 ]; then
    case "${MODE}" in
      restore) MODE=restore-dry ;;
      apply) MODE=dry-run ;;
    esac
  fi
  case "${MODE}" in
    dry-run) build_plan; print_plan ;;
    restore-dry) do_restore ;;
    apply) do_apply ;;
    restore) do_restore ;;
  esac
}

main "$@"

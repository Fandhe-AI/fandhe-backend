#!/usr/bin/env bash
# env-manifest.sh: 計測環境のマニフェストを JSON で標準出力へ出す（読み取り専用、sudo 不要）。
# - 各葉は {"status":"ok","value":...} か {"status":"unavailable","reason":"..."}。採れない項目も落とさない
# - 入れない情報: hostname・ユーザー名・環境変数・IP・MAC・PCI アドレス・シリアル（生データ公開を想定）
# - 終了コード: 0 出力成功（取得不可があっても 0） / 2 引数誤り・jq なし
# - テスト用差し替え: FANDHE_BACKEND_ENV_MANIFEST_{SYS_ROOT,PROC_ROOT,OS}
set -euo pipefail

SYS_ROOT="${FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT:-/sys}"
PROC_ROOT="${FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT:-/proc}"
OS_NAME="${FANDHE_BACKEND_ENV_MANIFEST_OS:-$(uname -s)}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"

usage() {
  cat <<'USAGE'
usage: env-manifest.sh [--nic IFACE] [--lock PATH]...
  --nic IFACE  対象 NIC（省略時は既定経路から推定）
  --lock PATH  ハッシュを採る追加の Cargo.lock（リポジトリ配下の通常ファイル。複数可）
USAGE
}

die_usage() { echo "env-manifest.sh: $1" >&2; usage >&2; exit 2; }

item_ok() { jq -nc --arg v "$1" '{status:"ok",value:$v}'; }
item_ok_json() { jq -nc --argjson v "$1" '{status:"ok",value:$v}'; }
item_na() { jq -nc --arg r "$1" '{status:"unavailable",reason:$r}'; }

NIC_RE='^[A-Za-z0-9_:][A-Za-z0-9_.:-]{0,14}$'   # 先頭 . と - を拒否（. / .. / オプション注入の防止）

is_linux() { [ "${OS_NAME}" = "Linux" ]; }

# 値の取得はすべて capture を通す（取得コマンドをパイプの先頭に置かない）。以降は CAP_OUT の純変換のみ。
# - 引数: LABEL（理由に使う名前） OK_RCS（許容する終了コード、空白区切り） EMPTY（allow-empty|nonempty） CMD...
# - 成功なら 0 を返し標準出力を CAP_OUT へ。コマンドなし・許容外の終了コード・（nonempty 時の）空出力は
#   1 を返し、理由を CAP_ERR へ入れる。標準エラーは値に混ぜない
capture() {
  local label="$1" ok_rcs="$2" empty="$3"; shift 3
  CAP_OUT="" CAP_ERR="" CAP_RC=0
  if ! command -v "$1" >/dev/null 2>&1; then CAP_ERR="コマンドなし: $1"; return 1; fi
  CAP_OUT="$("$@" 2>/dev/null </dev/null)" || CAP_RC=$?
  case " ${ok_rcs} " in
    *" ${CAP_RC} "*) ;;
    *) CAP_ERR="取得失敗（終了コード ${CAP_RC}）: ${label}"; return 1 ;;
  esac
  if [ "${empty}" != allow-empty ] && [ -z "${CAP_OUT//[[:space:]]/}" ]; then
    CAP_ERR="出力が空: ${label}"; return 1
  fi
  return 0
}

# capture の結果をそのまま item 化する。
capture_item() { if capture "$@"; then item_ok "${CAP_OUT}"; else item_na "${CAP_ERR}"; fi; }

# ファイルを読む（存在・権限の事前判定 + 実際の読み取りの成否を両方見る）。成功時は CAP_OUT に内容。
capture_file() {
  local path="$1" empty="${2:-nonempty}"
  if [ ! -e "${path}" ]; then CAP_ERR="存在しない: ${path}"; return 1; fi
  if [ ! -r "${path}" ]; then CAP_ERR="読み取り権限なし: ${path}"; return 1; fi
  capture "${path}" 0 "${empty}" cat -- "${path}"
}

# 1 ファイルの内容（空白を畳んだ 1 行）を item 化する。空ファイルは unavailable。
read_file_item() {
  if ! is_linux; then item_na "Linux 以外（${OS_NAME}）"; return 0; fi
  if ! capture_file "$1"; then item_na "${CAP_ERR}"; return 0; fi
  item_ok "$(printf '%s' "${CAP_OUT}" | tr -s '[:space:]' ' ' | sed -E 's/^ //; s/ $//')"
}

sysctl_item() { read_file_item "${PROC_ROOT}/sys/$1"; }

# turbo を {source, raw, enabled} へ正規化する。no_turbo は 1 が無効、boost は 1 が有効で極性が逆。
# 0/1 以外の生値は意味を決められないため unavailable にする。
turbo_item() {
  local src="$1" path="$2" raw enabled
  raw="$(read_file_item "${path}")"
  if [ "$(jq -r .status <<<"${raw}")" != ok ]; then printf '%s\n' "${raw}"; return 0; fi
  raw="$(jq -r .value <<<"${raw}")"
  case "${src}:${raw}" in
    intel_pstate/no_turbo:0|cpufreq/boost:1) enabled=true ;;
    intel_pstate/no_turbo:1|cpufreq/boost:0) enabled=false ;;
    *) item_na "想定外の値（${src}）: ${raw}"; return 0 ;;
  esac
  item_ok_json "$(jq -nc --arg s "${src}" --arg r "${raw}" --argjson e "${enabled}" '{source:$s,raw:$r,enabled:$e}')"
}

# 版を取得する。標準出力の先頭行のみを使う。wrk は -v で版を出した後 usage で exit 1 し出力先も
# 定まらないため、wrk に限り標準エラーを合わせ、先頭が "wrk " の場合だけ終了コード 1 を許容する。
_merged_stderr() { "$@" 2>&1; }
cmd_version_item() {
  local cmd="$1"; shift
  if [ "${cmd}" = wrk ]; then
    if ! command -v wrk >/dev/null 2>&1; then item_na "コマンドなし: wrk"; return 0; fi
    if ! capture wrk "0 1" nonempty _merged_stderr wrk "$@" || [ "${CAP_OUT#wrk }" = "${CAP_OUT}" ]; then
      item_na "${CAP_ERR:-版を取得できない: wrk}"; return 0
    fi
  elif ! capture "${cmd}" 0 nonempty "${cmd}" "$@"; then
    item_na "${CAP_ERR}"; return 0
  fi
  item_ok "${CAP_OUT%%$'\n'*}"
}

# 全 CPU の同名ファイルの値の重複なし集合を item 化する。1 つでも読めなければ集合全体を unavailable。
cpu_set_item() {
  local rel="$1" f vals=() any=0
  if ! is_linux; then item_na "Linux 以外（${OS_NAME}）"; return 0; fi
  for f in "${SYS_ROOT}"/devices/system/cpu/cpu[0-9]*/"${rel}"; do
    [ -e "${f}" ] || continue
    any=1
    if ! capture_file "${f}"; then item_na "${CAP_ERR}"; return 0; fi
    vals+=("${CAP_OUT//$'\n'/}")
  done
  if [ "${any}" = 0 ]; then item_na "存在しない: cpu*/${rel}（仮想環境など）"; return 0; fi
  item_ok_json "$(printf '%s\n' "${vals[@]}" | sort -u | jq -R . | jq -sc .)"
}

# cpuinfo の "KEY : 値" 行の値を取り出す（純変換。一致なしは空）。
cpuinfo_field() { { grep -E "^$1[[:space:]]*:" <<<"$2" || true; } | cut -d: -f2- | sed -E 's/^[[:space:]]+//'; }

section_host() {
  local virt cpu_model ncpu ucode kr kv arch
  if capture getconf 0 nonempty getconf _NPROCESSORS_ONLN && [[ "${CAP_OUT}" =~ ^[0-9]+$ ]]; then
    ncpu="$(item_ok_json "${CAP_OUT}")"
  else ncpu="$(item_na "${CAP_ERR:-getconf の出力が整数でない}")"; fi
  kr="$(capture_item "uname -r" 0 nonempty uname -r)"
  if capture "uname -v" 0 nonempty uname -v; then kv="$(item_ok "$(printf '%s' "${CAP_OUT}" | cut -c1-200)")"
  else kv="$(item_na "${CAP_ERR}")"; fi
  arch="$(capture_item "uname -m" 0 nonempty uname -m)"
  if is_linux; then
    # systemd-detect-virt は仮想化なしで "none" を出し終了コード 1 を返す
    if command -v systemd-detect-virt >/dev/null 2>&1; then
      virt="$(capture_item systemd-detect-virt "0 1" nonempty systemd-detect-virt)"
    elif [ -e /.dockerenv ]; then virt="$(item_ok docker)"
    else virt="$(item_na "仮想化の判定手段なし")"; fi
    if capture_file "${PROC_ROOT}/cpuinfo"; then
      local info="${CAP_OUT}" model mc
      model="$(cpuinfo_field 'model name' "${info}" | head -n1)"
      if [ -n "${model}" ]; then cpu_model="$(item_ok "${model}")"
      else cpu_model="$(item_na "cpuinfo に model name 行なし（ARM 等）")"; fi
      mc="$(cpuinfo_field microcode "${info}" | sort -u)"
      if [ -n "${mc}" ]; then ucode="$(item_ok_json "$(printf '%s\n' "${mc}" | jq -R . | jq -sc .)")"
      else ucode="$(item_na "cpuinfo に microcode 行なし")"; fi
    else
      cpu_model="$(item_na "${CAP_ERR}")"; ucode="${cpu_model}"
    fi
  else
    virt="$(item_na "Linux 以外（${OS_NAME}）")"
    ucode="${virt}"
    cpu_model="$(capture_item "sysctl machdep.cpu.brand_string" 0 nonempty sysctl -n machdep.cpu.brand_string)"
  fi
  jq -nc --arg os "${OS_NAME}" --argjson kr "${kr}" --argjson kv "${kv}" --argjson arch "${arch}" \
    --argjson n "${ncpu}" --argjson virt "${virt}" --argjson cm "${cpu_model}" --argjson uc "${ucode}" \
    '{os:$os,kernel_release:$kr,kernel_version:$kv,arch:$arch,logical_cpus:$n,virtualization:$virt,cpu_model:$cm,microcode:$uc}'
}

# /proc/cmdline は NUL 区切りの場合があるため、NUL と空白を改行へ変換して読む（bash 変数は NUL を保持できない）。
_read_cmdline() { tr '\0' '\n' <"$1" | tr ' ' '\n'; }

section_cpu_power() {
  local turbo cstate_cmd smt_c smt_a cs dis na
  na="$(item_na "Linux 以外（${OS_NAME}）")"
  if ! is_linux; then turbo="${na}" cstate_cmd="${na}" dis="${na}"; else
    if [ -e "${SYS_ROOT}/devices/system/cpu/intel_pstate/no_turbo" ]; then
      turbo="$(turbo_item intel_pstate/no_turbo "${SYS_ROOT}/devices/system/cpu/intel_pstate/no_turbo")"
    elif [ -e "${SYS_ROOT}/devices/system/cpu/cpufreq/boost" ]; then
      turbo="$(turbo_item cpufreq/boost "${SYS_ROOT}/devices/system/cpu/cpufreq/boost")"
    else turbo="$(item_na "no_turbo / boost ともに存在しない")"; fi
    # 該当するカーネル引数がないこと自体は正常（空配列の ok）
    if [ ! -r "${PROC_ROOT}/cmdline" ]; then cstate_cmd="$(item_na "読み取り不可: ${PROC_ROOT}/cmdline")"
    elif capture "${PROC_ROOT}/cmdline" 0 nonempty _read_cmdline "${PROC_ROOT}/cmdline"; then
      cstate_cmd="$(item_ok_json "$({ grep -E '^(intel_idle\.max_cstate|processor\.max_cstate|idle)=' <<<"${CAP_OUT}" || true; } | jq -R . | jq -sc .)")"
    else cstate_cmd="$(item_na "${CAP_ERR}")"; fi
    cs="${SYS_ROOT}/devices/system/cpu/cpu0/cpuidle"
    if [ -d "${cs}" ]; then
      local d nm rows="" bad=""
      for d in "${cs}"/state[0-9]*; do
        [ -d "${d}" ] || continue
        if ! capture_file "${d}/name"; then bad="${CAP_ERR}"; break; fi
        nm="${CAP_OUT//$'\n'/}"
        if ! capture_file "${d}/disable"; then bad="${CAP_ERR}"; break; fi
        rows+="$(basename "${d}")"$'\t'"${nm}"$'\t'"${CAP_OUT//$'\n'/}"$'\n'
      done
      if [ -n "${bad}" ]; then dis="$(item_na "${bad}")"
      elif [ -z "${rows}" ]; then dis="$(item_na "cpu0/cpuidle に state がない")"
      else dis="$(item_ok_json "$(printf '%s' "${rows}" | jq -R 'split("\t")|{state:.[0],name:.[1],disable:.[2]}' | jq -sc .)")"; fi
    else dis="$(item_na "存在しない: cpu0/cpuidle（仮想環境など）")"; fi
  fi
  smt_c="$(read_file_item "${SYS_ROOT}/devices/system/cpu/smt/control")"
  smt_a="$(read_file_item "${SYS_ROOT}/devices/system/cpu/smt/active")"
  jq -nc --argjson gov "$(cpu_set_item cpufreq/scaling_governor)" --argjson turbo "${turbo}" \
    --argjson cmd "${cstate_cmd}" --argjson st "${dis}" \
    --argjson sc "${smt_c}" --argjson sa "${smt_a}" \
    '{governor:$gov,turbo:$turbo,cstate_kernel_args:$cmd,cstate_states:$st,smt_control:$sc,smt_active:$sa}'
}

# /proc/interrupts の本文から NIC の IRQ 番号を取り出す（純変換。数字だけの NIC 名は回数の列と区別する）。
# 引数: NIC 名、interrupts の内容、NIC の PCI アドレス（任意。例 0000:00:03.0）。
# 名前が NIC 名で始まる IRQ を返す。無ければ、名前が「@pci:<PCI アドレス>」で終わる IRQ を返す
# （gve 等は IRQ 名に NIC 名を含まず gve-ntfy-blk0@pci:0000:00:03.0 の形になる）。
nic_irqs_of() {
  awk -v nic="$1" -v pci="${3:-}" '
    { for (i = 2; i <= NF; i++) { t = $i
        if (t !~ /^[0-9]+$/ && (t == nic || (substr(t, 1, length(nic) + 1) == nic "-") || (substr(t, 1, length(nic) + 1) == nic "_"))) { byname[++nn] = $0; break }
        if (pci != "" && length(t) > length(pci) + 5 && substr(t, length(t) - length(pci) - 4) == "@pci:" pci) { bypci[++np] = $0; break } } }
    END { if (nn) for (k = 1; k <= nn; k++) print byname[k]; else for (k = 1; k <= np; k++) print bypci[k] }' <<<"$2" \
    | sed -E 's/^[[:space:]]*([0-9]+):.*/\1/' | { grep -E '^[0-9]+$' || true; }
}

section_irq_numa() {
  local irqb nodes aff nic="$1" cpus mems na
  na="$(item_na "Linux 以外（${OS_NAME}）")"
  if ! is_linux; then irqb="${na}" nodes="${na}" aff="${na}" cpus="${na}" mems="${na}"
  else
    # systemctl is-active は inactive 等で終了コード 3。systemd 非稼働（出力なし）は pgrep へフォールバック。
    # pgrep は 1 が「該当なし」、2 以上は失敗
    if capture "systemctl is-active irqbalance" "0 3" nonempty systemctl is-active irqbalance; then
      irqb="$(item_ok "${CAP_OUT}")"
    elif capture "pgrep -x irqbalance" "0 1" allow-empty pgrep -x irqbalance; then
      if [ "${CAP_RC}" = 0 ]; then irqb="$(item_ok active)"; else irqb="$(item_ok inactive)"; fi
    else irqb="$(item_na "systemctl から状態を得られず pgrep も失敗（${CAP_ERR}）")"; fi
    if compgen -G "${SYS_ROOT}/devices/system/node/node[0-9]*" >/dev/null; then
      local d nrows="" nbad=""
      for d in "${SYS_ROOT}"/devices/system/node/node[0-9]*; do
        # CPU を持たないメモリのみのノードは cpulist が空のため空出力を許容する
        if ! capture_file "${d}/cpulist" allow-empty; then nbad="${CAP_ERR}"; break; fi
        nrows+="$(basename "${d}")"$'\t'"${CAP_OUT//$'\n'/}"$'\n'
      done
      if [ -n "${nbad}" ]; then nodes="$(item_na "${nbad}")"
      else nodes="$(item_ok_json "$(printf '%s' "${nrows}" | jq -R 'split("\t")|{node:.[0],cpulist:.[1]}' | jq -sc .)")"; fi
    else nodes="$(item_na "存在しない: sys/devices/system/node")"; fi
    if [ -z "${nic}" ]; then aff="$(item_na "対象 NIC を特定できない")"
    elif ! capture_file "${PROC_ROOT}/interrupts"; then aff="$(item_na "${CAP_ERR}")"
    else
      local irqs n arows="" abad=""
      local pci=""
      # 取れなければ空のまま続行する（set -e で全体を止めない。リンク先が - 始まりでも basename が失敗しない）
      if [ -L "${SYS_ROOT}/class/net/${nic}/device" ]; then
        pci="$(readlink -- "${SYS_ROOT}/class/net/${nic}/device" 2>/dev/null || true)"
        pci="$(basename -- "${pci}" 2>/dev/null || true)"
      fi
      [[ "${pci}" =~ ^[0-9a-fA-F]{4}:[0-9a-fA-F]{2}:[0-9a-fA-F]{2}\.[0-7]$ ]] || pci=""
      irqs="$(nic_irqs_of "${nic}" "${CAP_OUT}" "${pci}")"
      if [ -z "${irqs}" ]; then aff="$(item_na "NIC ${nic} の IRQ が interrupts にない")"
      else
        for n in ${irqs}; do
          if ! capture_file "${PROC_ROOT}/irq/${n}/smp_affinity_list"; then abad="${CAP_ERR}"; break; fi
          arows+="${n}"$'\t'"${CAP_OUT//$'\n'/}"$'\n'
        done
        if [ -n "${abad}" ]; then aff="$(item_na "${abad}")"
        else aff="$(item_ok_json "$(printf '%s' "${arows}" | jq -R 'split("\t")|{irq:.[0],affinity:.[1]}' | jq -sc .)")"; fi
      fi
    fi
    if capture_file "${PROC_ROOT}/self/status"; then
      local st="${CAP_OUT}" cv mv
      cv="$({ grep -m1 '^Cpus_allowed_list:' <<<"${st}" || true; } | cut -f2)"
      mv="$({ grep -m1 '^Mems_allowed_list:' <<<"${st}" || true; } | cut -f2)"
      if [ -n "${cv}" ]; then cpus="$(item_ok "${cv}")"; else cpus="$(item_na "Cpus_allowed_list 行なし")"; fi
      if [ -n "${mv}" ]; then mems="$(item_ok "${mv}")"; else mems="$(item_na "Mems_allowed_list 行なし")"; fi
    else cpus="$(item_na "${CAP_ERR}")"; mems="${cpus}"; fi
  fi
  jq -nc --argjson i "${irqb}" --argjson a "${aff}" --argjson n "${nodes}" --argjson c "${cpus}" --argjson m "${mems}" \
    '{irqbalance:$i,nic_irq_affinity:$a,numa_nodes:$n,process_cpu_affinity:$c,process_mems_allowed:$m}'
}

section_limits() {
  local soft hard ctm ctc
  soft="$(capture_item "ulimit -Sn" 0 nonempty ulimit -Sn)"
  hard="$(capture_item "ulimit -Hn" 0 nonempty ulimit -Hn)"
  if is_linux && [ ! -d "${PROC_ROOT}/sys/net/netfilter" ]; then
    ctm="$(item_na "conntrack モジュール未ロード")"; ctc="${ctm}"
  else
    ctm="$(sysctl_item net/netfilter/nf_conntrack_max)"; ctc="$(sysctl_item net/netfilter/nf_conntrack_count)"
  fi
  jq -nc --argjson soft "${soft}" --argjson hard "${hard}" \
    --argjson fm "$(sysctl_item fs/file-max)" --argjson no "$(sysctl_item fs/nr_open)" \
    --argjson sc "$(sysctl_item net/core/somaxconn)" --argjson pr "$(sysctl_item net/ipv4/ip_local_port_range)" \
    --argjson ctm "${ctm}" --argjson ctc "${ctc}" \
    --argjson sb "$(sysctl_item net/ipv4/tcp_max_syn_backlog)" --argjson nb "$(sysctl_item net/core/netdev_max_backlog)" \
    --argjson tw "$(sysctl_item net/ipv4/tcp_tw_reuse)" \
    '{nofile_soft:$soft,nofile_hard:$hard,fs_file_max:$fm,fs_nr_open:$no,somaxconn:$sc,ip_local_port_range:$pr,
      nf_conntrack_max:$ctm,nf_conntrack_count:$ctc,tcp_max_syn_backlog:$sb,netdev_max_backlog:$nb,tcp_tw_reuse:$tw}'
}

# ethtool -i の "KEY: 値" を item 化する（行なし・空値は unavailable）。
ethtool_field_item() {
  local v
  v="$({ grep -m1 "^$1: " <<<"$2" || true; } | sed "s/^$1: //")"
  if [ -n "${v}" ]; then item_ok "${v}"; else item_na "ethtool -i に $1 の値なし"; fi
}

section_nic() {
  local nic="$1" base drv fw u
  if ! is_linux; then u="$(item_na "Linux 以外（${OS_NAME}）")"
  elif [ -z "${nic}" ]; then u="$(item_na "対象 NIC を特定できない")"; fi
  if [ -n "${u:-}" ]; then
    jq -nc --argjson u "${u}" '{driver:$u,firmware:$u,speed:$u,mtu:$u,rx_queues:$u,tx_queues:$u}'; return 0
  fi
  base="${SYS_ROOT}/class/net/${nic}"
  if capture "ethtool -i" 0 nonempty ethtool -i "${nic}"; then
    drv="$(ethtool_field_item driver "${CAP_OUT}")"
    fw="$(ethtool_field_item firmware-version "${CAP_OUT}")"
  else
    drv="$(item_na "${CAP_ERR}")"; fw="${drv}"
  fi
  jq -nc --argjson d "${drv}" --argjson f "${fw}" --argjson s "$(read_file_item "${base}/speed")" \
    --argjson m "$(read_file_item "${base}/mtu")" \
    --argjson rx "$(count_queues "${base}/queues" 'rx-*')" --argjson tx "$(count_queues "${base}/queues" 'tx-*')" \
    '{driver:$d,firmware:$f,speed:$s,mtu:$m,rx_queues:$rx,tx_queues:$tx}'
}

count_queues() {
  local dir="$1" pat="$2"
  if [ ! -d "${dir}" ]; then item_na "存在しない: ${dir}"; return 0; fi
  if ! capture "find ${dir}" 0 allow-empty find "${dir}" -mindepth 1 -maxdepth 1 -name "${pat}"; then item_na "${CAP_ERR}"; return 0; fi
  item_ok "$({ grep -c . <<<"${CAP_OUT}" || true; })"
}

section_sysctl() {
  local k out='{}' key
  for k in net/core/rmem_max net/core/wmem_max net/core/busy_poll net/core/busy_read \
           net/ipv4/tcp_rmem net/ipv4/tcp_wmem kernel/sched_autogroup_enabled; do
    key="${k//\//.}"
    out="$(jq -c --arg k "${key}" --argjson v "$(sysctl_item "${k}")" '.[$k]=$v' <<<"${out}")"
  done
  printf '%s\n' "${out}"
}

# Cargo.lock の sha256 を item 化する。ツール不在とハッシュ計算の失敗を区別し、64 桁の 16 進以外は不採用。
sha256_item() {
  local f="$1" rel="$2" h ok
  if command -v sha256sum >/dev/null 2>&1; then
    capture "sha256sum ${rel}" 0 nonempty sha256sum -- "${f}" && ok=1 || ok=0
  elif command -v shasum >/dev/null 2>&1; then
    capture "shasum ${rel}" 0 nonempty shasum -a 256 -- "${f}" && ok=1 || ok=0
  else item_na "sha256sum・shasum ともになし"; return 0; fi
  if [ "${ok}" = 0 ]; then item_na "${CAP_ERR}"; return 0; fi
  h="${CAP_OUT%% *}"
  if [[ "${h}" =~ ^[0-9a-f]{64}$ ]]; then item_ok "${h}"; else item_na "ハッシュの出力形式が不正: ${rel}"; fi
}

section_build() {
  local locks=("${REPO_ROOT}/Cargo.lock" "${EXTRA_LOCKS[@]+"${EXTRA_LOCKS[@]}"}") l rel h hashes='{}' rv commit dirty
  # rustc・cargo は rust-toolchain.toml を解決させるためリポジトリで実行する（関数はサブシェル内で動く）
  cd "${REPO_ROOT}" || { item_na "リポジトリへ移動できない"; return 0; }
  for l in "${locks[@]}"; do
    rel="${l#"${REPO_ROOT}"/}"
    if [ ! -f "${l}" ]; then h="$(item_na "存在しない: ${rel}")"; else h="$(sha256_item "${l}" "${rel}")"; fi
    hashes="$(jq -c --arg k "${rel}" --argjson v "${h}" '.[$k]=$v' <<<"${hashes}")"
  done
  if capture "rustc -vV" 0 nonempty rustc -vV; then
    local rrel rcommit
    rrel="$(awk -F': ' '/^release:/{print $2; exit}' <<<"${CAP_OUT}")"
    rcommit="$(awk -F': ' '/^commit-hash:/{print $2; exit}' <<<"${CAP_OUT}")"
    if [ -z "${rrel}" ]; then rv="$(item_na "rustc -vV に release 行なし")"
    elif [ -n "${rcommit}" ]; then rv="$(item_ok "${rrel} (${rcommit})")"
    else rv="$(item_ok "${rrel}")"; fi
  else rv="$(item_na "${CAP_ERR}")"; fi
  if capture "git rev-parse HEAD" 0 nonempty git -C "${REPO_ROOT}" rev-parse HEAD && [[ "${CAP_OUT}" =~ ^[0-9a-f]{40,64}$ ]]; then
    commit="$(item_ok "${CAP_OUT}")"
    # 変更なしは空出力が正常。失敗を「変更なし（false）」と記録しない
    if capture "git status" 0 allow-empty git -C "${REPO_ROOT}" status --porcelain; then
      if [ -z "${CAP_OUT}" ]; then dirty="$(item_ok_json false)"; else dirty="$(item_ok_json true)"; fi
    else dirty="$(item_na "${CAP_ERR}")"; fi
  else commit="$(item_na "${CAP_ERR:-git rev-parse HEAD の出力が不正}")"; dirty="${commit}"; fi
  jq -nc --argjson rv "${rv}" --argjson cv "$(cmd_version_item cargo --version)" --argjson h "${hashes}" \
    --argjson c "${commit}" --argjson d "${dirty}" \
    '{rustc:$rv,cargo:$cv,cargo_lock_sha256:$h,git_commit:$c,git_dirty:$d}'
}

section_tools() {
  local out='{}' t
  for t in oha wrk jq perf bash numactl ethtool; do
    local flag=--version; [ "${t}" = wrk ] && flag=-v
    out="$(jq -c --arg k "${t}" --argjson v "$(cmd_version_item "${t}" "${flag}")" '.[$k]=$v' <<<"${out}")"
  done
  printf '%s\n' "${out}"
}

# セクションを実行し、失敗・不正 JSON ならセクション単位の unavailable に倒す（取得不可があっても exit 0 の契約）。
run_section() {
  local name="$1" out; shift
  if out="$("$@")" && jq -e 'type == "object"' >/dev/null 2>&1 <<<"${out}"; then printf '%s\n' "${out}"
  else item_na "セクションの取得に失敗: ${name}"; fi
}

guess_nic() {
  is_linux || return 0
  command -v ip >/dev/null 2>&1 || return 0
  ip route show default 2>/dev/null | sed -n 's/.* dev \([A-Za-z0-9_.:-]*\).*/\1/p' | head -n1 || true
}

main() {
  NIC=""; EXTRA_LOCKS=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --nic) [ $# -ge 2 ] || die_usage "--nic に値がない"; NIC="$2"; shift 2 ;;
      --lock) [ $# -ge 2 ] || die_usage "--lock に値がない"; EXTRA_LOCKS+=("$2"); shift 2 ;;
      -h|--help) usage; exit 0 ;;
      *) die_usage "未知の引数: $1" ;;
    esac
  done
  command -v jq >/dev/null 2>&1 || { echo "env-manifest.sh: jq が必要（自動導入はしない）" >&2; exit 2; }
  if [ -n "${NIC}" ]; then
    [[ "${NIC}" =~ ${NIC_RE} ]] || die_usage "--nic の形式が不正"
    if is_linux && [ ! -e "${SYS_ROOT}/class/net/${NIC}" ]; then die_usage "NIC が存在しない"; fi
  else
    NIC="$(guess_nic)"
    [[ -z "${NIC}" || "${NIC}" =~ ${NIC_RE} ]] || NIC=""
  fi
  local i resolved
  for i in "${!EXTRA_LOCKS[@]}"; do
    [ ! -L "${EXTRA_LOCKS[$i]}" ] || die_usage "--lock に symlink は使えない"
    [ -f "${EXTRA_LOCKS[$i]}" ] || die_usage "--lock が通常ファイルでない"
    resolved="$(cd "$(dirname "${EXTRA_LOCKS[$i]}")" && pwd -P)/$(basename "${EXTRA_LOCKS[$i]}")"
    case "${resolved}" in "${REPO_ROOT}"/*) ;; *) die_usage "--lock はリポジトリ配下に限る" ;; esac
    EXTRA_LOCKS[i]="${resolved}"
  done

  jq -n \
    --arg ts "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --argjson host "$(run_section host section_host)" --argjson cp "$(run_section cpu_power section_cpu_power)" \
    --argjson irq "$(run_section irq_numa section_irq_numa "${NIC}")" --argjson lim "$(run_section limits section_limits)" \
    --argjson nic "$(run_section nic section_nic "${NIC}")" --argjson sy "$(run_section sysctl section_sysctl)" \
    --argjson b "$(run_section build section_build)" --argjson t "$(run_section tools section_tools)" \
    '{manifest_version:1,generated_at:$ts,host:$host,cpu_power:$cp,irq_numa:$irq,limits:$lim,nic:$nic,sysctl:$sy,build:$b,tools:$t}
     | .unavailable_count = ([.. | objects | select(.status? == "unavailable")] | length)'
}

main "$@"

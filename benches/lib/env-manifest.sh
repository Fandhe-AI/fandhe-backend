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

# turbo を {source, raw, enabled} へ正規化する。no_turbo は 1 が無効、boost は 1 が有効で極性が逆。
turbo_item() {
  local src="$1" path="$2" raw
  raw="$(read_file_item "${path}")"
  jq -c --arg src "${src}" '
    if .status != "ok" then .
    else (.value) as $r
      | {status:"ok",value:{source:$src,raw:$r,
          enabled:(if $src == "intel_pstate/no_turbo" then (if $r == "0" then true elif $r == "1" then false else null end)
                   else (if $r == "1" then true elif $r == "0" then false else null end) end)}}
    end' <<<"${raw}"
}

is_linux() { [ "${OS_NAME}" = "Linux" ]; }

# Linux 専用項目の前置判定。Linux でなければ理由付き unavailable を出して 1 を返す。
need_linux() {
  if ! is_linux; then item_na "Linux 以外（${OS_NAME}）"; return 1; fi
}

# 1 ファイルの内容（空白を畳んだ 1 行）を item 化する。
read_file_item() {
  local path="$1" v
  need_linux || return 0
  if [ ! -e "${path}" ]; then item_na "存在しない: ${path}"; return 0; fi
  if [ ! -r "${path}" ]; then item_na "読み取り権限なし: ${path}"; return 0; fi
  if ! v="$(tr -s '[:space:]' ' ' <"${path}" 2>/dev/null)"; then item_na "読み取り失敗: ${path}"; return 0; fi
  item_ok "$(printf '%s' "${v}" | sed -E 's/[[:space:]]+$//')"
}

sysctl_item() { read_file_item "${PROC_ROOT}/sys/$1"; }

cmd_version_item() {
  local cmd="$1"; shift
  local out rc=0
  if ! command -v "${cmd}" >/dev/null 2>&1; then item_na "コマンドなし: ${cmd}"; return 0; fi
  out="$("${cmd}" "$@" 2>&1 </dev/null)" || rc=$?
  out="${out%%$'\n'*}"
  # 非 0 終了はエラー出力を版として記録しない。例外は wrk のみ（-v は版を出力した後 usage で exit 1 する）
  # ため、先頭が "wrk " で始まる場合に限り許容する
  if [ "${rc}" -ne 0 ] && { [ "${cmd}" != "wrk" ] || [ "${out#wrk }" = "${out}" ]; }; then
    item_na "版の取得に失敗（終了コード ${rc}）: ${cmd}"; return 0
  fi
  if [ -z "${out}" ]; then
    item_na "版を取得できない: ${cmd}"; return 0
  fi
  item_ok "${out}"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  else return 1; fi
}

# 全 CPU の同名ファイルの値の重複なし集合を item 化する。
cpu_set_item() {
  local rel="$1" f v vals=() out
  need_linux || return 0
  local any=0
  for f in "${SYS_ROOT}"/devices/system/cpu/cpu[0-9]*/"${rel}"; do
    [ -e "${f}" ] || continue
    any=1
    if [ ! -r "${f}" ]; then item_na "読み取り権限なし: ${f}"; return 0; fi
    if ! v="$(tr -d '\n' <"${f}" 2>/dev/null)"; then item_na "読み取り失敗: ${f}"; return 0; fi
    vals+=("${v}")
  done
  if [ "${any}" = 0 ]; then item_na "存在しない: cpu*/${rel}（仮想環境など）"; return 0; fi
  out="$(printf '%s\n' "${vals[@]}" | sort -u | jq -R . | jq -sc .)"
  item_ok_json "${out}"
}

section_host() {
  local virt cpu_model ncpu ucode
  ncpu="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 0)"
  if is_linux; then
    if command -v systemd-detect-virt >/dev/null 2>&1; then
      local vout
      vout="$(systemd-detect-virt 2>/dev/null || true)"
      if [ -n "${vout}" ]; then virt="$(item_ok "${vout}")"; else virt="$(item_na "systemd-detect-virt が出力を返さない")"; fi
    elif [ -e /.dockerenv ]; then virt="$(item_ok docker)"
    else virt="$(item_na "仮想化の判定手段なし")"; fi
    if [ -r "${PROC_ROOT}/cpuinfo" ]; then
      local model
      model="$({ grep -m1 -E '^model name' "${PROC_ROOT}/cpuinfo" || true; } | cut -d: -f2- | sed -E 's/^[[:space:]]+//')"
      if [ -n "${model}" ]; then cpu_model="$(item_ok "${model}")"
      else cpu_model="$(item_na "cpuinfo に model name 行なし（ARM 等）")"; fi
      ucode="$({ grep -E '^microcode' "${PROC_ROOT}/cpuinfo" || true; } | cut -d: -f2- | sed -E 's/^[[:space:]]+//' | sort -u | jq -R . | jq -sc .)"
      if [ "${ucode}" = "[]" ]; then ucode="$(item_na "cpuinfo に microcode 行なし")"; else ucode="$(item_ok_json "${ucode}")"; fi
    else
      cpu_model="$(item_na "読み取り不可: ${PROC_ROOT}/cpuinfo")"
      ucode="$(item_na "読み取り不可: ${PROC_ROOT}/cpuinfo")"
    fi
  else
    virt="$(item_na "Linux 以外（${OS_NAME}）")"
    ucode="$(item_na "Linux 以外（${OS_NAME}）")"
    local brand
    brand="$(sysctl -n machdep.cpu.brand_string 2>/dev/null || true)"
    if [ -n "${brand}" ]; then cpu_model="$(item_ok "${brand}")"
    else cpu_model="$(item_na "sysctl machdep.cpu.brand_string を取得できない")"; fi
  fi
  jq -nc --arg os "${OS_NAME}" --arg kr "$(uname -r)" --arg kv "$(uname -v | cut -c1-200)" \
    --arg arch "$(uname -m)" --argjson n "${ncpu}" \
    --argjson virt "${virt}" --argjson cm "${cpu_model}" --argjson uc "${ucode}" \
    '{os:$os,kernel_release:$kr,kernel_version:$kv,arch:$arch,logical_cpus:$n,virtualization:$virt,cpu_model:$cm,microcode:$uc}'
}

section_cpu_power() {
  local turbo cstate_cmd cmdline smt_c smt_a cs names dis
  if ! is_linux; then turbo="$(need_linux || true)"; else
    if [ -e "${SYS_ROOT}/devices/system/cpu/intel_pstate/no_turbo" ]; then
      turbo="$(turbo_item intel_pstate/no_turbo "${SYS_ROOT}/devices/system/cpu/intel_pstate/no_turbo")"
    elif [ -e "${SYS_ROOT}/devices/system/cpu/cpufreq/boost" ]; then
      turbo="$(turbo_item cpufreq/boost "${SYS_ROOT}/devices/system/cpu/cpufreq/boost")"
    else turbo="$(item_na "no_turbo / boost ともに存在しない")"; fi
  fi
  if is_linux; then
    if [ -r "${PROC_ROOT}/cmdline" ]; then
      cmdline="$(tr ' ' '\n' <"${PROC_ROOT}/cmdline" | { grep -E '^(intel_idle\.max_cstate|processor\.max_cstate|idle)=' || true; } | jq -R . | jq -sc . || echo '[]')"
      cstate_cmd="$(item_ok_json "${cmdline:-[]}")"
    else cstate_cmd="$(item_na "読み取り不可: ${PROC_ROOT}/cmdline")"; fi
    cs="${SYS_ROOT}/devices/system/cpu/cpu0/cpuidle"
    if [ -d "${cs}" ]; then
      local d nm dv bad=""
      names=""
      for d in "${cs}"/state[0-9]*; do
        [ -d "${d}" ] || continue
        if ! nm="$(cat "${d}/name" 2>/dev/null)" || ! dv="$(cat "${d}/disable" 2>/dev/null)"; then
          bad="${d}"; break
        fi
        names+="$(basename "${d}")"$'\t'"${nm}"$'\t'"${dv}"$'\n'
      done
      if [ -n "${bad}" ]; then dis="$(item_na "読み取り失敗: ${bad}")"
      else
        names="$(printf '%s' "${names}" | jq -R 'split("\t")|{state:.[0],name:.[1],disable:.[2]}' | jq -sc .)"
        dis="$(item_ok_json "${names}")"
      fi
    else dis="$(item_na "存在しない: cpu0/cpuidle（仮想環境など）")"; fi
  else
    cstate_cmd="$(need_linux || true)"; dis="$(need_linux || true)"
  fi
  smt_c="$(read_file_item "${SYS_ROOT}/devices/system/cpu/smt/control")"
  smt_a="$(read_file_item "${SYS_ROOT}/devices/system/cpu/smt/active")"
  jq -nc --argjson gov "$(cpu_set_item cpufreq/scaling_governor)" --argjson turbo "${turbo}" \
    --argjson cmd "${cstate_cmd}" --argjson st "${dis}" \
    --argjson sc "${smt_c}" --argjson sa "${smt_a}" \
    '{governor:$gov,turbo:$turbo,cstate_kernel_args:$cmd,cstate_states:$st,smt_control:$sc,smt_active:$sa}'
}

section_irq_numa() {
  local irqb nodes aff nic="$1" status_file cpus mems
  if ! is_linux; then irqb="$(need_linux || true)"; nodes="$(need_linux || true)"; aff="$(need_linux || true)"
  else
    # systemctl が出力を返さない環境（systemd 非稼働のコンテナ等）は pgrep へフォールバックする
    local irqb_state=""
    if command -v systemctl >/dev/null 2>&1; then
      irqb_state="$(systemctl is-active irqbalance 2>/dev/null || true)"
    fi
    if [ -n "${irqb_state}" ]; then irqb="$(item_ok "${irqb_state}")"
    elif command -v pgrep >/dev/null 2>&1; then
      if pgrep -x irqbalance >/dev/null 2>&1; then irqb="$(item_ok active)"; else irqb="$(item_ok inactive)"; fi
    else irqb="$(item_na "systemctl から状態を得られず pgrep もなし")"; fi
    if compgen -G "${SYS_ROOT}/devices/system/node/node[0-9]*" >/dev/null; then
      local d cl nbad="" nrows=""
      for d in "${SYS_ROOT}"/devices/system/node/node[0-9]*; do
        if ! cl="$(cat "${d}/cpulist" 2>/dev/null)"; then nbad="${d}"; break; fi
        nrows+="$(basename "${d}")"$'\t'"${cl}"$'\n'
      done
      if [ -n "${nbad}" ]; then nodes="$(item_na "読み取り失敗: ${nbad}/cpulist")"
      else
        nodes="$(printf '%s' "${nrows}" | jq -R 'split("\t")|{node:.[0],cpulist:.[1]}' | jq -sc .)"
        nodes="$(item_ok_json "${nodes}")"
      fi
    else nodes="$(item_na "存在しない: sys/devices/system/node")"; fi
    if [ -z "${nic}" ]; then aff="$(item_na "対象 NIC を特定できない")"
    elif [ ! -r "${PROC_ROOT}/interrupts" ]; then aff="$(item_na "読み取り不可: ${PROC_ROOT}/interrupts")"
    else
      local irqs; irqs="$(awk -v nic="${nic}" '{ for (i = 2; i <= NF; i++) { t = $i; if (t !~ /^[0-9]+$/ && (t == nic || (substr(t, 1, length(nic) + 1) == nic "-") || (substr(t, 1, length(nic) + 1) == nic "_"))) { print; break } } }' "${PROC_ROOT}/interrupts" | sed -E 's/^[[:space:]]*([0-9]+):.*/\1/' | grep -E '^[0-9]+$' || true)"
      if [ -z "${irqs}" ]; then aff="$(item_na "NIC ${nic} の IRQ が interrupts にない")"
      else
        local n al abad="" arows=""
        for n in ${irqs}; do
          if ! al="$(cat "${PROC_ROOT}/irq/${n}/smp_affinity_list" 2>/dev/null)"; then abad="${n}"; break; fi
          arows+="${n}"$'\t'"${al}"$'\n'
        done
        if [ -n "${abad}" ]; then aff="$(item_na "IRQ ${abad} の smp_affinity_list を読めない")"
        else
          aff="$(printf '%s' "${arows}" | jq -R 'split("\t")|{irq:.[0],affinity:.[1]}' | jq -sc .)"
          aff="$(item_ok_json "${aff}")"
        fi
      fi
    fi
  fi
  status_file="${PROC_ROOT}/self/status"
  cpus="$(need_linux || true)"; mems="$(need_linux || true)"
  if is_linux; then
    if [ -r "${status_file}" ]; then
      local cv mv
      cv="$({ grep -m1 '^Cpus_allowed_list' "${status_file}" || true; } | cut -f2)"
      mv="$({ grep -m1 '^Mems_allowed_list' "${status_file}" || true; } | cut -f2)"
      if [ -n "${cv}" ]; then cpus="$(item_ok "${cv}")"; else cpus="$(item_na "Cpus_allowed_list 行なし")"; fi
      if [ -n "${mv}" ]; then mems="$(item_ok "${mv}")"; else mems="$(item_na "Mems_allowed_list 行なし")"; fi
    else cpus="$(item_na "読み取り不可: ${status_file}")"; mems="${cpus}"; fi
  fi
  jq -nc --argjson i "${irqb}" --argjson a "${aff}" --argjson n "${nodes}" --argjson c "${cpus}" --argjson m "${mems}" \
    '{irqbalance:$i,nic_irq_affinity:$a,numa_nodes:$n,process_cpu_affinity:$c,process_mems_allowed:$m}'
}

section_limits() {
  local ct soft hard
  soft="$(item_ok "$(ulimit -Sn)")"; hard="$(item_ok "$(ulimit -Hn)")"
  if is_linux && [ ! -d "${PROC_ROOT}/sys/net/netfilter" ]; then ct="$(item_na "conntrack モジュール未ロード")"
  else ct="$(sysctl_item net/netfilter/nf_conntrack_max)"; fi
  jq -nc --argjson soft "${soft}" --argjson hard "${hard}" \
    --argjson fm "$(sysctl_item fs/file-max)" --argjson no "$(sysctl_item fs/nr_open)" \
    --argjson sc "$(sysctl_item net/core/somaxconn)" --argjson pr "$(sysctl_item net/ipv4/ip_local_port_range)" \
    --argjson ctm "${ct}" --argjson ctc "$(if is_linux && [ ! -d "${PROC_ROOT}/sys/net/netfilter" ]; then item_na "conntrack モジュール未ロード"; else sysctl_item net/netfilter/nf_conntrack_count; fi)" \
    --argjson sb "$(sysctl_item net/ipv4/tcp_max_syn_backlog)" --argjson nb "$(sysctl_item net/core/netdev_max_backlog)" \
    --argjson tw "$(sysctl_item net/ipv4/tcp_tw_reuse)" \
    '{nofile_soft:$soft,nofile_hard:$hard,fs_file_max:$fm,fs_nr_open:$no,somaxconn:$sc,ip_local_port_range:$pr,
      nf_conntrack_max:$ctm,nf_conntrack_count:$ctc,tcp_max_syn_backlog:$sb,netdev_max_backlog:$nb,tcp_tw_reuse:$tw}'
}

section_nic() {
  local nic="$1" base ethi drv fw
  if ! is_linux; then jq -nc --argjson u "$(need_linux || true)" '{driver:$u,firmware:$u,speed:$u,mtu:$u,rx_queues:$u,tx_queues:$u}'; return; fi
  if [ -z "${nic}" ]; then
    jq -nc --argjson u "$(item_na "対象 NIC を特定できない")" '{driver:$u,firmware:$u,speed:$u,mtu:$u,rx_queues:$u,tx_queues:$u}'; return
  fi
  base="${SYS_ROOT}/class/net/${nic}"
  if command -v ethtool >/dev/null 2>&1 && ethi="$(ethtool -i "${nic}" 2>/dev/null)"; then
    drv="$(item_ok "$(printf '%s\n' "${ethi}" | sed -n 's/^driver: //p')")"
    fw="$(item_ok "$(printf '%s\n' "${ethi}" | sed -n 's/^firmware-version: //p')")"
  else
    drv="$(item_na "ethtool なし、または取得失敗")"; fw="${drv}"
  fi
  jq -nc --argjson d "${drv}" --argjson f "${fw}" --argjson s "$(read_file_item "${base}/speed")" \
    --argjson m "$(read_file_item "${base}/mtu")" \
    --argjson rx "$(count_queues "${base}/queues" 'rx-*')" --argjson tx "$(count_queues "${base}/queues" 'tx-*')" \
    '{driver:$d,firmware:$f,speed:$s,mtu:$m,rx_queues:$rx,tx_queues:$tx}'
}

count_queues() {
  local dir="$1" pat="$2" n
  if [ ! -d "${dir}" ]; then item_na "存在しない: ${dir}"; return 0; fi
  n="$(find "${dir}" -maxdepth 1 -name "${pat}" | wc -l | tr -d ' ')"
  item_ok "${n}"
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

section_build() {
  local locks=("${REPO_ROOT}/Cargo.lock" "${EXTRA_LOCKS[@]+"${EXTRA_LOCKS[@]}"}") l rel h hashes='{}' rv commit dirty
  for l in "${locks[@]}"; do
    rel="${l#"${REPO_ROOT}"/}"
    if [ ! -f "${l}" ]; then h="$(item_na "存在しない: ${rel}")"
    elif h="$(sha256_of "${l}")" && [ -n "${h}" ]; then h="$(item_ok "${h}")"
    else h="$(item_na "sha256sum・shasum ともになし")"; fi
    hashes="$(jq -c --arg k "${rel}" --argjson v "${h}" '.[$k]=$v' <<<"${hashes}")"
  done
  if command -v rustc >/dev/null 2>&1; then
    local rvv rrel rcommit
    if rvv="$(cd "${REPO_ROOT}" && rustc -vV 2>/dev/null)"; then
      rrel="$(awk -F': ' '/^release:/{print $2; exit}' <<<"${rvv}")"
      rcommit="$(awk -F': ' '/^commit-hash:/{print $2; exit}' <<<"${rvv}")"
      if [ -z "${rrel}" ]; then rv="$(item_na "rustc -vV に release 行なし")"
      elif [ -n "${rcommit}" ]; then rv="$(item_ok "${rrel} (${rcommit})")"
      else rv="$(item_ok "${rrel}")"; fi
    else rv="$(item_na "rustc -vV が失敗（rustup の toolchain 未導入など）")"; fi
  else rv="$(item_na "コマンドなし: rustc")"; fi
  if commit="$(git -C "${REPO_ROOT}" rev-parse HEAD 2>/dev/null)"; then
    commit="$(item_ok "${commit}")"
    if [ -z "$(git -C "${REPO_ROOT}" status --porcelain 2>/dev/null)" ]; then dirty="$(item_ok_json false)"; else dirty="$(item_ok_json true)"; fi
  else commit="$(item_na "git 管理外または git なし")"; dirty="${commit}"; fi
  jq -nc --argjson rv "${rv}" --argjson cv "$(cd "${REPO_ROOT}" && cmd_version_item cargo --version)" --argjson h "${hashes}" \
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
    --argjson host "$(section_host)" --argjson cp "$(section_cpu_power)" \
    --argjson irq "$(section_irq_numa "${NIC}")" --argjson lim "$(section_limits)" \
    --argjson nic "$(section_nic "${NIC}")" --argjson sy "$(section_sysctl)" \
    --argjson b "$(section_build)" --argjson t "$(section_tools)" \
    '{manifest_version:1,generated_at:$ts,host:$host,cpu_power:$cp,irq_numa:$irq,limits:$lim,nic:$nic,sysctl:$sy,build:$b,tools:$t}
     | .unavailable_count = ([.. | objects | select(.status? == "unavailable")] | length)'
}

main "$@"

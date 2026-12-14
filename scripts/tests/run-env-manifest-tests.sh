#!/usr/bin/env bash
# env-manifest.sh / noise-controls.sh のセルフテスト（fixture の sysfs・proc を使うオフライン検査）。
set -uo pipefail
umask 022   # 状態ファイルの権限検査が実行環境の umask（002 等）に左右されないよう固定する

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
EM="${ROOT}/benches/lib/env-manifest.sh"
NC="${ROOT}/benches/noise-controls.sh"
command -v jq >/dev/null 2>&1 || { echo "jq が必要" >&2; exit 2; }

T="$(mktemp -d)"
trap 'rm -rf "${T}"' EXIT
PASS=0 FAIL=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1" >&2; }
check() { # desc expected actual
  if [ "$2" = "$3" ]; then ok "$1"; else ng "$1 (expected='$2' actual='$3')"; fi
}

SYS="${T}/sys" PRC="${T}/proc"
mkdir -p "${SYS}/devices/system/cpu/cpu0/cpufreq" "${SYS}/devices/system/cpu/cpu1/cpufreq" \
  "${SYS}/devices/system/cpu/cpu0/cpuidle/state2" "${SYS}/devices/system/cpu/smt" \
  "${SYS}/devices/system/node/node0" "${SYS}/class/net/eth0/queues/rx-0" "${SYS}/class/net/eth0/queues/tx-0" \
  "${PRC}/sys/net/core" "${PRC}/sys/net/ipv4" "${PRC}/self" "${PRC}/irq/33" "${PRC}/irq/34"
echo powersave >"${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor"
echo powersave >"${SYS}/devices/system/cpu/cpu1/cpufreq/scaling_governor"
echo C6 >"${SYS}/devices/system/cpu/cpu0/cpuidle/state2/name"
echo 0 >"${SYS}/devices/system/cpu/cpu0/cpuidle/state2/disable"
echo on >"${SYS}/devices/system/cpu/smt/control"
echo 1 >"${SYS}/devices/system/cpu/smt/active"
echo 0-3 >"${SYS}/devices/system/node/node0/cpulist"
echo 1500 >"${SYS}/class/net/eth0/mtu"
echo 4096 >"${PRC}/sys/net/core/somaxconn"
printf '32768\t60999\n' >"${PRC}/sys/net/ipv4/ip_local_port_range"
printf 'Name:\tx\nCpus_allowed_list:\t0-3\nMems_allowed_list:\t0\n' >"${PRC}/self/status"
echo 0-3 >"${PRC}/irq/33/smp_affinity_list"
echo 0-3 >"${PRC}/irq/34/smp_affinity_list"
printf ' 33:  1 2  PCI-MSI  eth0-TxRx-0\n 34:  1 2  PCI-MSI  eth01-TxRx-0\n' >"${PRC}/interrupts"
printf 'model name\t: Fixture CPU\nmicrocode\t: 0x1\n' >"${PRC}/cpuinfo"
echo 'BOOT_IMAGE=x intel_idle.max_cstate=1 quiet' >"${PRC}/cmdline"

run_linux() {
  FANDHE_BACKEND_ENV_MANIFEST_OS=Linux FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT="${SYS}" \
    FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT="${PRC}" bash "${EM}" "$@"
}

# 1. 妥当な JSON と必須キー
OUT="$(run_linux --nic eth0)"; rc=$?
check "linux: exit 0" 0 "${rc}"
check "linux: jq 解釈 + manifest_version" true "$(jq -e '.manifest_version == 1' <<<"${OUT}")"
check "linux: 必須キー" true "$(jq -e 'has("host") and has("cpu_power") and has("irq_numa") and has("limits") and has("nic") and has("sysctl") and has("build") and has("tools")' <<<"${OUT}")"

# 2. fixture の値
check "governor 集合" '["powersave"]' "$(jq -c '.cpu_power.governor.value' <<<"${OUT}")"
check "smt_active" 1 "$(jq -r '.cpu_power.smt_active.value' <<<"${OUT}" | tr -d ' ')"
check "somaxconn" 4096 "$(jq -r '.limits.somaxconn.value' <<<"${OUT}")"
check "port_range" "32768 60999" "$(jq -r '.limits.ip_local_port_range.value' <<<"${OUT}")"
check "Cpus_allowed_list" 0-3 "$(jq -r '.irq_numa.process_cpu_affinity.value' <<<"${OUT}")"
check "nic irq affinity" 33 "$(jq -r '.irq_numa.nic_irq_affinity.value[0].irq' <<<"${OUT}")"
check "nic irq は別 NIC（eth01）を含まない" 1 "$(jq -r '.irq_numa.nic_irq_affinity.value | length' <<<"${OUT}")"

# 2b. IRQ 名に NIC 名を含まないドライバ（gve 等）は、NIC の PCI アドレスで照合する（#1090）
G="${T}/gve"; mkdir -p "${G}/sys/class/net/ens3" "${G}/sys/devices/pci0000:00/0000:00:03.0" "${G}/proc/irq/41" "${G}/proc/irq/42" "${G}/proc/irq/43" "${G}/proc/self"
ln -s "../../../devices/pci0000:00/0000:00:03.0" "${G}/sys/class/net/ens3/device"
echo 1460 >"${G}/sys/class/net/ens3/mtu"
cp "${PRC}/self/status" "${G}/proc/self/status"
echo 0 >"${G}/proc/irq/41/smp_affinity_list"; echo 1 >"${G}/proc/irq/42/smp_affinity_list"; echo 0-7 >"${G}/proc/irq/43/smp_affinity_list"
printf ' 41:  5 0  PCI-MSIX-0000:00:03.0 0-edge gve-ntfy-blk0@pci:0000:00:03.0\n 42:  0 5  PCI-MSIX-0000:00:03.0 1-edge gve-ntfy-blk1@pci:0000:00:03.0\n 43:  0 0  PCI-MSIX-0000:00:04.0 0-edge nvme0q0@pci:0000:00:04.0\n' >"${G}/proc/interrupts"
OUTG="$(FANDHE_BACKEND_ENV_MANIFEST_OS=Linux FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT="${G}/sys" FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT="${G}/proc" bash "${EM}" --nic ens3)"
check "gve: PCI アドレスで IRQ を照合" '["41:0","42:1"]' "$(jq -c '[.irq_numa.nic_irq_affinity.value[] | "\(.irq):\(.affinity)"]' <<<"${OUTG}")"
rm "${G}/sys/class/net/ens3/device"
OUTG="$(FANDHE_BACKEND_ENV_MANIFEST_OS=Linux FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT="${G}/sys" FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT="${G}/proc" bash "${EM}" --nic ens3)"
check "gve: PCI アドレス不明なら従来どおり unavailable" unavailable "$(jq -r '.irq_numa.nic_irq_affinity.status' <<<"${OUTG}")"
# device のリンク先が「-」始まりでも basename / readlink が失敗せず、PCI 不明として処理を続ける
ln -s -- "-weird" "${G}/sys/class/net/ens3/device"
OUTG="$(FANDHE_BACKEND_ENV_MANIFEST_OS=Linux FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT="${G}/sys" FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT="${G}/proc" bash "${EM}" --nic ens3)"
check "gve: device のリンク先が - 始まりでも継続し unavailable" unavailable "$(jq -r '.irq_numa.nic_irq_affinity.status' <<<"${OUTG}")"
check "nic rx queues" 1 "$(jq -r '.nic.rx_queues.value' <<<"${OUT}")"

# 3. 取得不可は理由付き・件数一致
check "存在しない項目は unavailable" unavailable "$(jq -r '.limits.fs_file_max.status' <<<"${OUT}")"
check "unavailable は reason 付き" true "$(jq '[.. | objects | select(.status? == "unavailable") | .reason] | all(type == "string" and length > 0)' <<<"${OUT}")"
check "unavailable_count 一致" "$(jq '[.. | objects | select(.status? == "unavailable")] | length' <<<"${OUT}")" "$(jq '.unavailable_count' <<<"${OUT}")"
JQDIR="$(dirname "$(command -v jq)")"
if [ ! -e "${JQDIR}/ethtool" ]; then
  check "コマンドなしは理由付き" "コマンドなし: ethtool" "$(PATH="${JQDIR}" FANDHE_BACKEND_ENV_MANIFEST_OS=Linux FANDHE_BACKEND_ENV_MANIFEST_SYS_ROOT="${SYS}" \
    FANDHE_BACKEND_ENV_MANIFEST_PROC_ROOT="${PRC}" "${BASH}" "${EM}" 2>/dev/null | jq -r '.tools.ethtool.reason')"
fi

# 4. Linux 以外
OUT="$(FANDHE_BACKEND_ENV_MANIFEST_OS=Darwin bash "${EM}")"; rc=$?
check "darwin: exit 0" 0 "${rc}"
check "darwin: governor は Linux 以外" "Linux 以外（Darwin）" "$(jq -r '.cpu_power.governor.reason' <<<"${OUT}")"

# 5. プライバシー
HN="$(hostname)"
if jq -e --arg h "${HN}" '[.. | strings | select(. == $h)] | length == 0' <<<"${OUT}" >/dev/null; then ok "hostname を含まない"; else ng "hostname を含む"; fi

# 6. 引数検証
bash "${EM}" --bogus >/dev/null 2>&1; check "未知の引数は exit 2" 2 "$?"
FANDHE_BACKEND_ENV_MANIFEST_OS=Linux bash "${EM}" --nic 'eth0;rm' >/dev/null 2>&1; check "不正な --nic は exit 2" 2 "$?"
ln -s "${ROOT}/Cargo.lock" "${T}/lock-link"
bash "${EM}" --lock "${T}/lock-link" >/dev/null 2>&1; check "symlink の --lock は exit 2" 2 "$?"
bash "${EM}" --lock /etc/hosts >/dev/null 2>&1; check "リポジトリ外 --lock は exit 2" 2 "$?"

# 6b. 一致なしでも壊れない（cmdline に該当 arg なし・cpuinfo に microcode なし）
echo 'BOOT_IMAGE=x quiet' >"${PRC}/cmdline"
printf 'model name\t: Fixture CPU\n' >"${PRC}/cpuinfo"
OUT="$(run_linux --nic eth0)"; rc=$?
check "一致なし: exit 0" 0 "${rc}"
check "一致なし: cstate_kernel_args は空配列" "[]" "$(jq -c '.cpu_power.cstate_kernel_args.value' <<<"${OUT}")"
check "一致なし: microcode は unavailable" "unavailable" "$(jq -r '.host.microcode.status' <<<"${OUT}")"
echo 'BOOT_IMAGE=x intel_idle.max_cstate=1 quiet' >"${PRC}/cmdline"
printf 'model name\t: Fixture CPU\nmicrocode\t: 0x1\n' >"${PRC}/cpuinfo"

# 7. 実機で動く
if bash "${EM}" | jq -e . >/dev/null; then ok "実機で jq -e . が通る"; else ng "実機の出力が不正"; fi

# 8. noise-controls
nc() { FANDHE_BACKEND_NOISE_SYS_ROOT="${SYS}" FANDHE_BACKEND_NOISE_PROC_ROOT="${PRC}" FANDHE_BACKEND_NOISE_OS=Linux bash "${NC}" "$@"; }
before="$(find "${T}/sys" "${T}/proc" -type f -exec cat {} + | cksum)"
PLANOUT="$(nc --dry-run --nic eth0 --irq-cores 2-3 2>/dev/null)"; rc=$?
check "dry-run: exit 0" 0 "${rc}"
case "${PLANOUT}" in *"scaling_governor: powersave -> performance"*) ok "dry-run: governor 計画" ;; *) ng "dry-run: governor 計画なし" ;; esac
case "${PLANOUT}" in *"irq/34/"*) ng "dry-run: 別 NIC の IRQ を計画に含む" ;; *) ok "dry-run: 別 NIC の IRQ を除外" ;; esac
case "${PLANOUT}" in *"smp_affinity_list: 0-3 -> 2-3"*) ok "dry-run: irq 計画" ;; *) ng "dry-run: irq 計画なし" ;; esac
check "dry-run は fixture を書き換えない" "${before}" "$(find "${T}/sys" "${T}/proc" -type f -exec cat {} + | cksum)"
FANDHE_BACKEND_NOISE_OS=Darwin bash "${NC}" --apply --state-file "${T}/st" >/dev/null 2>&1; check "Linux 以外の --apply は exit 2" 2 "$?"
printf '/etc/passwd\tx\n' >"${T}/bad-state"
nc --restore --dry-run --state-file "${T}/bad-state" >/dev/null 2>&1; check "許可外の状態ファイルは exit 2" 2 "$?"
printf '/proc/sys/net/core/somaxconn\t4096\n' >"${T}/good-state"
nc --restore --dry-run --state-file "${T}/good-state" >/dev/null 2>&1; check "許可内の状態ファイルは exit 0" 0 "$?"
printf '/proc/sys/fs/file-max\t1000\n' >"${T}/filemax-state"
nc --restore --dry-run --state-file "${T}/filemax-state" >/dev/null 2>&1; check "file-max（ハイフン付き）の状態ファイルは exit 0" 0 "$?"
nc --irq-cores 'a;b' --nic eth0 >/dev/null 2>&1; check "不正な --irq-cores は exit 2" 2 "$?"
nc --somaxconn 0 >/dev/null 2>&1; check "不正な --somaxconn は exit 2" 2 "$?"
nc --dry-run --nic nosuchnic --irq-cores 2-3 >/dev/null 2>&1; check "存在しない NIC は exit 2" 2 "$?"
mkdir -p "${SYS}/class/net/2"
NUMOUT="$(nc --dry-run --nic 2 --irq-cores 1 2>/dev/null)"; check "数字だけの NIC でも exit 0" 0 "$?"
case "${NUMOUT}" in *"/proc/irq/"*) ng "数字だけの NIC が回数の列に一致して IRQ を計画に含む" ;; *) ok "数字だけの NIC は回数の列に一致しない" ;; esac
rmdir "${SYS}/class/net/2"

# 9. --apply / --restore の往復（fixture 上。root 判定と systemctl は環境変数で差し替え）
ncr() { FANDHE_BACKEND_NOISE_UID=0 FANDHE_BACKEND_NOISE_SYSTEMCTL="${T}/fake-systemctl" nc "$@"; }
cat >"${T}/fake-systemctl" <<'SC'
#!/usr/bin/env bash
echo "$*" >>"${FAKE_SC_LOG}"
[ "$1" = is-active ] && exit 0
exit 0
SC
chmod +x "${T}/fake-systemctl"
export FAKE_SC_LOG="${T}/sc.log"
nc --apply --state-file "${T}/st0" >/dev/null 2>&1; check "非 root の --apply は exit 2" 2 "$?"
echo 0 >"${SYS}/devices/system/cpu/smt/active"
snap() { find "${T}/sys" "${T}/proc" -type f | sort | while read -r f; do printf '%s=%s\n' "${f}" "$(tr -s '[:space:]' ' ' <"${f}" | sed 's/ $//')"; done | cksum; }
before="$(snap)"
ncr --apply --state-file "${T}/st1" --nic eth0 --irq-cores 2-3 --somaxconn 8192 >/dev/null 2>&1; check "apply: exit 0" 0 "$?"
check "apply: governor 書き込み" performance "$(cat "${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor")"
check "apply: somaxconn 書き込み" 8192 "$(tr -d '\n' <"${PRC}/sys/net/core/somaxconn")"
check "apply: irq 書き込み" 2-3 "$(tr -d '\n' <"${PRC}/irq/33/smp_affinity_list")"
check "apply: 状態に port_range が保存" "/proc/sys/net/ipv4/ip_local_port_range	32768	60999" "$(grep ip_local_port_range "${T}/st1")"
check "apply: irqbalance 行を保存" 1 "$(grep -c '^service	irqbalance	active$' "${T}/st1")"
check "apply: irqbalance 停止" 1 "$(grep -c '^stop irqbalance$' "${T}/sc.log")"
ncr --apply --state-file "${T}/st1" >/dev/null 2>&1; check "apply: 既存状態ファイルは上書きしない(exit 2)" 2 "$?"
ncr --restore --state-file "${T}/st1" >/dev/null 2>&1; check "restore: exit 0" 0 "$?"
check "restore: 全 fixture が元に戻る" "${before}" "$(snap)"
check "restore: irqbalance 起動" 1 "$(grep -c '^start irqbalance$' "${T}/sc.log")"
# 状態ファイルの所有者・権限・値の検証（fail-closed）
cp "${T}/st1" "${T}/st-perm"; chmod 666 "${T}/st-perm"
ncr --restore --dry-run --state-file "${T}/st-perm" >/dev/null 2>&1; check "restore: other 書き込み可は exit 2" 2 "$?"
chmod 620 "${T}/st-perm"
ncr --restore --dry-run --state-file "${T}/st-perm" >/dev/null 2>&1; check "restore: group 書き込み可は exit 2" 2 "$?"
# shellcheck disable=SC2016
printf '/proc/sys/net/core/somaxconn\t$(id)\n' >"${T}/st-val"; chmod 600 "${T}/st-val"
ncr --restore --dry-run --state-file "${T}/st-val" >/dev/null 2>&1; check "restore: 不正な値は exit 2" 2 "$?"
printf '/proc/sys/net/core/somaxconn_x\t1\n' >"${T}/st-path"; chmod 600 "${T}/st-path"
ncr --restore --dry-run --state-file "${T}/st-path" >/dev/null 2>&1; check "restore: 許可リスト外 sysctl は exit 2" 2 "$?"
# smt/control の復元（2 パス: smt を先に戻し、残りを後に戻す）
echo off >"${SYS}/devices/system/cpu/smt/control"; echo performance >"${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor"
printf '/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor\tpowersave\n/sys/devices/system/cpu/smt/control\ton\n' >"${T}/st-smt"
ncr --restore --state-file "${T}/st-smt" >/dev/null 2>&1; check "restore: smt 状態ファイルで exit 0" 0 "$?"
check "restore: smt/control 復元" on "$(tr -d '\n' <"${SYS}/devices/system/cpu/smt/control")"
check "restore: governor 復元" powersave "$(tr -d '\n' <"${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor")"
# 書き込み失敗は rc=1
printf '/sys/devices/system/cpu/cpu7/cpufreq/scaling_governor\tpowersave\n' >"${T}/st-fail"
ncr --restore --state-file "${T}/st-fail" >/dev/null 2>&1; check "restore: 書き込み失敗は exit 1" 1 "$?"

# 10. レビュー指摘（#1175）の回帰
# turbo は極性を正規化して出典を残す（no_turbo=1 は無効、boost=1 は有効）
mkdir -p "${SYS}/devices/system/cpu/intel_pstate"
echo 1 >"${SYS}/devices/system/cpu/intel_pstate/no_turbo"
OUT="$(run_linux --nic eth0)"
check "turbo: no_turbo=1 は enabled=false" "intel_pstate/no_turbo false" "$(jq -r '.cpu_power.turbo.value | "\(.source) \(.enabled)"' <<<"${OUT}")"
rm -r "${SYS}/devices/system/cpu/intel_pstate"
mkdir -p "${SYS}/devices/system/cpu/cpufreq"
echo 1 >"${SYS}/devices/system/cpu/cpufreq/boost"
OUT="$(run_linux --nic eth0)"
check "turbo: boost=1 は enabled=true" "cpufreq/boost true" "$(jq -r '.cpu_power.turbo.value | "\(.source) \(.enabled)"' <<<"${OUT}")"
rm -r "${SYS}/devices/system/cpu/cpufreq"
# --nic の . / .. / 先頭 - は拒否
for bad in . .. -x; do
  run_linux --nic "${bad}" >/dev/null 2>&1; check "env-manifest: --nic '${bad}' は exit 2" 2 "$?"
  nc --dry-run --nic "${bad}" --irq-cores 1 >/dev/null 2>&1; check "noise-controls: --nic '${bad}' は exit 2" 2 "$?"
done
# rustc -vV が失敗したら unavailable（status ok の " ()" を出さない）
mkdir -p "${T}/fakebin"
printf '#!/bin/sh\nexit 1\n' >"${T}/fakebin/rustc"; chmod +x "${T}/fakebin/rustc"
OUT="$(PATH="${T}/fakebin:${PATH}" run_linux --nic eth0)"
check "rustc 失敗は unavailable" unavailable "$(jq -r '.build.rustc.status' <<<"${OUT}")"
# ポート範囲は既存範囲との和集合（狭めない）
printf '512\t60999\n' >"${PRC}/sys/net/ipv4/ip_local_port_range"
PLANOUT="$(nc --dry-run 2>/dev/null)"
case "${PLANOUT}" in *"ip_local_port_range: 512"*"60999 -> 512 65535"*) ok "port range: 下限 512 を保つ和集合" ;; *) ng "port range: 和集合でない: ${PLANOUT}" ;; esac
printf '32768\t60999\n' >"${PRC}/sys/net/ipv4/ip_local_port_range"
# 64 文字超の IRQ affinity は復元検証を通る。復元できない現在値の apply は変更前に拒否
LONG="$(seq 0 100 | paste -sd, -)"
printf '/proc/irq/33/smp_affinity_list\t%s\n' "${LONG}" >"${T}/st-long"; chmod 600 "${T}/st-long"
nc --restore --dry-run --state-file "${T}/st-long" >/dev/null 2>&1; check "restore: 64 文字超の cpulist は exit 0" 0 "$?"
printf '/proc/irq/33/smp_affinity_list\t0-3;x\n' >"${T}/st-badlist"; chmod 600 "${T}/st-badlist"
nc --restore --dry-run --state-file "${T}/st-badlist" >/dev/null 2>&1; check "restore: 不正な cpulist は exit 2" 2 "$?"
echo 'bad;value' >"${PRC}/irq/33/smp_affinity_list"
ncr --apply --state-file "${T}/st-norestore" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 復元不能な現在値は exit 2" 2 "$?"
check "apply: 復元不能時は状態ファイルを作らない" no "$([ -e "${T}/st-norestore" ] && echo yes || echo no)"
check "apply: 復元不能時は governor を変えない" powersave "$(tr -d '\n' <"${SYS}/devices/system/cpu/cpu1/cpufreq/scaling_governor")"
echo 0-3 >"${PRC}/irq/33/smp_affinity_list"

# 取得失敗を正常な集合として記録しない（unavailable へ倒す）
printf 'processor\t: 0\n' >"${PRC}/cpuinfo"
OUT="$(run_linux --nic eth0)"
check "cpuinfo に model name なしは unavailable" unavailable "$(jq -r '.host.cpu_model.status' <<<"${OUT}")"
printf 'model name\t: Fixture CPU\nmicrocode\t: 0x1\n' >"${PRC}/cpuinfo"
chmod 000 "${PRC}/irq/33/smp_affinity_list"
if [ ! -r "${PRC}/irq/33/smp_affinity_list" ]; then
  OUT="$(run_linux --nic eth0)"
  check "IRQ affinity 読めないと unavailable" unavailable "$(jq -r '.irq_numa.nic_irq_affinity.status' <<<"${OUT}")"
fi
chmod 644 "${PRC}/irq/33/smp_affinity_list"
# 状態ファイルの親ディレクトリが group/other 書き込み可なら拒否
mkdir -p "${T}/open-dir"; chmod 777 "${T}/open-dir"
ncr --apply --state-file "${T}/open-dir/st" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 書き込み可の親ディレクトリは exit 2" 2 "$?"
check "apply: 拒否時は状態ファイルを作らない(親)" no "$([ -e "${T}/open-dir/st" ] && echo yes || echo no)"
cp "${T}/good-state" "${T}/open-dir/st"
ncr --restore --dry-run --state-file "${T}/open-dir/st" >/dev/null 2>&1; check "restore: 書き込み可の親ディレクトリは exit 2" 2 "$?"
# 祖先ディレクトリが他者書き込み可（sticky なし）なら、直近の親が安全でも拒否（差し替えによる脱出防止）
mkdir -p "${T}/gp/sub"; chmod 700 "${T}/gp/sub"; chmod 777 "${T}/gp"
ncr --apply --state-file "${T}/gp/sub/st" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 祖先が書き込み可は exit 2" 2 "$?"
check "apply: 拒否時は状態ファイルを作らない(祖先)" no "$([ -e "${T}/gp/sub/st" ] && echo yes || echo no)"
cp "${T}/good-state" "${T}/gp/sub/st"
ncr --restore --dry-run --state-file "${T}/gp/sub/st" >/dev/null 2>&1; check "restore: 祖先が書き込み可は exit 2" 2 "$?"
chmod 755 "${T}/gp"
ncr --restore --dry-run --state-file "${T}/gp/sub/st" >/dev/null 2>&1; check "restore: 祖先が安全なら exit 0" 0 "$?"

# 11. 取得失敗の系統（#1175）: 非 0 終了・空出力・部分失敗はすべて理由付き unavailable
# 「-r は通るが読み取りが失敗する」経路はファイルをディレクトリへ置き換えて再現する（root でも有効）
as_dir() { rm -f "$1"; mkdir "$1"; }
as_file() { rmdir "$1"; printf '%s\n' "$2" >"$1"; }
na_of() { run_linux --nic eth0 2>/dev/null | jq -r "$1.status"; }
G1="${SYS}/devices/system/cpu/cpu1/cpufreq/scaling_governor"
as_dir "${G1}"; check "読み取り失敗: governor の 1 CPU" unavailable "$(na_of .cpu_power.governor)"; as_file "${G1}" powersave
as_dir "${PRC}/irq/33/smp_affinity_list"; check "読み取り失敗: IRQ affinity" unavailable "$(na_of .irq_numa.nic_irq_affinity)"; as_file "${PRC}/irq/33/smp_affinity_list" 0-3
as_dir "${PRC}/interrupts"; check "読み取り失敗: interrupts" unavailable "$(na_of .irq_numa.nic_irq_affinity)"
rmdir "${PRC}/interrupts"; printf ' 33:  1 2  PCI-MSI  eth0-TxRx-0\n 34:  1 2  PCI-MSI  eth01-TxRx-0\n' >"${PRC}/interrupts"
cp "${PRC}/cpuinfo" "${T}/cpuinfo.bak"; as_dir "${PRC}/cpuinfo"
check "読み取り失敗: cpuinfo の model" unavailable "$(na_of .host.cpu_model)"; rmdir "${PRC}/cpuinfo"; cp "${T}/cpuinfo.bak" "${PRC}/cpuinfo"
as_dir "${SYS}/devices/system/cpu/cpu0/cpuidle/state2/disable"; check "読み取り失敗: C-state" unavailable "$(na_of .cpu_power.cstate_states)"
as_file "${SYS}/devices/system/cpu/cpu0/cpuidle/state2/disable" 0
as_dir "${PRC}/self/status"; check "読み取り失敗: self/status" unavailable "$(na_of .irq_numa.process_cpu_affinity)"
rmdir "${PRC}/self/status"; printf 'Name:\tx\nCpus_allowed_list:\t0-3\nMems_allowed_list:\t0\n' >"${PRC}/self/status"
: >"${SYS}/devices/system/cpu/smt/active"; check "空ファイルは unavailable" unavailable "$(na_of .cpu_power.smt_active)"; echo 1 >"${SYS}/devices/system/cpu/smt/active"
: >"${SYS}/devices/system/node/node0/cpulist"; check "CPU なし NUMA ノードの空 cpulist は ok" ok "$(na_of .irq_numa.numa_nodes)"; echo 0-3 >"${SYS}/devices/system/node/node0/cpulist"
mkdir -p "${SYS}/devices/system/cpu/cpufreq"; echo 2 >"${SYS}/devices/system/cpu/cpufreq/boost"
check "turbo の想定外の値は unavailable" unavailable "$(na_of .cpu_power.turbo)"; rm -r "${SYS}/devices/system/cpu/cpufreq"
# /proc/cmdline は NUL 区切りでも取りこぼさない
printf 'BOOT_IMAGE=x\0intel_idle.max_cstate=1\0quiet\0' >"${PRC}/cmdline"
check "NUL 区切りの cmdline" '["intel_idle.max_cstate=1"]' "$(run_linux --nic eth0 2>/dev/null | jq -c '.cpu_power.cstate_kernel_args.value')"
echo 'BOOT_IMAGE=x intel_idle.max_cstate=1 quiet' >"${PRC}/cmdline"
# コマンドの非 0 終了・空出力（fakebin で差し替え）
FB="${T}/fakebin2"; mkdir -p "${FB}"
REALGIT="$(command -v git)"
# shellcheck disable=SC2016
printf '#!/bin/sh\nfor a in "$@"; do [ "$a" = status ] && exit 128; done\nexec "%s" "$@"\n' "${REALGIT}" >"${FB}/git"
printf '#!/bin/sh\necho "error: toolchain not installed" >&2\nexit 1\n' >"${FB}/cargo"
printf '#!/bin/sh\nexit 3\n' >"${FB}/sha256sum"
printf '#!/bin/sh\nexit 1\n' >"${FB}/getconf"
printf '#!/bin/sh\nprintf "driver: fixdrv\\nversion: 1\\n"\n' >"${FB}/ethtool"
chmod +x "${FB}"/*
OUT="$(PATH="${FB}:${PATH}" run_linux --nic eth0 2>/dev/null)"
check "git status 失敗は dirty を unavailable" unavailable "$(jq -r '.build.git_dirty.status' <<<"${OUT}")"
check "cargo の非 0 終了は unavailable（エラー文を版にしない）" unavailable "$(jq -r '.build.cargo.status' <<<"${OUT}")"
check "sha256 計算失敗は理由を区別" "取得失敗（終了コード 3）: sha256sum Cargo.lock" "$(jq -r '.build.cargo_lock_sha256["Cargo.lock"].reason' <<<"${OUT}")"
check "getconf 失敗は logical_cpus を unavailable" unavailable "$(jq -r '.host.logical_cpus.status' <<<"${OUT}")"
check "ethtool の driver は ok" "fixdrv" "$(jq -r '.nic.driver.value' <<<"${OUT}")"
check "ethtool に firmware-version なしは unavailable" unavailable "$(jq -r '.nic.firmware.status' <<<"${OUT}")"
check "unavailable_count 一致（失敗注入時）" "$(jq '[.. | objects | select(.status? == "unavailable")] | length' <<<"${OUT}")" "$(jq '.unavailable_count' <<<"${OUT}")"
# プライバシー: Linux fixture・実機の出力にも hostname を含めない
for o in "$(run_linux --nic eth0 2>/dev/null)" "$(bash "${EM}" 2>/dev/null)"; do
  if jq -e --arg h "${HN}" '[.. | strings | select(. == $h)] | length == 0' <<<"${o}" >/dev/null; then ok "hostname を含まない（Linux/実機）"; else ng "hostname を含む（Linux/実機）"; fi
done

# 12. 保存前検証の系統（#1175）: 現在値は 1 回だけ読み、読めない・復元検証を通らない行があれば何も変えない
as_dir "${G1}"
ncr --apply --state-file "${T}/st-readfail" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 現在値を読めないと exit 2" 2 "$?"
check "apply: 読めない時は状態ファイルを作らない" no "$([ -e "${T}/st-readfail" ] && echo yes || echo no)"
check "apply: 読めない時は governor を変えない" powersave "$(tr -d '\n' <"${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor")"
as_file "${G1}" powersave
mkdir -p "${SYS}/devices/system/cpu/cpu0x/cpufreq"; echo powersave >"${SYS}/devices/system/cpu/cpu0x/cpufreq/scaling_governor"
ncr --apply --state-file "${T}/st-allow" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 許可リスト外のパスは exit 2" 2 "$?"
check "apply: 許可外時は状態ファイルを作らない" no "$([ -e "${T}/st-allow" ] && echo yes || echo no)"
check "apply: 許可外時は governor を変えない" powersave "$(tr -d '\n' <"${SYS}/devices/system/cpu/cpu0/cpufreq/scaling_governor")"
rm -r "${SYS}/devices/system/cpu/cpu0x"
: >"${T}/sc.log"
ncr --apply --state-file "${T}/st-ok2" --nic eth0 --irq-cores 2-3 >/dev/null 2>&1; check "apply: 正常系 exit 0" 0 "$?"
check "apply: 保存行はすべて復元検証を通る" 0 "$(ncr --restore --dry-run --state-file "${T}/st-ok2" >/dev/null 2>&1; echo $?)"
ncr --restore --state-file "${T}/st-ok2" >/dev/null 2>&1; check "restore: 正常系 exit 0" 0 "$?"

echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "${FAIL}" -eq 0 ]

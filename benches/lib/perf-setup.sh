#!/usr/bin/env bash
# baseline-2host.sh・alloc-compare.sh・commit-compare.sh が source する、サーバ VM の perf 準備と試し採取（cpu-clock サンプリング用）。
# perf_setup: linux-tools を入れ、perf 用の sysctl を設定する。失敗しても続行する（採取側が「perf なし」と記録する）
perf_setup() {
    sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >&2 || echo "警告: perf を導入できない" >&2
    sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >&2 || echo "警告: perf 用の sysctl を設定できない" >&2
}

# perf_probe <cpus>: serve（lib/session_profile.py の既定）と同じイベント・周波数・CPU 指定で 1 秒だけ採取し、データが書けたら 0
# 権限不足（perf_event_paranoid）やイベント不可を、計測の前に検出するため
perf_probe() {
    local d rc=0
    d="$(mktemp -d "${TMPDIR:-/tmp}/bench-perf-probe.XXXXXX")" || return 1
    perf record -q -a -C "$1" -e cpu-clock -F 499 -g -o "${d}/probe.data" -- sleep 1 >/dev/null 2>&1 || rc=$?
    if [ "${rc}" -eq 0 ] && [ ! -s "${d}/probe.data" ]; then rc=1; fi
    rm -f "${d}/probe.data" "${d}/probe.data.old"
    rmdir "${d}"
    return "${rc}"
}

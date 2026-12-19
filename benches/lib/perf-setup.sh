#!/usr/bin/env bash
# baseline-2host.sh と alloc-compare.sh が source する、サーバ VM の perf 準備（cpu-clock サンプリング用）。
# perf_setup: linux-tools を入れ、perf 用の sysctl を設定する。失敗しても続行する（採取側が「perf なし」と記録する）
perf_setup() {
    sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >&2 || echo "警告: perf を導入できない" >&2
    sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >&2 || echo "警告: perf 用の sysctl を設定できない" >&2
}

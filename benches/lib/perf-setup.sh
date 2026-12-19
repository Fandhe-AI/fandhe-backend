#!/usr/bin/env bash
# baseline-2host.sh・adr1-judge.sh・alloc-compare.sh・commit-compare.sh が source する、サーバ VM の perf 準備と試し採取（cpu-clock サンプリング用）。
# perf_setup: linux-tools を入れ、perf 用の sysctl を設定する。失敗しても続行する（採取側が「perf なし」と記録する）
perf_setup() {
    sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >&2 || echo "警告: perf を導入できない" >&2
    sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >&2 || echo "警告: perf 用の sysctl を設定できない" >&2
}

# perf_probe <cpus>: serve（lib/session_profile.py の既定）と同じイベント・周波数・CPU 指定で 1 秒だけ採取し、サンプルを 1 件以上読み出せたら 0
# - 権限不足（perf_event_paranoid）・イベント不可・サンプル 0 件を計測の前に検出する。失敗の理由は標準エラーへ出す
# - 件数は perf script の行（-F pid は 1 サンプル 1 行で数字だけ）で確かめる。ヘッダだけのデータも数十 KB あり、サイズでは分からない
# - アイドルの CPU でも cpu-clock のサンプルは入る（exclude_idle を付けていない）ので、負荷はかけない
perf_probe() {
    local d pids="" rc=0 why="perf record が失敗した"
    d="$(mktemp -d "${TMPDIR:-/tmp}/bench-perf-probe.XXXXXX")" || return 1
    perf record -q -a -C "$1" -e cpu-clock -F 499 -g -o "${d}/probe.data" -- sleep 1 >/dev/null 2>&1 || rc=$?
    if [ "${rc}" -eq 0 ]; then
        why="perf script で読めない（空・壊れたデータ）"
        pids="$(perf script -i "${d}/probe.data" -F pid 2>/dev/null)" || rc=1
    fi
    if [ "${rc}" -eq 0 ] && ! [[ "${pids}" =~ (^|$'\n')[[:blank:]]*-?[0-9]+[[:blank:]]*($'\n'|$) ]]; then
        why="サンプルが 0 件"
        [[ "${pids}" =~ ^[[:space:]]*$ ]] || why="perf script の出力からサンプルを読み取れない"
        rc=1
    fi
    [ "${rc}" -eq 0 ] || echo "perf の試し採り: ${why}" >&2
    rm -f "${d}/probe.data" "${d}/probe.data.old"
    rmdir "${d}"
    return "${rc}"
}

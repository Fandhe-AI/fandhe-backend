#!/usr/bin/env bash
# benches/spikes/probe-null/run-probe.sh の --render / --sanitize のセルフテスト（イシュー #1071）。
#
# fixture の result.json だけを使い、Linux・oha・cargo に依存しない。
# 実行: bash scripts/tests/run-bench-probe-null-tests.sh（ci.yml の unsafe-triage ジョブからも呼ばれる）。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
PROBE="${REPO_ROOT}/benches/spikes/probe-null/run-probe.sh"
FX="${SCRIPT_DIR}/fixtures/probe-null"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
has() { # desc text pattern
    if grep -Fq -- "$3" <<<"$2"; then ok "$1"; else ng "$1（'$3' が無い）"; fi
}
lacks() {
    if grep -Fq -- "$3" <<<"$2"; then ng "$1（'$3' がある）"; else ok "$1"; fi
}

v1="$(bash "${PROBE}" --render "${FX}/result-v1.json" 2>&1)"; rc=$?
[ "${rc}" -eq 0 ] && ok "v1 の render が成功" || ng "v1 の render が失敗 rc=${rc}"
has "v1: 既存の RPS 表" "${v1}" "### RPS（千）"
has "v1: 内訳のセルは - になる" "${v1}" "### CPU の内訳（µs/req"
lacks "v1: 判定印 † は付かない" "${v1}" "| 4† |"
lacks "v1: L1 差の表は出ない" "${v1}" "L1 の差の内訳"

v2="$(bash "${PROBE}" --render "${FX}/result-v2.json" 2>&1)"; rc=$?
[ "${rc}" -eq 0 ] && ok "v2(pmu) の render が成功" || ng "v2(pmu) の render が失敗 rc=${rc}"
has "v2: 4 サーバの内訳" "${v2}" "| 1 | 2.6 / 1.4 / 0.5 | 1.8 / 1.2 / 0.5 | 1.2 / 1 / 0.5 | 1 / 0.8 / 0.5 |"
has "v2: 比（和 100%）" "${v2}" "| 1 | 58 : 31 : 11 | 51 : 34 : 14 | 44 : 37 : 19 | 43 : 35 : 22 |"
has "v2: 判定外ワーカ数に † が付く" "${v2}" "| 4† |"
has "v2: perf の cycles 比" "${v2}" "| 1 | 2 | 2 | 2 | 2 |"
has "v2: L1 の差の表（判定ワーカ数のみ）" "${v2}" "| 1 | 0.8 | 0.2 | 0 | 1 | 80% | 20% | 0% |"
lacks "v2: L1 の差の表に参考点 4 は出ない" "${v2}" "| 4 | 0.8 |"
has "v2: 隣接機 load1" "${v2}" "0.4→0.6"
has "v2: paranoid の記録" "${v2}" "| perf_event_paranoid | 1 |"

sw="$(bash "${PROBE}" --render "${FX}/result-v2-software.json" 2>&1)"; rc=$?
[ "${rc}" -eq 0 ] && ok "v2(software) の render が成功" || ng "v2(software) の render が失敗 rc=${rc}"
has "software: mode 表示" "${sw}" "mode=software"
has "software: task-clock 表示" "${sw}" "1235 ms / 321"
has "software: 隣接機は未取得" "${sw}" "未取得"

# --sanitize
if bash "${PROBE}" --sanitize "${FX}/result-v2-paths.json" "${TMP}/out.json" 2>/dev/null; then
    ok "sanitize が成功"
    grep -Fq "/opt/work" "${TMP}/out.json" && ng "絶対パスが残っている" || ok "絶対パスが置換される"
    grep -Fq "<path>" "${TMP}/out.json" && ok "プレースホルダに置換" || ng "プレースホルダが無い"
else
    ng "sanitize が失敗"
fi
jq '.environment.cpu_model = "host 10.1.2.3"' "${FX}/result-v2.json" >"${TMP}/ip.json"
if bash "${PROBE}" --sanitize "${TMP}/ip.json" "${TMP}/ip-out.json" 2>/dev/null; then
    ng "IPv4 の形の文字列が残る入力で成功した（陰性対照）"
else
    [ ! -e "${TMP}/ip-out.json" ] && ok "IPv4 残りは非 0・出力削除" || ng "出力が残った"
fi
# 絶対パスは先に置換されるため、置換されない形（接頭辞付き）でホームパスを残す。
jq '.environment.cpu_model = "x/home/someone"' "${FX}/result-v2.json" >"${TMP}/home2.json"
if bash "${PROBE}" --sanitize "${TMP}/home2.json" "${TMP}/home-out.json" 2>/dev/null; then
    ng "ホームパス残りで成功した（陰性対照）"
else
    ok "ホームパス残りは非 0"
fi
jq '.environment.cpu_model = "ssh-secret-cmd"' "${FX}/result-v2.json" >"${TMP}/cmd.json"
err="$(NEIGHBOR_LOADAVG_CMD='ssh-secret-cmd' bash "${PROBE}" --sanitize "${TMP}/cmd.json" "${TMP}/cmd-out.json" 2>&1)" && rc=0 || rc=$?
[ "${rc}" -eq 1 ] && ok "NEIGHBOR_LOADAVG_CMD の値が残れば非 0" || ng "NEIGHBOR_LOADAVG_CMD 陰性対照 rc=${rc}"
[ ! -e "${TMP}/cmd-out.json" ] && ok "コマンド値混入時は出力が残らない" || ng "出力が残った"
has "コマンド値混入のエラーメッセージ" "${err}" "NEIGHBOR_LOADAVG_CMD"
# 絶対パス形のコマンドは置換で消えるため、置換前の入力でも検出する。
jq '.environment.cpu_model = "x /proc/loadavg"' "${FX}/result-v2.json" >"${TMP}/cmdp.json"
NEIGHBOR_LOADAVG_CMD='/proc/loadavg' bash "${PROBE}" --sanitize "${TMP}/cmdp.json" "${TMP}/cmdp-out.json" >/dev/null 2>&1 \
    && ng "絶対パス形コマンドの混入で成功した" || ok "絶対パス形コマンドの混入は置換前に検出"
# 引用符・改行を含むコマンドは JSON 内でエスケープされるため、デコード後に検出する。
jq --arg v $'ssh "h" \'x\'\ncat /p' '.environment.cpu_model = $v' "${FX}/result-v2.json" >"${TMP}/cmdq.json"
NEIGHBOR_LOADAVG_CMD=$'ssh "h" \'x\'\ncat /p' bash "${PROBE}" --sanitize "${TMP}/cmdq.json" "${TMP}/cmdq-out.json" >/dev/null 2>&1 \
    && ng "引用符・改行入りコマンドの混入で成功した" || ok "引用符・改行入りコマンドの混入は検出"
# 空白を含む設定パスは全体を置換する。未設定の空白入りパスの断片は失敗させる。
jq '.environment.cpu_model = "/opt/bench zq9sp/target/release/probe-uring"' "${FX}/result-v2.json" >"${TMP}/sp.json"
FANDHE_BIN='/opt/bench zq9sp/target/release/probe-uring' bash "${PROBE}" --sanitize "${TMP}/sp.json" "${TMP}/sp-out.json" >/dev/null 2>&1 \
    && ! grep -q 'zq9sp' "${TMP}/sp-out.json" && ok "空白入り設定パスは全体を置換" || ng "空白入り設定パスが残った"
bash "${PROBE}" --sanitize "${TMP}/sp.json" "${TMP}/sp-out2.json" >/dev/null 2>&1 \
    && ng "未設定の空白入りパス断片で成功した" || ok "未設定の空白入りパス断片は非 0"
# URING_BIN の空白入りパスも全体を置換する。
jq '.environment.cpu_model = "/opt/bench zq9su/target/release/probe-uring"' "${FX}/result-v2.json" >"${TMP}/ub.json"
URING_BIN='/opt/bench zq9su/target/release/probe-uring' bash "${PROBE}" --sanitize "${TMP}/ub.json" "${TMP}/ub-out.json" >/dev/null 2>&1 \
    && ! grep -q 'zq9su' "${TMP}/ub-out.json" && ok "URING_BIN の空白入りパスを置換" || ng "URING_BIN の空白入りパスが残った"
# 連続空白・タブで区切られた未設定パス断片は失敗させる。
jq '.environment.cpu_model = "/opt/bench  zq9sd/target/release/probe-uring"' "${FX}/result-v2.json" >"${TMP}/sp2.json"
bash "${PROBE}" --sanitize "${TMP}/sp2.json" "${TMP}/sp2-out.json" >/dev/null 2>&1 \
    && ng "連続空白のパス断片で成功した" || ok "連続空白のパス断片は非 0"
jq '.environment.cpu_model = "/opt/bench\tzq9st/target/release/probe-uring"' "${FX}/result-v2.json" >"${TMP}/sp3.json"
bash "${PROBE}" --sanitize "${TMP}/sp3.json" "${TMP}/sp3-out.json" >/dev/null 2>&1 \
    && ng "タブ区切りのパス断片で成功した" || ok "タブ区切りのパス断片は非 0"
# 末尾要素に空白を含む未設定パス（後続に "/" なし）も失敗させる。
jq '.environment.cpu_model = "/opt/bench/private result.json"' "${FX}/result-v2.json" >"${TMP}/sp4.json"
bash "${PROBE}" --sanitize "${TMP}/sp4.json" "${TMP}/sp4-out.json" >/dev/null 2>&1 \
    && ng "末尾要素に空白を含むパスで成功した" || ok "末尾要素に空白を含むパスは非 0"
# 非 ASCII を含む未設定パス（中間要素・先頭要素）は失敗させ、設定値なら全体を置換する。
jq '.environment.cpu_model = "/opt/計測/target/release/probe-uring"' "${FX}/result-v2.json" >"${TMP}/na1.json"
bash "${PROBE}" --sanitize "${TMP}/na1.json" "${TMP}/na1-out.json" >/dev/null 2>&1 \
    && ng "中間要素が非 ASCII のパスで成功した" || ok "中間要素が非 ASCII のパスは非 0"
jq '.environment.cpu_model = "/計測/probe-uring"' "${FX}/result-v2.json" >"${TMP}/na2.json"
bash "${PROBE}" --sanitize "${TMP}/na2.json" "${TMP}/na2-out.json" >/dev/null 2>&1 \
    && ng "先頭要素が非 ASCII のパスで成功した" || ok "先頭要素が非 ASCII のパスは非 0"
URING_BIN='/opt/計測/target/release/probe-uring' bash "${PROBE}" --sanitize "${TMP}/na1.json" "${TMP}/na3-out.json" >/dev/null 2>&1 \
    && ! grep -q '計測' "${TMP}/na3-out.json" && ok "非 ASCII の設定パスは全体を置換" || ng "非 ASCII の設定パスが残った"
# 同一ファイル・ハードリンクは拒否し、入力を壊さない。
cp "${FX}/result-v2-paths.json" "${TMP}/same.json"
before="$(cksum <"${TMP}/same.json")"
bash "${PROBE}" --sanitize "${TMP}/same.json" "${TMP}/same.json" >/dev/null 2>&1 && ng "同一ファイル指定で成功した" || ok "同一ファイル指定は非 0"
[ "$(cksum <"${TMP}/same.json")" = "${before}" ] && ok "同一ファイル指定で入力が無傷" || ng "入力が破壊された"
ln "${TMP}/same.json" "${TMP}/same-hard.json"
bash "${PROBE}" --sanitize "${TMP}/same.json" "${TMP}/same-hard.json" >/dev/null 2>&1 && ng "ハードリンク指定で成功した" || ok "ハードリンク指定は非 0"
[ "$(cksum <"${TMP}/same.json")" = "${before}" ] && ok "ハードリンクで入力が無傷" || ng "ハードリンクで破壊"

# NEIGHBOR_REQUIRED の窓内確認（スイープは実機が要るため配線の存在のみ静的に確認）
grep -Fq 'NEIGHBOR_REQUIRED}" = "1" ] && { [ -z "${nb0}" ] || [ -z "${nb1}" ]; }' "${PROBE}" \
    && ok "窓内の隣接機取得失敗を BLOCKED にする配線がある" || ng "窓内の隣接機確認が無い"

# PERF_REQUIRED の窓内確認: attach 失敗（数値なし・イベント欠落）を欠落として検出する
eval "$(sed -n '/^perf_missing_events() {/,/^}/p' "${PROBE}")"
printf '<not counted>,,cycles:u,0,100.00\n' >"${TMP}/perf-bad.csv"
[ -n "$(perf_missing_events "${TMP}/perf-bad.csv" "cycles:u,cycles:k")" ] && ok "attach 失敗の perf 出力は欠落扱い" || ng "欠落を検出できない"
printf '100,,cycles:u,1,100\n200,,cycles:k,1,100\n' >"${TMP}/perf-good.csv"
[ -z "$(perf_missing_events "${TMP}/perf-good.csv" "cycles:u,cycles:k")" ] && ok "取得済みは欠落なし" || ng "取得済みを欠落扱い"
[ -n "$(perf_missing_events "${TMP}/none.csv" "cycles:u")" ] && ok "出力ファイル無しは欠落扱い" || ng "ファイル無しを検出できない"
grep -Fq 'PERF_REQUIRED}" = "1" ] && [ -n "${perf_pid}" ]' "${PROBE}" \
    && ok "窓内の perf 取得失敗を BLOCKED にする配線がある" || ng "窓内の perf 確認が無い"

# PROBE_RSS は opt-in（既定 OFF では points に rss_kib を足さない）
grep -Fq 'if [ "${PROBE_RSS:-0}" = "1" ]' "${PROBE}" && grep -Fq 'if $rss == null then {} else {rss_kib: $rss} end' "${PROBE}" \
    && ok "PROBE_RSS=1 のときだけ rss_kib を付ける配線がある" || ng "PROBE_RSS の配線が無い"
rss_awk="$(sed -n "s/.*rss_json=\"\$(awk '\(.*\)' \"\/proc.*/\1/p" "${PROBE}")"
printf 'Name:\tx\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\n' >"${TMP}/status"
[ "$(awk "${rss_awk}" "${TMP}/status")" = '{"hwm":2048,"end":1024}' ] && ok "VmHWM/VmRSS の抽出" || ng "VmHWM/VmRSS の抽出（got: $(awk "${rss_awk}" "${TMP}/status")）"

# 異常系
bash "${PROBE}" --render "${TMP}/none.json" >/dev/null 2>&1 && ng "存在しない入力の render が成功" || ok "存在しない入力の render は失敗"
bash "${PROBE}" --sanitize "${FX}/result-v2.json" >/dev/null 2>&1 && ng "引数不足の sanitize が成功" || ok "引数不足の sanitize は失敗"

echo "===== 結果: PASS=${PASS} FAIL=${FAIL} ====="
[ "${FAIL}" -eq 0 ]

#!/usr/bin/env bash
# benches/lib/linger-probe-window.jq・linger-probe-summary.jq の判定規則のセルフテスト（イシュー #1495）。
# ci.yml の unsafe-triage ジョブから呼ばれる。実行: bash scripts/tests/run-bench-linger-probe-tests.sh
# 合成した窓の JSON と、計測の手前で止まる run（再開時の照合・パラメータの下限・drain 未了・固定待ちの失敗・計測の中断）だけを使い、計測もネットワークも使わない。
# 要るのは jq・curl・rustc（run の依存確認と環境記録）。oha は偽物を PATH の先頭に置き、計測の中断のケースだけ
# curl・netstat・ss とサーバも、固定待ちの失敗のケースは sleep も偽物にする。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
JQ_FILE="${ROOT}/benches/lib/linger-probe-summary.jq"
WINDOW_JQ="${ROOT}/benches/lib/linger-probe-window.jq"
BENCH="${ROOT}/benches/bench-linger-probe.sh"
fail=0
# shellcheck source=../../benches/lib/sha256.sh
source "${ROOT}/benches/lib/sha256.sh"

# 引数: 名前, on-a の rps 列, off の rps 列, on-b の rps 列, invalid にする "pair:arm"（任意）。
# 第 5〜7 引数は p99 の列（省略時は一定の 1.0 で rps だけで判定させる）。第 8 引数はセル名（既定 t:1）。
# window_rows は窓の行だけを出し、summarize_case はそれを集計に通す（複数セルは行をつないで集計する）。
window_rows() {
    local on_a="$1" off="$2" on_b="$3" bad="${4:-}"
    local pa="${5:-[1,1,1,1,1]}" po="${6:-[1,1,1,1,1]}" pb="${7:-[1,1,1,1,1]}" cell="${8:-t:1}"
    jq -n -c --argjson a "${on_a}" --argjson o "${off}" --argjson b "${on_b}" --arg bad "${bad}" \
        --argjson pa "${pa}" --argjson po "${po}" --argjson pb "${pb}" --arg cell "${cell}" '
        def arm_rows($name; $vals; $p99): $vals | to_entries[] | {arm: $name, pair: (.key + 1), rps: .value, p99_ms: $p99[.key]};
        (arm_rows("on-a"; $a; $pa), arm_rows("off"; $o; $po), arm_rows("on-b"; $b; $pb))
        | . + {cell: $cell, p50_ms: 0.5, load_before: 1, load_after: 1}
        | (("\(.pair):\(.arm)") == $bad) as $is_bad
        | . + {valid: ($is_bad | not), reason: (if $is_bad then "errors: x=1" else null end)}'
}

summarize_case() {
    window_rows "$@" | jq -s -f "${JQ_FILE}"
}

check() {
    local name="$1" got="$2" want="$3"
    if [ "${got}" = "${want}" ]; then
        echo "ok: ${name}"
    else
        echo "NG: ${name}: got=${got} want=${want}" >&2
        fail=1
    fi
}

# 差なし: off は on-a と同程度、A/A の揺れ（約 5%）の内側
out="$(summarize_case '[100,100,100,100,100]' '[101,99,102,98,100]' '[105,95,103,97,100]')"
check "差なし" "$(jq -r '.cells[0].rps.verdict' <<<"${out}")" "within_noise"

# 差あり: off が一貫して 20% 高く、A/A は 2% 以内
out="$(summarize_case '[100,100,100,100,100]' '[120,121,119,120,120]' '[101,99,100,102,98]')"
check "差あり" "$(jq -r '.cells[0].rps.verdict' <<<"${out}")" "exceeds_noise"
check "差あり(方向)" "$(jq -r '.cells[0].rps.direction' <<<"${out}")" "off_higher"
check "差あり(全体)" "$(jq -r '.overall' <<<"${out}")" "exceeds_noise"

# invalid を含むペアの除外
out="$(summarize_case '[100,100,100,100,100]' '[100,100,100,100,100]' '[100,100,100,100,100]' '2:off')"
check "除外の件数" "$(jq -r '.cells[0].pairs_excluded' <<<"${out}")" "1"
check "除外後の有効数" "$(jq -r '.cells[0].pairs_valid' <<<"${out}")" "4"
check "理由が残る" "$(jq -r '.cells[0].invalid_windows[0].reason' <<<"${out}")" "errors: x=1"

# 有効ペアが 3 未満
out="$(summarize_case '[100,100,100]' '[100,100,100]' '[100,100,100]' '1:off')"
check "有効ペア不足" "$(jq -r '.cells[0].verdict' <<<"${out}")" "inconclusive"
check "有効ペア不足(全体)" "$(jq -r '.overall' <<<"${out}")" "inconclusive"
check "有効ペア不足(セル名)" "$(jq -r '.inconclusive_cells | @json' <<<"${out}")" '["t:1"]'

# exceeds_noise のセルと inconclusive のセルが混ざる: overall は exceeds_noise を優先し、
# inconclusive のセル名は inconclusive_cells に残る
out="$( { window_rows '[100,100,100,100,100]' '[120,121,119,120,120]' '[101,99,100,102,98]' '' \
        '[1,1,1,1,1]' '[1,1,1,1,1]' '[1,1,1,1,1]' 'a:1'
    window_rows '[100,100,100]' '[100,100,100]' '[100,100,100]' '1:off' \
        '[1,1,1]' '[1,1,1]' '[1,1,1]' 'b:1'; } | jq -s -f "${JQ_FILE}")"
check "混在(全体)" "$(jq -r '.overall' <<<"${out}")" "exceeds_noise"
check "混在(残るセル)" "$(jq -r '.inconclusive_cells | @json' <<<"${out}")" '["b:1"]'
# within_noise と inconclusive の混在は inconclusive
out="$( { window_rows '[100,100,100,100,100]' '[101,99,102,98,100]' '[105,95,103,97,100]' '' \
        '[1,1,1,1,1]' '[1,1,1,1,1]' '[1,1,1,1,1]' 'a:1'
    window_rows '[100,100,100]' '[100,100,100]' '[100,100,100]' '1:off' \
        '[1,1,1]' '[1,1,1]' '[1,1,1]' 'b:1'; } | jq -s -f "${JQ_FILE}")"
check "within と inconclusive" "$(jq -r '.overall' <<<"${out}")" "inconclusive"

# p99 だけが誤差を超える（rps は差なし）: 全体も exceeds_noise
out="$(summarize_case '[100,100,100,100,100]' '[100,100,100,100,100]' '[100,100,100,100,100]' '' \
    '[1,1,1,1,1]' '[2,2,2,2,2]' '[1.01,0.99,1,1.02,0.98]')"
check "p99 のみ(rps)" "$(jq -r '.cells[0].rps.verdict' <<<"${out}")" "within_noise"
check "p99 のみ(p99)" "$(jq -r '.cells[0].p99_ms.verdict' <<<"${out}")" "exceeds_noise"
check "p99 のみ(全体)" "$(jq -r '.overall' <<<"${out}")" "exceeds_noise"

# 境界: off の乖離が W ちょうどなら within_noise（判定は厳密な「超える」）
out="$(summarize_case '[100,100,100,100,100]' '[105,105,105,105,105]' '[105,100,100,100,100]')"
check "境界(W と等しい)" "$(jq -r '.cells[0].rps.verdict' <<<"${out}")" "within_noise"
out="$(summarize_case '[100,100,100,100,100]' '[106,106,106,106,106]' '[105,100,100,100,100]')"
check "境界(W 超)" "$(jq -r '.cells[0].rps.verdict' <<<"${out}")" "exceeds_noise"

# 窓の判定: 合成した oha JSON を linger-probe-window.jq に通す。引数: oha JSON, load の前, 後, drain, abort。
window_case() {
    local meta="${6:-}"
    [ -n "${meta}" ] || meta='{}'
    jq -c --arg cell "close11:1" --argjson pair 1 --arg arm "off" --argjson reqs 10 \
        --arg lb "${2-1.5}" --arg la "${3-2}" --arg drain "${4-}" --arg abort "${5-}" --argjson meta "${meta}" \
        -f "${WINDOW_JQ}" <<<"$1"
}
ok_json='{"summary":{"requestsPerSec":100.5},"latencyPercentiles":{"p50":0.001,"p99":0.002},"statusCodeDistribution":{"200":10},"errorDistribution":{}}'

out="$(window_case "${ok_json}")"
check "窓: 有効" "$(jq -r '[.valid, .reason, .p99_ms, .load_before, .load_after] | @json' <<<"${out}")" '[true,null,2,1.5,2]'

out="$(window_case "$(jq -c '.errorDistribution = {"connection refused": 2}' <<<"${ok_json}")")"
check "窓: エラーあり" "$(jq -r '[.valid, .reason] | @json' <<<"${out}")" '[false,"errors: connection refused=2"]'

out="$(window_case "$(jq -c '.statusCodeDistribution = {"200": 8, "503": 2}' <<<"${ok_json}")")"
check "窓: 200 以外" "$(jq -r '.reason' <<<"${out}")" "status: 200=8, 503=2"

out="$(window_case "$(jq -c '.statusCodeDistribution = {"200": 9}' <<<"${ok_json}")")"
check "窓: 件数不足" "$(jq -r '.reason' <<<"${out}")" "count: 9 of 10"

out="$(window_case "$(jq -c '.summary.requestsPerSec = 0' <<<"${ok_json}")")"
check "窓: rps が 0" "$(jq -r '.reason' <<<"${out}")" "rps: missing or non-positive"

out="$(window_case "$(jq -c 'del(.latencyPercentiles.p99)' <<<"${ok_json}")")"
check "窓: p99 欠落" "$(jq -r '[.valid, .reason] | @json' <<<"${out}")" '[false,"latency: percentiles missing or non-positive"]'

# load1 が数値でなくても落ちず、欠損（null）として記録し、有効判定には影響しない
out="$(window_case "${ok_json}" "n/a" "")"
check "窓: load 欠損" "$(jq -r '[.valid, .load_before, .load_after] | @json' <<<"${out}")" '[true,null,null]'
out="$(window_case "${ok_json}" "1,23" "-1")"
check "窓: load 不正形" "$(jq -r '[.load_before, .load_after] | @json' <<<"${out}")" '[null,null]'

# TIME_WAIT の待ちが終わらない窓: 測らずに（入力 null）invalid として記録し、集計で除外される
out="$(window_case "null" "" "" "TIME_WAIT 300 left after 120s")"
check "窓: drain 未了" "$(jq -r '[.valid, .reason, .rps] | @json' <<<"${out}")" '[false,"drain: TIME_WAIT 300 left after 120s",null]'

# 計測が途中で止まった窓: 理由つきの invalid として記録し、集計で除外される
out="$(window_case "null" "" "" "" "oha failed (exit 1)")"
check "窓: 中断" "$(jq -r '[.valid, .reason, .rps] | @json' <<<"${out}")" '[false,"aborted: oha failed (exit 1)",null]'

# 付帯情報（待ちの終わり方・ウォームアップ）はそのまま残り、有効判定には影響しない
out="$(window_case "${ok_json}" 1 1 "" "" '{"started_at":"t","drain_wait":{"how":"fixed","waited_secs":1,"time_wait_left":null,"threshold":0},"warmup":{"requests":1,"errors":1}}')"
check "窓: 付帯情報" "$(jq -c '[.valid, .started_at, .drain_wait.how, .warmup.errors]' <<<"${out}")" '[true,"t","fixed",1]'
out="$(window_case "${ok_json}")"
check "窓: 付帯情報なし" "$(jq -c '[.started_at, .drain_wait, .warmup]' <<<"${out}")" '[null,null,null]'

# 窓の判定の出力をそのまま集計に通せる（形の一致）
out="$(for p in 1 2 3; do for a in on-a off on-b; do
    jq -c --arg cell "close11:1" --argjson pair "${p}" --arg arm "${a}" --argjson reqs 10 \
        --arg lb 1 --arg la 1 --arg drain "" --arg abort "" --argjson meta '{}' -f "${WINDOW_JQ}" <<<"${ok_json}"
done; done | jq -s -f "${JQ_FILE}")"
check "窓→集計" "$(jq -r '[.cells[0].pairs_valid, .cells[0].verdict] | @json' <<<"${out}")" '[3,"within_noise"]'

# 再開時の照合: run を計測の手前まで通す。ダミーの実行ファイルを LINGER_PROBE_BIN に渡し、
# 不一致なら終了コード 2 で止まり、一致なら窓をすべて飛ばしてサーバを起動せずに 0 で終わる。
tmp="$(mktemp -d)"
cases="same reqs rebuilt nolog broken fresh port multi fail sig warm ok fixed errs dead resume slpall slponce param zero"
# shellcheck disable=SC2329 # trap EXIT から呼ぶ
cleanup() {
    local c d
    for c in ${cases}; do
        for d in close11-1 http10-1; do
            rm -f "${tmp}/${c}/${d}/run-params.json" "${tmp}/${c}/${d}/"*.win.json "${tmp}/${c}/${d}/"*.oha.json \
                "${tmp}/${c}/${d}/"*.warmup.json
            rmdir "${tmp}/${c}/${d}" 2>/dev/null || true
        done
        rm -f "${tmp}/${c}/env.jsonl" "${tmp}/${c}/summary.json"
        rmdir "${tmp}/${c}" 2>/dev/null || true
    done
    rm -f "${tmp}/bin" "${tmp}/server" "${tmp}/deadserver" "${tmp}/deadpid" "${tmp}/fakebin/netstat" "${tmp}/fakebin/ss" "${tmp}/ohabin/oha" \
        "${tmp}/abortbin/oha" "${tmp}/abortbin/curl" "${tmp}/nocount/netstat" "${tmp}/nocount/ss" \
        "${tmp}/badsleep/sleep" "${tmp}/badsleep/failed" "${tmp}/zerotw/netstat" "${tmp}/zerotw/ss" \
        "${tmp}/sum/a.win.json" "${tmp}/sum/b.win.json" "${tmp}/sum/summary.json"
    rmdir "${tmp}/fakebin" "${tmp}/ohabin" "${tmp}/abortbin" "${tmp}/nocount" "${tmp}/badsleep" "${tmp}/zerotw" "${tmp}/sum" "${tmp}" 2>/dev/null || true
}
trap cleanup EXIT
printf '#!/bin/sh\nexit 0\n' >"${tmp}/bin"
chmod +x "${tmp}/bin"
# 偽の oha: --version にだけ答え、それ以外で呼ばれたら失敗する（計測に進んだら NG になる）
mkdir -p "${tmp}/ohabin"
# shellcheck disable=SC2016 # $1 は偽の oha の中で展開する
printf '#!/bin/sh\n[ "$1" = --version ] && { echo "oha 0.0.0-fake"; exit 0; }\nexit 1\n' >"${tmp}/ohabin/oha"
chmod +x "${tmp}/ohabin/oha"

# 出力先を用意する: close11:1 の valid な窓 9 件（PAIRS=3）と、第 2 引数が空でなければセルの記録（今回の条件）
seed_out() {
    local out="${tmp}/$1" p a
    mkdir -p "${out}/close11-1"
    for p in 1 2 3; do for a in on-a off on-b; do
        jq -c --arg cell "close11:1" --argjson pair "${p}" --arg arm "${a}" --argjson reqs 10 \
            --arg lb 1 --arg la 1 --arg drain "" --arg abort "" --argjson meta '{}' -f "${WINDOW_JQ}" <<<"${ok_json}" >"${out}/close11-1/${p}-${a}.win.json"
    done; done
    if [ -n "${2:-}" ]; then
        jq -n -c --arg sha "$(sha256_of "${tmp}/bin")" \
            '{bin_sha256: $sha, cell: "close11:1", target_port: 3020, reqs: 10, warmup_reqs: 1, drain_max: 1,
              drain_threshold: 0, drain_fallback_secs: 1}' >"${out}/close11-1/run-params.json"
    fi
}

# 引数: 出力先の名前, 追加の環境変数。終了コードを出し、照合で止まったときは ":guard" を付ける
run_probe() {
    local out="${tmp}/$1" rc=0 err
    shift
    err="$(env PATH="${tmp}/ohabin:${PATH}" CELL=close11:1 OUT_DIR="${out}" LINGER_PROBE_BIN="${tmp}/bin" PAIRS=3 REQS=10 WARMUP_REQS=1 \
        DRAIN_MAX=1 DRAIN_THRESHOLD=0 DRAIN_FALLBACK_SECS=1 TARGET_PORT=3020 "$@" bash "${BENCH}" run 2>&1 >/dev/null)" || rc=$?
    if printf '%s\n' "${err}" | grep -q '別の OUT_DIR を指定してください'; then
        echo "${rc}:guard"
    else
        echo "${rc}"
    fi
}

seed_out same 1
check "再開: 条件が一致" "$(run_probe same)" "0"
# 環境の記録は run ごとに 1 行足す（再開しても前回の行を上書きせず、今回の行が増える）
check "環境記録: 1 回目" "$(jq -s -c '[length, .[-1].cell, .[-1].oha, (.[-1].started_at | test("Z$"))]' "${tmp}/same/env.jsonl")" \
    '[1,"close11:1","oha 0.0.0-fake",true]'
check "環境記録: 再開で追記" "$(run_probe same)" "0"
check "環境記録: 2 行" "$(jq -s 'length' "${tmp}/same/env.jsonl")" "2"
seed_out reqs 1
check "再開: REQS が違う" "$(run_probe reqs REQS=20)" "2:guard"
seed_out rebuilt 1
printf '# rebuilt\n' >>"${tmp}/bin"
check "再開: バイナリが違う" "$(run_probe rebuilt)" "2:guard"
seed_out nolog ""
check "再開: 窓はあるが記録が無い" "$(run_probe nolog)" "2:guard"
seed_out broken 1
echo '{' >"${tmp}/broken/close11-1/run-params.json"
check "再開: 記録が読めない" "$(run_probe broken)" "2:guard"
seed_out port 1
check "再開: TARGET_PORT が違う" "$(run_probe port TARGET_PORT=3021)" "2:guard"

# 記録はあるが窓が 0 件: 混ざる窓が無いので今回の条件で書き直して進む（drain 未了で窓は invalid）
mkdir -p "${tmp}/fresh/close11-1"
echo '{"reqs": 1}' >"${tmp}/fresh/close11-1/run-params.json"
# TIME_WAIT を 1 件返す偽の netstat / ss を PATH の先頭に置き、DRAIN_MAX=0 で待ちを終わらせない
mkdir -p "${tmp}/fakebin"
printf '#!/bin/sh\necho "tcp4 0 0 127.0.0.1.3020 127.0.0.1.50000 TIME_WAIT"\n' >"${tmp}/fakebin/netstat"
printf '#!/bin/sh\necho "TIME-WAIT 0 0 127.0.0.1:3020 127.0.0.1:50000"\n' >"${tmp}/fakebin/ss"
chmod +x "${tmp}/fakebin/netstat" "${tmp}/fakebin/ss"
# 有効な窓が 1 件も無いので run は 4 で終わる（照合では止まらない）
check "drain 未了: run は測らず 4" "$(run_probe fresh PATH="${tmp}/fakebin:${tmp}/ohabin:${PATH}" DRAIN_MAX=0 TARGET_PORT=3020)" "4"
check "drain 未了: 窓 9 件が invalid" \
    "$(cat "${tmp}/fresh/close11-1/"*.win.json | jq -s -c '[length, (map(.valid) | unique), (map(.reason) | unique)]')" \
    '[9,[false],["drain: TIME_WAIT 1 left after 0s"]]'
check "drain 未了: 待ちの終わり方" \
    "$(cat "${tmp}/fresh/close11-1/"*.win.json | jq -s -c 'map(.drain_wait | [.how, .time_wait_left, .threshold]) | unique')" \
    '[["timeout",1,0]]'
check "drain 未了: 環境記録の数え方と条件" \
    "$(jq -c '[(.time_wait_counter | IN("ss", "netstat")), .params.pairs, .params.drain_fallback_source, (.bin_sha256 | length)]' "${tmp}/fresh/env.jsonl")" \
    '[true,3,"env",64]'
check "drain 未了: 環境記録" "$(jq -s 'length' "${tmp}/fresh/env.jsonl")" "1"
check "drain 未了: 記録を書き直す" "$(jq -r '[.reqs, .cell, .target_port] | @json' "${tmp}/fresh/close11-1/run-params.json")" '[10,"close11:1",3020]'
# スクリプト自身が書いた記録と照合する（REQS を変えると止まる）
check "再開: 自身の記録と不一致" "$(run_probe fresh PATH="${tmp}/fakebin:${tmp}/ohabin:${PATH}" DRAIN_MAX=0 TARGET_PORT=3020 REQS=20)" "2:guard"

# 有効な窓が 8 件残る再開で、測り直した 1 件が有効にならない: 以前の有効な窓があっても 4
seed_out resume 1
rm -f "${tmp}/resume/close11-1/2-off.win.json"
check "再開で全滅: 終了コード" "$(run_probe resume PATH="${tmp}/fakebin:${tmp}/ohabin:${PATH}")" "4"
check "再開で全滅: 測り直した窓" "$(jq -c '[.valid, .drain_wait.how]' "${tmp}/resume/close11-1/2-off.win.json")" '[false,"timeout"]'

# 同じ OUT_DIR に別のセルを足す: 記録はセルごとなので止まらず、元のセルの記録は変わらない
seed_out multi 1
before_params="$(cat "${tmp}/multi/close11-1/run-params.json")"
check "セル追加: 照合で止まらない" "$(run_probe multi CELL=http10:1 PATH="${tmp}/fakebin:${tmp}/ohabin:${PATH}" DRAIN_MAX=0)" "4"
check "セル追加: 元の記録" "$(cat "${tmp}/multi/close11-1/run-params.json")" "${before_params}"
check "セル追加: 新しいセルの記録" "$(jq -r '.cell' "${tmp}/multi/http10-1/run-params.json")" "http10:1"
check "セル追加: 元のセルを再開" "$(run_probe multi)" "0"

# 計測が途中で止まる窓: drain は通し（TIME_WAIT 1 件・閾値 1）、偽の curl で起動確認と smoke を通し、
# 偽の oha が本計測（-n 10）で失敗する（fail）か、親に TERM を送る（term）。warmup（-n 1）は通す
printf '#!/bin/sh\nexec sleep 30\n' >"${tmp}/server"
chmod +x "${tmp}/server"
mkdir -p "${tmp}/abortbin"
# shellcheck disable=SC2016 # $1 などは偽物の中で展開する
# -n 0（ウォームアップなし）は実物と同じく要求 0 件で成功する。
# FAKE_OHA_MODE: fail（本計測で失敗）/ term（本計測で親に TERM）/ warmup（ウォームアップで失敗）/
# ok（応答 10 件がすべて 200）/ errs（本計測の応答がエラー。oha は 0 で終わる）
# FAKE_DEAD_PID: サーバの pid が書かれるファイル。本計測の間に、そのサーバが終わる（ゾンビを含む）まで待つ（最大 60 秒）
cat >"${tmp}/abortbin/oha" <<'FAKE'
#!/bin/sh
[ "$1" = --version ] && { echo "oha 0.0.0-fake"; exit 0; }
ok='{"summary":{"requestsPerSec":100.5},"latencyPercentiles":{"p50":0.001,"p99":0.002},"statusCodeDistribution":{"200":10},"errorDistribution":{}}'
[ "$2" = 0 ] && { echo '{"statusCodeDistribution":{},"errorDistribution":{}}'; exit 0; }
if [ "$2" = 1 ]; then
    [ "$FAKE_OHA_MODE" = warmup ] && exit 1
    echo '{"statusCodeDistribution":{"200":1},"errorDistribution":{}}'
    exit 0
fi
i=0
while [ -n "${FAKE_DEAD_PID:-}" ] && [ "$i" -lt 600 ]; do
    pid="$(cat "$FAKE_DEAD_PID" 2>/dev/null)" || pid=""
    if [ -n "$pid" ]; then
        case "$(ps -o stat= -p "$pid" 2>/dev/null)" in '' | *Z*) break ;; esac
    fi
    i=$((i + 1))
    sleep 0.1
done
case "$FAKE_OHA_MODE" in
    ok) echo "$ok"; exit 0 ;;
    errs) echo '{"summary":{"requestsPerSec":1},"statusCodeDistribution":{},"errorDistribution":{"connection refused":10}}'; exit 0 ;;
    term) kill -TERM "$PPID" ;;
esac
exit 1
FAKE
# shellcheck disable=SC2016 # $a は偽物の中で展開する
printf '#!/bin/sh\nfor a; do [ "$a" = -D ] && { printf "HTTP/1.1 200 OK\\r\\nconnection: close\\r\\n\\r\\n"; exit 0; }; done\nprintf 200\n' >"${tmp}/abortbin/curl"
chmod +x "${tmp}/abortbin/oha" "${tmp}/abortbin/curl"
abort_probe() {
    local name="$1"
    shift
    run_probe "${name}" PATH="${tmp}/abortbin:${tmp}/fakebin:${PATH}" LINGER_PROBE_BIN="${tmp}/server" DRAIN_THRESHOLD=1 "$@"
}
abort_state() {
    local d="${tmp}/$1/close11-1"
    printf '%s %s ' "$(find "${d}" -name '*.tmp' | wc -l | tr -d ' ')" "$(find "${d}" -name '*.win.json' | wc -l | tr -d ' ')"
    jq -c '[.pair, .arm, .valid, .reason]' "${d}/1-on-a.win.json"
}
check "中断(oha 失敗): 終了コード" "$(abort_probe fail FAKE_OHA_MODE=fail)" "1"
check "中断(oha 失敗): 窓" "$(abort_state fail)" '0 1 [1,"on-a",false,"aborted: oha failed (exit 1)"]'
# 再開すると invalid の窓を測り直す（照合で止まらず、窓は 1 件のまま）
check "中断(oha 失敗): 再開" "$(abort_probe fail FAKE_OHA_MODE=fail)" "1"
check "中断(oha 失敗): 再開後の窓" "$(abort_state fail)" '0 1 [1,"on-a",false,"aborted: oha failed (exit 1)"]'
# 中断した窓は集計で除外され、理由が残る（腕が欠けたペアでも集計は落ちない）
rc=0
bash "${BENCH}" summarize "${tmp}/fail" >/dev/null 2>&1 || rc=$?
check "中断: summarize の終了コード" "${rc}" "3"
check "中断: summarize の理由" "$(jq -c '[.cells[0].pairs_valid, .cells[0].invalid_windows[0].reason]' "${tmp}/fail/summary.json")" \
    '[0,"aborted: oha failed (exit 1)"]'
check "中断(シグナル): 終了コード" "$(abort_probe sig FAKE_OHA_MODE=term)" "143"
check "中断(シグナル): 窓" "$(abort_state sig)" '0 1 [1,"on-a",false,"aborted: signal TERM during oha"]'
# 中断した窓にも待ちの終わり方が残る
check "中断: 待ちの終わり方" "$(jq -c '.drain_wait | [.how, .time_wait_left]' "${tmp}/fail/close11-1/1-on-a.win.json")" '["count",1]'
# ウォームアップの失敗も中断として残す（本計測へ進まない）
check "中断(ウォームアップ失敗): 終了コード" "$(abort_probe warm FAKE_OHA_MODE=warmup)" "1"
check "中断(ウォームアップ失敗): 窓" "$(abort_state warm)" '0 1 [1,"on-a",false,"aborted: warmup failed (exit 1)"]'
check "中断(ウォームアップ失敗): 本計測なし" "$(find "${tmp}/warm/close11-1" -name '*.oha.json' | wc -l | tr -d ' ')" "0"

# 全窓が有効に測れる run: 0 で終わり、有効な窓にも待ちの終わり方とウォームアップの結果が残る
check "成功: 終了コード" "$(abort_probe ok FAKE_OHA_MODE=ok)" "0"
check "成功: 窓" "$(cat "${tmp}/ok/close11-1/"*.win.json | jq -s -c '[length, (map(.valid) | unique), (map(.drain_wait.how) | unique), (map(.warmup.requests) | unique), (map(.started_at | test("Z$")) | unique)]')" \
    '[9,[true],["count"],[1],[true]]'
# TIME_WAIT を数えられない環境: 固定待ちで測り、窓にも環境記録にも固定待ちが残る
mkdir -p "${tmp}/nocount"
printf '#!/bin/sh\nexit 0\n' >"${tmp}/nocount/netstat"
printf '#!/bin/sh\nexit 1\n' >"${tmp}/nocount/ss"
chmod +x "${tmp}/nocount/netstat" "${tmp}/nocount/ss"
check "固定待ち: 終了コード" "$(run_probe fixed PATH="${tmp}/abortbin:${tmp}/nocount:${PATH}" LINGER_PROBE_BIN="${tmp}/server" \
    DRAIN_FALLBACK_SECS=0 FAKE_OHA_MODE=ok)" "0"
check "固定待ち: 窓" "$(cat "${tmp}/fixed/close11-1/"*.win.json | jq -s -c 'map(.drain_wait | [.how, .time_wait_left]) | unique')" '[["fixed",null]]'
check "固定待ち: 環境記録" "$(jq -c '[.time_wait_counter, .params.drain_fallback_secs]' "${tmp}/fixed/env.jsonl")" '["none",0]'
# 固定待ちの sleep が失敗する: 窓は測らず、残数で待ち切れなかった場合と違う理由の invalid になる。
# 偽の sleep は固定待ちの秒数（7）のときだけ、毎回（all）か最初の 1 回だけ（once）5 で失敗し、ほかは本物を呼ぶ
mkdir -p "${tmp}/badsleep"
real_sleep="$(command -v sleep)"
cat >"${tmp}/badsleep/sleep" <<FAKE
#!/bin/sh
if [ "\$1" = 7 ]; then
    [ "\$FAKE_SLEEP_MODE" = once ] && [ -e "${tmp}/badsleep/failed" ] && exit 0
    : >"${tmp}/badsleep/failed"
    exit 5
fi
exec "${real_sleep}" "\$@"
FAKE
chmod +x "${tmp}/badsleep/sleep"
sleep_probe() {
    local name="$1"
    shift
    run_probe "${name}" PATH="${tmp}/badsleep:${tmp}/abortbin:${tmp}/nocount:${PATH}" LINGER_PROBE_BIN="${tmp}/server" \
        DRAIN_FALLBACK_SECS=7 FAKE_OHA_MODE=ok "$@"
}
check "固定待ちの失敗: 終了コード" "$(sleep_probe slpall FAKE_SLEEP_MODE=all)" "4"
check "固定待ちの失敗: 窓" "$(cat "${tmp}/slpall/close11-1/"*.win.json | jq -s -c '[length, (map([.valid, .reason, .drain_wait.how, .drain_wait.time_wait_left]) | unique)]')" \
    '[9,[[false,"drain: fixed wait failed (sleep 7, exit 5)","fixed_failed",null]]]'
check "固定待ちの失敗: 本計測なし" "$(find "${tmp}/slpall/close11-1" -name '*.oha.json' | wc -l | tr -d ' ')" "0"
# 1 回だけ失敗する: その窓だけが invalid で、残りは測る。再開すると測り直して有効になる
rm -f "${tmp}/badsleep/failed"
check "固定待ちが 1 回失敗: 終了コード" "$(sleep_probe slponce FAKE_SLEEP_MODE=once)" "0"
check "固定待ちが 1 回失敗: 窓" "$(cat "${tmp}/slponce/close11-1/"*.win.json | jq -s -c '[(map(select(.valid)) | length), (map(select(.valid | not) | [.pair, .arm, .drain_wait.how]))]')" \
    '[8,[[1,"on-a","fixed_failed"]]]'
check "固定待ちが 1 回失敗: 再開" "$(sleep_probe slponce FAKE_SLEEP_MODE=once)" "0"
check "固定待ちが 1 回失敗: 再開後の窓" "$(cat "${tmp}/slponce/close11-1/"*.win.json | jq -s -c '[length, (map(.valid) | unique)]')" '[9,[true]]'

# パラメータの下限: 範囲外と整数でない値は、出力先を作る前に 2 で止まり、名前をエラーに出す
param_case() {
    local rc=0 err made=no
    err="$(env PATH="${tmp}/ohabin:${PATH}" CELL=close11:1 OUT_DIR="${tmp}/param" LINGER_PROBE_BIN="${tmp}/bin" \
        "$1" bash "${BENCH}" run 2>&1 >/dev/null)" || rc=$?
    [ ! -e "${tmp}/param" ] || made=yes
    printf '%s %s %s\n' "${rc}" "${made}" "$(printf '%s\n' "${err}" | grep -c "^エラー: ${1%%=*} は")"
}
for kv in REQS=0 PAIRS=2 REQS=-1 PAIRS=x WARMUP_REQS=-1 WARMUP_REQS=1.5 DRAIN_MAX=-1 DRAIN_MAX=x DRAIN_THRESHOLD=-1 \
    DRAIN_THRESHOLD=x DRAIN_FALLBACK_SECS=-1 DRAIN_FALLBACK_SECS=1.5 TARGET_PORT=0 TARGET_PORT=x; do
    check "下限: ${kv}" "$(param_case "${kv}")" "2 no 1"
done
# 0 に意味がある値: ウォームアップなし・1 回だけ数え、残りが 0 件（閾値 0 以下）ならそのまま測る
# （DRAIN_MAX=0 で閾値を超える場合は「drain 未了」、DRAIN_FALLBACK_SECS=0 は「固定待ち」のケースで見ている）
mkdir -p "${tmp}/zerotw"
printf '#!/bin/sh\necho "tcp4 0 0 127.0.0.1.3020 *.* LISTEN"\n' >"${tmp}/zerotw/netstat"
printf '#!/bin/sh\nexit 0\n' >"${tmp}/zerotw/ss"
chmod +x "${tmp}/zerotw/netstat" "${tmp}/zerotw/ss"
check "0 を許す: 終了コード" "$(run_probe zero PATH="${tmp}/abortbin:${tmp}/zerotw:${PATH}" LINGER_PROBE_BIN="${tmp}/server" \
    WARMUP_REQS=0 DRAIN_MAX=0 DRAIN_THRESHOLD=0 FAKE_OHA_MODE=ok)" "0"
check "0 を許す: 窓" "$(cat "${tmp}/zero/close11-1/"*.win.json | jq -s -c '[length, (map([.valid, .drain_wait.how, .drain_wait.time_wait_left, .warmup.requests, .warmup.errors]) | unique)]')" \
    '[9,[[true,"count",0,0,0]]]'
# 本計測の応答がすべてエラー（oha は 0）: 窓はすべて invalid で、有効な窓が無いので 4
check "全窓 invalid: 終了コード" "$(abort_probe errs FAKE_OHA_MODE=errs)" "4"
check "全窓 invalid: 理由" "$(cat "${tmp}/errs/close11-1/"*.win.json | jq -s -c '[length, (map(.reason) | unique)]')" \
    '[9,["errors: connection refused=10"]]'
# 起動したサーバが終わっている（bind の失敗など）: 別のプロセスが答えても窓は invalid。
# 負荷が高いと、計測の前の確認にサーバの終了が間に合わないことがある。偽の oha に終了を待たせ、計測の後の確認で必ず見つける
printf '#!/bin/sh\necho "$$" >"%s/deadpid"\nexit 0\n' "${tmp}" >"${tmp}/deadserver"
chmod +x "${tmp}/deadserver"
check "サーバ終了: 終了コード" "$(abort_probe dead LINGER_PROBE_BIN="${tmp}/deadserver" \
    FAKE_DEAD_PID="${tmp}/deadpid" FAKE_OHA_MODE=ok)" "1"
check "サーバ終了: 窓" "$(jq -c '[.valid, (.reason | test("^aborted: (server start|server check) failed"))]' "${tmp}/dead/close11-1/1-on-a.win.json")" '[false,true]'

# summarize: exceeds_noise と inconclusive のセルが混ざると overall=exceeds_noise・終了コード 3
mkdir -p "${tmp}/sum"
window_rows '[100,100,100,100,100]' '[120,121,119,120,120]' '[101,99,100,102,98]' '' \
    '[1,1,1,1,1]' '[1,1,1,1,1]' '[1,1,1,1,1]' 'a:1' >"${tmp}/sum/a.win.json"
window_rows '[100,100,100]' '[100,100,100]' '[100,100,100]' '1:off' \
    '[1,1,1]' '[1,1,1]' '[1,1,1]' 'b:1' >"${tmp}/sum/b.win.json"
rc=0
line="$(bash "${BENCH}" summarize "${tmp}/sum" 2>/dev/null | tail -n1)" || rc=$?
check "summarize: 終了コード" "${rc}" "3"
check "summarize: 表示" "${line%% →*}" "overall=exceeds_noise inconclusive_cells=b:1"

# usage: 引数なしは 2 で、冒頭コメントを最後の行まで出し、本体（set -euo）は出さない
rc=0
usage_out="$(bash "${BENCH}" 2>&1)" || rc=$?
check "usage: 終了コード" "${rc}" "2"
check "usage: 冒頭コメントの最後の行" "$(printf '%s\n' "${usage_out}" | grep -c '計測は手動専用（CI では回さない')" "1"
check "usage: 本体を含まない" "$(printf '%s\n' "${usage_out}" | grep -c 'set -euo' || true)" "0"

exit "${fail}"

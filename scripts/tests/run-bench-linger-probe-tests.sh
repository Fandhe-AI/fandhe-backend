#!/usr/bin/env bash
# benches/lib/linger-probe-window.jq・linger-probe-summary.jq の判定規則のセルフテスト（イシュー #1495）。手動で実行する（CI には配線しない）。
# 合成した窓の JSON だけを使い、計測もネットワークも使わない。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
JQ_FILE="${ROOT}/benches/lib/linger-probe-summary.jq"
WINDOW_JQ="${ROOT}/benches/lib/linger-probe-window.jq"
fail=0

# 引数: 名前, on-a の rps 列, off の rps 列, on-b の rps 列, invalid にする "pair:arm"（任意）。
# 第 5〜7 引数は p99 の列（省略時は一定の 1.0 で rps だけで判定させる）。
summarize_case() {
    local on_a="$1" off="$2" on_b="$3" bad="${4:-}"
    local pa="${5:-[1,1,1,1,1]}" po="${6:-[1,1,1,1,1]}" pb="${7:-[1,1,1,1,1]}"
    jq -n -c --argjson a "${on_a}" --argjson o "${off}" --argjson b "${on_b}" --arg bad "${bad}" \
        --argjson pa "${pa}" --argjson po "${po}" --argjson pb "${pb}" '
        def arm_rows($name; $vals; $p99): $vals | to_entries[] | {arm: $name, pair: (.key + 1), rps: .value, p99_ms: $p99[.key]};
        (arm_rows("on-a"; $a; $pa), arm_rows("off"; $o; $po), arm_rows("on-b"; $b; $pb))
        | . + {cell: "t:1", p50_ms: 0.5, load_before: 1, load_after: 1}
        | (("\(.pair):\(.arm)") == $bad) as $is_bad
        | . + {valid: ($is_bad | not), reason: (if $is_bad then "errors: x=1" else null end)}' \
        | jq -s -f "${JQ_FILE}"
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

# 窓の判定: 合成した oha JSON を linger-probe-window.jq に通す。引数: oha JSON, load の前, 後。
window_case() {
    jq -c --arg cell "close11:1" --argjson pair 1 --arg arm "off" --argjson reqs 10 \
        --arg lb "${2-1.5}" --arg la "${3-2}" -f "${WINDOW_JQ}" <<<"$1"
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

# 窓の判定の出力をそのまま集計に通せる（形の一致）
out="$(for p in 1 2 3; do for a in on-a off on-b; do
    jq -c --arg cell "close11:1" --argjson pair "${p}" --arg arm "${a}" --argjson reqs 10 \
        --arg lb 1 --arg la 1 -f "${WINDOW_JQ}" <<<"${ok_json}"
done; done | jq -s -f "${JQ_FILE}")"
check "窓→集計" "$(jq -r '[.cells[0].pairs_valid, .cells[0].verdict] | @json' <<<"${out}")" '[3,"within_noise"]'

exit "${fail}"

#!/usr/bin/env bash
# benches/lib/linger-probe-summary.jq の判定規則のセルフテスト（イシュー #1495）。手動で実行する（CI には配線しない）。
# 合成した窓の JSON だけを使い、計測もネットワークも使わない。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
JQ_FILE="${ROOT}/benches/lib/linger-probe-summary.jq"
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

exit "${fail}"

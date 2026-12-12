#!/usr/bin/env bash
# benches/lib/open-loop.sh のオフライン・セルフテスト（イシュー #1084）。
# cargo・oha・ネットワークに依存しない。CI には配線せず手動実行する
# （`run-bench-cpu-probe-tests.sh` と同じ方針）。

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../benches/lib/open-loop.sh
source "${SCRIPT_DIR}/../../benches/lib/open-loop.sh"

PASS_COUNT=0
FAIL_COUNT=0
ok() { echo "PASS: $1"; PASS_COUNT=$((PASS_COUNT + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL_COUNT=$((FAIL_COUNT + 1)); }
assert_eq() { if [ "$2" = "$3" ]; then ok "$1"; else ng "$1（期待 '$2' / 実際 '$3'）"; fi; }
assert_rc() { # desc expected_rc cmd...
    local desc="$1" want="$2"
    shift 2
    "$@" >/dev/null 2>&1
    assert_eq "${desc}" "${want}" "$?"
}

# 率の展開
assert_eq "M1 の 50/70/90% を整数 rps に展開" "5000:0.5
7000:0.7
9000:0.9" "$(ol_expand_rates 10000 0.5,0.7,0.9)"
assert_eq "下限は 1 rps" "1:0.1" "$(ol_expand_rates 5 0.1)"
assert_rc "不正な割合を拒否" 1 ol_expand_rates 100 "0.5,abc"

# 数値検証
assert_rc "正の小数を受理" 0 ol_validate_positive X 0.5
assert_rc "0 を拒否" 1 ol_validate_positive X 0
assert_rc "負数を拒否" 1 ol_validate_positive X -1
assert_rc "空文字を拒否" 1 ol_validate_positive X ""
assert_rc "コマンド置換風を拒否" 1 ol_validate_positive X '1;rm'
assert_rc "正整数を受理" 0 ol_validate_posint X 8
assert_rc "小数を拒否(整数)" 1 ol_validate_posint X 1.5
assert_rc "0 を拒否(整数)" 1 ol_validate_posint X 0
assert_rc "10s を受理" 0 ol_validate_duration X 10s
assert_rc "0s を拒否" 1 ol_validate_duration X 0s
assert_rc "単位なしを拒否" 1 ol_validate_duration X 10
assert_eq "2m は 120 秒" "120" "$(ol_duration_secs 2m)"

# ループバック限定
assert_rc "127.0.0.1 を受理" 0 ol_require_loopback 127.0.0.1
assert_rc "外部アドレスを拒否" 1 ol_require_loopback 192.0.2.1
assert_rc "0.0.0.0 を拒否" 1 ol_require_loopback 0.0.0.0

# 到着率の達成判定（99% 境界）
assert_eq "99% ちょうどは OK" "OK" "$(ol_achieved_verdict 990 1000)"
assert_eq "98.9% は SHORT" "SHORT" "$(ol_achieved_verdict 989 1000)"
assert_eq "超過は OK" "OK" "$(ol_achieved_verdict 1001 1000)"
assert_eq "目標 0 は SHORT" "SHORT" "$(ol_achieved_verdict 10 0)"

# 比・統計
assert_eq "比" "1.250000" "$(ol_ratio 4 5)"
assert_eq "分母 0 は nan" "nan" "$(ol_ratio 0 5)"
assert_eq "奇数個の median/min/max" "1.0000 0.9000 3.0000" "$(printf '%s\n' 3 1 0.9 | ol_ratio_stats)"
assert_eq "偶数個の median" "1.5000 1.0000 2.0000" "$(printf '%s\n' 1 2 | ol_ratio_stats)"
assert_rc "空入力は失敗" 1 bash -c "source '${SCRIPT_DIR}/../../benches/lib/open-loop.sh'; printf '' | ol_ratio_stats"
assert_eq "1.05 は境界内" "WITHIN" "$(ol_aa_verdict 1.05)"
assert_eq "0.94 は境界外" "OUTSIDE" "$(ol_aa_verdict 0.94)"
assert_eq "奇数組は AB" "AB" "$(ol_pair_order 3)"
assert_eq "偶数組は BA" "BA" "$(ol_pair_order 4)"

echo "合計: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT}"
[ "${FAIL_COUNT}" -eq 0 ]

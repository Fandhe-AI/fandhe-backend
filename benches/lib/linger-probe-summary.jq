# イシュー #1495: 閉じる前の探り読みの計測結果の集計と判定（benches/bench-linger-probe.sh summarize）。
#
# 入力: 窓ごとの JSON を `jq -s` で束ねた配列。各要素は
#   {cell, pair, arm(on-a|off|on-b), valid, reason, rps, p50_ms, p99_ms, load_before, load_after}
# 出力: セルごとの腕別統計・ペア比・判定（判定規則は benches/README.md の「linger-probe」節）。
#
# 判定: 有効ペア（3 腕とも valid）の `off/on-a` の比の中央値と 1 の差が、A/A（`on-b/on-a`）の
# 最大の乖離 W を超えたら exceeds_noise。有効ペアが 3 未満なら inconclusive。
# overall の優先順位: exceeds_noise のセルが 1 つでもあれば exceeds_noise、無くて inconclusive の
# セルがあれば（またはセルが 0 件なら）inconclusive、それ以外は within_noise。inconclusive のセル名は
# overall に関係なく inconclusive_cells に残す（exceeds_noise に隠れないように）。

def quantile($q):
  sort as $s
  | ($s | length) as $n
  | if $n == 0 then null
    else (($n - 1) * $q) as $pos
      | ($pos | floor) as $lo
      | ($pos - $lo) as $frac
      | if $lo + 1 < $n then $s[$lo] + ($s[$lo + 1] - $s[$lo]) * $frac else $s[$lo] end
    end;

def stats:
  if length == 0 then null
  else {
    median: quantile(0.5),
    min: min,
    max: max,
    iqr: (quantile(0.75) - quantile(0.25))
  } end;

def metric_summary($pairs; $f):
  ($pairs | map({
    on_a: (.["on-a"][$f]),
    off: (.off[$f]),
    on_b: (.["on-b"][$f])
  })) as $p
  | ($p | map(.off / .on_a)) as $r_off
  | ($p | map(.on_b / .on_a)) as $r_aa
  | ($r_aa | map(. - 1 | fabs) | if length == 0 then null else max end) as $w
  | ($r_off | quantile(0.5)) as $med
  | {
      on_a: ($p | map(.on_a) | stats),
      off: ($p | map(.off) | stats),
      on_b: ($p | map(.on_b) | stats),
      ratio_off_over_on_a: {median: $med, min: ($r_off | min), max: ($r_off | max)},
      ratio_aa: {median: ($r_aa | quantile(0.5)), min: ($r_aa | min), max: ($r_aa | max)},
      noise_width_w: $w,
      off_deviation: (if $med == null then null else ($med - 1 | fabs) end),
      verdict: (
        if ($p | length) < 3 then "inconclusive"
        elif ($med - 1 | fabs) > $w then "exceeds_noise"
        else "within_noise" end
      ),
      direction: (
        if $med == null then null
        elif $med > 1 then "off_higher"
        elif $med < 1 then "off_lower"
        else "equal" end
      )
    };

def cell_summary:
  . as $ws
  | ($ws | group_by(.pair)) as $by_pair
  | ($by_pair | map(
      select(length == 3 and all(.[]; .valid and all(.rps, .p50_ms, .p99_ms; type == "number" and . > 0)))
      | map({key: .arm, value: .}) | from_entries
      | select(has("on-a") and has("off") and has("on-b"))
    )) as $valid_pairs
  | metric_summary($valid_pairs; "rps") as $rps
  | metric_summary($valid_pairs; "p99_ms") as $p99
  | {
      cell: $ws[0].cell,
      pairs_total: ($by_pair | length),
      pairs_valid: ($valid_pairs | length),
      pairs_excluded: (($by_pair | length) - ($valid_pairs | length)),
      invalid_windows: ($ws | map(select(.valid | not) | {pair, arm, reason})),
      rps: $rps,
      p99_ms: $p99,
      p50_ms: metric_summary($valid_pairs; "p50_ms"),
      verdict: (
        if ($valid_pairs | length) < 3 then "inconclusive"
        elif $rps.verdict == "exceeds_noise" or $p99.verdict == "exceeds_noise" then "exceeds_noise"
        else "within_noise" end
      )
    };

{
  cells: (group_by(.cell) | map(cell_summary)),
}
| .inconclusive_cells = [.cells[] | select(.verdict == "inconclusive") | .cell]
| .overall = (
    if any(.cells[]; .verdict == "exceeds_noise") then "exceeds_noise"
    elif (.cells | length) == 0 or (.inconclusive_cells | length) > 0 then "inconclusive"
    else "within_noise" end
  )

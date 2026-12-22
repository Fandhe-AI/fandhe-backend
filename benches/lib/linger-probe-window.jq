# イシュー #1495: 窓 1 件の oha JSON から窓の記録（有効判定と理由つき）を作る
# （benches/bench-linger-probe.sh run）。
#
# 入力: oha の `--output-format json` の出力（drain か abort が空でないときは `jq -n` の null）。
# 引数: --arg cell / --argjson pair / --arg arm / --argjson reqs / --arg lb / --arg la / --arg drain / --arg abort / --argjson meta
#   （lb・la は窓の前後の load1。数値として読めなければ null にし、窓の有効判定には使わない。
#   drain は窓の前の TIME_WAIT の待ちが終わらなかったときの理由。空なら待ちは終わった。
#   abort は計測が途中で止まった（oha の失敗・シグナルなど）ときの理由。空なら止まっていない。
#   meta は計測の付帯情報 {started_at, drain_wait, warmup} で、そのまま記録する（有効判定には使わない）。
#   drain_wait は TIME_WAIT の待ちの終わり方 {how(count|fixed|fixed_failed|timeout), waited_secs, time_wait_left, threshold}、
#   warmup はウォームアップの {requests, errors}。測っていなければ null）
# 出力: {cell, pair, arm, valid, reason, rps, p50_ms, p99_ms, load_before, load_after, started_at, drain_wait, warmup}
#
# 有効の条件: TIME_WAIT の待ちが終わった（drain が空）、途中で止まっていない（abort が空）、errorDistribution が空、応答がすべて 200、件数が reqs と一致、rps と p50・p99 が正の数。
# 外れたら valid=false とし、reason に最初に外れた条件を残す。

# load1 の文字列を数値にする。数値の形でなければ null（欠損）。
def load_num:
  if type == "string" and test("^[0-9]+(\\.[0-9]+)?$") then tonumber else null end;

def positive_number: type == "number" and . > 0;

((.statusCodeDistribution // {}) | to_entries) as $sc
| ((.errorDistribution // {}) | to_entries) as $er
| (if $drain != "" then "drain: " + $drain
   elif $abort != "" then "aborted: " + $abort
   elif ($er | length) > 0 then "errors: " + ($er | map("\(.key)=\(.value)") | join(", "))
   elif ($sc | length) != 1 or $sc[0].key != "200" then "status: " + ($sc | map("\(.key)=\(.value)") | join(", "))
   elif $sc[0].value != $reqs then "count: \($sc[0].value) of \($reqs)"
   elif (.summary.requestsPerSec | positive_number | not) then "rps: missing or non-positive"
   elif (.latencyPercentiles.p50 | positive_number | not) or (.latencyPercentiles.p99 | positive_number | not) then "latency: percentiles missing or non-positive"
   else null end) as $why
| {cell: $cell, pair: $pair, arm: $arm, valid: ($why == null), reason: $why,
   rps: (.summary.requestsPerSec // null),
   p50_ms: ((.latencyPercentiles.p50 // null) | if . == null then null else . * 1000 end),
   p99_ms: ((.latencyPercentiles.p99 // null) | if . == null then null else . * 1000 end),
   load_before: ($lb | load_num), load_after: ($la | load_num),
   started_at: ($meta.started_at // null), drain_wait: ($meta.drain_wait // null), warmup: ($meta.warmup // null)}

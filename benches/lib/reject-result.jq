# bench-reject.sh の組み立て器（純関数）。入力 {meta, groups} から {result, summary} を作る。
#   result  = 結果 JSON スキーマ v1（benches/schema/bench-result-v1.schema.json）
#   summary = ハーネス独自の要約（スキーマ外。未飽和でも rps・CPU/req・比を残す参考値つき）
# 入力の groups[]: {key, metric(M1|M5), path, lifetime, healthy_key(M5 のみ), points[]}
#   points[]: {connections, rps, cpu_per_req_us|null, server_cpu_pct|null, loadgen_cpu_pct|null,
#              non_2xx, conn_errors, raw[]}（接続数の昇順。値は RUNS 回の中央値/合計済み）
# meta.server_cpu_reason / loadgen_cpu_reason: 該当値が null のときの取得不可理由。

def round2: if . == null then null else . * 100 | round / 100 end;
def cid: gsub("_"; "-");

def cond($value; $thr; $op; $reason):
  if $value == null
  then {value: null, threshold: $thr, op: $op, met: false, unavailable_reason: $reason}
  else ($value | round2) as $v
       # met は出力する丸め後の値から計算する（出力値から再計算した結果と一致させる）。
       | {value: $v, threshold: $thr, op: $op,
          met: (if $op == "ge" then $v >= $thr elif $op == "lt" then $v < $thr else $v == $thr end)}
  end;

# 飽和判定。pts は接続数昇順の点列、最後の点が主要値。
def saturation($m; pts):
  (pts | last) as $L
  | (pts | length) as $n
  | (if $n >= 2 then pts[$n - 2] else null end) as $P
  | (if $P != null and $P.rps > 0 then (($L.rps / $P.rps) - 1) * 100 else null end) as $growth
  | {
      server_cpu: cond($L.server_cpu_pct; $m.thresholds.server_cpu_pct; "ge"; ($m.server_cpu_reason // "取得不可")),
      rps_growth: (cond($growth; $m.thresholds.rps_growth_pct; "lt"; "接続数の比較点がない")
                   + {compared_with_connections: (($P // $L).connections)}),
      loadgen_cpu: cond($L.loadgen_cpu_pct; $m.thresholds.loadgen_cpu_pct; "lt"; ($m.loadgen_cpu_reason // "取得不可")),
      errors: ({value: ($L.non_2xx + $L.conn_errors), threshold: 0, op: "eq",
                met: (($L.non_2xx + $L.conn_errors) == 0),
                non_2xx: $L.non_2xx, conn_errors: $L.conn_errors})
    } as $c
  | ($c | to_entries | map(select(.value.met | not) | .key)) as $unmet
  | {status: (if ($unmet | length) == 0 then "saturated" else "unsaturated" end), conditions: $c}
    + (if ($unmet | length) == 0 then {} else {unsaturated_reasons: $unmet} end);

def sweep(pts):
  pts | map({connections, rps: (.rps | round2),
             server_cpu_pct: ((.server_cpu_pct // 0) | round2),
             loadgen_cpu_pct: ((.loadgen_cpu_pct // 0) | round2),
             non_2xx, conn_errors});

. as $in
| $in.meta as $m
| ($in.groups | map({key: .key, value: (. + {sat: saturation($m; .points)})}) | from_entries) as $g
| ($in.groups | map(.key)) as $keys
| ($in.groups | map(
    . as $x
    | ($g[$x.key].sat) as $sat
    | ($x.points | last) as $L
    | (if $x.metric == "M5" then $g[$x.healthy_key] else null end) as $h
    | (if $h != null then ($h.points | last) else null end) as $HL
    | (if $x.metric == "M1" then
         (if $sat.status == "saturated" then {rps: ($L.rps | round2), cpu_per_request_us: ($L.cpu_per_req_us | round2)} else null end)
       else
         (if $sat.status == "saturated" and $HL != null and $HL.rps > 0
          then {path: $x.path, rps: ($L.rps | round2), cpu_per_request_us: ($L.cpu_per_req_us | round2),
                ratio_vs_healthy: (($L.rps / $HL.rps) | . * 1000 | round / 1000)}
          else null end)
       end) as $res
    | {
        id: (if $x.metric == "M1" then "m1-reject-bench-health-" + ($x.lifetime | cid) else "m5-reject-bench-" + ($x.path | cid) end),
        target: "reject-bench",
        metric: $x.metric,
        axes: {response_size: "plaintext_small", connection_lifetime: $x.lifetime},
        load: {model: "closed", connections: $L.connections, pipeline_depth: 1,
               duration_s: $m.duration_s, warmup_s: $m.warmup_s, runs: $m.runs},
        saturation: $sat,
        sweep: sweep($x.points),
        latency: {unavailable: {reason: "M5 は RPS と CPU/req が対象で、HDR 遅延は採取しない"}},
        perf_stat: {unavailable: {reason: "perf stat は本ハーネスの対象外（2 台構成の本計測で採取する）"}},
        result: $res,
        raw: ($x.points | map(.raw) | add // [])
      })) as $cases
| ($cases | map(select(.metric == "M5" and .result != null) | .id) | length) as $nres
| ([$in.groups[] | select(.metric == "M5") | .healthy_key] | unique
   | all(. as $k | $g[$k].sat.status == "saturated")) as $ref_sat
| {
    result: {
      schema: "fandhe-bench-result",
      schema_version: "1.0",
      run: ({id: $m.run_id, started_at: $m.started_at, finished_at: $m.finished_at,
             commit_sha: $m.commit_sha, dirty: $m.dirty}),
      harness: {
        script: "benches/bench-reject.sh",
        load_tool: {name: "reject-load", version: $m.load_tool_version},
        args: ($m.args + {ratio_reference_saturated_all: $ref_sat})
      },
      environment: $m.environment,
      targets: [$m.target],
      cases: $cases
    },
    summary: {
      run_id: $m.run_id,
      ratio_reference_saturated_all: $ref_sat,
      note: "rps・CPU/req・比は未飽和でも参考値として載せる。主張に使えるのは saturated=true かつ denominator_saturated=true の行だけ。",
      paths: ($in.groups | map(
        . as $x
        | ($g[$x.key].sat) as $sat
        | ($x.points | last) as $L
        | (if $x.metric == "M5" then $g[$x.healthy_key] else null end) as $h
        | (if $h != null then ($h.points | last) else null end) as $HL
        | {
            path: $x.path, metric: $x.metric, lifetime: $x.lifetime,
            connections: $L.connections,
            rps: ($L.rps | round2),
            cpu_per_request_us: (if $L.cpu_per_req_us == null then null else ($L.cpu_per_req_us | round2) end),
            ratio_vs_healthy_rps: (if $HL != null and $HL.rps > 0 then (($L.rps / $HL.rps) | . * 1000 | round / 1000) else null end),
            cpu_ratio_healthy_over_reject: (if $HL != null and $HL.cpu_per_req_us != null and $L.cpu_per_req_us != null and $L.cpu_per_req_us > 0
                                            then (($HL.cpu_per_req_us / $L.cpu_per_req_us) | . * 1000 | round / 1000) else null end),
            saturated: ($sat.status == "saturated"),
            unsaturated_reasons: ($sat.unsaturated_reasons // []),
            denominator_saturated: (if $h != null then ($h.sat.status == "saturated") else null end),
            sweep: ($x.points | map({connections, rps: (.rps | round2)}))
          }))
    }
  }

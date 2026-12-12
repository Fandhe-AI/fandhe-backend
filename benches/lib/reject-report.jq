# summary.json → report.md（`jq -r -f`）。数値は summary から写すだけで、手で書き写さない。
def n(v): if v == null then "取得不可" else (v | tostring) end;
def mark: if .saturated and (.denominator_saturated != false) then "" else "（参考・未飽和）" end;
"# M5 拒否経路 計測レポート\n\n"
+ "run: `\(.run_id)`\n\n"
+ "\(.note)\n\n"
+ (if .ratio_reference_saturated_all then "" else "**注意**: 比の分母（正常経路）が未飽和の行がある。比は参考値。\n\n" end)
+ "| 経路 | 指標 | 接続寿命 | 接続数 | RPS | CPU/req [us] | RPS 比（対 正常） | CPU 比（正常/拒否） | 飽和 | 未飽和の理由 |\n"
+ "|---|---|---|---|---|---|---|---|---|---|\n"
+ (.paths | map(
    "| \(.path) | \(.metric) | \(.lifetime) | \(.connections) | \(.rps) \(mark) | \(n(.cpu_per_request_us)) | \(n(.ratio_vs_healthy_rps)) | \(n(.cpu_ratio_healthy_over_reject)) | \(if .saturated then "yes" else "no" end) | \(.unsaturated_reasons | join(", ")) |"
  ) | join("\n"))
+ "\n"

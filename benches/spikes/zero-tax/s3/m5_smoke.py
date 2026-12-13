"""m5-smoke.sh の集計と描画（#1202）。標準ライブラリのみ。

summarize: run-dir（env.json・m5.jsonl・schedule.json）から正本 JSON を作る。
render:    正本 JSON から md を作る（数値は JSON から写すだけで、手で書かない）。

判定（閾値は bench-reject.sh の既定のまま。記録の閾値が違えば集計を拒否する）:
- 判定に使える = その経路が飽和（4 条件）かつ分母（healthy の同じ接続の張り方）が飽和
- 確認の条件 = M5 の 6 経路と分母 2 種の全セッションで、サーバ CPU >= 95 かつ負荷生成 CPU < 70
"""

import argparse
import json
import os
import sys

SRV_MIN = 95
LG_MAX = 70
GROWTH_MAX = 2
M5_PATHS = ["gate_401", "gate_403", "gate_429", "not_found_404", "payload_too_large_413", "malformed_400"]
DENOMS = ["keep_alive", "reconnect_each"]


def die(msg):
    print("m5_smoke.py: " + msg, file=sys.stderr)
    sys.exit(1)


def load_jsonl(path):
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def rng(vals):
    vals = [v for v in vals if v is not None]
    if not vals:
        return None
    return {"min": min(vals), "max": max(vals)}


def summarize(out_dir, notes_path):
    with open(os.path.join(out_dir, "env.json"), encoding="utf-8") as f:
        env = json.load(f)
    with open(os.path.join(out_dir, "schedule.json"), encoding="utf-8") as f:
        sched = json.load(f)
    rows = load_jsonl(os.path.join(out_dir, "m5.jsonl"))
    planned = len(sched["m5"])
    seen = set()
    for r in rows:
        if r["session"] in seen:
            die("セッション %d が重複している" % r["session"])
        seen.add(r["session"])
        if r.get("accept_loop_thread") != "tokio-rt-worker":
            die("セッション %d の accept ループが worker でない" % r["session"])
        for p in r["paths"]:
            th = p.get("thresholds", {})
            if (th.get("server_cpu"), th.get("loadgen_cpu"), th.get("rps_growth")) != (SRV_MIN, LG_MAX, GROWTH_MAX):
                die("セッション %d の %s の閾値が既定（95 / 70 / 2）でない" % (r["session"], p.get("path")))

    def entries(kind, key):
        out = []
        for r in rows:
            for p in r["paths"]:
                if kind == "m5" and p["metric"] == "M5" and p["path"] == key:
                    out.append((r, p))
                elif kind == "denom" and p["metric"] != "M5" and p["lifetime"] == key:
                    out.append((r, p))
        return out

    def stat(items, usable_fn):
        unmet = {}
        for _, p in items:
            for u in p.get("unsaturated_reasons") or []:
                unmet[u] = unmet.get(u, 0) + 1
        return {
            "n": len(items),
            "saturated": sum(1 for _, p in items if p["saturated"]),
            "usable": sum(1 for _, p in items if usable_fn(p)),
            "server_cpu_pct": rng([p["server_cpu_pct"] for _, p in items]),
            "loadgen_cpu_pct": rng([p["loadgen_cpu_pct"] for _, p in items]),
            "rps_growth_pct": rng([p["rps_growth_pct"] for _, p in items]),
            "rps": rng([p["rps"] for _, p in items]),
            "cpu_per_request_us": rng([p["cpu_per_request_us"] for _, p in items]),
            "errors_max": max([p["errors"] for _, p in items if p.get("errors") is not None], default=None),
            "cpu_condition_met": sum(1 for _, p in items if cpu_ok(p)),
            "unmet": unmet,
        }

    def cpu_ok(p):
        return p["server_cpu_pct"] is not None and p["loadgen_cpu_pct"] is not None \
            and p["server_cpu_pct"] >= SRV_MIN and p["loadgen_cpu_pct"] < LG_MAX

    paths = {k: stat(entries("m5", k), lambda p: p["saturated"] and p.get("denominator_saturated") is True) for k in M5_PATHS}
    denoms = {k: stat(entries("denom", k), lambda p: p["saturated"]) for k in DENOMS}
    by_arm = {}
    for arm in env["harness"]["arms"]:
        items = [(r, p) for r in rows if r["arm"] == arm for p in r["paths"]]
        m5i = [(r, p) for r, p in items if p["metric"] == "M5"]
        by_arm[arm] = {
            "sessions": sum(1 for r in rows if r["arm"] == arm),
            "usable": sum(1 for _, p in m5i if p["saturated"] and p.get("denominator_saturated") is True),
            "n": len(m5i),
            "server_cpu_pct": rng([p["server_cpu_pct"] for _, p in items]),
            "loadgen_cpu_pct": rng([p["loadgen_cpu_pct"] for _, p in items]),
        }
    all_items = [(r, p) for r in rows for p in r["paths"]]
    violations = [
        {"session": r["session"], "arm": r["arm"], "round": r["round"], "path": p["path"], "lifetime": p["lifetime"],
         "server_cpu_pct": p["server_cpu_pct"], "loadgen_cpu_pct": p["loadgen_cpu_pct"]}
        for r, p in all_items if not cpu_ok(p)
    ]
    lg_max = max((p["loadgen_cpu_pct"] for _, p in all_items if p["loadgen_cpu_pct"] is not None), default=None)
    srv_min = min((p["server_cpu_pct"] for _, p in all_items if p["server_cpu_pct"] is not None), default=None)
    usable = sum(v["usable"] for v in paths.values())
    total = sum(v["n"] for v in paths.values())
    doc = {
        "schema": "s3-m5-smoke-report/v1",
        "environment": env,
        "thresholds": {"server_cpu_pct_min": SRV_MIN, "loadgen_cpu_pct_lt": LG_MAX, "rps_growth_pct_lt": GROWTH_MAX},
        "sessions": {"planned": planned, "recorded": len(rows),
                     "loadavg_before": rng([r.get("loadavg_before") for r in rows]),
                     "started": min((r["started"] for r in rows), default=None),
                     "finished": max((r["finished"] for r in rows), default=None)},
        "paths": paths,
        "denominators": denoms,
        "by_arm": by_arm,
        "overall": {
            "usable": usable, "total": total,
            # 欠落は満たしたと扱わない（fail-closed）: 6 経路と分母 2 種のすべてで件数が予定セッション数に一致し、全件が条件を満たすこと
            "all_cpu_conditions_met": planned > 0 and len(rows) == planned and not violations
                and all(v["n"] == planned and v["cpu_condition_met"] == planned for v in list(paths.values()) + list(denoms.values())),
            "missing": {k: planned - v["n"] for k, v in list(paths.items()) + [("healthy." + k, v) for k, v in denoms.items()] if v["n"] != planned},
            "violations": violations,
            "server_cpu_pct_min": srv_min,
            "loadgen_cpu_pct_max": lg_max,
            "loadgen_margin_pt": None if lg_max is None else round(LG_MAX - lg_max, 2),
        },
        "sessions_detail": rows,
    }
    if notes_path:
        with open(notes_path, encoding="utf-8") as f:
            doc["notes"] = json.load(f)
    json.dump(doc, sys.stdout, ensure_ascii=False, indent=1, sort_keys=False)
    sys.stdout.write("\n")


def fn(x, fmt="%.2f"):
    """数値の整形。None（記録 0 件・欠損）は「-」。"""
    return "-" if x is None else fmt % x


def fr(x, fmt="%.2f"):
    if x is None or x.get("min") is None or x.get("max") is None:
        return "-"
    return (fmt % x["min"]) + "〜" + (fmt % x["max"]) if x["min"] != x["max"] else fmt % x["min"]


def render(path):
    with open(path, encoding="utf-8") as f:
        d = json.load(f)
    e, o, s = d["environment"], d["overall"], d["sessions"]
    out = []
    w = out.append
    w("# S3（#1107）M5 だけの GCP smoke（accept ループを worker に載せた reject-server、#1202）")
    w("")
    w("> 本ファイルは `m5-smoke.sh render` が JSON（正本 `issue1202-m5-smoke.json`）から生成する。数値は手で書き写さない。")
    w("")
    w("> **変更前の M5（再 smoke `issue1107-s3-resmoke.md`・診断 `issue1107-s3-m5-reconnect-diag.md` の base まで）とこの結果は混ぜない。**"
      " reject-server の accept ループの置き場所が変わり、全系統の M5 の絶対値と CPU/req が変わる。プール・比の算出・T_ref への流用をしない。")
    w("")
    w("## 0. 結論")
    w("")
    w("- 判定に使える（飽和かつ分母飽和）経路×セッション: **%d / %d**（前回の再 smoke は 60 / 90）。" % (o["usable"], o["total"]))
    if o.get("missing"):
        w("- 予定セッション数に届かない経路（欠落数）: %s。欠落があるため条件を満たしたとは扱わない。" % ", ".join("%s=%d" % kv for kv in o["missing"].items()))
    verdict = "満たした" if o["all_cpu_conditions_met"] else "満たさなかった"
    w("- 確認の条件（M5 の 6 経路と分母 2 種の全セッションで、サーバ CPU >= %d%% かつ負荷生成 CPU < %d%%）: **%s**（記録 %d / 予定 %d セッション、条件を外れた経路×セッション %d 件）。"
      % (d["thresholds"]["server_cpu_pct_min"], d["thresholds"]["loadgen_cpu_pct_lt"], verdict, s["recorded"], s["planned"], len(o["violations"])))
    w("- サーバ CPU の最小 %s%%、負荷生成 CPU の最大 %s%%。70%% の条件に対する余裕は **%s ポイント**（全経路・全セッション・分母を含む最大値から）。"
      % (fn(o["server_cpu_pct_min"]), fn(o["loadgen_cpu_pct_max"]), fn(o["loadgen_margin_pt"])))
    for line in d.get("notes", {}).get("conclusion", []):
        w("- " + line)
    w("")
    w("## 1. 経路ごとの飽和（接続 256、全系統・全セッション）")
    w("")
    w("| 経路 | 接続の張り方 | n | 飽和 | 判定に使える | サーバ CPU %（>= 95） | 負荷生成 CPU %（< 70） | RPS の伸び %（128→256、< 2） | エラー（最大） | CPU 2 条件を満たす | 未達の条件（件数） |")
    w("|---|---|---|---|---|---|---|---|---|---|---|")
    lt = {"payload_too_large_413": "reconnect_each", "malformed_400": "reconnect_each"}
    for k, v in d["paths"].items():
        unmet = ", ".join("%s=%d" % kv for kv in sorted(v["unmet"].items())) or "なし"
        w("| %s | %s | %d | %d | %d | %s | %s | %s | %s | %d | %s |" % (k, lt.get(k, "keep_alive"), v["n"], v["saturated"], v["usable"],
          fr(v["server_cpu_pct"]), fr(v["loadgen_cpu_pct"]), fr(v["rps_growth_pct"]), fn(v["errors_max"], "%d"), v["cpu_condition_met"], unmet))
    for k, v in d["denominators"].items():
        unmet = ", ".join("%s=%d" % kv for kv in sorted(v["unmet"].items())) or "なし"
        w("| 分母 healthy | %s | %d | %d | - | %s | %s | %s | %s | %d | %s |" % (k, v["n"], v["saturated"],
          fr(v["server_cpu_pct"]), fr(v["loadgen_cpu_pct"]), fr(v["rps_growth_pct"]), fn(v["errors_max"], "%d"), v["cpu_condition_met"], unmet))
    w("")
    w("## 2. 系統ごと")
    w("")
    w("| 系統 | セッション | 判定に使える（M5 の経路×セッション） | サーバ CPU %（全経路・分母含む） | 負荷生成 CPU %（全経路・分母含む） |")
    w("|---|---|---|---|---|")
    for arm, v in d["by_arm"].items():
        w("| %s | %d | %d / %d | %s | %s |" % (arm, v["sessions"], v["usable"], v["n"], fr(v["server_cpu_pct"]), fr(v["loadgen_cpu_pct"])))
    w("")
    w("RPS・CPU/req（参考、接続 256）:")
    w("")
    w("| 経路 | RPS | CPU/req (us) |")
    w("|---|---|---|")
    for k, v in list(d["paths"].items()) + [("分母 healthy " + k, v) for k, v in d["denominators"].items()]:
        w("| %s | %s | %s |" % (k, fr(v["rps"], "%.0f"), fr(v["cpu_per_request_us"])))
    w("")
    if o["violations"]:
        w("### 条件を外れた経路×セッション")
        w("")
        w("| セッション | 系統 | ラウンド | 経路 | 接続の張り方 | サーバ CPU % | 負荷生成 CPU % |")
        w("|---|---|---|---|---|---|---|")
        for x in o["violations"]:
            w("| %d | %s | %d | %s | %s | %s | %s |" % (x["session"], x["arm"], x["round"], x["path"], x["lifetime"], fn(x["server_cpu_pct"]), fn(x["loadgen_cpu_pct"])))
        w("")
    h = e["harness"]
    w("## 3. 手順と環境")
    w("")
    w("- 道具: `benches/spikes/zero-tax/s3/m5-smoke.sh run`。本番の M5 セッション（`s3-measure.sh`）と同じ子の条件で `bench-reject.sh` を呼ぶ"
      "（RUNS=%d・接続 %s・計測 %d 秒・ウォームアップ %d 秒・経路 %s。閾値は %s）。"
      % (h["child_env"]["RUNS"], h["child_env"]["CONNECTIONS_SWEEP"], h["child_env"]["DURATION_S"], h["child_env"]["WARMUP_S"],
         h["child_env"]["PATHS"].replace(" ", "・"), h["child_env"]["SAT"]))
    w("- 系統: %s（%d ラウンド、シード %s の無作為順。s3-measure.sh と同じ予定表の M5 部分）。毎セッションでサーバを起動し直し、直前に静穏確認を通した（直前の loadavg %s）。"
      % (", ".join(h["arms"]), h["rounds"], h["seed"], fr(s["loadavg_before"])))
    w("- 全セッションでサーバの起動時の出力が `accept loop thread: tokio-rt-worker`（accept ループが worker 上）であることを確かめた（無ければ道具が止まる）。")
    w("- ハーネスの commit: `%s`（dirty: %s）。腕の `benches/reject` の出どころ（tree）: %s。BASE: `%s`。"
      % (h["commit"], str(h["dirty"]).lower(), ", ".join("`%s`" % x["tree"] for x in e["binaries"]["reject_src"]), e["binaries"]["base"]))
    w("- reject-server の sha256（先頭 12 桁）: %s。reject-load: `%s`。"
      % (", ".join("%s `%s`" % (a, v[:12]) for a, v in e["binaries"]["reject_server_sha256"].items()), e["binaries"]["reject_load_sha256"][:12]))
    env = e["environment"]
    w("- 環境: %s・%s、%s、vCPU %s、kernel %s、%s。CPU の割り当て: サーバ %s / 負荷生成 %s（トポロジ検査済み、`lscpu` の短縮ハッシュ %s）。"
      % (env.get("machine_type") or "不明", env.get("zone") or "不明", env.get("cpu_model") or "不明", env.get("ncpu") or "不明",
         env.get("kernel") or "不明", env.get("rustc") or "不明", e["cpus"]["server"], e["cpus"]["loadgen"], e["cpus"]["topology_sha256_16"]))
    w("- 計測の時刻（UTC）: %s 〜 %s。" % (s["started"] or "-", s["finished"] or "-"))
    w("")
    for title, lines in d.get("notes", {}).get("sections", []):
        w("## " + title)
        w("")
        for line in lines:
            w(line if line.startswith(("|", "```")) else "- " + line)
        w("")
    sys.stdout.write("\n".join(out).rstrip("\n") + "\n")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("summarize")
    a.add_argument("--out-dir", required=True)
    a.add_argument("--notes")
    b = sub.add_parser("render")
    b.add_argument("--input", required=True)
    args = ap.parse_args()
    if args.cmd == "summarize":
        summarize(args.out_dir, args.notes)
    else:
        render(args.input)


if __name__ == "__main__":
    main()

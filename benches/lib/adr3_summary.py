#!/usr/bin/env python3
"""ADR-3 の追加計測（イシュー #1238、`benches/adr3-extra.sh`）のログから、スライスごとの結果 JSON と Markdown の表を作る。標準ライブラリのみ。

入力は `run.sh measure` が回収した client.out（`BL-POINT` / `BL-REF` / `SK-RESULT` / `BAFF` / `SLICE-BEGIN|END` 行）と server.log
（`BL-CPU` 行。偏りの窓ごとのコア別 CPU の算出に使う）。環境マニフェストは `--manifest` で渡した JSON を、ホスト名・IP・ホームのパス・
実行 ID を伏せてから結果へ埋め込む。数値は集計だけを行い、判定（腕の推奨）は書かない。

使い方: python3 -I benches/lib/adr3_summary.py --run G1=client.out:server.log [--run G2=...] [--manifest NAME=file.json]... --out result.json [--md out.md]
"""
import argparse
import json
import re
import statistics
import sys
from pathlib import Path

MARK = re.compile(r"^BL-([A-Z]+) (.*)$")


def med(v):
    v = [x for x in v if x is not None]
    return statistics.median(v) if v else None


def parse_client(path):
    """client.out をスライスごとに分ける。{slice: {"points": [...], "refs": [...], "sk": [...], "baff": [...], "t0": ms, "t1": ms}}。"""
    out, cur = {}, None
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.rstrip()
        m = re.match(r"^SLICE-(BEGIN|END) (\S+) (\d+)$", line)
        if m:
            name = m.group(2)
            if m.group(1) == "BEGIN":
                cur = out.setdefault(name, {"points": [], "refs": [], "sk": [], "baff": [], "t0": int(m.group(3)), "t1": None})
            elif cur is not None:
                cur["t1"] = int(m.group(3))
                cur = None
            continue
        if cur is None:
            continue
        m = re.match(r"^SK-RESULT (\{.*\})$", line)
        if m:
            try:
                cur["sk"].append(json.loads(m.group(1)))
            except ValueError:
                pass
            continue
        m = re.match(r"^BAFF (\S+) (.*)$", line)
        if m:
            cur["baff"].append({"impl": m.group(1), "reply": m.group(2)})
            continue
        m = MARK.match(line)
        if not m:
            continue
        kind, body = m.groups()
        if kind in ("POINT", "REF"):
            try:
                cur["points" if kind == "POINT" else "refs"].append(json.loads(body))
            except ValueError:
                pass
    return out


def parse_cpu(path):
    rows = []
    if not path or not Path(path).is_file():
        return rows
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = MARK.match(line.rstrip())
        if m and m.group(1) == "CPU":
            p = m.group(2).split()
            if len(p) == 10 and re.fullmatch(r"cpu[0-9]*", p[1]):
                rows.append((int(p[0]), p[1]) + tuple(int(x) for x in p[2:10]))
    return rows


def parse_cgstat(path):
    """server.log の `CGSTAT <スライス> <実装> quota_pct=.. nr_periods=.. nr_throttled=.. throttled_usec=..` 行。{slice: {impl: {...}}}。"""
    out = {}
    if not path or not Path(path).is_file():
        return out
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = re.match(r"^CGSTAT (\S+) (\S+) (.*)$", line.rstrip())
        if not m:
            continue
        kv = dict(re.findall(r"(\w+)=(\d+)", m.group(3)))
        out.setdefault(m.group(1), {})[m.group(2)] = {k: int(v) for k, v in kv.items()} if kv else {"unavailable": True}
    return out


def core_busy(rows, t0, t1):
    """窓 [t0+1s, t1-1s] の CPU（cpuN）ごとの busy%。窓にサンプルが 2 点未満なら空。"""
    lo, hi = t0 + 1000, t1 - 1000
    by = {}
    for r in rows:
        if lo <= r[0] <= hi and r[1] != "cpu":
            by.setdefault(r[1], []).append(r)
    out = {}
    for k, v in by.items():
        if len(v) < 2:
            continue
        d = [v[-1][2 + i] - v[0][2 + i] for i in range(8)]
        tot = sum(d)
        if tot > 0:
            out[k] = round(100.0 * (d[0] + d[1] + d[2] + d[5] + d[6]) / tot, 1)
    return out


def r1(x):
    return None if x is None else round(x, 1)


def closed_table(points):
    """閉ループの点を (impl, cell, conns) ごとに集約する。ラウンド別の中央値も残す（A/A の差の分布に使う）。"""
    g = {}
    for p in points:
        if p.get("model") != "closed":
            continue
        g.setdefault((p["impl"], "%s-%s" % (p["size"], p["life"]), p["conns"]), []).append(p)
    rows = []
    for (impl, cell, conns), ps in sorted(g.items()):
        byr = {}
        for p in ps:
            byr.setdefault(p.get("round", 0), []).append(p)
        rows.append({
            "impl": impl, "cell": cell, "conns": conns, "n": len(ps),
            "rps": r1(med([p["rps"] for p in ps])), "rps_min": r1(min(p["rps"] for p in ps)), "rps_max": r1(max(p["rps"] for p in ps)),
            "p50_us": r1(med([p["lat"]["p50_us"] for p in ps])), "p99_us": r1(med([p["lat"]["p99_us"] for p in ps])),
            "p999_us": r1(med([p["lat"]["p999_us"] for p in ps])),
            "errors": sum((p.get("non_2xx") or 0) + (p.get("conn_errors") or 0) for p in ps),
            "lg_cpu_pct_max": r1(max((p.get("lg_cpu_pct") or 0) for p in ps)),
            "lg_core_pct_max": r1(max((p.get("lg_max_core_pct") or 0) for p in ps)),
            "by_round": {str(r): {"rps": r1(med([p["rps"] for p in q])), "p99_us": r1(med([p["lat"]["p99_us"] for p in q]))} for r, q in sorted(byr.items())},
        })
    return rows


def open_table(points, refs):
    """開ループ（到着率は各実装の閉ループ基準の 50/70/90%）。到着率 / 基準 RPS から割合を復元する。"""
    ref = {}
    for r in refs:
        ref[(r["impl"], "%s-%s" % (r["size"], r["life"]))] = r["rps"]
    g = {}
    for p in points:
        if p.get("model") != "open":
            continue
        cell = "%s-%s" % (p["size"], p["life"])
        base = ref.get((p["impl"], cell))
        frac = round((p["rate"] or 0) / base, 1) if base else None
        g.setdefault((p["impl"], cell, frac), []).append(p)
    rows = []
    for (impl, cell, frac), ps in sorted(g.items(), key=lambda kv: (kv[0][0], kv[0][1], kv[0][2] or 0)):
        rows.append({"impl": impl, "cell": cell, "fraction": frac, "n": len(ps), "rate": r1(med([p["rate"] for p in ps])),
                     "rps": r1(med([p["rps"] for p in ps])), "p50_us": r1(med([p["lat"]["p50_us"] for p in ps])),
                     "p99_us": r1(med([p["lat"]["p99_us"] for p in ps])), "p999_us": r1(med([p["lat"]["p999_us"] for p in ps])),
                     "p99_by_run": [r1(p["lat"]["p99_us"]) for p in ps]})
    return rows


AA_PAIRS = (("tokio", "tokio-aa"), ("arm-a", "arm-a-aa"), ("arm-b", "arm-b-aa"), ("tokio-w3", "tokio-w3-aa"))


def aa_stats(rows):
    """同一 VM 組内の A/A: 同じ構成の 2 インスタンスの比（A2/A - 1）を、セル・接続数・ラウンドごとに出し、その絶対値の最大・中央値を求める。"""
    by = {(r["impl"], r["cell"], r["conns"]): r for r in rows}
    out = []
    for a, b in AA_PAIRS:
        for (impl, cell, conns), ra in sorted(by.items()):
            if impl != a or (b, cell, conns) not in by:
                continue
            rb = by[(b, cell, conns)]
            per_round = []
            for rk, va in ra["by_round"].items():
                vb = rb["by_round"].get(rk)
                if vb and va["rps"] and va["p99_us"]:
                    per_round.append({"round": rk, "rps_pct": r1(100.0 * (vb["rps"] / va["rps"] - 1)), "p99_pct": r1(100.0 * (vb["p99_us"] / va["p99_us"] - 1))})
            out.append({"pair": "%s/%s" % (b, a), "cell": cell, "conns": conns,
                        "rps_pct": r1(100.0 * (rb["rps"] / ra["rps"] - 1)) if ra["rps"] else None,
                        "p99_pct": r1(100.0 * (rb["p99_us"] / ra["p99_us"] - 1)) if ra["p99_us"] else None, "per_round": per_round})
    return out


def open_aa_stats(rows):
    """開ループの A/A: 同じ構成の 2 インスタンスの p99 の比（A2/A - 1、%）を負荷率ごとに出す。到着率は各インスタンスの閉ループ基準の割合で、
    2 本の到着率は僅かに違う（`rate_pct` に差を残す）。"""
    by = {(r["impl"], r["cell"], r["fraction"]): r for r in rows}
    out = []
    for a, b in AA_PAIRS:
        for (impl, cell, frac), ra in sorted(by.items(), key=lambda kv: (kv[0][0], kv[0][1], kv[0][2] or 0)):
            if impl != a or (b, cell, frac) not in by:
                continue
            rb = by[(b, cell, frac)]
            if not ra["p99_us"] or not ra["rate"]:
                continue
            out.append({"pair": "%s/%s" % (b, a), "cell": cell, "fraction": frac,
                        "p99_pct": r1(100.0 * (rb["p99_us"] / ra["p99_us"] - 1)), "rate_pct": r1(100.0 * (rb["rate"] / ra["rate"] - 1)),
                        "p99_by_run": [ra["p99_by_run"], rb["p99_by_run"]]})
    return out


def sk_table(sk, cpu_rows):
    g = {}
    for e in sk:
        r = e.get("result") or {}
        row = {"impl": e.get("impl"), "rep": e.get("rep"), "label": e.get("label"), "rps": r.get("rps"), "done_rps": r.get("done_rps"), "p50_us": r.get("p50_us"), "p99_us": r.get("p99_us"),
               "p999_us": r.get("p999_us"), "max_us": r.get("max_us"), "errors": r.get("errors"), "conns_used": r.get("conns_used"),
               "conns_opened": r.get("conns_opened"), "reconnects": r.get("reconnects"), "placement": r.get("placement"),
               "core_busy_pct": core_busy(cpu_rows, e["t0_ms"], e["t1_ms"]) if cpu_rows else {}}
        if r.get("error"):
            row["error"] = r["error"]
        g.setdefault((e.get("impl"), e.get("label")), []).append(row)
    out = []
    for (impl, label), rows in sorted(g.items(), key=lambda kv: (str(kv[0][0]), str(kv[0][1]))):
        done = [x["done_rps"] for x in rows if x["done_rps"] is not None]
        out.append({"impl": impl, "label": label, "reps": rows,
                    "rps": r1(med([x["rps"] for x in rows])), "done_rps": r1(med(done)) if done else None, "p99_us": r1(med([x["p99_us"] for x in rows])),
                    "p999_us": r1(med([x["p999_us"] for x in rows]))})
    return out


def redact(obj):
    """環境マニフェストから、ホスト名・IP・ホームのパス・ユーザー名・VM 名・実行 ID・プロジェクトを伏せる。"""
    if isinstance(obj, dict):
        drop = re.compile(r"host_?name|user|project|account|email|instance|vm_?name|run_?id|zone_?url|self_?link|ssh|fingerprint|machine_?id|boot_?id|serial", re.I)
        return {k: ("<redacted>" if drop.search(k) else redact(v)) for k, v in obj.items()}
    if isinstance(obj, list):
        return [redact(v) for v in obj]
    if isinstance(obj, str):
        s = re.sub(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "<ip>", obj)
        s = re.sub(r"/(?:home|Users)/[^/\s\"']+", "/<home>", s)
        s = re.sub(r"fandhe-bench-[A-Za-z0-9-]+", "<vm>", s)
        return s
    return obj


def fmt(v, nd=0):
    if v is None:
        return "-"
    return ("%." + str(nd) + "f") % v


def render(doc):
    L = []
    for sname, s in doc["slices"].items():
        L.append("### %s" % sname)
        if s["closed"]:
            L.append("")
            L.append("| 実装 | セル | 接続数 | RPS | RPS 範囲 | p50 µs | p99 µs | p99.9 µs | エラー | 負荷生成機 CPU% |")
            L.append("|---|---|---|---|---|---|---|---|---|---|")
            for r in s["closed"]:
                L.append("| %s | %s | %d | %s | %s〜%s | %s | %s | %s | %d | %s |" % (r["impl"], r["cell"], r["conns"], fmt(r["rps"]), fmt(r["rps_min"]), fmt(r["rps_max"]),
                                                                             fmt(r["p50_us"]), fmt(r["p99_us"]), fmt(r["p999_us"]), r["errors"], fmt(r["lg_cpu_pct_max"])))
        if s["open"]:
            L.append("")
            L.append("| 実装 | セル | 到着率/基準 | 到着率 | RPS | p50 µs | p99 µs | p99.9 µs | p99 の各回 |")
            L.append("|---|---|---|---|---|---|---|---|---|")
            for r in s["open"]:
                L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (r["impl"], r["cell"], r["fraction"], fmt(r["rate"]), fmt(r["rps"]), fmt(r["p50_us"]), fmt(r["p99_us"]), fmt(r["p999_us"]),
                                                                       " / ".join(fmt(x) for x in r["p99_by_run"])))
        if s["aa"]:
            L.append("")
            L.append("同一 VM 組内の A/A（2 本目 / 1 本目 - 1、%）")
            L.append("")
            L.append("| 組 | セル | 接続数 | RPS | p99 | ラウンド別 RPS / p99 |")
            L.append("|---|---|---|---|---|---|")
            for r in s["aa"]:
                L.append("| %s | %s | %d | %s | %s | %s |" % (r["pair"], r["cell"], r["conns"], fmt(r["rps_pct"], 1), fmt(r["p99_pct"], 1),
                                                         " ; ".join("r%s %s / %s" % (x["round"], fmt(x["rps_pct"], 1), fmt(x["p99_pct"], 1)) for x in r["per_round"])))
        if s.get("open_aa"):
            L.append("")
            L.append("開ループの A/A（p99 の 2 本目 / 1 本目 - 1、%）")
            L.append("")
            L.append("| 組 | セル | 到着率/基準 | p99 | 到着率の差 | p99 の各回（1 本目 ; 2 本目） |")
            L.append("|---|---|---|---|---|---|")
            for r in s["open_aa"]:
                L.append("| %s | %s | %s | %s | %s | %s ; %s |" % (r["pair"], r["cell"], r["fraction"], fmt(r["p99_pct"], 1), fmt(r["rate_pct"], 1),
                                                          "/".join(fmt(x) for x in r["p99_by_run"][0]), "/".join(fmt(x) for x in r["p99_by_run"][1])))
        if s.get("cgstat"):
            L.append("")
            L.append("cgroup の `cpu.stat`（スライス全体の累計）")
            L.append("")
            L.append("| 実装 | quota（1 コア = 100） | nr_periods | nr_throttled | throttled 秒 |")
            L.append("|---|---|---|---|---|")
            for impl, c in s["cgstat"].items():
                if c.get("unavailable"):
                    L.append("| %s | - | - | - | 取得できず |" % impl)
                else:
                    L.append("| %s | %s | %s | %s | %.1f |" % (impl, c.get("quota_pct"), c.get("nr_periods"), c.get("nr_throttled"), c.get("throttled_usec", 0) / 1e6))
        if s["sk"]:
            L.append("")
            L.append("| 実装 | 条件 | RPS（予定到着数、中央値） | done_rps（窓内の完了数、中央値） | エラー（各回） | p99 µs | p99.9 µs | 各回のコア別 busy% | 行き先 | 張り直し |")
            L.append("|---|---|---|---|---|---|---|---|---|---|")
            for r in s["sk"]:
                cores = " ; ".join(",".join("%s=%s" % (k.replace("cpu", ""), v) for k, v in sorted(x["core_busy_pct"].items())) or "-" for x in r["reps"])
                place = " ; ".join(json.dumps(x["placement"], separators=(",", ":")).replace("per-core-", "") if x["placement"] else "-" for x in r["reps"])
                L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (r["impl"], r["label"], fmt(r["rps"]), fmt(r["done_rps"]), "/".join(str(x["errors"]) if x.get("errors") is not None else "-" for x in r["reps"]),
                                                                  fmt(r["p99_us"]), fmt(r["p999_us"]), cores, place,
                                                                  "/".join(str(x["reconnects"]) for x in r["reps"])))
        if s["baff"]:
            L.append("")
            for b in s["baff"]:
                L.append("- `/baff` %s: `%s`" % (b["impl"], b["reply"]))
        L.append("")
    return "\n".join(L)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--run", action="append", required=True, help="NAME=client.out:server.log")
    ap.add_argument("--manifest", action="append", default=[], help="NAME=file.json（環境マニフェスト。伏せてから埋め込む）")
    ap.add_argument("--out", required=True)
    ap.add_argument("--md", default="")
    a = ap.parse_args()
    doc = {"schema": "adr3-extra/v1", "slices": {}, "manifests": {}}
    for spec in a.run:
        name, _, rest = spec.partition("=")
        cpath, _, spath = rest.partition(":")
        cpu_rows = parse_cpu(spath)
        cg = parse_cgstat(spath)
        for sname, s in parse_client(cpath).items():
            closed = closed_table(s["points"])
            opened = open_table(s["points"], s["refs"])
            doc["slices"][sname] = {"run": name, "t0_ms": s["t0"], "t1_ms": s["t1"], "closed": closed, "open": opened,
                                    "aa": aa_stats(closed), "open_aa": open_aa_stats(opened), "sk": sk_table(s["sk"], cpu_rows), "baff": s["baff"],
                                    "cgstat": cg.get(sname, {}), "complete": s["t1"] is not None}
    for spec in a.manifest:
        name, _, path = spec.partition("=")
        try:
            doc["manifests"][name] = redact(json.loads(Path(path).read_text(encoding="utf-8")))
        except (OSError, ValueError) as e:
            doc["manifests"][name] = {"unavailable": str(e)}
    Path(a.out).write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    if a.md:
        Path(a.md).write_text(render(doc) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())

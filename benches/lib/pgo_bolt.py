#!/usr/bin/env python3
"""PGO / BOLT の効果の集計と、ビルドの来歴・再現性の記録（イシュー #1139）。入口は benches/pgo-bolt.sh。

- build-info: サーバ VM のビルド結果（バイナリの sha256・サイズ・再現性の比較・段階の成否）を build.json にまとめる
- analyze:    `baseline-2host.sh drive --rounds N` の client.out と serve の server.log から、変種ごとの
              ラウンド内ペア比（変種 / base）の中央値・信頼区間・A/A の揺れを求める
- render:     analyze の JSON から Markdown を標準出力へ出す（数値は JSON から生成し手で写さない）

判定の考え方（#1090 の規則を、ペア比の中央値に置き換えて流用）:
- 比 = 同じラウンド・同じセルで測った 変種 / base の値。CPU/req は小さいほど良い（比 < 1 が改善）
- A/A（同一バイナリの `fandhe-aa`）の比の中央値の 90% ブートストラップ区間の半幅を MDE とする
- 実効閾値 T_eff = max(T_REF, ceil_0.5%(3 x max(MDE_AA, |d_AA|)))。T_REF は #1090 の 2 ワーカ・CPU 1,2 固定の 2.5%
- 「改善（確定）」は 比の中央値 <= 1 - T_eff かつ区間の上端 < 1。区間が 1 を含めば「判定不能」。T_eff 未満でも
  区間が 1 を除く場合は「傾向（T 未満）」とし、効果の確定とは扱わない
"""
import argparse
import hashlib
import json
import math
import os
import random
import re
import statistics
import sys
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import baseline_2host as bl  # noqa: E402

Fail = bl.Fail
T_REF = 2.5
MIN_ROUNDS = 5  # 判定に必要な有効ラウンド数の下限
BOOT_N = 5000
BOOT_SEED = 1139
VARIANTS = ("fandhe-aa", "fandhe-pgo", "fandhe-bolt", "fandhe-pgobolt")
LABEL = {"fandhe": "base", "fandhe-aa": "A/A（同一バイナリ）", "fandhe-pgo": "PGO", "fandhe-bolt": "BOLT", "fandhe-pgobolt": "PGO+BOLT"}
CELL_LABEL = {("small", "ka"): "plaintext_small / keep_alive", ("large", "ka"): "json_headers_kb / keep_alive",
              ("small", "rc"): "plaintext_small / reconnect_each", ("large", "rc"): "json_headers_kb / reconnect_each"}


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# --- build-info -----------------------------------------------------------------------------


def read_tsv(path):
    p = Path(path)
    if not p.exists():
        return []
    return [line.split("\t") for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]


def diff_bytes(pa, pb):
    """同じ長さの 2 ファイルの異なるバイト数。長さが違う・読めないときは None（差異の大きさを記録する補助）。"""
    try:
        if pa is None or pb is None or os.path.getsize(pa) != os.path.getsize(pb):
            return None
        n = 0
        with open(pa, "rb") as fa, open(pb, "rb") as fb:
            while True:
                x, y = fa.read(1 << 20), fb.read(1 << 20)
                if not x:
                    return n
                n += sum(1 for i, j in zip(x, y) if i != j)
    except OSError:
        return None


def cmd_build_info(a):
    work = Path(a.work)
    files = {}
    files_path = {}
    for row in read_tsv(work / "files.tsv"):
        label, path = row[0], row[1]
        files_path[label] = path
        if not os.path.isfile(path):
            files[label] = {"path_present": False}
            continue
        files[label] = {"path_present": True, "bytes": os.path.getsize(path), "sha256": sha256_of(path)}
    text = {}
    for row in read_tsv(work / "text-size.tsv"):
        text[row[0]] = int(row[1])
    pairs = []
    for row in read_tsv(work / "pairs.tsv"):
        label, x, y, expect = row[0], row[1], row[2], row[3]
        fx, fy = files.get(x, {}), files.get(y, {})
        same = bool(fx.get("sha256")) and fx.get("sha256") == fy.get("sha256")
        diff = diff_bytes(files_path.get(x), files_path.get(y)) if not same else 0
        pairs.append({"label": label, "a": x, "b": y, "expect": expect, "identical": same, "diff_bytes": diff,
                      "ok": (same if expect == "same" else (not same) if expect == "differ" else None)})
    stages = [{"name": r[0], "rc": int(r[1])} for r in read_tsv(work / "stages.tsv")]
    facts = {r[0]: r[1] for r in read_tsv(work / "facts.tsv") if len(r) > 1}
    out = {"schema": "pgo-bolt-build/v1", "files": files, "text_bytes": text, "pairs": pairs, "stages": stages, "facts": facts,
           "binaries": [r[0] for r in read_tsv(work / "bins.tsv")]}
    Path(a.out).write_text(json.dumps(out, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return 0


# --- analyze --------------------------------------------------------------------------------


def boot_ci(vals, rng, n=BOOT_N):
    """中央値の 90% パーセンタイルブートストラップ区間。"""
    if len(vals) < 2:
        return None
    meds = sorted(statistics.median([rng.choice(vals) for _ in vals]) for _ in range(n))
    return meds[int(0.05 * n)], meds[int(0.95 * n) - 1]


def ceil_half(x):
    return math.ceil(x * 2 - 1e-9) / 2


def collect(session_dirs, cpus):
    """各セッションの client.out / server.log から (impl,size,life,round) ごとの集計を作る。"""
    pinned = ["cpu%d" % c for c in bl.parse_cpus(cpus)]
    cells = {}
    parity = {}
    conns_seen = set()
    for d in session_dirs:
        cl = bl.parse_log(os.path.join(d, "client.out"))
        sv = bl.parse_log(os.path.join(d, "server.log"))
        for m in sv["META"]:
            if isinstance(m, dict) and m.get("kind") == "server":
                parity.update(m.get("parity") or {})
        groups = {}
        for p in cl["POINT"]:
            if p.get("model") != "closed":
                continue
            bl.clean(p)
            conns_seen.add(p["conns"])
            groups.setdefault((p["impl"], p["size"], p["life"], int(p.get("round", 0))), []).append(p)
        for key, runs in groups.items():
            agg = bl.aggregate(runs, sv["CPU"], sv["PROC"], pinned, key[0])
            if key in cells:
                raise Fail("同じ (impl,cell,round) が複数のセッションにある: %s" % (key,))
            agg["n_runs"] = len(runs)
            cells[key] = agg
    # 集計キーに接続数を持たないため、複数の接続数（drive の既定の掃引）が混ざる入力は受け付けない。
    # `--conns` に評価点 1 つだけを指定して測る（イシュー #1139）。
    if len(conns_seen) > 1:
        raise Fail("接続数が複数ある（%s）。drive は --conns に 1 つだけ指定して測る" % sorted(conns_seen))
    return cells, parity


def valid_point(agg):
    """飽和 4 条件のうちこの集計で見られるもの（サーバ最小コア busy >= 95%、生成機 < 70%、エラー 0）。"""
    reasons = []
    if agg["server_cpu"] is None or agg["server_cpu"] < bl.THR["server_cpu"]:
        reasons.append("server_cpu")
    if agg["loadgen_cpu"] is not None and agg["loadgen_cpu"] >= bl.THR["loadgen_cpu"]:
        reasons.append("loadgen_cpu")
    if agg["non_2xx"] or agg["conn_errors"]:
        reasons.append("errors")
    if agg["cpu_us"] is None or agg["proc_split"] is None:
        reasons.append("cpu_unavailable")
    return reasons


def metric_of(agg, name):
    if name == "cpu_us":
        return agg["cpu_us"]
    if name == "pinned_cpu_us":
        return agg["pinned_cpu_us"]
    if name == "user_us":
        return agg["proc_split"]["user_us_per_req"] if agg["proc_split"] else None
    if name == "sys_us":
        return agg["proc_split"]["sys_us_per_req"] if agg["proc_split"] else None
    if name == "rps":
        return agg["rps"]
    if name == "rss_kb":
        return agg["rss_kb"]
    raise Fail(name)


METRICS = ("cpu_us", "pinned_cpu_us", "user_us", "sys_us", "rps", "rss_kb")


def ratios(cells, base, variant, size, life, metric):
    rounds = sorted({k[3] for k in cells if k[0] == base and k[1] == size and k[2] == life})
    out, excluded = [], []
    for r in rounds:
        b, v = cells.get((base, size, life, r)), cells.get((variant, size, life, r))
        if b is None or v is None:
            excluded.append({"round": r, "reason": "missing"})
            continue
        why = valid_point(b) + valid_point(v)
        if why:
            excluded.append({"round": r, "reason": ",".join(sorted(set(why)))})
            continue
        mb, mv = metric_of(b, metric), metric_of(v, metric)
        if not mb or mv is None:
            excluded.append({"round": r, "reason": "metric_unavailable"})
            continue
        out.append({"round": r, "ratio": mv / mb})
    return out, excluded


def summarize(rs, rng):
    vals = [x["ratio"] for x in rs]
    if not vals:
        return None
    ci = boot_ci(vals, rng)
    return {"n": len(vals), "median": statistics.median(vals), "min": min(vals), "max": max(vals),
            "ci90": list(ci) if ci else None, "per_round": [round(x["ratio"], 5) for x in rs]}


def verdict(s, t_eff, lower_is_better=True):
    if s is None or s["ci90"] is None or s.get("n", 99) < MIN_ROUNDS:
        return "判定不能（有効ラウンド数 %d 未満）" % MIN_ROUNDS
    med, (lo, hi) = s["median"], s["ci90"]
    if not lower_is_better:
        med, lo, hi = 1 / med, 1 / hi, 1 / lo
    gain = (1 - med) * 100
    if hi < 1 and gain >= t_eff:
        return "改善（確定）"
    if hi < 1:
        return "改善の傾向（T 未満。確定とは扱わない）"
    if lo > 1 and -gain >= t_eff:
        return "悪化（確定）"
    if lo > 1:
        return "悪化の傾向（T 未満）"
    return "判定不能（区間が 1 を含む）"


def cmd_analyze(a):
    if a.t_ref <= 0:
        raise Fail("--t-ref は正")
    cells, parity = collect(a.session, a.server_cpus)
    if not cells:
        raise Fail("closed の POINT が無い")
    rng = random.Random(BOOT_SEED)
    present = sorted({k[0] for k in cells})
    if "fandhe" not in present:
        raise Fail("base（fandhe）が無い")
    cellset = sorted({(k[1], k[2]) for k in cells})
    result = {"schema": "pgo-bolt-analysis/v1", "t_ref_pct": a.t_ref, "bootstrap": {"n": BOOT_N, "seed": BOOT_SEED, "ci": 0.90},
              "server_cpus": a.server_cpus, "cells": [], "variants": [v for v in VARIANTS if v in present]}
    for size, life in cellset:
        crow = {"size": size, "life": life, "label": CELL_LABEL.get((size, life), "%s-%s" % (size, life)), "levels": {}, "variants": {}}
        base_rounds = sorted({k[3] for k in cells if k[0] == "fandhe" and k[1] == size and k[2] == life})
        crow["rounds"] = base_rounds
        absv = {}
        for impl in present:
            aggs = [cells[(impl, size, life, r)] for r in base_rounds if (impl, size, life, r) in cells]
            ok = [x for x in aggs if not valid_point(x)]
            absv[impl] = {"n_rounds": len(aggs), "n_valid": len(ok)}
            for m in METRICS:
                vals = [metric_of(x, m) for x in ok if metric_of(x, m) is not None]
                absv[impl][m + "_median"] = statistics.median(vals) if vals else None
        crow["levels"] = absv
        # A/A から MDE と実効閾値を求める。
        aa = {}
        for m in METRICS:
            rs, ex = ratios(cells, "fandhe", "fandhe-aa", size, life, m)
            aa[m] = summarize(rs, rng)
        mde = None
        d_aa = None
        t_eff = None
        s = aa.get("cpu_us")
        # A/A の有効ラウンドが下限未満なら、ノイズの較正ができていないため実効閾値を求めず、確定判定をしない。
        calibrated = bool(s and s["ci90"] and s["n"] >= MIN_ROUNDS)
        if calibrated:
            mde = (s["ci90"][1] - s["ci90"][0]) / 2 * 100
            d_aa = abs(s["median"] - 1) * 100
            t_eff = max(a.t_ref, ceil_half(3 * max(mde, d_aa)))
        crow["aa"] = {"cpu_us": s, "mde_pct": mde, "d_aa_pct": d_aa, "t_eff_pct": t_eff, "calibrated": calibrated}
        crow["aa_all"] = aa
        for v in ("fandhe-pgo", "fandhe-bolt", "fandhe-pgobolt"):
            if v not in present:
                continue
            row = {}
            excl = {}
            for m in METRICS:
                rs, ex = ratios(cells, "fandhe", v, size, life, m)
                row[m] = summarize(rs, rng)
                if m == "cpu_us":
                    excl = ex
            row["excluded_rounds"] = excl
            uncal = "判定不能（A/A の有効ラウンドが %d 未満で、ノイズを較正できない）" % MIN_ROUNDS
            row["verdict_cpu_per_req"] = verdict(row["cpu_us"], t_eff) if calibrated else uncal
            row["verdict_vs_t_ref"] = verdict(row["cpu_us"], a.t_ref)
            row["verdict_rps"] = verdict(row["rps"], t_eff, lower_is_better=False) if calibrated else uncal
            crow["variants"][v] = row
        result["cells"].append(crow)
    # 応答パリティ（変種が base と同じ応答を返すか）。
    base_p = parity.get("fandhe")
    result["parity"] = {k: (v == base_p) for k, v in parity.items()} if base_p else None
    if a.build_json:
        result["build"] = json.loads(Path(a.build_json).read_text(encoding="utf-8"))
    Path(a.out).write_text(json.dumps(result, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return 0


# --- render ---------------------------------------------------------------------------------


def pct(r):
    return "%+.2f%%" % ((r - 1) * 100)


def f(v, nd=2):
    return "-" if v is None else ("%.*f" % (nd, v))


def cmd_render(a):
    d = json.loads(Path(a.input).read_text(encoding="utf-8"))
    o = []
    w = o.append
    w("## 結果（ラウンド内ペア比。数値は JSON から生成）\n")
    w("比 = 同じラウンド・同じセルで測った 変種 / base。CPU/req・user/req は **小さいほど良い**（比 < 1 が改善）、RPS は大きいほど良い。")
    w("区間は中央値の 90%% ブートストラップ（%d 回、seed %d）。T_ref = %.1f%%（#1090 の 2 ワーカ・CPU 1,2 固定）。\n" % (d["bootstrap"]["n"], d["bootstrap"]["seed"], d["t_ref_pct"]))
    for c in d["cells"]:
        aa = c["aa"]
        w("### %s\n" % c["label"])
        w("ラウンド数 %d。A/A（同一バイナリ）: CPU/req 比の中央値 %s、MDE（区間の半幅）%s%%、|d_AA| %s%%、**実効閾値 T_eff = %s%%**%s。\n" % (
            len(c["rounds"]), pct(aa["cpu_us"]["median"]) if aa["cpu_us"] else "-", f(aa["mde_pct"]), f(aa["d_aa_pct"]), f(aa["t_eff_pct"], 1),
            "" if aa.get("calibrated", True) else "（A/A の有効ラウンドが不足のため較正できず、確定判定しない）"))
        w("| 変種 | 指標 | n | 比の中央値 | 90% 区間 | 範囲（ラウンド別 min〜max） | 判定（T_eff） |")
        w("|---|---|---|---|---|---|---|")
        names = [("cpu_us", "CPU/req（マシン全体）"), ("pinned_cpu_us", "CPU/req（固定 CPU のみ）"), ("user_us", "user CPU/req（プロセス）"),
                 ("sys_us", "sys CPU/req（プロセス）"), ("rps", "RPS"), ("rss_kb", "負荷時 RSS（最大）")]
        for v, row in [("fandhe-aa", {m: c["aa_all"][m] for m in c["aa_all"]})] + list(c["variants"].items()):
            for m, mname in names:
                s = row.get(m)
                if not s:
                    continue
                ci = "%s 〜 %s" % (pct(s["ci90"][0]), pct(s["ci90"][1])) if s["ci90"] else "-"
                ver = ""
                if v != "fandhe-aa" and m == "cpu_us":
                    ver = row["verdict_cpu_per_req"]
                elif v != "fandhe-aa" and m == "rps":
                    ver = row["verdict_rps"]
                w("| %s | %s | %d | %s | %s | %s 〜 %s | %s |" % (LABEL[v], mname, s["n"], pct(s["median"]), ci, pct(s["min"]), pct(s["max"]), ver))
        w("")
        w("絶対値（有効ラウンドの中央値）:\n")
        w("| 実装 | 有効/全ラウンド | RPS | CPU/req（µs） | 固定 CPU（µs） | user（µs） | sys（µs） | RSS 最大（MiB、負荷時） |")
        w("|---|---|---|---|---|---|---|---|")
        for impl, lv in c["levels"].items():
            w("| %s | %d/%d | %s | %s | %s | %s | %s | %s |" % (LABEL.get(impl, impl), lv["n_valid"], lv["n_rounds"], f(lv["rps_median"], 0), f(lv["cpu_us_median"]),
                                                              f(lv["pinned_cpu_us_median"]), f(lv["user_us_median"]), f(lv["sys_us_median"]),
                                                              f(None if lv["rss_kb_median"] is None else lv["rss_kb_median"] / 1024.0, 1)))
        w("")
        for v, row in c["variants"].items():
            if row["excluded_rounds"]:
                w("- %s の除外ラウンド: %s" % (LABEL[v], ", ".join("r%d（%s）" % (x["round"], x["reason"]) for x in row["excluded_rounds"])))
        w("")
    if d.get("parity") is not None:
        w("応答パリティ（`/health`・`/bench/large` のステータス・ヘッダ名・本文の sha256 が base と一致）: " +
          ", ".join("%s=%s" % (LABEL.get(k, k), "一致" if v else "**不一致**") for k, v in sorted(d["parity"].items())) + "\n")
    b = d.get("build")
    if b:
        w("## バイナリとビルドの再現性\n")
        w("| バイナリ | サイズ（bytes） | .text（bytes） | sha256（先頭 16 桁） |")
        w("|---|---|---|---|")
        for name in b.get("binaries", []):
            fi = b["files"].get(name, {})
            w("| %s | %s | %s | %s |" % (name, fi.get("bytes", "-"), b["text_bytes"].get(name, "-"), (fi.get("sha256") or "-")[:16]))
        w("")
        w("| 比較 | 期待 | 結果 | 異なるバイト数（同じ長さのとき） | 注 |")
        w("|---|---|---|---|---|")
        for p in b["pairs"]:
            w("| %s | %s | %s | %s | %s |" % (p["label"], {"same": "同一", "differ": "差異（変種が適用済み）"}.get(p["expect"], p["expect"]),
                                        "同一" if p["identical"] else "差異", "-" if p.get("diff_bytes") in (None, 0) else p["diff_bytes"], p.get("caveat", "")))
        w("")
        w("段階の終了コード: " + ", ".join("%s=%d" % (s["name"], s["rc"]) for s in b["stages"]) + "\n")
    print("\n".join(o))
    return 0


def main(argv):
    ap = argparse.ArgumentParser(prog="pgo_bolt.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build-info")
    b.add_argument("--work", required=True)
    b.add_argument("--out", required=True)
    n = sub.add_parser("analyze")
    n.add_argument("--session", action="append", required=True)
    n.add_argument("--server-cpus", default="1,2")
    n.add_argument("--t-ref", type=float, default=T_REF)
    n.add_argument("--build-json", default="")
    n.add_argument("--out", required=True)
    r = sub.add_parser("render")
    r.add_argument("--input", required=True)
    a = ap.parse_args(argv)
    try:
        return {"build-info": cmd_build_info, "analyze": cmd_analyze, "render": cmd_render}[a.cmd](a)
    except Fail as e:
        print("エラー: %s" % e, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""アロケータ比較（イシュー #1140）の集計。入口は benches/alloc-compare.sh summarize。

- 入力: run ディレクトリの client-<n>.out と server-<n>.log（n = ラウンド。baseline-2host の serve / drive の出力）
- 出力: 腕 x セル x 接続数の M1（RPS・CPU/req）・M3（p99・負荷時 RSS）と、対照（glibc）に対する差を Markdown と JSON で出す
- ラウンドごとに集計してから中央値を取る。差は「同じラウンド内の腕の比」の中央値で、符号がそろったラウンド数も出す
- 同一バイナリの A/A 対（glibcaa）の差を実行内のノイズ幅として並べる。#1090 の T（2 サーバ CPU 固定で 2.5%）と合わせて読む
- 標準ライブラリのみ。終了コード: 0 成功 / 1 失敗
"""

import argparse
import json
import statistics
import sys
import os
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import baseline_2host as b  # noqa: E402

CONTROL = "glibc"
AA = "glibcaa"
T_PCT = 2.5
MIN_VALID_ROUNDS = 3  # 有効なペアがこれ未満なら判定せず参考のみ
SIZE_LABEL = {"small": "plaintext_small", "large": "json_headers_kb"}
LIFE_LABEL = {"ka": "keep_alive", "rc": "reconnect_each"}


def pct(a, base):
    return None if a is None or not base else 100.0 * (a - base) / base


def run_invalid_reason(run, cpu_rows, proc_rows, pinned, impl):
    """反復 1 回の計測窓が M1 の飽和条件を満たさない理由。満たせば None。"""
    w = b.window_stats(cpu_rows, proc_rows, impl, run["t0_ms"], run["t1_ms"], pinned)
    why = []
    if w is None or w["min_core_pct"] < b.THR["server_cpu"]:
        why.append("サーバ未飽和")
    lg = run.get("lg_cpu_pct")
    if lg is None or lg >= b.THR["loadgen_cpu"]:
        why.append("生成機 CPU 不足")
    if run["non_2xx"] or run["conn_errors"]:
        why.append("エラーあり")
    return "、".join(why) if why else None


def collect(run_dir):
    d = Path(run_dir)
    rounds = sorted(int(p.stem.split("-", 1)[1]) for p in d.glob("client-*.out"))
    if not rounds:
        raise b.Fail("client-<n>.out が無い")
    cells = {}  # (arm, size, life, conns) -> {round: aggregate}
    meta = {"server": None, "client": None}
    for n in rounds:
        c = b.parse_log(d / ("client-%d.out" % n))
        s = b.parse_log(d / ("server-%d.log" % n))
        sm = [m for m in s["META"] if m.get("kind") == "server"]
        cm = [m for m in c["META"] if m.get("kind") == "client"]
        done = [m for m in c["META"] if m.get("kind") == "client_done"]
        if not sm or not cm or not done:
            raise b.Fail("ラウンド %d が未完了（META または client_done が無い）" % n)
        meta["server"], meta["client"] = sm[0], cm[0]
        pinned = ["cpu%d" % x for x in b.parse_cpus(sm[0]["cpus"])]
        by = {}
        for p in (b.clean(p) for p in c["POINT"]):
            if p["model"] != "closed":
                continue
            by.setdefault((p["impl"], p["size"], p["life"], p["conns"]), []).append(p)
        for key, runs in by.items():
            # 反復（oha の 1 回）ごとに飽和条件を確かめ、無効な反復は集約から外す（外した件数は表に出す）
            valid = [r for r in runs if run_invalid_reason(r, s["CPU"], s["PROC"], pinned, key[0]) is None]
            agg = b.aggregate(valid or runs, s["CPU"], s["PROC"], pinned, key[0])
            # aggregate は RPS 順で中央の反復のレイテンシを採るため、p99 は有効な反復の p99 自体の中央値で置き直す
            agg["p99_us"] = statistics.median([r["lat"]["p99_us"] for r in (valid or runs)])
            agg["runs_excluded"] = len(runs) - len(valid)
            agg["runs_total"] = len(runs)
            agg["all_invalid"] = not valid
            agg["order"] = sm[0]["impls"]
            cells.setdefault(key, {})[n] = agg
    return rounds, cells, meta


def med(vals):
    vals = [v for v in vals if v is not None]
    return statistics.median(vals) if vals else None


def growth_reason(cells, key, n):
    """次の接続数への RPS の伸びが閾値以上なら理由を返す。次の接続数が無い（検証不能）なら "未検証"、通れば None。"""
    arm, size, life, conns = key
    higher = sorted(c for (a, sz, lf, c) in cells if (a, sz, lf) == (arm, size, life) and c > conns)
    if not higher:
        return "未検証"
    nxt = cells[(arm, size, life, higher[0])].get(n)
    cur = cells[key].get(n)
    # 比較先・評価点のどちらかが無効な計測（全反復無効など）なら、その RPS は伸びの根拠にしない
    if not nxt or not cur or not cur["rps"] or invalid_reason(nxt) or invalid_reason(cur):
        return "未検証"
    g = 100.0 * (nxt["rps"] - cur["rps"]) / cur["rps"]
    return "RPS 伸び %.1f%%（閾値 %.0f%%）" % (g, b.THR["rps_growth"]) if g >= b.THR["rps_growth"] else None


def summarize(rounds, cells):
    out = {}
    for (arm, size, life, conns), per in sorted(cells.items()):
        ctl = cells.get((CONTROL, size, life, conns), {})
        row = {"rounds": sorted(per),
               "rps": med([a["rps"] for a in per.values()]),
               "cpu_us": med([a["cpu_us"] for a in per.values()]),
               "pinned_cpu_us": med([a["pinned_cpu_us"] for a in per.values()]),
               "p99_us": med([a["p99_us"] for a in per.values()]),
               "server_cpu_min_core": med([a["server_cpu"] for a in per.values()]),
               "rss_kb_median": med([a["rss_kb"] for a in per.values()]),
               "rss_kb_max": max([a["rss_kb"] for a in per.values() if a["rss_kb"]] or [0]) or None,
               "loadgen_cpu": med([a["loadgen_cpu"] for a in per.values()]),
               "runs_excluded": sum(a["runs_excluded"] for a in per.values()), "runs_total": sum(a["runs_total"] for a in per.values()),
               "errors": sum(a["non_2xx"] + a["conn_errors"] for a in per.values())}
        d = {}
        excluded = {}
        unverified = False
        for metric, key, lower_better in (("cpu_us", "cpu_us", True), ("rps", "rps", False), ("p99_us", "p99", True), ("rss_kb", "rss_kb", True)):
            ratios = []
            for n, a in per.items():
                c = ctl.get(n)
                if not c:
                    continue
                # 対照・比較腕のどちらかのラウンドが飽和条件を満たさなければ、そのペアは比率に入れない
                bad = invalid_reason(a) or invalid_reason(c)
                if not bad:
                    gr = [growth_reason(cells, (arm, size, life, conns), n), growth_reason(cells, (CONTROL, size, life, conns), n)]
                    # 検証不能（次の接続数が無い）は除外せず、行に「未検証」を残す。伸びが閾値以上なら飽和していないので除外する
                    bad = next((g for g in gr if g and g != "未検証"), None)
                    if not bad and "未検証" in gr:
                        unverified = True
                if bad:
                    excluded.setdefault(metric, []).append("ラウンド%d: %s" % (n, bad))
                    continue
                if key == "p99":
                    x, y = a["p99_us"], c["p99_us"]
                else:
                    x, y = a[key], c[key]
                r = pct(x, y)
                if r is not None:
                    ratios.append(r)
            if ratios or excluded.get(metric):
                d[metric] = {"median_pct": statistics.median(ratios) if ratios else None, "per_round_pct": ratios,
                             "same_sign": max(sum(1 for r in ratios if r > 0), sum(1 for r in ratios if r < 0)), "n": len(ratios),
                             "rounds_total": len(per), "excluded": excluded.get(metric, [])}
        row["vs_control"] = d
        row["growth_unverified"] = unverified
        out["%s|%s|%s|%d" % (arm, size, life, conns)] = row
    return out


def invalid_reason(row):
    """M1 の飽和条件（サーバ固定 CPU の最小コア busy、生成機の余力、エラー 0）を満たさない理由。満たせば None。
    row は 1 ラウンドの集計（aggregate の戻り値）でも、ラウンド中央値の行（summarize の値）でもよい。"""
    server = row["server_cpu_min_core"] if "server_cpu_min_core" in row else row["server_cpu"]
    errors = row["errors"] if "errors" in row else row["non_2xx"] + row["conn_errors"]
    if row.get("all_invalid"):
        return "全反復が無効"
    why = []
    if server is None or server < b.THR["server_cpu"]:
        why.append("サーバ未飽和")
    if row["loadgen_cpu"] is None or row["loadgen_cpu"] >= b.THR["loadgen_cpu"]:
        why.append("生成機 CPU 不足")
    if errors:
        why.append("エラーあり")
    return "、".join(why) if why else None


def validity_label(row, no_growth):
    """表の「有効」列。無効なら理由、有効なら「有効」（RPS 伸び未検証の注記つき）。反復除外があれば件数を後ろに足す。"""
    label = invalid_reason(row) or ("有効" + (no_growth if row["growth_unverified"] else ""))
    if row["runs_excluded"]:
        label += "（反復除外 %d/%d）" % (row["runs_excluded"], row["runs_total"])
    return label


def f(v, nd=0):
    return "-" if v is None else ("%.*f" % (nd, v))


def fp(v):
    return "-" if v is None else "%+.1f%%" % v


def render(rounds, res, meta, conns_main):
    # M1 の飽和 4 条件のうち「次の接続数への RPS の伸び < 3%」は接続数の掃引が要る。単一点なら検証できず、判定は参考にとどめる
    single = any(r["growth_unverified"] for r in res.values())
    no_growth = "（RPS 伸び未検証）"
    L = ["## 結果（%d ラウンド、腕の並びはラウンドごとに入れ替え）" % len(rounds), ""]
    sm, cm = meta["server"], meta["client"]
    L.append("- サーバ %s・固定 CPU %s、負荷生成 %s、oha %s。各点は %ss x %s 回の中央値、点ごとに先頭 %ss の暖機" % (
        sm.get("machine_type"), sm.get("cpus"), cm.get("machine_type"), cm.get("oha_version"),
        cm["args"]["duration_s"], cm["args"]["runs"], cm["args"]["warmup_s"]))
    L.append("- 差は同じラウンド内の glibc に対する比の中央値（CPU/req・p99・RSS は負なら良い、RPS は正なら良い）。「同符号」は符号がそろったラウンド数 / 全ラウンド数")
    L += ["", "| 応答 | 接続寿命 | 接続数 | 腕 | RPS | CPU/req（µs） | CPU/req 差 | RPS 差 | p99（µs） | p99 差 | 最大 RSS（MiB） | RSS 差 | 同符号（CPU） | 飽和（最小コア%） | 生成機 CPU% | エラー | 有効 |",
          "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    keys = sorted(res, key=lambda k: (k.split("|")[1], k.split("|")[2], int(k.split("|")[3]), ["glibc", "glibcaa", "mimalloc", "jemalloc"].index(k.split("|")[0])))
    for k in keys:
        arm, size, life, conns = k.split("|")
        r = res[k]
        d = r["vs_control"]
        ss = "%d/%d（全%d）" % (d["cpu_us"]["same_sign"], d["cpu_us"]["n"], d["cpu_us"]["rounds_total"]) if "cpu_us" in d and arm != CONTROL else "-"
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            SIZE_LABEL[size], LIFE_LABEL[life], conns, arm, f(r["rps"]), f(r["cpu_us"], 2),
            fp(d.get("cpu_us", {}).get("median_pct")) if arm != CONTROL else "-", fp(d.get("rps", {}).get("median_pct")) if arm != CONTROL else "-",
            f(r["p99_us"]), fp(d.get("p99_us", {}).get("median_pct")) if arm != CONTROL else "-",
            f(r["rss_kb_max"] / 1024.0 if r["rss_kb_max"] else None, 1), fp(d.get("rss_kb", {}).get("median_pct")) if arm != CONTROL else "-",
            ss, f(r["server_cpu_min_core"], 1), f(r["loadgen_cpu"], 1), r["errors"], validity_label(r, no_growth)))
    L.append("")
    if single:
        L.append("**評価点より大きい接続数の計測が無く、飽和条件のうち「次の接続数への RPS の伸び < 3%」を検証できない点がある。その点の判定は参考（M1 の飽和の確認は最小コア busy で代用）。伸びが 3% 以上の点は無効として比率から外す**")
    L.append("「有効」は M1 の飽和条件（サーバ固定 CPU の最小コア busy >= %.0f%%、生成機 CPU < %.0f%%、エラー 0）を満たす点。満たさない点は理由付きで参考値に留め、下の判定から外す" % (b.THR["server_cpu"], b.THR["loadgen_cpu"]))
    L += ["", "### 判定の目安（接続数 %d の点）" % conns_main, "",
          "T = %.1f%%（#1090 の 2 ワーカ・サーバ CPU 固定の A/A）。A/A は同一バイナリ（glibcaa）の差で、この実行のノイズ幅を示す。" % T_PCT, "",
          "| 応答 | 接続寿命 | A/A の CPU/req 差 | mimalloc の CPU/req 差 | jemalloc の CPU/req 差 | 読み |", "|---|---|---|---|---|---|"]
    for size in ("small", "large"):
        for life in ("ka", "rc"):
            def g(arm):
                r = res.get("%s|%s|%s|%d" % (arm, size, life, conns_main))
                return None if not r else r["vs_control"].get("cpu_us")
            aa, mi, je = g(AA), g("mimalloc"), g("jemalloc")
            if not (aa and mi and je):
                continue

            no_growth_note = "参考: " if any(res["%s|%s|%s|%d" % (n_, size, life, conns_main)]["growth_unverified"] for n_ in (CONTROL, "mimalloc", "jemalloc")) else ""

            def verdict(x):
                m = x["median_pct"]
                if aa["n"] < MIN_VALID_ROUNDS:
                    return "参考のみ（A/A の有効ラウンドが %d/%d）" % (aa["n"], aa["rounds_total"])
                if x["n"] < MIN_VALID_ROUNDS:
                    return "参考のみ（有効ラウンド %d/%d、除外: %s）" % (x["n"], x["rounds_total"], "、".join(x["excluded"]))
                if abs(m) < max(T_PCT, abs(aa["median_pct"])):
                    return no_growth_note + "差を検出できない"
                same = x["same_sign"] == x["n"]
                note = "" if not x["excluded"] else "、除外 %d: %s" % (len(x["excluded"]), "、".join(x["excluded"]))
                return no_growth_note + ("改善" if m < 0 else "悪化") + (("（有効 %d ラウンドとも同符号%s）" if same else "（符号が割れた、断定しない。有効 %d ラウンド%s）") % (x["n"], note))
            L.append("| %s | %s | %s | %s | %s | mimalloc: %s / jemalloc: %s |" % (
                SIZE_LABEL[size], LIFE_LABEL[life], fp(aa["median_pct"]), fp(mi["median_pct"]), fp(je["median_pct"]), verdict(mi), verdict(je)))
    return "\n".join(L)


def main(argv):
    ap = argparse.ArgumentParser(prog="alloc_compare.py")
    ap.add_argument("--run-dir", required=True)
    ap.add_argument("--json-out", default="")
    ap.add_argument("--conns", type=int, default=256, help="判定の目安に使う接続数")
    a = ap.parse_args(argv)
    try:
        rounds, cells, meta = collect(a.run_dir)
    except b.Fail as e:
        print("エラー: %s" % e, file=sys.stderr)
        return 1
    res = summarize(rounds, cells)
    if a.json_out:
        Path(a.json_out).write_text(json.dumps({"rounds": rounds, "cells": res}, ensure_ascii=False, indent=1) + "\n")
    print(render(rounds, res, meta, a.conns))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""2 台構成 A/A の解析（aa-mde/v2）。系統 A・A2（同一バイナリ）・B（別ビルド）の組ごとに MDE と Go 閾値 T を出す。

- サブコマンド: analyze / render（標準ライブラリのみ。`python3 -E` で起動する）
- T の規則: T = ceil_0.5%(3 x max(MDE_同一, MDE_別ビルド, |d_別ビルド|))。両比較で (b) 偽陽性率 <= 5% を
  満たすまで 0.5% ずつ上げ、T0 の 3 倍を超えれば「判定不能（保留）」とする（No-Go と区別）
- 判定は「比が T 以上か」で行う。区間が 1 を除く率 (a) は透明性のための併記のみ
- 終了コード: 0 成功 / 1 入力不正 / 2 使い方の誤り。同じ入力・シードからは同じ出力になる
"""

import math
import os
import random
import statistics
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import aa_mde as base  # noqa: E402

SCHEMA = "aa-mde/v2"
FP_LIMIT = 0.05
T_MAX_FACTOR = 3.0


def ranks(xs):
    order = sorted(range(len(xs)), key=lambda i: xs[i])
    r = [0.0] * len(xs)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and xs[order[j + 1]] == xs[order[i]]:
            j += 1
        for k in range(i, j + 1):
            r[order[k]] = (i + j) / 2 + 1
        i = j + 1
    return r


def pearson(x, y):
    mx, my = statistics.fmean(x), statistics.fmean(y)
    sx = math.sqrt(sum((a - mx) ** 2 for a in x))
    sy = math.sqrt(sum((b - my) ** 2 for b in y))
    if sx == 0 or sy == 0:
        return None
    return sum((a - mx) * (b - my) for a, b in zip(x, y)) / (sx * sy)


def drift(vals):
    """実行順の値列から Spearman 順位相関と lag-1 自己相関を返す（3 件未満は None）。"""
    if len(vals) < 3:
        return {"spearman_vs_order": None, "lag1_autocorr": None}
    return {"spearman_vs_order": pearson(ranks(list(range(len(vals)))), ranks(vals)),
            "lag1_autocorr": pearson(vals[:-1], vals[1:])}


def ratio_ge_t_rate(a, b, m, t, key, reps):
    rng = random.Random(key)
    big = 0
    for _ in range(reps):
        sa, sb = rng.sample(a, m), rng.sample(b, m)
        if abs(statistics.median(sb) / statistics.median(sa) - 1) >= t:
            big += 1
    return big / reps


def stages_for(avail, min_n):
    return [n for n in base.STAGES_N if min_n <= n <= avail]


def cell(sessions, comp, tool, w, c, metric, n, seed, boot, util_min):
    x, y = comp
    ex, ey = {}, {}
    a = base.usable(sessions, x, n, w, c, metric, util_min, ex, tool)
    b = base.usable(sessions, y, n, w, c, metric, util_min, ey, tool)
    if len(a) < 3 or len(b) < 3:
        return {"insufficient": True, "n_a": len(a), "n_b": len(b), "excluded_a": ex, "excluded_b": ey}
    m = min(max(2, n // 2), len(a), len(b))
    key = "%s:%s:%s:w%dc%d:%s:%d" % (seed, "-".join(comp), tool, w, c, metric, n)
    st = base.stage_stats(a, b, key, boot, m)
    st["excluded_a"], st["excluded_b"] = ex, ey
    st["a"], st["b"] = a, b
    return st


def analyze(sessions, meta, seed, comps, boot, fp_reps, fp_boot, util_min, min_n):
    arms = sorted({s["arm"] for s in sessions})
    for comp in comps:
        if any(x not in arms for x in comp):
            raise base.InputError("比較に未知の系統: %s" % ":".join(comp))
    per_arm = {a: sum(1 for s in sessions if s["arm"] == a) for a in arms}
    avail = min(per_arm[x] for comp in comps for x in comp)
    stages = stages_for(avail, min_n)
    if not stages:
        raise base.InputError("系統あたり %d 件では評価段が無い（未完了。計測を続けること）" % avail)
    n = stages[-1]
    keys = sorted({(p.get("tool", "closed"), p["workers"], p["conns"]) for s in sessions for p in s["points"]})
    if not keys:
        raise base.InputError("点が無い")
    same = next((c for c in comps if c == ("A", "A2")), comps[0])
    build = next((c for c in comps if c[1] == "B"), None)
    out_cells = {}
    for (tool, w, c) in keys:
        pk = "%s:w%dc%d" % (tool, w, c)
        out_cells[pk] = {}
        metrics = base.METRICS if tool == "closed" else (
            ["server_cpu_us_per_req", "p99_ms", "rps"] if tool == "open" else ["server_cpu_us_per_req", "rps"])
        for metric in metrics:
            res = {"comparisons": {}}
            for comp in comps:
                st = cell(sessions, comp, tool, w, c, metric, n, seed, boot, util_min)
                res["comparisons"][":".join(comp)] = st
            sm = res["comparisons"][":".join(same)]
            bd = res["comparisons"][":".join(build)] if build else None
            valid = [s for s in (sm, bd) if s is not None]
            if any(s.get("insufficient") for s in valid) or any(s["m"] < max(2, n // 2) for s in valid):
                res["verdict"] = "reference_only"
            else:
                d = abs(bd["ratio"] - 1) if bd else 0.0
                # ゼロ分散（MDE=d=0）でも T0 を 1 刻み以上にする（ceil_step の下限）。探索上限も正になる
                t0 = base.ceil_step(base.GO_FACTOR * max(s["mde"] for s in valid + [{"mde": d}]))
                t, verdict = t0, "undetermined"
                while t <= t0 * T_MAX_FACTOR + 1e-9:
                    rates = [ratio_ge_t_rate(s["a"], s["b"], s["m"], t, "%s:fp:%s:%s:%s" % (seed, pk, metric, i), fp_reps)
                             for i, s in enumerate(valid)]
                    if all(r <= FP_LIMIT for r in rates):
                        verdict = "determined"
                        break
                    t += base.T_STEP
                res.update({"t0": t0, "t": t if verdict == "determined" else None, "verdict": verdict,
                            "d_build": d if bd else None})
                for i, s in enumerate(valid):
                    s["false_positive"] = base.false_positive(
                        s["a"], s["b"], s["m"], t0, "%s:fpa:%s:%s:%d" % (seed, pk, metric, i), fp_reps, fp_boot)
            for comp in comps:
                st = res["comparisons"][":".join(comp)]
                if not st.get("insufficient"):
                    for arm, k in ((comp[0], "a"), (comp[1], "b")):
                        st["drift_" + arm] = drift(st[k])
                    st["raw_a"], st["raw_b"] = st.pop("a"), st.pop("b")
            out_cells[pk][metric] = res
    be = (meta.get("harness") or {}).get("blocked_events", 0)
    return {
        "schema": SCHEMA,
        "analysis": {"seed": seed, "boot_iters": boot, "fp_reps": fp_reps, "fp_boot_iters": fp_boot,
                     "worker_util_min": util_min, "loadgen_busy_max": base.LOADGEN_BUSY_MAX,
                     "rate_met_min": base.RATE_MET_MIN, "go_factor": base.GO_FACTOR, "fp_limit": FP_LIMIT,
                     "comparisons": [":".join(c) for c in comps], "sessions_per_arm": per_arm,
                     "chosen_n_per_arm": n, "blocked_sessions": be if isinstance(be, int) else 0,
                     "notes": ["別ビルド B はリンク時の配置 shuffle による代理で、実コード変更の配置差そのものではない。",
                               "MDE はこの回の VM 組でだけ有効（VM 間でぶれる）。"]},
        "cells": out_cells,
        "environment": meta.get("environment", {}),
        "harness": meta.get("harness", {}),
        "sessions": sessions,
    }


def pct(x):
    return "%.2f%%" % (x * 100)


def render(doc):
    a, h = doc["analysis"], doc.get("harness", {})
    L = ["# 2 台構成 A/A による MDE と Go 閾値 T", "",
         "> 本ファイルは `aa-mde.sh render` が JSON（正本）から生成する。数値は手で書き写さない。", "",
         "## 1. 結論", "",
         "- topology: %s、系統あたり N = %d、比較: %s" % (h.get("topology", "未記録"), a["chosen_n_per_arm"], ", ".join(a["comparisons"])),
         "- BLOCKED（静穏未達）発生回数: %d。計測の停止: %s" % (
             a.get("blocked_sessions", 0), ("%s（セッション %s で停止）" % (h["stop_reason"], h.get("stop_session"))) if h.get("stop_reason") else "なし"),
         "- 判定は「比が T 以上か」。(a) は併記のみ。T を確定できない項目は「判定不能（保留）」で No-Go と区別する。", "",
         "| 点 | 指標 | 比較 | m | 比 | MDE_m | (a) 区間が 1 を除く率 | (b) 比が T0 以上の率 | T | 判定 |",
         "|---|---|---|---:|---:|---:|---:|---:|---:|---|"]
    for pk, ms in sorted(doc["cells"].items()):
        for metric, res in sorted(ms.items()):
            for cn, st in sorted(res["comparisons"].items()):
                if st.get("insufficient"):
                    L.append("| %s | %s | %s | | 有効データ不足 (%d, %d) | | | | | 対象外 |" % (pk, metric, cn, st["n_a"], st["n_b"]))
                    continue
                fp = st.get("false_positive")
                L.append("| %s | %s | %s | %d | %.4f | %s | %s | %s | %s | %s |" % (
                    pk, metric, cn, st["m"], st["ratio"], pct(st["mde"]),
                    "%d/%d" % (fp["ci_excludes_1"], fp["reps"]) if fp else "-",
                    "%d/%d" % (fp["ratio_ge_t"], fp["reps"]) if fp else "-",
                    pct(res["t"]) if res.get("t") else "-", res["verdict"]))
    L += ["", "## 2. 除外とドリフト", ""]
    for pk, ms in sorted(doc["cells"].items()):
        for metric, res in sorted(ms.items()):
            for cn, st in sorted(res["comparisons"].items()):
                exa = ", ".join("%s=%d" % kv for kv in sorted(st["excluded_a"].items())) or "なし"
                exb = ", ".join("%s=%d" % kv for kv in sorted(st["excluded_b"].items())) or "なし"
                if st.get("insufficient"):
                    # 有効データ不足でも除外件数と理由は必ず出す（省くのはドリフト診断のみ）
                    L.append("- %s / %s / %s: 除外(先頭系統) %s、除外(後続系統) %s。ドリフト診断なし（有効データ不足）" % (pk, metric, cn, exa, exb))
                    continue
                dr = ", ".join("%s: rho=%s lag1=%s" % (
                    k[6:], "n/a" if v["spearman_vs_order"] is None else "%.3f" % v["spearman_vs_order"],
                    "n/a" if v["lag1_autocorr"] is None else "%.3f" % v["lag1_autocorr"])
                    for k, v in sorted(st.items()) if k.startswith("drift_"))
                L.append("- %s / %s / %s: 除外(先頭系統) %s、除外(後続系統) %s。%s" % (pk, metric, cn, exa, exb, dr))
    L += ["", "## 3. 限界と引き継ぎ", ""]
    L += ["- " + x for x in a["notes"]]
    L.append("- S1・S3 の計測でも同じ回の中に A2 の番兵系統を 1 つ入れて自己点検することを推奨する。")
    L += ["", "## 環境", ""]
    for k, v in sorted(h.items()):
        L.append("- harness.%s: %s" % (k, v))
    for k, v in sorted(doc.get("environment", {}).items()):
        L.append("- %s: %s" % (k, v))
    return "\n".join(L) + "\n"


def main(argv):
    if len(argv) < 2:
        sys.stderr.write("使い方: aa_mde_v2.py analyze --sessions F --meta F --seed S --compare A:A2 [--compare A:B] [--boot N] [--fp-reps N] [--fp-boot N] [--min-n N]\n        aa_mde_v2.py render --input F\n")
        return 2
    cmd, args = argv[1], argv[2:]
    try:
        if cmd == "analyze":
            comps = [tuple(args[i + 1].split(":")) for i, v in enumerate(args) if v == "--compare" and i + 1 < len(args)]
            if not comps or any(len(c) != 2 or c[0] == c[1] for c in comps):
                return 2
            # same（A:A2）が必須。重複比較は同じ統計を二重に入れるため拒否
            if ("A", "A2") not in comps or len(set(comps)) != len(comps):
                return 2
            # 判定（T・偽陽性率）に使う比較は A:A2 と A:B のみ。他は黙って無視されるため拒否する
            if any(c not in (("A", "A2"), ("A", "B")) for c in comps):
                return 2
            g = base.get_opt
            sp, mp, seed = g(args, "--sessions", None), g(args, "--meta", None), g(args, "--seed", None)
            if not (sp and mp and seed):
                return 2
            boot, fpr, fpb = int(g(args, "--boot", "10000")), int(g(args, "--fp-reps", "500")), int(g(args, "--fp-boot", "2000"))
            min_n = int(g(args, "--min-n", str(base.STAGES_N[0])))
            if boot < 2 or fpr < 1 or fpb < 2 or min_n < 2:
                return 2
            meta = base.parse_json(base.load_json_file(mp))
            base.check_strings(meta)
            sessions = base.load_sessions(sp)
            sys.stdout.write(base.dump(analyze(sessions, meta, seed, comps, boot, fpr, fpb, 0.9, min_n)))
        elif cmd == "render":
            path = base.get_opt(args, "--input", None)
            if not path:
                return 2
            doc = base.parse_json(base.load_json_file(path))
            base.check_strings(doc)
            if doc.get("schema") != SCHEMA:
                raise base.InputError("schema 不一致")
            sys.stdout.write(render(doc))
        else:
            return 2
    except base.InputError as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 1
    except ValueError:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

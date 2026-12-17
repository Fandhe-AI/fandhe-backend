#!/usr/bin/env python3
"""層 3（専有機）の退行判定器。2 台構成 A/A ハーネスの run-dir を、同じ run 内の比で判定する。標準ライブラリのみ。

- 系統: A=基準 / A2=A のコピー（番兵） / B=計測対象 / C=直前（任意）。T は A:A2 だけから出す（B を含めない）
- サブコマンド: judge / validate-verdict / history / eval-aa / eval-inject（`python3 -I` で起動する）
- 終了コード: 0 PASS / 1 FAIL / 2 BLOCKED・入力不正・使い方の誤り / 3 INCONCLUSIVE（データ不整合）
- 設計: docs/design/bench-regression-detection.md 12 章
"""

import json
import math
import os
import re
import statistics
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import aa_mde as base  # noqa: E402
import aa_mde_v2 as v2  # noqa: E402

SCHEMA = "fandhe-bench-verdict"
VERSION = 1
MIN_SESSIONS = 20
BUDGET_CUM = 0.025
UTIL_MIN = 0.9  # 旧条件（worker_util）。固定コアの記録が無い旧データへ明示的に戻すときだけ使う
PINNED_MIN = 92.0  # 層 3 の飽和: 固定コアのうち busy の高い上位 N（N=ワーカ数）の最小値の下限（%）。ADR-1 4.1 節の条件 1（95%）より低い。根拠は bench-regression-detection.md 12.2 節
JUDGED = ("server_cpu_us_per_req", "rps")
DEFERRED = ("p99_ms", "machine_cpu_us_per_req")
VERDICTS = ("PASS", "FAIL", "BLOCKED", "INCONCLUSIVE")
EXIT = {"PASS": 0, "FAIL": 1, "BLOCKED": 2, "INCONCLUSIVE": 3}
REASONS = ("unavailable", "build_failed", "env_drift", "loadgen_limit", "unsaturated", "mde_stale",
           "insufficient_history", "none")
INCONC_REASONS = ("data_inconsistent", "identical_binary")
SHA = re.compile(r"^[0-9a-f]{40}$")
CELL = re.compile(r"^[1-9][0-9]{0,1}:[1-9][0-9]{0,4}$")
ENV_KEYS = ("cpu_power", "sysctl", "limits")
# 設定ではなく実行時に変わる値（使用量など）。環境の一致の判定からは外す
ENV_VOLATILE = {"limits": ("nf_conntrack_count",)}
HOSTLIKE = re.compile(r"/home/|/Users/|(^|[^0-9.])(10|192\.168|172\.(1[6-9]|2[0-9]|3[01]))\.[0-9]{1,3}\.[0-9]{1,3}(\.[0-9]{1,3})?|@[A-Za-z0-9.-]+\.[a-z]{2,}")


class Bad(Exception):
    pass


def metric_worse(metric, ratio, t):
    """悪化の判定。CPU/req は上がる方向、RPS は下がる方向。"""
    return ratio >= 1 + t if metric == "server_cpu_us_per_req" else ratio <= 1 - t


def degradation(metric, ratio):
    return ratio - 1 if metric == "server_cpu_us_per_req" else 1 - ratio


def vals(sessions, arm, tool, w, c, metric):
    excl = {}
    v = base.usable(sessions, arm, 10 ** 6, w, c, metric, UTIL_MIN, excl, tool, PINNED_MIN)
    return v, excl


def derive_t(a, a2, key, boot, fp_reps):
    """A:A2 から T を出す。判定不能なら None。"""
    m = min(max(2, len(a) // 2), len(a), len(a2))
    st = base.stage_stats(a, a2, key, boot, m)
    t0 = base.ceil_step(base.GO_FACTOR * st["mde"])
    t = t0
    while t <= t0 * v2.T_MAX_FACTOR + 1e-9:
        if v2.ratio_ge_t_rate(a, a2, m, t, key + ":fp:%.4f" % t, fp_reps) <= v2.FP_LIMIT:
            return t, st["mde"]
        t += base.T_STEP
    return None, st["mde"]


def judge_cell(sessions, tool, w, c, arms, seed, boot, fp_reps):
    """1 セル分。戻り値: (cell 辞書, FAIL か, BLOCKED 理由のリスト)。"""
    cell = {"workers": w, "conns": c, "metrics": {}}
    blocked, fail = [], False
    ref_arm = "C" if "C" in arms else "A"
    for metric in JUDGED:
        pk = "%s:w%dc%d:%s" % (tool, w, c, metric)
        data, excl = {}, {}
        for arm in arms:
            data[arm], excl[arm] = vals(sessions, arm, tool, w, c, metric)
        res = {"excluded": excl, "n": {a: len(v) for a, v in data.items()}}
        cell["metrics"][metric] = res
        if any(e.get("loadgen_bound") for e in excl.values()):
            blocked.append("loadgen_limit")
            res["status"] = "BLOCKED"
            continue
        if any(len(v) < MIN_SESSIONS for v in data.values()):
            blocked.append("unsaturated")
            res["status"] = "BLOCKED"
            continue
        t, mde = derive_t(data["A"], data["A2"], "%s:%s" % (seed, pk), boot, fp_reps)
        res["mde"] = mde
        if t is None:
            blocked.append("mde_stale")
            res["status"] = "BLOCKED"
            continue
        res["t"] = t
        per = statistics.median(data["B"]) / statistics.median(data[ref_arm])
        cum = statistics.median(data["B"]) / statistics.median(data["A"])
        m = min(max(2, len(data["B"]) // 2), len(data["B"]), len(data[ref_arm]))
        st = base.stage_stats(data[ref_arm], data["B"], "%s:per" % pk + seed, boot, m)
        res.update({"ref_arm": ref_arm, "ratio_vs_ref": per, "ci95_vs_ref": st["ci95"], "ratio_vs_base": cum,
                    "budget_cum": BUDGET_CUM, "budget_exceeded": degradation(metric, cum) > BUDGET_CUM})
        worse = metric_worse(metric, per, t)
        res["status"] = "FAIL" if worse else "PASS"
        fail = fail or worse
    return cell, fail, blocked


def pick_reason(reasons):
    for r in REASONS:
        if r in reasons:
            return r
    return "none"


def judge(sessions, meta, p):
    """判定本体。p: seed/boot/fp_reps/cells/shas/layer。"""
    arms = sorted({s["arm"] for s in sessions})
    out = {"schema": SCHEMA, "version": VERSION, "layer": p.get("layer", 3), "commits": p["shas"],
           "arms": arms, "judged_cells": [], "not_judged": [], "not_measured": [], "budget": {},
           "params": {"seed": p["seed"], "boot": p["boot"], "fp_reps": p["fp_reps"], "min_sessions": MIN_SESSIONS}}

    def finish(verdict, reason, extra=None):
        out.update({"verdict": verdict, "exit_code": EXIT[verdict], "reason": reason})
        out.update(extra or {})
        return out

    sh = (meta.get("environment") or {}).get("binary_sha256_by_arm") or {}
    if not {"A", "A2", "B"} <= set(arms):
        return finish("BLOCKED", "insufficient_history", {"detail": "系統 A・A2・B が揃わない"})
    prev_sha = (p.get("shas") or {}).get("prev")
    if prev_sha and prev_sha != (p.get("shas") or {}).get("base") and "C" not in arms:
        # 直前を指定したのに C が無いとき、黙って B/A に切り替えない
        return finish("BLOCKED", "insufficient_history", {"detail": "直前の commit を指定したが系統 C が無い"})
    if sh and (sh.get("A") != sh.get("A2") or sh.get("B") == sh.get("A")):
        return finish("INCONCLUSIVE", "data_inconsistent", {"detail": "A と A2 が非同一、または B が A と同一バイナリ"})
    if p.get("env_drift"):
        return finish("BLOCKED", "env_drift", {"detail": p["env_drift"]})
    keys = sorted({(q.get("tool", "closed"), q["workers"], q["conns"]) for s in sessions for q in s["points"]})
    want = p.get("cells")
    selected = []
    for (tool, w, c) in keys:
        if tool != "closed":
            out["not_judged"].append({"cell": "%s:w%dc%d" % (tool, w, c), "reason": "adr1_deferred"})
        elif (want and "%d:%d" % (w, c) in want) or (not want and c == 256):
            selected.append((w, c))
        else:
            out["not_judged"].append({"cell": "closed:w%dc%d" % (w, c), "reason": "not_selected"})
    for (tool, w, c) in keys:
        for mname in DEFERRED:
            out["not_judged"].append({"cell": "%s:w%dc%d:%s" % (tool, w, c, mname), "reason": "adr1_deferred"})
    out["not_measured"] = ["m3_rss", "m4_doc_worst_total", "m5_reject_path_cpu"]
    present = {"%d:%d" % (w, c) for (tool, w, c) in keys if tool == "closed"}
    missing = sorted(set(want or []) - present)
    for x in missing:
        out["not_judged"].append({"cell": "closed:w%sc%s" % tuple(x.split(":")), "reason": "missing"})
    if not selected:
        return finish("BLOCKED", "unsaturated", {"detail": "判定対象のセルが 0 件"})
    fail, blocked = False, (["unsaturated"] if missing else [])
    for (w, c) in selected:
        cell, f, b = judge_cell(sessions, "closed", w, c, arms, p["seed"], p["boot"], p["fp_reps"])
        out["judged_cells"].append(cell)
        fail, blocked = fail or f, blocked + b
    exceeded = [
        {"workers": cl["workers"], "conns": cl["conns"], "metric": mn}
        for cl in out["judged_cells"] for mn, r in cl["metrics"].items() if r.get("budget_exceeded")]
    out["budget"] = {"limit": BUDGET_CUM, "exceeded": bool(exceeded), "items": exceeded,
                     "note": "記録と起票のみ。自動停止はしない"}
    be = (meta.get("harness") or {}).get("blocked_events", 0)
    if (meta.get("harness") or {}).get("stop_reason"):
        blocked.append("unavailable")
    if fail:
        return finish("FAIL", "none")
    if blocked:
        return finish("BLOCKED", pick_reason(blocked), {"blocked_events": be})
    return finish("PASS", "none")


# ---- verdict の検証（許可リスト）----

TOP_KEYS = {"schema", "version", "layer", "commits", "arms", "judged_cells", "not_judged", "not_measured", "budget",
            "params", "verdict", "exit_code", "reason", "detail", "blocked_events", "created_utc", "consecutive_blocked",
            "phase_base", "note", "history_dir"}


def validate_verdict(d):
    if not isinstance(d, dict) or set(d) - TOP_KEYS:
        raise Bad("未知のキー: %s" % sorted(set(d) - TOP_KEYS if isinstance(d, dict) else []))
    if d.get("schema") != SCHEMA or d.get("version") != VERSION:
        raise Bad("schema/version 不一致")
    if d.get("verdict") not in VERDICTS or d.get("exit_code") != EXIT.get(d.get("verdict")):
        raise Bad("verdict と exit_code が不整合")
    if d["verdict"] == "BLOCKED" and d.get("reason") not in REASONS[:-1]:
        raise Bad("BLOCKED の理由コードが不正")
    if d["verdict"] == "INCONCLUSIVE" and d.get("reason") not in INCONC_REASONS:
        raise Bad("INCONCLUSIVE の理由が不正")
    if d["verdict"] in ("PASS", "FAIL") and d.get("reason") != "none":
        raise Bad("PASS/FAIL の理由は none")
    if d["verdict"] == "PASS" and not d.get("judged_cells"):
        raise Bad("判定対象 0 件の PASS は不可")
    commits = d.get("commits")
    if not isinstance(commits, dict) or not SHA.match(str(commits.get("cur"))):
        raise Bad("commits.cur が無い")
    for k, v in commits.items():
        if k not in ("base", "cur", "prev") or not (v is None or SHA.match(str(v))):
            raise Bad("commits が不正")
    if not isinstance(d.get("judged_cells", []), list):
        raise Bad("judged_cells が不正")
    for cl in d.get("judged_cells", []):
        if not isinstance(cl, dict) or not isinstance(cl.get("metrics"), dict) or set(cl["metrics"]) != set(JUDGED):
            raise Bad("judged_cells の各セルには判定指標（%s）がすべて要る" % ",".join(JUDGED))
        for r in cl["metrics"].values():
            if not isinstance(r, dict) or r.get("status") not in ("PASS", "FAIL", "BLOCKED"):
                raise Bad("セルの status が不正")
    if d["verdict"] == "PASS" and any(r.get("status") != "PASS" for cl in d["judged_cells"] for r in cl["metrics"].values()):
        raise Bad("PASS なのに PASS でないセルがある（丸め禁止）")
    if HOSTLIKE.search(json.dumps(d)):
        raise Bad("ホスト名・IP・ホームのパスらしき文字列を含む")
    return True


# ---- 履歴 ----


def load_history(hdir):
    """履歴ディレクトリの verdict を日付順に返す。壊れたものは例外（握りつぶさない）。"""
    items = []
    if not os.path.isdir(hdir):
        return items
    for name in sorted(os.listdir(hdir)):
        p = os.path.join(hdir, name, "verdict.json")
        if not os.path.isfile(p) or os.path.islink(p):
            continue
        d = json.loads(base.load_json_file(p))
        validate_verdict(d)
        items.append((name, d))
    return items


def history_summary(hdir):
    """基準 commit（最新の phase_base）と直前の PASS の commit、連続 BLOCKED 数を返す。"""
    items = load_history(hdir)
    phase = next((n for n, d in reversed(items) if d.get("phase_base")), None)
    phase_sha = next((d["commits"]["cur"] for n, d in reversed(items) if d.get("phase_base")), None)
    # 直前（C）は最新の PASS に限る。FAIL した commit を基準へ繰り入れると、その上の変更が PASS になり退行が埋もれる
    prev = next((d["commits"]["cur"] for n, d in reversed(items) if d["verdict"] == "PASS"), None)
    streak = 0
    for _, d in reversed(items):
        if d["verdict"] != "BLOCKED":
            break
        streak += 1
    return {"entries": len(items), "phase_base_entry": phase, "base_sha": phase_sha, "prev_sha": prev,
            "consecutive_blocked": streak}


def env_drift(cur_path, base_path):
    """基準の環境マニフェストと cpu_power・sysctl・limits が違えば理由文を返す。"""
    if not cur_path or not base_path:
        return None
    cur, ref = (json.loads(base.load_json_file(x)) for x in (cur_path, base_path))
    def cfg(doc, k):
        v = doc.get(k)
        if isinstance(v, dict) and k in ENV_VOLATILE:
            v = {kk: vv for kk, vv in v.items() if kk not in ENV_VOLATILE[k]}
        return v

    diff = [k for k in ENV_KEYS if cfg(cur, k) != cfg(ref, k)]
    return "環境マニフェストが基準と異なる: %s" % ",".join(diff) if diff else None


# ---- 検知力の評価 ----


def session_ok(s):
    return all(q.get("valid") and base.saturated(q, UTIL_MIN, PINNED_MIN)[0]
               and (q.get("loadgen_busy_pct") or 0) < base.LOADGEN_BUSY_MAX for q in s["points"])


def resample(sessions, rng):
    """採用可能なセッションだけを系統ごとに復元抽出する（件数を保つ。順序番号は振り直す）。"""
    sessions = [s for s in sessions if session_ok(s)]
    out, n = [], 0
    for arm in sorted({s["arm"] for s in sessions}):
        ss = [s for s in sessions if s["arm"] == arm]
        for s in rng.choices(ss, k=len(ss)):
            out.append(dict(s, session=n, order_index=n))
            n += 1
    return out


def shift(sessions, arm, delta):
    out = []
    for s in sessions:
        if s["arm"] != arm:
            out.append(s)
            continue
        pts = []
        for q in s["points"]:
            q = dict(q)
            if q.get("server_cpu_us_per_req"):
                q["server_cpu_us_per_req"] *= 1 + delta
            if q.get("rps"):
                q["rps"] *= 1 - delta
            pts.append(q)
        out.append(dict(s, points=pts))
    return out


def eval_core(sessions, deltas, reps, seed, boot, fp_reps, cells):
    import random
    rng = random.Random(seed)
    meta = {"environment": {}}
    shas = {"base": None, "cur": None, "prev": None}
    res = {"reps": reps, "null": {}, "inject": {}}
    for (w, c) in cells:
        res["null"]["w%dc%d" % (w, c)] = {"fail": 0, "pass": 0, "blocked": 0}
        for d in deltas:
            res["inject"].setdefault(d["name"], {})["w%dc%d" % (w, c)] = {"detected": 0, "blocked": 0, "trials": 0}
    for i in range(reps):
        rs = resample(sessions, rng)
        for (w, c) in cells:
            p = {"seed": "%s:%d" % (seed, i), "boot": boot, "fp_reps": fp_reps, "cells": ["%d:%d" % (w, c)], "shas": shas}
            nul = judge(rs, meta, p)
            k = "w%dc%d" % (w, c)
            if nul["verdict"] == "BLOCKED":
                res["null"][k]["blocked"] += 1
                continue
            res["null"][k]["fail" if nul["verdict"] == "FAIL" else "pass"] += 1
            mde = nul["judged_cells"][0]["metrics"]["server_cpu_us_per_req"].get("mde") or 0
            tcpu = nul["judged_cells"][0]["metrics"]["server_cpu_us_per_req"].get("t") or 0
            for d in deltas:
                delta = {"mde1": mde, "mde2": 2 * mde, "mde3": 3 * mde, "t": tcpu, "pct20": 0.20}[d["name"]]
                v = judge(shift(rs, "B", delta), meta, p)
                cur = res["inject"][d["name"]][k]
                cur["trials"] += 1
                if v["verdict"] == "FAIL":
                    cur["detected"] += 1
                elif v["verdict"] == "BLOCKED":
                    cur["blocked"] += 1
    return res


# ---- CLI ----


def opt(args, name, default=None):
    if name in args:
        i = args.index(name)
        if i + 1 >= len(args):
            raise Bad("%s に値が必要" % name)
        return args[i + 1]
    return default


def req(args, name):
    v = opt(args, name)
    if v is None:
        raise Bad("%s が必要" % name)
    return v


def sha_arg(args, name, required):
    v = opt(args, name)
    if v is None:
        if required:
            raise Bad("%s が必要" % name)
        return None
    if not SHA.match(v):
        raise Bad("%s は 40 桁の小文字 16 進" % name)
    return v


def dump(o):
    return json.dumps(o, ensure_ascii=False, sort_keys=True, indent=2) + "\n"


def main(argv):
    if len(argv) < 2:
        sys.stderr.write("使い方: regression_judge.py judge|validate-verdict|history|eval-aa|eval-inject ...\n")
        return 2
    cmd, a = argv[1], argv[2:]
    try:
        if cmd == "judge":
            rd = opt(a, "--run-dir")
            if not rd or not opt(a, "--out"):
                raise Bad("--run-dir と --out が必要")
            sessions = base.load_sessions(os.path.join(rd, "sessions.jsonl"))
            meta = base.parse_json(base.load_json_file(os.path.join(rd, "meta.json")))
            cells = opt(a, "--cells")
            cl = cells.split(",") if cells else None
            if cl and not all(CELL.match(x) for x in cl):
                raise Bad("--cells は <workers>:<conns> のカンマ区切り")
            shas = {"base": sha_arg(a, "--base-sha", True), "cur": sha_arg(a, "--cur-sha", True),
                    "prev": sha_arg(a, "--prev-sha", False)}
            p = {"seed": opt(a, "--seed", "regress"), "boot": int(opt(a, "--boot", "2000")),
                 "fp_reps": int(opt(a, "--fp-reps", "500")), "cells": cl, "shas": shas, "layer": 3,
                 "env_drift": env_drift(opt(a, "--env-manifest"), opt(a, "--base-env-manifest"))}
            if p["boot"] < 2 or p["fp_reps"] < 1:
                raise Bad("--boot/--fp-reps が小さすぎる")
            v = judge(sessions, meta, p)
            if "--phase-base" in a and v["verdict"] == "PASS":
                v["phase_base"] = True
            validate_verdict(v)
            tmp = opt(a, "--out") + ".tmp"
            with open(tmp, "w") as f:
                f.write(dump(v))
            os.replace(tmp, opt(a, "--out"))
            sys.stderr.write("判定: %s（%s）\n" % (v["verdict"], v["reason"]))
            return v["exit_code"]
        if cmd == "blocked":
            out_path = req(a, "--out")
            reason = opt(a, "--reason")
            if reason not in REASONS[:-1]:
                raise Bad("--reason は BLOCKED の理由コード")
            shas = {"base": sha_arg(a, "--base-sha", False), "cur": sha_arg(a, "--cur-sha", True),
                    "prev": sha_arg(a, "--prev-sha", False)}
            v = {"schema": SCHEMA, "version": VERSION, "layer": 3, "commits": shas, "arms": [], "judged_cells": [],
                 "not_judged": [], "not_measured": [], "budget": {}, "params": {}, "verdict": "BLOCKED",
                 "exit_code": 2, "reason": reason, "detail": opt(a, "--detail", "計測に至らなかった")}
            validate_verdict(v)
            with open(out_path, "w") as f:
                f.write(dump(v))
            return 2
        if cmd == "validate-verdict":
            validate_verdict(json.loads(base.load_json_file(req(a, "--input"))))
            return 0
        if cmd == "history":
            sys.stdout.write(dump(history_summary(req(a, "--dir"))))
            return 0
        if cmd in ("eval-aa", "eval-inject"):
            doc = json.loads(base.load_json_file(req(a, "--input")))
            sessions = doc["sessions"]
            keys = sorted({(q["workers"], q["conns"]) for s in sessions for q in s["points"] if q.get("tool", "closed") == "closed"})
            deltas = [{"name": n} for n in ("mde1", "mde2", "mde3", "t", "pct20")] if cmd == "eval-inject" else []
            sys.stdout.write(dump(eval_core(sessions, deltas, int(opt(a, "--reps", "200")), opt(a, "--seed", "eval"),
                                            int(opt(a, "--boot", "300")), int(opt(a, "--fp-reps", "100")), keys)))
            return 0
        raise Bad("未知のサブコマンド")
    except (Bad, base.InputError, ValueError, KeyError, OSError, json.JSONDecodeError) as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))

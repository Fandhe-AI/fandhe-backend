#!/usr/bin/env python3
"""層 3 の履歴から、緩やかな退行（変化点）を検知する。標準ライブラリのみ。`python3 -I` で起動する。

- 系列: 最新の Phase 基準より後の PASS の run だけを、同じ run 内の比（ratio_vs_base）で作る。
  VM の組が run ごとに別なので、run をまたいだ絶対値は比べない（設計 12.2）
- 規則: S=中央値の段差、C=片側 CUSUM。どちらかが悪化側で成立すれば FAIL（層 3 の合否とは別の信号）
- サブコマンド: detect / validate / eval。終了コード: 0 PASS / 1 FAIL（変化点あり）/ 2 BLOCKED・入力不正
- 設計: docs/design/bench-changepoint-detection.md
"""

import json
import math
import os
import random
import re
import statistics
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import regression_judge as rj  # noqa: E402

base = rj.base
Bad = rj.Bad
SCHEMA = "fandhe-bench-changepoint"
VERSION = 1
JUDGED = rj.JUDGED
VERDICTS = ("PASS", "FAIL", "BLOCKED")
EXIT = {"PASS": 0, "FAIL": 1, "BLOCKED": 2}
EXCLUDED = ("fail", "blocked", "inconclusive", "other_base", "same_as_base", "cell_invalid", "points_mismatch",
            "job_config_unreadable", "off_main")
RULES = ("S", "C")
ENTRY = re.compile(r"^[0-9]{8}-[0-9]{6}-[0-9a-f]{12}(-[0-9]+)?$")
# 暫定値。3 の A/A 評価（eval）で 1 系列あたりの偽陽性率 5% 以下になるよう較正した（設計書に根拠）
PARAMS = {"w": 3, "k": 0.5, "h_c": 4.0, "c_s": 3.5, "n_min": 4, "sigma_floor": 0.002}
MAX_JOB_BYTES = 65536


def sigma_from_mde(mde, floor):
    """MDE（= exp(Z·se)-1）から run の比の標準誤差 se を戻す。下限を設ける。"""
    return max(floor, math.log1p(mde) / base.Z_SUM)


def oriented(metric, ratio):
    """悪化を正にそろえた対数比。CPU/req は上がる方向、RPS は下がる方向が悪化。"""
    return math.log(ratio) if metric == "server_cpu_us_per_req" else -math.log(ratio)


def rule_s(xs, sg, p):
    """段差: 直近 w 点と、その前の w 点の中央値の差。戻り値: (差, しきい値) か、点が足りなければ None。"""
    w = p["w"]
    if len(xs) < 2 * w:
        return None
    d = statistics.median(xs[-w:]) - statistics.median(xs[-2 * w:-w])
    return d, p["c_s"] * statistics.median(sg[-2 * w:])


def rule_c(xs, sg, p):
    """片側 CUSUM（基準は Phase 基準 = 0）。戻り値: (統計量, しきい値)。"""
    s = 0.0
    for x, g in zip(xs, sg):
        s = max(0.0, s + x / g - p["k"])
    return s, p["h_c"]


def scan(xs, sg, p):
    """1 指標の系列に規則を当てる。戻り値: (悪化側の成立リスト, 改善側の成立リスト)。各要素 (rule, stat, threshold)。"""
    bad, good = [], []
    r = rule_s(xs, sg, p)
    if r:
        if r[0] > r[1]:
            bad.append(("S", r[0], r[1]))
        elif r[0] < -r[1]:
            good.append(("S", -r[0], r[1]))
    st, h = rule_c(xs, sg, p)
    if st >= h:
        bad.append(("C", st, h))
    return bad, good


# ---- 系列の構築 ----


def read_points(hdir, name):
    """履歴エントリの job-config.json の points。読めなければ None。"""
    f = os.path.join(hdir, name, "job-config.json")
    try:
        if os.path.islink(f) or not os.path.isfile(f) or os.path.getsize(f) > MAX_JOB_BYTES:
            return None
        with open(f, encoding="utf-8") as fh:
            v = json.load(fh).get("points")
        return v if isinstance(v, str) else None
    except (OSError, ValueError, AttributeError):
        return None


def cell_values(d, cell):
    """対象セルの指標ごとの (x, σ)。判定が両指標 PASS で値が正常なときだけ返す。"""
    w, c = (int(v) for v in cell.split(":"))
    cl = next((x for x in d.get("judged_cells", []) if x.get("workers") == w and x.get("conns") == c), None)
    if cl is None:
        return None
    out = {}
    for m in JUDGED:
        r = cl["metrics"][m]
        ratio, mde = r.get("ratio_vs_base"), r.get("mde")
        ok = (r.get("status") == "PASS" and isinstance(ratio, (int, float)) and isinstance(mde, (int, float))
              and not isinstance(ratio, bool) and not isinstance(mde, bool) and ratio > 0 and math.isfinite(ratio) and 0 <= mde < 10)
        if not ok:
            return None
        out[m] = (oriented(m, ratio), sigma_from_mde(mde, PARAMS["sigma_floor"]))
    return out


def build(items, hdir, cell, allowed):
    """履歴から系列を作る。戻り値: (点, 除外, phase エントリ名, 基準 SHA)。基準が無ければ点は空。"""
    pi = next((i for i in range(len(items) - 1, -1, -1) if items[i][1].get("phase_base")), None)
    if pi is None:
        return [], [], None, None
    pname, pd = items[pi]
    sha = pd["commits"]["cur"]
    ref_points = read_points(hdir, pname)
    points, excluded = [], []
    for name, d in items[pi + 1:]:
        v, cm = d["verdict"], d["commits"]
        reason = {"FAIL": "fail", "BLOCKED": "blocked", "INCONCLUSIVE": "inconclusive"}.get(v)
        if reason is None and cm.get("base") != sha:
            reason = "other_base"
        if reason is None and cm["cur"] == sha:
            reason = "same_as_base"
        if reason is None and allowed is not None and cm["cur"] not in allowed:
            reason = "off_main"
        if reason is None:
            pts = read_points(hdir, name)
            reason = "job_config_unreadable" if pts is None or ref_points is None else (
                "points_mismatch" if pts != ref_points else None)
        vals = cell_values(d, cell) if reason is None else None
        if reason is None and vals is None:
            reason = "cell_invalid"
        if reason:
            excluded.append({"entry": name, "reason": reason})
        else:
            points.append({"entry": name, "cur": cm["cur"],
                           "x": {m: vals[m][0] for m in JUDGED}, "sigma": {m: vals[m][1] for m in JUDGED}})
    return points, excluded, pname, sha


def detect(hdir, cell, allowed, p=PARAMS):
    items = rj.load_history(hdir)
    out = {"schema": SCHEMA, "version": VERSION, "layer": 3, "phase_base_entry": None, "base_sha": None,
           "cell": cell, "points": [], "detections": [], "improvements": [], "excluded": [],
           "params": {k: p[k] for k in sorted(p)}}

    def fin(verdict, reason):
        out.update({"verdict": verdict, "exit_code": EXIT[verdict], "reason": reason})
        return out

    if not items:
        return fin("BLOCKED", "insufficient_history")
    last = items[-1][1]
    if last["verdict"] == "BLOCKED":  # 専有機が使えないときは合否を出さない
        return fin("BLOCKED", last["reason"])
    pts, exc, pname, sha = build(items, hdir, cell, allowed)
    out.update({"points": pts, "excluded": exc, "phase_base_entry": pname, "base_sha": sha})
    if len(pts) < p["n_min"]:
        return fin("BLOCKED", "insufficient_history")
    for m in JUDGED:
        xs, sg = [q["x"][m] for q in pts], [q["sigma"][m] for q in pts]
        bad, good = scan(xs, sg, p)
        for key, lst in (("detections", bad), ("improvements", good)):
            for rule, stat, h in lst:
                out[key].append({"metric": m, "rule": rule, "at_entry": pts[-1]["entry"], "stat": stat, "threshold": h})
    return fin("FAIL" if out["detections"] else "PASS", "none")


# ---- 検証（許可リスト）----

TOP = {"schema", "version", "layer", "verdict", "exit_code", "reason", "phase_base_entry", "base_sha", "cell", "points",
       "detections", "improvements", "excluded", "params"}


def finite(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def validate_changepoint(d):
    if not isinstance(d, dict) or set(d) - TOP:
        raise Bad("未知のキー")
    if d.get("schema") != SCHEMA or d.get("version") != VERSION or d.get("layer") != 3:
        raise Bad("schema/version/layer 不一致")
    v = d.get("verdict")
    if v not in VERDICTS or d.get("exit_code") != EXIT[v]:
        raise Bad("verdict と exit_code が不整合")
    if (v == "BLOCKED") != (d.get("reason") in rj.REASONS[:-1]) or (v != "BLOCKED" and d.get("reason") != "none"):
        raise Bad("reason が不正")
    if not (isinstance(d.get("cell"), str) and rj.CELL.match(d["cell"])):
        raise Bad("cell が不正")
    if d.get("phase_base_entry") is not None and not ENTRY.match(str(d["phase_base_entry"])):
        raise Bad("phase_base_entry が不正")
    if d.get("base_sha") is not None and not rj.SHA.match(str(d["base_sha"])):
        raise Bad("base_sha が不正")
    pts = d.get("points")
    if not isinstance(pts, list):
        raise Bad("points が不正")
    for q in pts:
        if (not isinstance(q, dict) or set(q) != {"entry", "cur", "x", "sigma"} or not ENTRY.match(str(q["entry"]))
                or not rj.SHA.match(str(q["cur"]))):
            raise Bad("points の要素が不正")
        for k in ("x", "sigma"):
            if not isinstance(q[k], dict) or set(q[k]) != set(JUDGED) or not all(finite(x) for x in q[k].values()):
                raise Bad("points.%s が不正" % k)
    names = {q["entry"] for q in pts}
    for key in ("detections", "improvements"):
        lst = d.get(key)
        if not isinstance(lst, list):
            raise Bad("%s が不正" % key)
        for e in lst:
            if (not isinstance(e, dict) or set(e) != {"metric", "rule", "at_entry", "stat", "threshold"}
                    or not all(isinstance(e[k], str) for k in ("metric", "rule", "at_entry"))
                    or e["metric"] not in JUDGED or e["rule"] not in RULES or e["at_entry"] not in names
                    or not finite(e["stat"]) or not finite(e["threshold"])):
                raise Bad("%s の要素が不正" % key)
    if not isinstance(d.get("excluded"), list) or not isinstance(d.get("params"), dict):
        raise Bad("excluded/params が不正")
    for e in d["excluded"]:
        if (not isinstance(e, dict) or set(e) != {"entry", "reason"} or not ENTRY.match(str(e["entry"]))
                or not isinstance(e["reason"], str) or e["reason"] not in EXCLUDED):
            raise Bad("excluded の要素が不正")
    if not all(finite(x) for x in d["params"].values()):
        raise Bad("params が不正")
    if v in ("PASS", "FAIL") and len(pts) < d["params"].get("n_min", 1 << 30):
        raise Bad("点数が足りない PASS/FAIL は不可（丸め禁止）")
    if (v == "FAIL") != bool(d["detections"]):
        raise Bad("FAIL と detections が不整合")
    if v == "BLOCKED" and d["detections"]:
        raise Bad("BLOCKED に detections は付けない")
    if rj.HOSTLIKE.search(json.dumps(d)):
        raise Bad("ホスト名・IP・ホームのパスらしき文字列を含む")
    return True


# ---- 検知力の評価（GCP を使わない。seed 固定で決定的）----

L = 10
STEP_AT = 4  # 0 始まり。5 点目から段差
RAMP_AT = 2  # 3 点目から積み上げ
RAMPS = (0.005, 0.01)
REAL = {"real_inject5": (1.0658, 0.937), "real_inject20": (1.193, 0.8379)}
EVAL_BOOT = 100
POOL = 200
BATCHES = 10


def load_source(path):
    if path.endswith(".jsonl"):
        return base.load_sessions(path)
    return json.loads(base.load_json_file(path))["sessions"]


def make_pool(sessions, rng, n):
    """A/A2 を run 内で復元抽出し、無変化の 1 run 分（x と σ）を n 個作る。"""
    ok = [s for s in sessions if rj.session_ok(s)]
    for m in JUDGED:
        for arm in ("A", "A2"):
            k = len(rj.vals(ok, arm, "closed", 1, 256, m)[0])
            if k < rj.MIN_SESSIONS:
                raise Bad("評価に使える 1x256 の %s セッションが %d 件で、%d 件に満たない（%s）" % (arm, k, rj.MIN_SESSIONS, m))
    pool, tries = [], 0
    while len(pool) < n:
        tries += 1
        if tries > n * 100:
            raise Bad("A/A2 の復元抽出で無変化の点を作れない")
        rs = rj.resample(sessions, rng)
        pt = {}
        for m in JUDGED:
            a, _ = rj.vals(rs, "A", "closed", 1, 256, m)
            a2, _ = rj.vals(rs, "A2", "closed", 1, 256, m)
            if len(a) < rj.MIN_SESSIONS or len(a2) < rj.MIN_SESSIONS:
                break
            mm = min(max(2, len(a) // 2), len(a), len(a2))
            se = base.se_log_ratio(a, a2, mm, rng, EVAL_BOOT)
            pt[m] = (oriented(m, statistics.median(a2) / statistics.median(a)), max(PARAMS["sigma_floor"], se))
        if len(pt) == len(JUDGED):
            pool.append(pt)
    return pool


def degrade(m, delta):
    """比に δ の悪化を掛けたときの、向きをそろえた対数比の増分。"""
    return math.log1p(delta) if m == "server_cpu_us_per_req" else -math.log1p(-delta)


def first_hit(series, start, p):
    """点が start+1 以上になった prefix から順に当て、最初の成立 (点数, 規則集合) を返す。無ければ None。"""
    for n in range(max(p["n_min"], start + 1), len(series) + 1):
        rules = set()
        for m in JUDGED:
            xs, sg = [q[m][0] for q in series[:n]], [q[m][1] for q in series[:n]]
            rules |= {r for r, _, _ in scan(xs, sg, p)[0]}
        if rules:
            return n, rules
    return None


def single_run_hit(series, start):
    """比較用: 既存の 1 run 判定（累積予算 2.5% の点推定）が最初に超える点数。"""
    for n in range(start + 1, len(series) + 1):
        q = series[n - 1]
        if any((math.expm1(q[m][0]) if m == "server_cpu_us_per_req" else -math.expm1(-q[m][0])) > rj.BUDGET_CUM
               for m in JUDGED):
            return n
    return None


def inject(series, kind, arg, start):
    out = []
    for i, q in enumerate(series):
        if i < start:
            out.append(q)
            continue
        nq = {}
        for m in JUDGED:
            x, g = q[m]
            if kind == "step":
                x += degrade(m, arg)
            elif kind == "ramp":
                x += degrade(m, arg * (i - start + 1))
            else:  # 実測の比（CPU/req 比, RPS 比）
                cpu, rps = arg
                x += oriented(m, cpu if m == "server_cpu_us_per_req" else rps)
            nq[m] = (x, g)
        out.append(nq)
    return out


def run_eval(sources, reps, seed, p=PARAMS):
    rng = random.Random(seed)
    pools = [make_pool(s, rng, POOL) for s in sources]

    def draw():
        return [rng.choice(rng.choice(pools)) for _ in range(L)]

    res = {"schema": "fandhe-bench-changepoint-eval/v1", "series_length": L, "reps": reps, "seed": seed,
           "sources": len(sources), "params": {k: p[k] for k in sorted(p)}, "null": {}, "inject": {}}
    per, fp, by = [], 0, {"S": 0, "C": 0}
    scen = {}
    for b in range(BATCHES):
        bf = 0
        for _ in range(reps // BATCHES):
            s = draw()
            h = first_hit(s, 0, p)
            if h:
                fp += 1
                bf += 1
                for r in h[1]:
                    by[r] += 1
            for name, (kind, arg, start) in scenarios(s).items():
                scen.setdefault(name, {"trials": 0, "detected": 0, "delays": [], "S": 0, "C": 0, "single": 0,
                                       "single_delays": []})
                t = scen[name]
                inj = inject(s, kind, arg, start)
                t["trials"] += 1
                hit = first_hit(inj, start, p)
                if hit:
                    t["detected"] += 1
                    t["delays"].append(hit[0] - start)
                    for r in hit[1]:
                        t[r] += 1
                sh = single_run_hit(inj, start)
                if sh:
                    t["single"] += 1
                    t["single_delays"].append(sh - start)
        per.append(bf / (reps // BATCHES))
    n = (reps // BATCHES) * BATCHES
    res["null"] = {"series": n, "fail": fp, "fp_rate": fp / n, "by_rule": by,
                   "fp_rate_per_batch": [round(x, 4) for x in per]}
    for name, t in scen.items():
        res["inject"][name] = {
            "trials": t["trials"], "detected": t["detected"], "rate": t["detected"] / t["trials"],
            "median_delay": statistics.median(t["delays"]) if t["delays"] else None,
            "by_rule": {"S": t["S"], "C": t["C"]},
            "single_run_budget_rate": t["single"] / t["trials"],
            "single_run_median_delay": statistics.median(t["single_delays"]) if t["single_delays"] else None}
    return res


def scenarios(series):
    """系列ごとの注入。MDE・T はその系列の σ の中央値から換算する。"""
    mde = math.expm1(base.Z_SUM * statistics.median(q["server_cpu_us_per_req"][1] for q in series))
    t = base.ceil_step(base.GO_FACTOR * mde)
    sc = {"step_mde": ("step", mde, STEP_AT), "step_budget_2.5pct": ("step", rj.BUDGET_CUM, STEP_AT),
          "step_t_half": ("step", t / 2, STEP_AT), "step_t": ("step", t, STEP_AT)}
    for r in RAMPS:
        sc["ramp_%gpct_per_run" % (r * 100)] = ("ramp", r, RAMP_AT)
    for n, v in REAL.items():
        sc[n] = ("real", v, STEP_AT)
    return sc


# ---- CLI ----


def opts(args, name):
    return [args[i + 1] for i, a in enumerate(args) if a == name and i + 1 < len(args)]


def main(argv):
    if len(argv) < 2:
        sys.stderr.write("使い方: changepoint.py detect|validate|eval ...\n")
        return 2
    cmd, a = argv[1], argv[2:]
    try:
        if cmd == "detect":
            hdir, outp = rj.req(a, "--dir"), rj.req(a, "--out")
            cell = rj.opt(a, "--cell", "1:256")
            if not rj.CELL.match(cell):
                raise Bad("--cell は <workers>:<conns>")
            allowed = None
            af = rj.opt(a, "--allowed-commits")
            if af is not None:
                allowed = set(base.load_json_file(af).split())
                if not all(rj.SHA.match(x) for x in allowed):
                    raise Bad("--allowed-commits は 40 桁 SHA の列")
            v = detect(hdir, cell, allowed)
            validate_changepoint(v)
            tmp = outp + ".tmp"
            with open(tmp, "w") as f:
                f.write(rj.dump(v))
            os.replace(tmp, outp)
            sys.stderr.write("変化点検知: %s（%s、点 %d）\n" % (v["verdict"], v["reason"], len(v["points"])))
            return v["exit_code"]
        if cmd == "validate":
            validate_changepoint(json.loads(base.load_json_file(rj.req(a, "--input"))))
            return 0
        if cmd == "eval":
            srcs = [load_source(x) for x in opts(a, "--input")]
            if not srcs:
                raise Bad("--input が必要")
            reps = int(rj.opt(a, "--reps", "1000"))
            if reps < BATCHES:
                raise Bad("--reps が小さすぎる")
            sys.stdout.write(rj.dump(run_eval(srcs, reps, rj.opt(a, "--seed", "eval1145"))))
            return 0
        raise Bad("未知のサブコマンド")
    except (Bad, base.InputError, ValueError, KeyError, TypeError, OSError, json.JSONDecodeError) as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))

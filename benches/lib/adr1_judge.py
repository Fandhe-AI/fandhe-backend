#!/usr/bin/env python3
"""ADR-1（docs/design/world-fastest-benchmark-definition.md）8.1 節の判定手順の解析（イシュー #1237）。入口は benches/adr1-judge.sh。

- preflight: 事前のスイープ（baseline_2host.py の結果 JSON）から、P = c=256・Q = c=512 の飽和 4 条件を実装・セルごとに評価する
- judge:     `baseline_2host.py drive --sessions N` のセッション（client-<k>.out / server-<k>.log）と事前のスイープから
             組み合わせ（セル）ごとの判定と全体の判定を出す。除外は条件 1（固定 CPU の最小コア busy >= 95%）と条件 4（エラー 0）だけ
- render:    結果 JSON から Markdown を標準出力へ出す（数値は JSON から生成し手で写さない）
- 系統: fandhe（対象）・fandhe-aa（同一バイナリの番兵）・actix（比較先）。T は番兵と対象の A/A（aa_mde_v2.py の規則・B なし）で求める
- 終了コード: 0 PASS / 1 FAIL / 2 BLOCKED / 4 入力不正・使い方の誤り・機密混入（`bench-p95-criteria.md` の PASS/FAIL/BLOCKED に合わせる。
  INCONCLUSIVE は本手順では生じない）
- 未飽和・欠測・BLOCKED を PASS にしない（フェイルクローズ）。標準ライブラリのみ。
"""
import argparse
import hashlib
import json
import math
import random
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import aa_mde as base  # noqa: E402
import aa_mde_v2 as v2  # noqa: E402
import baseline_2host as bl  # noqa: E402
import loadgen_ceiling as lgc  # noqa: E402

SCHEMA = "adr1-judge/v1"
TARGET, SENTINEL, REFERENCE = "fandhe", "fandhe-aa", "actix"
CELLS = ("small-ka", "large-ka", "small-rc", "large-rc")
SIZE_AXIS = {"small": "plaintext_small", "large": "json_headers_kb"}
LIFE_AXIS = {"ka": "keep_alive", "rc": "reconnect_each"}
P_CONNS, Q_CONNS = 256, 512
N_MIN = 20  # 系統あたりの採用セッション数の下限（8.1 節 手順 2・4）
MIN_CORE_MIN = 95.0  # 条件 1
LOADGEN_MAX = 70.0
T_RECHECK = 0.05  # 10 章: T がこれを超えたら再検討
METRICS = (("rps", "higher"), ("cpu_us", "lower"))
EXIT = {"PASS": 0, "FAIL": 1, "BLOCKED": 2}
EXIT_INPUT = 4


class InputFail(Exception):
    pass


def sha256_of(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


# --- 事前のスイープ（手順 1） ---------------------------------------------------------------


def eval_conditions(p, q):
    """P（c=256）と Q（c=512）の点から飽和 4 条件を評価する。p・q は rps / server_cpu_pct / loadgen_cpu_pct / non_2xx / conn_errors を持つ。"""
    try:
        growth = (q["rps"] / p["rps"] - 1.0) * 100.0
        errs = p["non_2xx"] + p["conn_errors"] + q["non_2xx"] + q["conn_errors"]
        lg = max(p["loadgen_cpu_pct"], q["loadgen_cpu_pct"])
        srv = p["server_cpu_pct"]
        if srv is None or lg is None:
            raise TypeError("欠測")
    except (KeyError, TypeError, ZeroDivisionError):
        return {"status": "missing", "reasons": ["sweep の点に必要な値が無い"], "conditions": {}}
    conds = {
        "server_cpu": {"value": srv, "threshold": MIN_CORE_MIN, "op": "ge", "met": srv >= MIN_CORE_MIN},
        "rps_growth": {"value": round(growth, 2), "threshold": 3.0, "op": "lt", "met": growth < 3.0},
        "loadgen_cpu": {"value": lg, "threshold": LOADGEN_MAX, "op": "lt", "met": lg < LOADGEN_MAX},
        "errors": {"value": errs, "threshold": 0, "op": "eq", "met": errs == 0},
    }
    unmet = [k for k, c in conds.items() if not c["met"]]
    return {"status": "unsaturated" if unmet else "saturated", "reasons": unmet, "conditions": conds}


def preflight(doc):
    """baseline_2host.py の結果 JSON から (実装, セル) ごとに P=256・Q=512 の 4 条件を評価する。
    条件 1・4 は P の点の値（エラーは P と Q の合算）、条件 2・3 はこの事前のスイープでだけ評価する（8.1 節）。"""
    out = {}
    for case in doc.get("cases", []):
        # M5 の healthy 行も metric=M1 で同じ軸を持つため、2 台構成の M1 のケース id（m1-）に限る
        if case.get("metric") != "M1" or not str(case.get("id", "")).startswith("m1-") or case.get("target") not in (TARGET, REFERENCE):
            continue
        axes = case.get("axes") or {}
        cell = None
        for c in CELLS:
            s, lf = c.split("-")
            if axes.get("response_size") == SIZE_AXIS[s] and axes.get("connection_lifetime") == LIFE_AXIS[lf]:
                cell = c
        if cell is None:
            continue
        pts = {p.get("connections"): p for p in case.get("sweep") or []}
        if P_CONNS not in pts or Q_CONNS not in pts:
            ent = {"status": "missing", "reasons": ["sweep に c=%d・c=%d の点が無い" % (P_CONNS, Q_CONNS)], "conditions": {}}
        else:
            ent = eval_conditions(pts[P_CONNS], pts[Q_CONNS])
        ent["rps_by_conns"] = {str(c): pt.get("rps") for c, pt in sorted(pts.items()) if isinstance(c, int)}
        out[(case["target"], cell)] = ent
    return out


def preflight_from_logs(run_dir):
    """事前のスイープの生ログ（baseline_2host.py drive の通常モードの client-<n>.out / server-<n>.log）から直接評価する。
    各点は `baseline_2host.aggregate`（3 窓の中央値）で、結果 JSON の組み立て（build.json・環境マニフェスト）を要しない。"""
    d = Path(run_dir)
    clients = sorted(d.glob("client-*.out"))
    if not clients:
        raise InputFail("スイープの client-<n>.out が無い")
    pts_by, cpu, proc, raws, pinned, cmetas, smetas = {}, [], [], [], None, [], []
    for cp in clients:
        sp = d / ("server-%s.log" % cp.stem.split("-", 1)[1])
        if not sp.is_file():
            raise InputFail("%s の組の server ログが無い" % cp.name)
        c, s = bl.parse_log(cp), bl.parse_log(sp)
        sm = [m for m in s["META"] if m.get("kind") == "server"]
        cm = [m for m in c["META"] if m.get("kind") == "client"]
        done = [m for m in c["META"] if m.get("kind") == "client_done"]
        if len(sm) != 1 or len(cm) != 1 or len(done) != 1:
            raise InputFail("%s: server META・client META・client_done がそれぞれちょうど 1 件必要（未完了のスイープか）" % cp.name)
        cmetas.append(cm[0])
        smetas.append(sm[0])
        pinned = ["cpu%d" % x for x in bl.parse_cpus(sm[0]["cpus"])]
        cpu += s["CPU"]
        proc += s["PROC"]
        for pt in c["POINT"]:
            bl.clean(pt)
            if pt["model"] == "closed":
                pts_by.setdefault((pt["impl"], "%s-%s" % (pt["size"], pt["life"]), pt["conns"]), []).append(pt)
        raws += [{"path": f.name, "sha256": sha256_of(f), "bytes": f.stat().st_size} for f in (cp, sp)]
    agg = {k: bl.aggregate(v, cpu, proc, pinned, k[0]) for k, v in pts_by.items()}
    out = {}
    for impl in (TARGET, REFERENCE):
        for cell in CELLS:
            p, q = agg.get((impl, cell, P_CONNS)), agg.get((impl, cell, Q_CONNS))
            if p is None or q is None:
                ent = {"status": "missing", "reasons": ["スイープに c=%d・c=%d の点が無い" % (P_CONNS, Q_CONNS)], "conditions": {}}
            else:
                conv = lambda x: {"rps": x["rps"], "server_cpu_pct": x["server_cpu"], "loadgen_cpu_pct": x["loadgen_cpu"],  # noqa: E731
                                  "non_2xx": x["non_2xx"], "conn_errors": x["conn_errors"]}
                ent = eval_conditions(conv(p), conv(q))
            ent["rps_by_conns"] = {str(k[2]): v["rps"] for k, v in sorted(agg.items()) if k[0] == impl and k[1] == cell}
            out[(impl, cell)] = ent
    return out, raws, collect_meta(cmetas, smetas)


def collect_meta(cmetas, smetas):
    """ログの META から来歴・構成を集める。値は系統・スライスをまたいで 1 通りでなければならない（検査は check_provenance）。"""
    return {
        "server_cpus": sorted({m["cpus"] for m in smetas}),
        "server_machine_type": sorted({str(m.get("machine_type")) for m in smetas}),
        "client_machine_type": sorted({str(m.get("machine_type")) for m in cmetas}),
        "oha_version": sorted({str(m.get("oha_version")) for m in cmetas}),
        "commit": sorted({str(m.get("commit")) for m in cmetas}),
        "duration_s": sorted({m["args"].get("duration_s") for m in cmetas}),
        "warmup_s": sorted({m["args"].get("warmup_s") for m in cmetas}),
        "conns": sorted({str(m["args"].get("conns")) for m in cmetas}),
        "dirty": sorted({bool(m.get("dirty")) for m in cmetas}),
    }


EXPECT_CPUS = "1,2"
COMPARED = ("server_cpus", "server_machine_type", "client_machine_type", "oha_version", "commit", "duration_s", "warmup_s")


def check_provenance(sess_env, sweep_env, build_info, allow_dirty):
    """同じ VM 組・同じ版・同じ構成（8.1 節 手順 1・2）であることを確かめる。確認できない・食い違うときは判定を拒否する。"""
    for k in ("server_cpus", "server_machine_type", "client_machine_type", "oha_version", "commit", "duration_s", "warmup_s", "dirty"):
        if len(sess_env[k]) != 1:
            raise InputFail("セッションのスライス間で %s が一致しない: %s" % (k, sess_env[k]))
    if sess_env["server_cpus"] != [EXPECT_CPUS]:
        raise InputFail("サーバの固定 CPU が %s でない: %s" % (EXPECT_CPUS, sess_env["server_cpus"]))
    if sess_env["conns"] != [str(P_CONNS)]:
        raise InputFail("セッションの接続数が c=%d 固定でない: %s" % (P_CONNS, sess_env["conns"]))
    if not (len(sess_env["commit"][0]) == 40 and all(ch in "0123456789abcdef" for ch in sess_env["commit"][0])):
        raise InputFail("commit が 40 桁の SHA でない")
    if sess_env["dirty"] != [False] and not allow_dirty:
        raise InputFail("作業ツリーが dirty の記録がある（--allow-dirty で明示したときだけ受け付ける）")
    if sweep_env is not None:
        for k in COMPARED:
            if k in sweep_env and sweep_env[k] != sess_env[k]:
                raise InputFail("事前のスイープとセッションで %s が一致しない（スイープ %s、セッション %s）" % (k, sweep_env[k], sess_env[k]))
        if sweep_env.get("dirty") not in (None, [False]) and not allow_dirty:
            raise InputFail("事前のスイープの作業ツリーが dirty の記録がある")
    if build_info is not None and build_info.get("commit") != sess_env["commit"][0]:
        raise InputFail("ビルドの commit（%s）が計測の commit と一致しない" % build_info.get("commit"))


# --- セッションの読み込み -------------------------------------------------------------------


def load_sessions(run_dir):
    """client-<k>.out と server-<k>.log の組から、POINT ごとの値を作る。窓の統計は baseline_2host.window_stats と同じ
    （両端 1 秒を削る）。サンプルが足りない点は値を None にして残し、除外理由 `no_cpu_samples` で落とす。"""
    d = Path(run_dir)
    clients = sorted(d.glob("client-*.out"))
    if not clients:
        raise InputFail("client-<n>.out が無い")
    recs, raws, cmetas, smetas = [], [], [], []
    for cp in clients:
        k = cp.stem.split("-", 1)[1]
        sp = d / ("server-%s.log" % k)
        if not sp.is_file():
            raise InputFail("server-%s.log が無い" % k)
        c, s = bl.parse_log(cp), bl.parse_log(sp)
        cm = [m for m in c["META"] if m.get("kind") == "client"]
        done = [m for m in c["META"] if m.get("kind") == "client_done"]
        sm = [m for m in s["META"] if m.get("kind") == "server"]
        if len(cm) != 1 or len(done) != 1 or len(sm) != 1:
            raise InputFail("client-%s.out / server-%s.log の META が揃っていない（未完了のスライスか）" % (k, k))
        if int((cm[0].get("args") or {}).get("sessions", 0)) <= 0:
            raise InputFail("client-%s.out はセッションモード（--sessions）の出力でない" % k)
        cmetas.append(cm[0])
        smetas.append(sm[0])
        pinned = ["cpu%d" % x for x in bl.parse_cpus(sm[0]["cpus"])]
        for pt in c["POINT"]:
            bl.clean(pt)
            if pt["model"] != "closed":
                raise InputFail("閉ループ以外の POINT がある")
            if pt["conns"] != P_CONNS:
                raise InputFail("c=%d 以外の POINT がある（c=%d）" % (P_CONNS, pt["conns"]))
            ws = bl.window_stats(s["CPU"], s["PROC"], pt["impl"], pt["t0_ms"], pt["t1_ms"], pinned)
            rec = {"impl": pt["impl"], "cell": "%s-%s" % (pt["size"], pt["life"]), "session": pt["round"], "slice": k,
                   "conns": pt["conns"], "rps": pt["rps"], "non_2xx": pt["non_2xx"], "conn_errors": pt["conn_errors"],
                   "lg_cpu_pct": pt.get("lg_cpu_pct"), "min_core_pct": None, "cpu_us": None, "pinned_cpu_us": None}
            if ws is not None:
                rec["min_core_pct"] = ws["min_core_pct"]
                if pt["rps"] > 0:
                    rec["cpu_us"] = ws["busy_all_jiffies"] / bl.CLK * 1e6 / (pt["rps"] * ws["dt_s"])
                    rec["pinned_cpu_us"] = ws["pinned_busy_jiffies"] / bl.CLK * 1e6 / (pt["rps"] * ws["dt_s"])
            recs.append(rec)
        raws += [{"path": f.name, "sha256": sha256_of(f), "bytes": f.stat().st_size} for f in (cp, sp)]
    seen = set()
    for r in recs:
        key = (r["impl"], r["cell"], r["session"])
        if key in seen:
            raise InputFail("同じ (実装, セル, セッション) の記録が重複: %s" % (key,))
        seen.add(key)
    return recs, raws, collect_meta(cmetas, smetas)


# --- 除外（手順 4） -------------------------------------------------------------------------


def exclusion_reason(r):
    """条件 1（固定 CPU の最小コア busy >= 95%）と条件 4（非 2xx と接続エラー 0）だけで判定する。理由は 1 つ（先に当たったもの）。"""
    if r["min_core_pct"] is None or r["cpu_us"] is None:
        return "no_cpu_samples"
    if r["non_2xx"] + r["conn_errors"] > 0:
        return "errors"
    if r["min_core_pct"] < MIN_CORE_MIN:
        return "server_cpu_below_95"
    if r["rps"] <= 0:
        return "no_requests"
    return None


def split_arm(recs, impl, cell):
    adopted, excluded = [], []
    for r in sorted((x for x in recs if x["impl"] == impl and x["cell"] == cell), key=lambda x: x["session"]):
        why = exclusion_reason(r)
        if why:
            excluded.append({"session": r["session"], "reason": why, "min_core_pct": r["min_core_pct"], "rps": r["rps"],
                             "non_2xx": r["non_2xx"], "conn_errors": r["conn_errors"]})
        else:
            adopted.append(r)
    return adopted, excluded


# --- T（手順 3。aa_mde_v2.py の規則・B なし） ----------------------------------------------


def derive_t(a, b, seed, boot, fp_reps):
    """a=対象、b=番兵の値（採用順）。T0 = ceil_0.5%(3 x MDE)、偽陽性率（比が T 以上になる率）<= 5% になるまで 0.5% ずつ上げ、
    T0 の 3 倍を超えたら判定不能。評価段 n は STAGES_N のうち採用数以下で最大のもの。"""
    avail = min(len(a), len(b))
    stages = [n for n in base.STAGES_N if n <= avail]
    if not stages:
        return {"verdict": "insufficient", "n_a": len(a), "n_b": len(b)}
    n = stages[-1]
    a, b = a[:n], b[:n]
    m = min(max(2, n // 2), len(a), len(b))
    st = base.stage_stats(a, b, "%s:stage" % seed, boot, m)
    t0 = base.ceil_step(base.GO_FACTOR * st["mde"])
    t, verdict = t0, "undetermined"
    while t <= t0 * v2.T_MAX_FACTOR + 1e-9:
        if v2.ratio_ge_t_rate(a, b, m, t, "%s:fp:%.4f" % (seed, t), fp_reps) <= v2.FP_LIMIT:
            verdict = "determined"
            break
        t += base.T_STEP
    return {"verdict": verdict, "t": round(t, 4) if verdict == "determined" else None, "t0": round(t0, 4), "n": n, "m": m,
            "ratio_a2_over_a": st["ratio"], "mde": st["mde"], "ci95": st["ci95"]}


# --- セルと全体の判定（手順 5・6） ----------------------------------------------------------


def judge_cell(cell, recs, pre, seed, boot, fp_reps):
    res = {"cell": cell, "preflight": {}, "arms": {}, "t": {}, "ratios": None, "verdict": None, "reason_code": None, "reasons": []}
    for impl in (TARGET, REFERENCE):
        res["preflight"][impl] = pre.get((impl, cell), {"status": "missing", "reasons": ["事前のスイープにこのセルが無い"], "conditions": {}})
    arms = {}
    for impl in (TARGET, SENTINEL, REFERENCE):
        adopted, excluded = split_arm(recs, impl, cell)
        arms[impl] = adopted
        counts = {}
        for e in excluded:
            counts[e["reason"]] = counts.get(e["reason"], 0) + 1
        res["arms"][impl] = {"sessions": len(adopted) + len(excluded), "adopted": len(adopted), "excluded_count": len(excluded),
                             "excluded_by_reason": counts, "excluded": excluded,
                             "median_rps": statistics.median([r["rps"] for r in adopted]) if adopted else None,
                             "median_cpu_us": statistics.median([r["cpu_us"] for r in adopted]) if adopted else None,
                             "median_min_core_pct": statistics.median([r["min_core_pct"] for r in adopted]) if adopted else None}
    pf = res["preflight"]
    peaks = {}
    for impl in (TARGET, REFERENCE):
        vals = [v for v in (pf[impl].get("rps_by_conns") or {}).values() if isinstance(v, (int, float))]
        peaks[impl] = max(vals) if vals else None
    res["sweep_peak"] = {"fandhe_rps": peaks[TARGET], "actix_rps": peaks[REFERENCE],
                         "ratio": peaks[TARGET] / peaks[REFERENCE] if peaks[TARGET] and peaks[REFERENCE] else None,
                         "note": "事前のスイープ（c=64〜512）の最大 RPS 同士の比。単発値で区間なし（8.1 節 手順 7）"}
    # 手順 1: fandhe 側の欠落・未飽和は BLOCKED、比較先 actix の未飽和は対象外（8.3 節）。BLOCKED を優先する
    if pf[TARGET]["status"] == "missing" or pf[REFERENCE]["status"] == "missing":
        return _fin(res, "BLOCKED", "preflight_missing", "事前のスイープに必要な点が無い")
    if pf[TARGET]["status"] == "unsaturated":
        return _fin(res, "BLOCKED", "unsaturated", "fandhe が事前のスイープで飽和 4 条件を満たさない: %s" % ",".join(pf[TARGET]["reasons"]))
    if pf[REFERENCE]["status"] == "unsaturated":
        res["in_scope"] = False
        return _fin(res, "OUT_OF_SCOPE", "reference_unsaturated", "比較先 actix が事前のスイープで未飽和（%s）のため対象外" % ",".join(pf[REFERENCE]["reasons"]))
    res["in_scope"] = True
    short = [i for i in (TARGET, SENTINEL, REFERENCE) if len(arms[i]) < N_MIN]
    if short:
        return _fin(res, "BLOCKED", "unsaturated", "採用セッションが %d 未満の系統: %s（条件 1・4 による除外後）" % (N_MIN, ",".join(
            "%s=%d" % (i, len(arms[i])) for i in short)))
    for metric, _ in METRICS:
        key = "rps" if metric == "rps" else "cpu_us"
        res["t"][metric] = derive_t([r[key] for r in arms[TARGET]], [r[key] for r in arms[SENTINEL]], "%s:%s:%s" % (seed, cell, metric), boot, fp_reps)
    undetermined = [m for m, t in res["t"].items() if t["verdict"] != "determined"]
    if undetermined:
        return _fin(res, "BLOCKED", "mde_stale", "T が判定不能の指標: %s（番兵 A/A の偽陽性率が 5%% 以下にならない）" % ",".join(undetermined))
    t_used = max(t["t"] for t in res["t"].values())
    res["t_used"] = t_used
    res["t_exceeds_5pct"] = t_used > T_RECHECK
    f_rps, a_rps = [r["rps"] for r in arms[TARGET]], [r["rps"] for r in arms[REFERENCE]]
    f_cpu, a_cpu = [r["cpu_us"] for r in arms[TARGET]], [r["cpu_us"] for r in arms[REFERENCE]]
    rps_r = statistics.median(f_rps) / statistics.median(a_rps)
    cpu_r = statistics.median(f_cpu) / statistics.median(a_cpu)
    rng = random.Random("%s:%s:ci" % (seed, cell))
    res["ratios"] = {
        "rps_fandhe_over_actix": rps_r, "rps_ci95": list(base.boot_ci(a_rps, f_rps, rng, boot)),
        "cpu_us_fandhe_over_actix": cpu_r, "cpu_us_ci95": list(base.boot_ci(a_cpu, f_cpu, rng, boot)),
        "rps_threshold_min": 1 - t_used, "cpu_us_threshold_max": 1 + t_used,
        "note": "区間は参考。判定は比と目標の比較だけで、区間が 1 を除くかは使わない（8.1 節 手順 6）"}
    ok_rps, ok_cpu = rps_r >= 1 - t_used, cpu_r <= 1 + t_used
    if ok_rps and ok_cpu:
        return _fin(res, "PASS", None, "RPS 比 %.4f >= %.4f かつ CPU/req 比 %.4f <= %.4f" % (rps_r, 1 - t_used, cpu_r, 1 + t_used))
    bad = [n for n, ok in (("rps", ok_rps), ("cpu_us", ok_cpu)) if not ok]
    return _fin(res, "FAIL", "target_missed", "目標未達: %s（RPS 比 %.4f、CPU/req 比 %.4f、T=%.3f）" % (",".join(bad), rps_r, cpu_r, t_used))


def _fin(res, verdict, code, reason):
    res["verdict"], res["reason_code"] = verdict, code
    res["reasons"].append(reason)
    res.setdefault("in_scope", verdict != "OUT_OF_SCOPE")
    return res


def overall(cells, run_blocked):
    """FAIL が 1 つでもあれば FAIL、無くて BLOCKED が 1 つでもあれば BLOCKED、対象セルが 1 つ以上でその全部が PASS のときだけ PASS。
    対象セルが 0 なら PASS にせず BLOCKED（unsaturated）。生成機の上限（loadgen_limit）に当たったら回全体を BLOCKED にする。"""
    vs = {c["cell"]: c["verdict"] for c in cells}
    out_of_scope = [c["cell"] for c in cells if c["verdict"] == "OUT_OF_SCOPE"]
    if run_blocked:
        return {"verdict": "BLOCKED", "reason_codes": ["loadgen_limit"], "reasons": run_blocked, "out_of_scope": out_of_scope,
                "note": "事前のスイープの前提が崩れたため、事前のスイープからやり直す（8.1 節 手順 4）"}
    if "FAIL" in vs.values():
        return {"verdict": "FAIL", "reason_codes": ["target_missed"], "reasons": ["FAIL のセル: %s" % ",".join(k for k, v in vs.items() if v == "FAIL")],
                "out_of_scope": out_of_scope}
    blocked = [c for c in cells if c["verdict"] == "BLOCKED"]
    if blocked:
        return {"verdict": "BLOCKED", "reason_codes": sorted({c["reason_code"] for c in blocked}),
                "reasons": ["BLOCKED のセル: %s" % ",".join("%s(%s)" % (c["cell"], c["reason_code"]) for c in blocked)], "out_of_scope": out_of_scope}
    scope = [c for c in cells if c["verdict"] in ("PASS", "FAIL")]
    if not scope:
        return {"verdict": "BLOCKED", "reason_codes": ["unsaturated"], "reasons": ["対象のセルが 0（比較先が全セルで未飽和）。PASS にしない"],
                "out_of_scope": out_of_scope}
    return {"verdict": "PASS", "reason_codes": [], "reasons": ["対象 %d セルすべて PASS" % len(scope)], "out_of_scope": out_of_scope}


def run_judge(recs, pre, cells, seed, boot, fp_reps):
    run_blocked = []
    unknown = sorted({r["cell"] for r in recs} - set(CELLS))
    if unknown:
        raise InputFail("未知のセル: %s" % ",".join(unknown))
    if any(r["lg_cpu_pct"] is None for r in recs):
        run_blocked.append("生成機の CPU を採れないセッションがある（70% 未満を確認できない）")
    over = [r for r in recs if r["lg_cpu_pct"] is not None and r["lg_cpu_pct"] >= LOADGEN_MAX]
    if over:
        run_blocked.append("生成機 CPU が %.0f%% 以上のセッションが %d 件（最大 %.1f%%）" % (LOADGEN_MAX, len(over), max(r["lg_cpu_pct"] for r in over)))
    res_cells = []
    for cell in cells:
        if not any(r["cell"] == cell for r in recs):
            c = {"cell": cell, "preflight": {}, "arms": {}, "t": {}, "ratios": None, "reasons": [], "in_scope": True}
            res_cells.append(_fin(c, "BLOCKED", "no_data", "このセルのセッションが無い"))
        else:
            res_cells.append(judge_cell(cell, recs, pre, seed, boot, fp_reps))
    return res_cells, overall(res_cells, run_blocked)


def build_result(a):
    if bool(a.sweep) == bool(a.sweep_dir):
        raise InputFail("--sweep（結果 JSON）と --sweep-dir（生ログ）はどちらか一方だけ指定する")
    if a.sweep:
        sdoc = lgc.loads(Path(a.sweep).read_text(encoding="utf-8"))
        pre = preflight(sdoc)
        sweep_raw = [{"path": "sweep.json", "sha256": sha256_of(a.sweep), "bytes": Path(a.sweep).stat().st_size}]
        hargs = (sdoc.get("harness") or {}).get("args") or {}
        sweep_env = {"commit": [str((sdoc.get("run") or {}).get("commit_sha"))], "server_cpus": [str(hargs.get("server_cpus"))]}
    else:
        pre, sweep_raw, sweep_env = preflight_from_logs(a.sweep_dir)
        sweep_raw = [dict(r, path="sweep/" + r["path"]) for r in sweep_raw]
    build_info = None
    if a.build_info:
        build_info = lgc.loads(Path(a.build_info).read_text(encoding="utf-8"))
        sweep_raw.append({"path": "build-ref.json", "sha256": sha256_of(a.build_info), "bytes": Path(a.build_info).stat().st_size})
    recs, raws, env = load_sessions(a.run_dir)
    check_provenance(env, sweep_env, build_info, a.allow_dirty)
    cells = a.cells.split()
    res_cells, ov = run_judge(recs, pre, cells, a.seed, a.boot, a.fp_reps)
    raws += sweep_raw
    doc = {"schema": SCHEMA, "overall": ov, "exit_code": EXIT[ov["verdict"]],
           "procedure": {"adr": "docs/design/world-fastest-benchmark-definition.md 8.1 節", "cells": cells, "target": TARGET,
                         "sentinel": SENTINEL, "reference": REFERENCE, "conns": P_CONNS, "n_min": N_MIN,
                         "exclusion": {"server_cpu_min_core_pct_min": MIN_CORE_MIN, "errors": 0},
                         "loadgen_cpu_max_pct": LOADGEN_MAX, "t_recheck": T_RECHECK, "seed": a.seed, "boot": a.boot, "fp_reps": a.fp_reps,
                         "goal": "案 A: RPS 比 >= 1 - T かつ CPU/req 比 <= 1 + T（CPU/req はマシン全体の busy）"},
           "preflight": {"%s/%s" % k: v for k, v in sorted(pre.items())},
           "cells": res_cells, "environment": dict(env, sweep=sweep_env, build=build_info),
           "sessions": [{k: (round(v, 4) if isinstance(v, float) else v) for k, v in r.items()}
                        for r in sorted(recs, key=lambda x: (x["cell"], x["session"], x["impl"]))],
           "raw": raws}
    return doc


def dump(doc):
    text = json.dumps(doc, ensure_ascii=False, indent=1, sort_keys=True) + "\n"
    for pat in lgc.LEAK:
        m = pat.search(text)
        if m:
            raise InputFail("出力に機密らしい文字列が混入している（fail-closed）: %r" % m.group(0)[:20])
    return text


def pct(x):
    return "%.2f%%" % (x * 100)


def render(doc):
    ov = doc["overall"]
    L = ["# ADR-1 の判定手順の結果（adr1-judge/v1）", "", "> `benches/adr1-judge.sh render` が JSON（正本）から生成した。数値は手で書き写さない。", "",
         "## 1. 全体の判定", "", "- 判定: **%s**（終了コード %d）" % (ov["verdict"], doc["exit_code"]),
         "- 理由コード: %s" % (", ".join(ov["reason_codes"]) or "なし")]
    L += ["- " + r for r in ov["reasons"]]
    if ov.get("out_of_scope"):
        L.append("- 対象外のセル: %s（比較先が未飽和）" % ", ".join(ov["out_of_scope"]))
    L += ["", "## 2. セルごとの判定", "",
          "| セル | 判定 | 理由コード | fandhe 採用 | 番兵 採用 | actix 採用 | T（rps / cpu） | RPS 比 | CPU/req 比 |", "|---|---|---|---:|---:|---:|---|---:|---:|"]
    for c in doc["cells"]:
        ad = [str(c["arms"].get(i, {}).get("adopted", "-")) for i in (TARGET, SENTINEL, REFERENCE)]
        t = c.get("t") or {}
        ts = "%s / %s" % tuple(pct(t[m]["t"]) if t.get(m, {}).get("t") is not None else "-" for m in ("rps", "cpu_us"))
        r = c.get("ratios")
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            c["cell"], c["verdict"], c["reason_code"] or "-", ad[0], ad[1], ad[2], ts if t else "-",
            "%.4f" % r["rps_fandhe_over_actix"] if r else "-", "%.4f" % r["cpu_us_fandhe_over_actix"] if r else "-"))
    L += ["", "## 3. 除外と事前のスイープ", ""]
    for c in doc["cells"]:
        for impl, a in sorted(c["arms"].items()):
            ex = ", ".join("%s=%d" % kv for kv in sorted(a["excluded_by_reason"].items())) or "なし"
            L.append("- %s / %s: 全 %d 件・採用 %d 件、除外 %s" % (c["cell"], impl, a["sessions"], a["adopted"], ex))
        for impl, p in sorted(c["preflight"].items()):
            L.append("- %s / %s の事前のスイープ: %s%s" % (c["cell"], impl, p["status"], "（%s）" % ",".join(p["reasons"]) if p["reasons"] else ""))
        if c.get("t_exceeds_5pct"):
            L.append("- %s: T が 5%% を超えた（10 章の再検討条件）" % c["cell"])
    L += ["", "## 4. 飽和点の最大値同士の比（事前のスイープ、単発値・区間なし）", "", "| セル | fandhe 最大 RPS | actix 最大 RPS | 比 |", "|---|---:|---:|---:|"]
    for c in doc["cells"]:
        sp = c.get("sweep_peak")
        if sp and sp["ratio"] is not None:
            L.append("| %s | %.0f | %.0f | %.4f |" % (c["cell"], sp["fandhe_rps"], sp["actix_rps"], sp["ratio"]))
    L += ["", "## 5. 環境", ""]
    for k, v in sorted(doc["environment"].items()):
        L.append("- %s: %s" % (k, v))
    return "\n".join(L) + "\n"


def main(argv):
    ap = argparse.ArgumentParser(prog="adr1_judge.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    j = sub.add_parser("judge")
    j.add_argument("--sweep", default="", help="事前のスイープの結果 JSON（baseline_2host.py assemble の出力）")
    j.add_argument("--sweep-dir", default="", help="事前のスイープの生ログ（client-<n>.out / server-<n>.log）の置き場。--sweep の代わり")
    j.add_argument("--run-dir", required=True, help="client-<n>.out / server-<n>.log（drive --sessions の出力）の置き場")
    j.add_argument("--out", required=True)
    j.add_argument("--build-info", default="", help="prepare が書く build-ref.json（commit とバイナリの sha256）。あれば commit を照合し結果に残す")
    j.add_argument("--allow-dirty", action="store_true", help="作業ツリーが dirty の記録を受け付ける（既定は拒否）")
    j.add_argument("--cells", default=" ".join(CELLS))
    j.add_argument("--seed", default="adr1-1237")
    j.add_argument("--boot", type=int, default=10000)
    j.add_argument("--fp-reps", type=int, default=500)
    p = sub.add_parser("preflight")
    p.add_argument("--sweep", default="")
    p.add_argument("--sweep-dir", default="")
    r = sub.add_parser("render")
    r.add_argument("--input", required=True)
    ns = ap.parse_args(argv)
    try:
        if ns.cmd == "preflight":
            if bool(ns.sweep) == bool(ns.sweep_dir):
                raise InputFail("--sweep と --sweep-dir はどちらか一方だけ指定する")
            pre = preflight(lgc.loads(Path(ns.sweep).read_text(encoding="utf-8"))) if ns.sweep else preflight_from_logs(ns.sweep_dir)[0]
            sys.stdout.write(dump({"%s/%s" % k: v for k, v in sorted(pre.items())}))
            return 0
        if ns.cmd == "render":
            sys.stdout.write(render(lgc.loads(Path(ns.input).read_text(encoding="utf-8"))))
            return 0
        if ns.boot < 2 or ns.fp_reps < 1 or not set(ns.cells.split()) <= set(CELLS) or not ns.cells.split():
            raise InputFail("--boot / --fp-reps / --cells が不正")
        doc = build_result(ns)
        text = dump(doc)
        out = Path(ns.out)
        if out.is_symlink():
            raise InputFail("--out が symlink")
        tmp = out.with_name(out.name + ".tmp")
        tmp.write_text(text, encoding="utf-8")
        tmp.replace(out)
        print("判定: %s（%s）" % (doc["overall"]["verdict"], "; ".join(doc["overall"]["reasons"])), file=sys.stderr)
        return doc["exit_code"]
    except (InputFail, lgc.Fail, bl.Fail, KeyError, ValueError, OSError) as e:
        print("エラー: %s" % (e if isinstance(e, (InputFail, lgc.Fail)) else "%s: %s" % (type(e).__name__, e)), file=sys.stderr)
        return EXIT_INPUT


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

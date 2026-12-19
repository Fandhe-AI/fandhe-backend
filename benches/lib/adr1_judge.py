#!/usr/bin/env python3
"""ADR-1（docs/design/world-fastest-benchmark-definition.md）8.1 節の判定手順の解析（イシュー #1237）。入口は benches/adr1-judge.sh。

- preflight: 事前のスイープ（baseline_2host.py の結果 JSON）から、P = c=256・Q = c=512 の飽和 4 条件を実装・セルごとに評価する
             再起動・採取ありのスイープ（drive の --restart・--profile）は status=diagnostic で、judge は BLOCKED（diagnostic_sweep）・preflight は終了コード 2
             server META に malloc_arena_max（serve --malloc-arena-max、#1320）があるスイープも同じ扱い。セッション側は BLOCKED（malloc_arena_max_set）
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
# 判定に使う T（RPS・CPU/req の大きい方）の上限。10 章の再検討トリガと同じ 5% で、超えたセルは BLOCKED（t_too_wide）。
# 境界の判定は t_within_cap だけで行う（t_exceeds_5pct・判定・render を食い違わせない）
T_CAP = 0.05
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


SWEEP_CONNS = (64, 128, 256, 512)
SWEEP_WINDOWS = 3  # 各点は 3 窓の中央値（8.1 節 手順 1）
GROWTH_MAX = 3.0


def norm_point(x):
    """スイープの点を共通の形にする。x は rps / server_cpu_pct / loadgen_cpu_pct / non_2xx / conn_errors を持つ。"""
    return {"rps": x["rps"], "server_cpu_pct": x["server_cpu_pct"], "loadgen_cpu_pct": x["loadgen_cpu_pct"],
            "non_2xx": x["non_2xx"], "conn_errors": x["conn_errors"]}


def point_saturation(pts, conns):
    """c=conns の点が飽和点か。4.1 節の 4 条件を、評価点 P とその比較先の点で見る（`loadgen_ceiling.conditions` と同じ合算・大きい方の規則）。
    最後の点（c=512）には次の点が無いので、直前の点からの伸びが 3% 未満（平らな部分に着いている）ことを条件 2 とし、
    条件 3・4 は直前の点との合算・大きい方で見る。条件 1 は常にその点自身の値。"""
    i = SWEEP_CONNS.index(conns)
    p = pts[conns]
    if i + 1 < len(SWEEP_CONNS):
        a, b = p, pts[SWEEP_CONNS[i + 1]]
    else:
        a, b = pts[SWEEP_CONNS[i - 1]], p
    try:
        growth = (b["rps"] / a["rps"] - 1.0) * 100.0
        errs = a["non_2xx"] + a["conn_errors"] + b["non_2xx"] + b["conn_errors"]
        lg = max(a["loadgen_cpu_pct"], b["loadgen_cpu_pct"])
        srv = p["server_cpu_pct"]
        if srv is None or lg is None:
            raise TypeError("欠測")
    except (KeyError, TypeError, ZeroDivisionError):
        return {"saturated": False, "reasons": ["missing"]}
    unmet = [name for name, ok in (("server_cpu", srv >= MIN_CORE_MIN), ("rps_growth", growth < GROWTH_MAX),
                                   ("loadgen_cpu", lg < LOADGEN_MAX), ("errors", errs == 0)) if not ok]
    return {"saturated": not unmet, "reasons": unmet}


def sweep_entry(pts):
    """(実装, セル) の事前のスイープ。pts は {接続数: 点}。P=256・Q=512 の 4 条件（判定用）と、飽和を確認できた点だけの最大 RPS（報告用、手順 7）を作る。
    c=64・128・256・512 がそろわなければ missing（判定に使わない）。"""
    if not all(c in pts for c in SWEEP_CONNS):
        ent = {"status": "missing", "reasons": ["sweep に c=%s の点がそろっていない" % "・".join(str(c) for c in SWEEP_CONNS)], "conditions": {}}
        ent["rps_by_conns"] = {str(c): pts[c].get("rps") for c in sorted(pts)}
        return ent
    ent = eval_conditions(pts[P_CONNS], pts[Q_CONNS])
    ent["rps_by_conns"] = {str(c): pts[c].get("rps") for c in sorted(pts)}
    sat = {c: point_saturation(pts, c) for c in SWEEP_CONNS}
    ent["point_saturation"] = {str(c): v for c, v in sat.items()}
    ok = [pts[c]["rps"] for c in SWEEP_CONNS if sat[c]["saturated"] and isinstance(pts[c].get("rps"), (int, float))]
    ent["saturated_peak_rps"] = max(ok) if ok else None
    return ent


def cell_of(axes):
    for c in CELLS:
        s, lf = c.split("-")
        if axes.get("response_size") == SIZE_AXIS[s] and axes.get("connection_lifetime") == LIFE_AXIS[lf]:
            return c
    return None


def preflight(doc):
    """baseline_2host.py の結果 JSON から (実装, セル) ごとに P=256・Q=512 の 4 条件を評価する。
    条件 1・4 は P の点の値（エラーは P と Q の合算）、条件 2・3 はこの事前のスイープでだけ評価する（8.1 節）。"""
    out = {}
    for case in doc.get("cases", []):
        # M5 の healthy 行も metric=M1 で同じ軸を持つため、2 台構成の M1 のケース id（m1-）に限る
        if case.get("metric") != "M1" or not str(case.get("id", "")).startswith("m1-") or case.get("target") not in (TARGET, REFERENCE):
            continue
        cell = cell_of(case.get("axes") or {})
        if cell is None:
            continue
        pts = {}
        for p in case.get("sweep") or []:
            try:
                pts[p["connections"]] = norm_point(p)
            except (KeyError, TypeError):
                pts[p.get("connections") if isinstance(p, dict) else None] = {}
        pts = {c: v for c, v in pts.items() if isinstance(c, int)}
        if all(all(k in v for k in ("rps", "server_cpu_pct", "loadgen_cpu_pct", "non_2xx", "conn_errors")) for v in pts.values()):
            out[(case["target"], cell)] = sweep_entry(pts)
        else:
            out[(case["target"], cell)] = {"status": "missing", "reasons": ["sweep の点に必要な値が無い"], "conditions": {}}
    return out


def sweep_env_from_json(sdoc):
    """結果 JSON から、セッションと照合する条件を取り出す。無い項目は入れない（check_provenance が欠測として拒否する）。"""
    run, env = sdoc.get("run") or {}, sdoc.get("environment") or {}
    h = sdoc.get("harness") or {}
    hargs, tool = h.get("args") or {}, h.get("load_tool") or {}
    mt = env.get("machine_types") or {}
    out = {}

    def put(k, v, f=lambda x: x):
        if v is not None and not isinstance(v, dict):
            out[k] = [f(v)]
    put("commit", run.get("commit_sha"), str)
    put("dirty", run.get("dirty"), bool)
    put("server_cpus", hargs.get("server_cpus"), str)
    put("duration_s", hargs.get("duration_s"))
    put("warmup_s", hargs.get("warmup_s"))
    put("server_machine_type", mt.get("server"), str)
    put("client_machine_type", mt.get("client"), str)
    if tool.get("name") == "oha" and tool.get("version"):
        out["oha_version"] = ["oha %s" % tool["version"]]
    put("runs", hargs.get("runs"))
    return out


def preflight_from_logs(run_dir, cells=CELLS):
    """事前のスイープの生ログ（baseline_2host.py drive の通常モードの client-<n>.out / server-<n>.log）から直接評価する。
    各点は `baseline_2host.aggregate`（3 窓の中央値）で、結果 JSON の組み立て（build.json・環境マニフェスト）を要しない。
    判定するセルでは、fandhe・actix の c=64・128・256・512 が各ちょうど 3 窓そろっていなければ拒否する（手順 1 の事前のスイープを完了していない入力）。"""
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
    for impl in (TARGET, REFERENCE):
        for cell in cells:
            for conns in SWEEP_CONNS:
                n = len(pts_by.get((impl, cell, conns), []))
                if n != SWEEP_WINDOWS:
                    raise InputFail("事前のスイープが不完全: %s / %s / c=%d の窓が %d 件（%d 件必要）" % (impl, cell, conns, n, SWEEP_WINDOWS))
    agg = {k: bl.aggregate(v, cpu, proc, pinned, k[0]) for k, v in pts_by.items()}
    out = {}
    for impl in (TARGET, REFERENCE):
        for cell in CELLS:
            if cell not in cells:
                continue
            pts = {}
            for conns in SWEEP_CONNS:
                x = agg[(impl, cell, conns)]
                pts[conns] = norm_point({"rps": x["rps"], "server_cpu_pct": x["server_cpu"], "loadgen_cpu_pct": x["loadgen_cpu"],
                                         "non_2xx": x["non_2xx"], "conn_errors": x["conn_errors"]})
            out[(impl, cell)] = sweep_entry(pts)
    diag = sorted({k for m in cmetas for k in bl.DIAG_ARGS if k in (m.get("args") or {})} | {"malloc_arena_max" for m in smetas if "malloc_arena_max" in m})
    for ent in out.values() if diag else ():
        mark_diagnostic(ent, diag)
    return out, raws, dict(collect_meta(cmetas, smetas), runs=[SWEEP_WINDOWS])  # 窓数は上の検査で確認済み


def sweep_settings(client_out):
    """スイープの client ログの META から、再起動・採取・タグの始まりを (restart, profile, tag_base) で返す（既定は off・off・0）。
    client META がちょうど 1 件で、通常モード（sessions が 0）のログでなければ InputFail。"""
    cm = [m for m in bl.parse_log(Path(client_out))["META"] if m.get("kind") == "client"]
    if len(cm) != 1 or (cm[0].get("args") or {}).get("sessions", 0) != 0:
        raise InputFail("スイープの client META が読めない（ちょうど 1 件・sessions=0 でない）")
    args = cm[0]["args"]
    return str(args.get("restart", "off")), str(args.get("profile", "off")), int(args.get("profile_tag_base", 0))


def check_sweep_settings(client_out, restart, profile, tag_base):
    """回収済みのスイープが今回の要求と同じ設定で測られたかを確かめ、違えば InputFail（--resume で別の設定の値を返さない）。"""
    have, want = sweep_settings(client_out), (restart, profile, tag_base)
    if have != want:
        raise InputFail("回収済みのスイープの設定（restart=%s profile=%s tag_base=%d）が今回の要求（restart=%s profile=%s tag_base=%d）と違う。"
                        "新しい --out-dir で測り直す" % (have + want))


def check_arena_setting(server_log, want):
    """server ログの MALLOC_ARENA_MAX の記録（無ければ unset）が want と同じかを確かめ、違えば InputFail（run の --resume 用、#1320）。"""
    sm = [m for m in bl.parse_log(Path(server_log))["META"] if m.get("kind") == "server"]
    if not sm:
        raise InputFail("server META が無い")
    have = sorted({str(m.get("malloc_arena_max", "unset")) for m in sm})
    if have != [want]:
        raise InputFail("server ログの MALLOC_ARENA_MAX（%s）が今回の要求（%s）と違う" % ("・".join(have), want))


def mark_diagnostic(ent, diag):
    """再起動・採取ありのスイープ（8.1 節 手順 1 と別の手順）の評価を診断用にする。値は残し、status を diagnostic にして判定に使わせない。"""
    ent["measured_status"] = ent["status"]
    ent["status"] = "diagnostic"
    ent["diagnostic"] = diag


def collect_meta(cmetas, smetas):
    """ログの META から来歴・構成を集める。値は系統・スライスをまたいで 1 通りでなければならない（検査は check_provenance）。"""
    return {
        "server_cpus": sorted({m["cpus"] for m in smetas}),
        "server_machine_type": sorted({str(m.get("machine_type")) for m in smetas}),
        "client_machine_type": sorted({str(m.get("machine_type")) for m in cmetas}),
        "server_vm": sorted({str(m.get("vm_id")) for m in smetas}),
        "client_vm": sorted({str(m.get("vm_id")) for m in cmetas}),
        "oha_version": sorted({str(m.get("oha_version")) for m in cmetas}),
        "commit": sorted({str(m.get("commit")) for m in cmetas}),
        "duration_s": sorted({m["args"].get("duration_s") for m in cmetas}),
        "warmup_s": sorted({m["args"].get("warmup_s") for m in cmetas}),
        "conns": sorted({str(m["args"].get("conns")) for m in cmetas}),
        "dirty": sorted({bool(m.get("dirty")) for m in cmetas}),
        "malloc_arena_max": sorted({str(m.get("malloc_arena_max", "unset")) for m in smetas}),
    }


EXPECT_CPUS = "1,2"
VM_KEYS = ("server_vm", "client_vm")  # 同じ VM 組か（再作成の検知）。結果 JSON のスイープには無いため、確認なしを明示したときだけ省ける
COMPARED = ("server_cpus", "server_machine_type", "client_machine_type", "oha_version", "commit", "duration_s", "warmup_s") + VM_KEYS


def check_provenance(sess_env, sweep_env, build_info, allow_dirty, allow_unverified_vm=False):
    """同じ VM 組・同じ版・同じ構成（8.1 節 手順 1・2）であることを確かめる。確認できない・食い違うときは判定を拒否する。"""
    for k in COMPARED + ("dirty",):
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
    for k in COMPARED:
        if any(str(v) == "None" for v in sess_env[k]):
            raise InputFail("セッションの %s が記録されていない" % k)
    # 事前のスイープも同じ VM 組・版・構成でなければならない。比べる項目が 1 つでも欠ければ拒否する（欠測を一致扱いにしない）
    if sweep_env is None:
        raise InputFail("事前のスイープの来歴が無い")
    if sweep_env.get("runs") != [SWEEP_WINDOWS]:
        raise InputFail("事前のスイープの窓数（runs）が %d であると確認できない（欠測または不一致: %s）" % (SWEEP_WINDOWS, sweep_env.get("runs")))
    for k in COMPARED:
        if k in VM_KEYS and allow_unverified_vm and k not in sweep_env:
            continue
        if k not in sweep_env or len(sweep_env[k]) != 1 or str(sweep_env[k][0]) == "None":
            raise InputFail("事前のスイープの %s が確認できない（欠測または複数値: %s）" % (k, sweep_env.get(k)))
        if sweep_env[k] != sess_env[k]:
            raise InputFail("事前のスイープとセッションで %s が一致しない（スイープ %s、セッション %s）" % (k, sweep_env[k], sess_env[k]))
    if sweep_env.get("dirty") not in (None, [False]) and not allow_dirty:
        raise InputFail("事前のスイープの作業ツリーが dirty の記録がある")
    if sweep_env.get("dirty") is None:
        raise InputFail("事前のスイープの dirty が確認できない")
    # MALLOC_ARENA_MAX（#1320）は COMPARED に入れない（結果 JSON のスイープは持たない）。セッション内の混在だけ拒否する
    if len(sess_env.get("malloc_arena_max", ["unset"])) != 1:
        raise InputFail("セッションのスライス間で MALLOC_ARENA_MAX が一致しない: %s" % sess_env["malloc_arena_max"])
    if build_info is not None and build_info.get("commit") != sess_env["commit"][0]:
        raise InputFail("ビルドの commit（%s）が計測の commit と一致しない" % build_info.get("commit"))


# --- セッションの読み込み -------------------------------------------------------------------


def load_sessions(run_dir, windows=False):
    """client-<k>.out と server-<k>.log の組から、POINT ごとの値を作る。窓の統計は baseline_2host.window_stats と同じ
    （両端 1 秒を削る）。サンプルが足りない点は値を None にして残し、除外理由 `no_cpu_samples` で落とす。
    windows=True は `--sessions` なしの drive（スライス方式、--runs 回の窓が同じ round に並ぶ。イシュー #1263）の出力を読む。
    セッションモードの検査と (実装, セル, round) の重複検査だけを省き、他の検査・値の作り方は同じ。"""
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
        if not windows and int((cm[0].get("args") or {}).get("sessions", 0)) <= 0:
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
            if pt.get("profiled"):
                rec["profiled"] = True
            if "malloc_arena_max" in sm[0]:
                rec["malloc_arena_max"] = str(sm[0]["malloc_arena_max"])
            recs.append(rec)
        raws += [{"path": f.name, "sha256": sha256_of(f), "bytes": f.stat().st_size} for f in (cp, sp)]
    seen = set()
    for r in recs:
        key = (r["impl"], r["cell"], r["session"])
        if key in seen and not windows:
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


def t_within_cap(t_used):
    """判定に使う T が上限（5%）以内なら True。ちょうど 5% は以内（10 章の「超えた」に合わせる）。T は 0.5% 刻みの丸め値。"""
    return t_used <= T_CAP + 1e-9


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
    peaks = {impl: pf[impl].get("saturated_peak_rps") for impl in (TARGET, REFERENCE)}
    res["sweep_peak"] = {"fandhe_rps": peaks[TARGET], "actix_rps": peaks[REFERENCE],
                         "ratio": peaks[TARGET] / peaks[REFERENCE] if peaks[TARGET] and peaks[REFERENCE] else None,
                         "note": "事前のスイープ（c=64〜512）で飽和を確認できた点だけの最大 RPS 同士の比。単発値で区間なし（8.1 節 手順 7）"}
    # T は判定と独立に、番兵と対象の A/A（採用がともに N_MIN 以上）がそろえば必ず求めて残す（事前のスイープが未飽和・欠落でも、A/A の生データから T を記録できるように）
    if len(arms[TARGET]) >= N_MIN and len(arms[SENTINEL]) >= N_MIN:
        for metric, _ in METRICS:
            key = "rps" if metric == "rps" else "cpu_us"
            res["t"][metric] = derive_t([r[key] for r in arms[TARGET]], [r[key] for r in arms[SENTINEL]], "%s:%s:%s" % (seed, cell, metric), boot, fp_reps)
        if all(t["verdict"] == "determined" for t in res["t"].values()):
            res["t_used"] = max(t["t"] for t in res["t"].values())
            res["t_exceeds_5pct"] = not t_within_cap(res["t_used"])
    # 手順 1: 診断用のスイープ・fandhe 側の欠落・未飽和は BLOCKED、比較先 actix の未飽和は対象外（8.3 節）。BLOCKED を優先する
    if "diagnostic" in (pf[TARGET]["status"], pf[REFERENCE]["status"]):
        return _fin(res, "BLOCKED", "diagnostic_sweep", "事前のスイープが診断用（%s あり）。判定に使わない" % "・".join(
            pf[TARGET].get("diagnostic") or pf[REFERENCE].get("diagnostic") or []))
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
    undetermined = [m for m, t in res["t"].items() if t["verdict"] != "determined"]
    if undetermined:
        return _fin(res, "BLOCKED", "mde_stale", "T が判定不能の指標: %s（番兵 A/A の偽陽性率が 5%% 以下にならない）" % ",".join(undetermined))
    t_used = res["t_used"]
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
    # 比は参考として残すが、T が広すぎるセルは目標と比べない（T が広いほど PASS しやすいため。FAIL にもしない）
    if not t_within_cap(t_used):
        res["ratios"]["note"] = "参考。T が上限 %.1f%% を超えたため判定に使わない（10 章）" % (T_CAP * 100)
        return _fin(res, "BLOCKED", "t_too_wide", "T=%.3f が上限 %.3f を超えた（RPS %.3f・CPU/req %.3f。参考: RPS 比 %.4f、CPU/req 比 %.4f）" % (
            t_used, T_CAP, res["t"]["rps"]["t"], res["t"]["cpu_us"]["t"], rps_r, cpu_r))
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
    # 8.1 節 手順 6: 対象は 4 セルすべて。--cells で一部だけ測った回は、セル別の結果を残したまま全体を PASS にしない（fail-closed）
    unmeasured = [c for c in CELLS if c not in vs]
    if unmeasured:
        return {"verdict": "BLOCKED", "reason_codes": ["cells_not_measured"],
                "reasons": ["未測定のセル: %s（4 セルがそろうまで全体を PASS にしない）" % ",".join(unmeasured)], "out_of_scope": out_of_scope}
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
    ov = overall(res_cells, run_blocked)
    if any(r.get("profiled") for r in recs):
        # 採取（perf 自身・サンプリング割り込み）が RPS とマシン全体の CPU を汚すため、採取ありの回は PASS にしない（診断用）
        n = sum(1 for r in recs if r.get("profiled"))
        ov = dict(ov, reason_codes=sorted(set(ov["reason_codes"]) | {"profiled_sessions"}),
                  reasons=ov["reasons"] + ["プロファイル採取ありのセッションが %d 件。判定には使えない" % n])
        if ov["verdict"] == "PASS":
            ov["verdict"] = "BLOCKED"
    arenas = sorted({r["malloc_arena_max"] for r in recs if "malloc_arena_max" in r})
    if arenas:
        # アリーナ数を変えた回（#1320）は ADR-1 の手順と別の構成。値は残し、PASS にしない（診断用）
        ov = dict(ov, reason_codes=sorted(set(ov["reason_codes"]) | {"malloc_arena_max_set"}),
                  reasons=ov["reasons"] + ["MALLOC_ARENA_MAX=%s のセッションがある。判定には使えない" % "・".join(arenas)])
        if ov["verdict"] == "PASS":
            ov["verdict"] = "BLOCKED"
    return res_cells, ov


def build_result(a):
    if bool(a.sweep) == bool(a.sweep_dir):
        raise InputFail("--sweep（結果 JSON）と --sweep-dir（生ログ）はどちらか一方だけ指定する")
    if a.sweep:
        sdoc = lgc.loads(Path(a.sweep).read_text(encoding="utf-8"))
        pre = preflight(sdoc)
        sweep_raw = [{"path": "sweep.json", "sha256": sha256_of(a.sweep), "bytes": Path(a.sweep).stat().st_size}]
        sweep_env = sweep_env_from_json(sdoc)
    else:
        pre, sweep_raw, sweep_env = preflight_from_logs(a.sweep_dir, a.cells.split())
        sweep_raw = [dict(r, path="sweep/" + r["path"]) for r in sweep_raw]
    build_info = None
    if a.build_info:
        build_info = lgc.loads(Path(a.build_info).read_text(encoding="utf-8"))
        sweep_raw.append({"path": "build-ref.json", "sha256": sha256_of(a.build_info), "bytes": Path(a.build_info).stat().st_size})
    recs, raws, env = load_sessions(a.run_dir)
    check_provenance(env, sweep_env, build_info, a.allow_dirty, a.allow_unverified_vm)
    cells = a.cells.split()
    res_cells, ov = run_judge(recs, pre, cells, a.seed, a.boot, a.fp_reps)
    raws += sweep_raw
    doc = {"schema": SCHEMA, "overall": ov, "exit_code": EXIT[ov["verdict"]],
           "procedure": {"adr": "docs/design/world-fastest-benchmark-definition.md 8.1 節", "cells": cells, "target": TARGET,
                         "sentinel": SENTINEL, "reference": REFERENCE, "conns": P_CONNS, "n_min": N_MIN,
                         "exclusion": {"server_cpu_min_core_pct_min": MIN_CORE_MIN, "errors": 0},
                         "loadgen_cpu_max_pct": LOADGEN_MAX, "t_recheck": T_CAP, "seed": a.seed, "boot": a.boot, "fp_reps": a.fp_reps,
                         "goal": "案 A: RPS 比 >= 1 - T かつ CPU/req 比 <= 1 + T（CPU/req はマシン全体の busy）"},
           "preflight": {"%s/%s" % k: v for k, v in sorted(pre.items())},
           "cells": res_cells, "environment": dict(env, sweep=sweep_env, build=build_info,
                                                      vm_identity="unverified（--allow-unverified-vm）" if a.allow_unverified_vm and "server_vm" not in sweep_env else "verified"),
           "sessions": [{k: (round(v, 4) if isinstance(v, float) else v) for k, v in r.items()}
                        for r in sorted(recs, key=lambda x: (x["cell"], x["session"], x["impl"]))],
           "raw": raws}
    return doc


def verify_build(ref_path, bins, profile_path):
    """prepare が書いた build-ref.json と、VM 上の実バイナリ・ビルド構成を照合する。再利用してよいときだけ commit を返す。
    fandhe-aa が fandhe と byte 同一であること（番兵の前提）、3 つの実行ファイルとビルドプロファイルの sha256 が保存値と一致することを要求する。"""
    ref = lgc.loads(Path(ref_path).read_text(encoding="utf-8"))
    kv = dict(x.split("=", 1) for x in bins.split(",") if "=" in x)
    want = ref.get("sha256") or {}
    for name in (TARGET, SENTINEL, REFERENCE):
        if name not in kv or name not in want:
            raise InputFail("%s のバイナリまたは保存済みハッシュが無い" % name)
        f = Path(kv[name])
        if not f.is_file():
            raise InputFail("%s の実行ファイルが無い" % name)
        if sha256_of(f) != want[name]:
            raise InputFail("%s の sha256 が build-ref.json と一致しない（別の構成で上書きされた可能性）" % name)
    if want[TARGET] != want[SENTINEL] or sha256_of(kv[TARGET]) != sha256_of(kv[SENTINEL]):
        raise InputFail("番兵 %s が %s と byte 同一でない" % (SENTINEL, TARGET))
    pf = Path(profile_path)
    if not ref.get("build_profile_sha256") or not pf.is_file() or sha256_of(pf) != ref["build_profile_sha256"]:
        raise InputFail("ビルドプロファイル（build-profile.json）が build-ref.json の記録と一致しない")
    c = str(ref.get("commit"))
    if not (len(c) == 40 and all(ch in "0123456789abcdef" for ch in c)):
        raise InputFail("build-ref.json の commit が 40 桁の SHA でない")
    return c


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
        ref = "" if c["verdict"] in ("PASS", "FAIL") else "参考 "  # BLOCKED（t_too_wide）の比は判定に使っていない
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            c["cell"], c["verdict"], c["reason_code"] or "-", ad[0], ad[1], ad[2], ts if t else "-",
            ref + "%.4f" % r["rps_fandhe_over_actix"] if r else "-", ref + "%.4f" % r["cpu_us_fandhe_over_actix"] if r else "-"))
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
    j.add_argument("--allow-unverified-vm", action="store_true",
                   help="結果 JSON のスイープ（VM の識別子を持たない）を、同じ VM 組かの確認なしで受け付ける。結果に unverified と残す。生ログのスイープには不要")
    j.add_argument("--cells", default=" ".join(CELLS))
    j.add_argument("--seed", default="adr1-1237")
    j.add_argument("--boot", type=int, default=10000)
    j.add_argument("--fp-reps", type=int, default=500)
    p = sub.add_parser("preflight")
    p.add_argument("--sweep", default="")
    p.add_argument("--sweep-dir", default="")
    r = sub.add_parser("render")
    r.add_argument("--input", required=True)
    k = sub.add_parser("sweep-check", help="回収済みのスイープの設定を今回の要求と照合する（run の --resume 用。違えば終了コード 4）")
    k.add_argument("--client-out", required=True)
    k.add_argument("--restart", default="off", choices=("off", "cell"))
    k.add_argument("--profile", default="off", choices=("off", "on"))
    k.add_argument("--tag-base", type=int, default=0)
    m = sub.add_parser("arena-check", help="server ログの MALLOC_ARENA_MAX の記録を今回の要求と照合する（run の --resume 用。違えば終了コード 4）")
    m.add_argument("--server-log", required=True)
    m.add_argument("--want", required=True, help="要求した値（1〜64）か unset")
    v = sub.add_parser("verify-build")
    v.add_argument("--ref", required=True)
    v.add_argument("--bins", required=True, help="fandhe=PATH,fandhe-aa=PATH,actix=PATH")
    v.add_argument("--profile", required=True, help="build-profile.json")
    ns = ap.parse_args(argv)
    try:
        if ns.cmd == "sweep-check":
            check_sweep_settings(ns.client_out, ns.restart, ns.profile, ns.tag_base)
            return 0
        if ns.cmd == "arena-check":
            check_arena_setting(ns.server_log, ns.want)
            return 0
        if ns.cmd == "verify-build":
            print(verify_build(ns.ref, ns.bins, ns.profile))
            return 0
        if ns.cmd == "preflight":
            if bool(ns.sweep) == bool(ns.sweep_dir):
                raise InputFail("--sweep と --sweep-dir はどちらか一方だけ指定する")
            pre = preflight(lgc.loads(Path(ns.sweep).read_text(encoding="utf-8"))) if ns.sweep else preflight_from_logs(ns.sweep_dir)[0]
            sys.stdout.write(dump({"%s/%s" % k: v for k, v in sorted(pre.items())}))
            if any(v["status"] == "diagnostic" for v in pre.values()):
                print("注意: 診断用のスイープ（再起動・採取あり）。値は参考で、事前の確認・判定には使わない（BLOCKED）", file=sys.stderr)
                return EXIT["BLOCKED"]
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

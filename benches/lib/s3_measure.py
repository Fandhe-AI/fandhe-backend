#!/usr/bin/env python3
"""S3 の項目ごとの計測（#1107）の予定表・解析・判定・腕ごとの結果 JSON・md 生成。

- サブコマンド: schedule / check-schedule / check-topology / analyze / render（標準ライブラリのみ。`python3 -E` で起動する）
- 統計の定義（反復・シード・GO_FACTOR・T_STEP・T_TARGET）は aa_mde.py と共有する
- 同じ入力・シードからはバイト単位で同じ出力になる
- 終了コード: 0 成功 / 1 入力不正 / 2 使い方の誤り
- 判定は「比が T 以上」で行う。区間は記録するが判定に使わない（A/A で区間判定の偽陽性が高かったため）
"""

import json
import math
import os
import random
import re
import statistics
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import aa_mde as aa  # noqa: E402

MAX_INPUT_BYTES = 8 * 1024 * 1024
SCHEMA = "s3-items/v1"
RULES_VERSION = "1"
ARM_RE = re.compile(r"^[a-z0-9][a-z0-9-]{0,31}$")
BASE, BASE_AA = "base", "base-aa"
ITEMS = [  # (腕名, イシュー, 表示名)
    ("derived-flags", 1103, "導出フラグ分岐"),
    ("sync-direct", 1104, "同期ハンドラの直接呼び出し"),
    ("s3-time", 1105, "時刻取得の削減"),
]
JUDGE_POINT = (1, 256)
M13_JUDGE = [  # (キー, 表示, 主指標か)
    ("server_cpu_us_per_req", "M1/M3 CPU/req (us)", True),
    ("p99_ms", "M3 p99 (ms)", False),
    ("rss_hwm_kib", "M3 RSS 最大 (KiB)", False),
]
M13_REF = ["rps", "machine_cpu_us_per_req"]
M5_PATHS = ["gate_401", "gate_403", "gate_429", "not_found_404", "payload_too_large_413", "malformed_400"]
M5_JUDGE = "cpu_per_request_us"
M5_REF = "rps"
UTIL_MIN = 0.9
VERDICTS = ["go", "no_go", "no_go_regression", "hold_regression_suspect", "undeterminable"]
PRESERIALIZE = {
    "id": "preserialize",
    "name": "応答の事前直列化",
    "issue": 1106,
    "status": "not_performed",
    "reason": "取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）",
    "source": "benches/reports/issue1106-s3-preserialize-decision.md",
    "evidence": "serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）",
}

M13_KEYS = {
    "workers", "conns", "valid", "invalid_reason", "worker_util", "oha_cores", "server_cpu_us_per_req",
    "rps", "machine_cpu_us_per_req", "p99_ms", "rss_hwm_kib", "rss_end_kib", "machine",
}
M5_KEYS = {"path", "rps", "cpu_per_request_us", "ratio_vs_healthy_rps", "saturated", "denominator_saturated", "connections",
           "saturation", "sweep"}
InputError = aa.InputError


# --- 入力 -------------------------------------------------------------------------------------

def read_text(path):
    try:
        if os.path.getsize(path) > MAX_INPUT_BYTES:
            raise InputError("入力が 8 MiB を超える: " + os.path.basename(path))
        with open(path, "r", encoding="utf-8") as f:
            return f.read()
    except OSError as e:
        raise InputError("読めない: " + str(e))


def read_json(path):
    doc = aa.parse_json(read_text(path))
    aa.check_strings(doc)
    return doc


def parse_arms(text):
    arms = [a for a in text.split(",") if a]
    if len(arms) != len(set(arms)) or len(arms) < 2 or len(arms) > 12:
        raise InputError("arms は 2〜12 個の重複しない腕名")
    for a in arms:
        if not ARM_RE.match(a):
            raise InputError("腕名が不正: " + a)
    if BASE not in arms or BASE_AA not in arms:
        raise InputError("arms に base と base-aa が必要")
    return arms


def check_dict_keys(d, allowed, what):
    if not isinstance(d, dict) or set(d) - allowed:
        raise InputError(what + " に未知のキー")


def check_run_field(rec, what):
    """記録の実行番号は 1 以上の整数であること（欄が無い記録は持ち越しに対応する前の形式として許す）。"""
    if "run" in rec and (not aa.is_int(rec["run"]) or rec["run"] < 1):
        raise InputError(what + " の run が 1 以上の整数でない")


def check_runs(meta, sessions, m5, sched):
    """実行（VM）番号の連続性・重複・順序を検査し、実行ごとの件数を返す。

    - meta.runs の run が 1..K の連続、boot（VM の起動識別子の短縮ハッシュ）が実行間で重複しない。
    - 全記録が run を持ち meta.runs に存在する。記録を予定表の順（M1/M3 の全件、続いて M5）に並べて run が減らない。
    - meta.runs が無い（持ち越しに対応する前の形式）のに記録が run を持つ場合は不整合として拒否する。
    meta.runs が無く記録にも run が無ければ None を返す（実行の区別なし）。
    """
    runs = meta.get("runs")
    have = [r for r in list(sessions) + list(m5) if "run" in r]
    if runs is None:
        if have:
            raise InputError("記録に run があるのに meta.json に runs が無い")
        return None
    if not isinstance(runs, list) or not runs:
        raise InputError("meta.runs が空または配列でない")
    boots = set()
    for i, r in enumerate(runs, 1):
        if not isinstance(r, dict) or r.get("run") != i or isinstance(r.get("run"), bool):
            raise InputError("実行番号が 1 から連続していない（%d 番目が %r）" % (i, r.get("run") if isinstance(r, dict) else r))
        boot = r.get("boot")
        if not isinstance(boot, str) or not re.fullmatch(r"[0-9a-f]{16}", boot):
            raise InputError("実行 %d の boot が不正" % i)
        if boot in boots:
            raise InputError("実行 %d が別の実行と同じ VM（boot 重複）" % i)
        boots.add(boot)
    if len(have) != len(sessions) + len(m5):
        raise InputError("run の無い記録がある（meta.runs があるのに run が欠けている）")
    k = len(runs)
    for r in sessions + m5:
        if r["run"] > k:
            raise InputError("記録の run=%d が meta.runs（1..%d）に無い" % (r["run"], k))
    order = sorted(sessions, key=lambda r: r["session"]) + sorted(m5, key=lambda r: r["session"])
    prev = 0
    for r in order:
        if r["run"] < prev:
            raise InputError("セッション %d の run=%d が前のセッションより小さい（予定表の順で run が戻っている）" % (r["session"], r["run"]))
        prev = r["run"]
    return [{"run": i, "m13_sessions": sum(1 for r in sessions if r["run"] == i), "m5_sessions": sum(1 for r in m5 if r["run"] == i)}
            for i in range(1, k + 1)]


def load_m13(path, arms):
    out, seen = [], set()
    for ln, line in enumerate(read_text(path).splitlines(), 1):
        if not line.strip():
            continue
        s = aa.parse_json(line)
        aa.check_strings(s)
        check_dict_keys(s, {"session", "arm", "order_index", "loadavg_before", "points", "run"}, "sessions.jsonl:%d" % ln)
        check_run_field(s, "sessions.jsonl:%d" % ln)
        if not aa.is_int(s.get("session")) or s.get("arm") not in arms:
            raise InputError("sessions.jsonl:%d session/arm 不正" % ln)
        if s["session"] in seen:
            raise InputError("セッション重複: %d" % s["session"])
        seen.add(s["session"])
        if not isinstance(s.get("points"), list):
            raise InputError("points が配列でない")
        for p in s["points"]:
            check_dict_keys(p, M13_KEYS, "points")
            for k in ("workers", "conns"):
                if not aa.is_int(p.get(k)) or p[k] < 1:
                    raise InputError(k + " 不正")
            if "valid" in p and not isinstance(p["valid"], bool):
                raise InputError("valid は真偽値であること")
            for k in M13_KEYS - {"workers", "conns", "valid", "invalid_reason", "machine"}:
                if p.get(k) is not None:
                    aa.check_number(p[k], k)
            m = p.get("machine") or {}
            check_dict_keys(m, aa.MACHINE_KEYS, "machine")
            for k, v in m.items():
                if v is not None:
                    aa.check_number(v, "machine." + k)
        out.append(s)
    return out


def load_m5(path, arms):
    out, seen = [], set()
    for ln, line in enumerate(read_text(path).splitlines(), 1):
        if not line.strip():
            continue
        s = aa.parse_json(line)
        aa.check_strings(s)
        check_dict_keys(s, {"session", "arm", "paths", "run"}, "m5.jsonl:%d" % ln)
        check_run_field(s, "m5.jsonl:%d" % ln)
        if not aa.is_int(s.get("session")) or s.get("arm") not in arms or not isinstance(s.get("paths"), list):
            raise InputError("m5.jsonl:%d session/arm/paths 不正" % ln)
        if s["session"] in seen:
            raise InputError("M5 セッション重複: %d" % s["session"])
        seen.add(s["session"])
        for p in s["paths"]:
            check_dict_keys(p, M5_KEYS, "m5 paths")
            if p.get("path") not in M5_PATHS:
                raise InputError("m5 の path が不正")
            for k in ("rps", "cpu_per_request_us", "ratio_vs_healthy_rps"):
                if p.get(k) is not None:
                    aa.check_number(p[k], k)
        out.append(s)
    return out


# --- 予定表 -----------------------------------------------------------------------------------

def make_schedule(seed, rounds, m5_rounds, arms):
    def one(tag, n):
        rng = random.Random("s3:%s:%s" % (tag, seed))
        order = []
        for r in range(n):
            round_arms = list(arms)
            rng.shuffle(round_arms)
            for a in round_arms:
                order.append({"index": len(order), "arm": a, "round": r})
        return order
    return {"schema": SCHEMA + "-schedule", "seed": seed, "arms": arms, "rounds_m13": rounds,
            "rounds_m5": m5_rounds, "m13": one("m13", rounds), "m5": one("m5", m5_rounds)}


def validate_schedule(doc, arms):
    if not isinstance(doc, dict) or doc.get("arms") != arms:
        raise InputError("schedule の arms が一致しない")
    for key in ("m13", "m5"):
        order = doc.get(key)
        if not isinstance(order, list) or len(order) > 2000:
            raise InputError("schedule の %s が不正" % key)
        for pos, e in enumerate(order):
            if not isinstance(e, dict) or not aa.is_int(e.get("index")) or e["index"] != pos:
                raise InputError("schedule の index が不正（%s %d）" % (key, pos))
            if e.get("arm") not in arms or not aa.is_int(e.get("round")) or e["round"] < 0:
                raise InputError("schedule の arm/round が不正（%s %d）" % (key, pos))


# --- 統計 -------------------------------------------------------------------------------------

def m13_values(sessions, arm, rounds, w, c, key, excl):
    return aa.usable(sessions, arm, rounds, w, c, key, UTIL_MIN, excl)


def m5_claimable(p):
    """M5 の行を主張に使えるか。経路と分母（正常経路）の双方が飽和と明記されている場合だけ真（欠測は偽）。"""
    return p.get("saturated") is True and p.get("denominator_saturated") is True


def m5_values(m5, arm, rounds, path, key):
    """M5 の値。判定指標（CPU/req）は飽和と明記された行だけを数える（未飽和・欠測は除外し m 不足にする）。"""
    ss = sorted((s for s in m5 if s["arm"] == arm), key=lambda s: s["session"])[:rounds]
    vals = []
    for s in ss:
        p = next((q for q in s["paths"] if q["path"] == path), None)
        if p is None or p.get(key) is None or p[key] <= 0:
            continue
        if key == M5_JUDGE and not m5_claimable(p):
            continue
        vals.append(p[key])
    return vals


def ratio_stats(base, other, seed_key, boot):
    if len(base) < 3 or len(other) < 3:
        return {"insufficient": True, "n_base": len(base), "n_item": len(other)}
    rng = random.Random(seed_key)
    lo, hi = aa.boot_ci(base, other, rng, boot)
    return {"n_base": len(base), "n_item": len(other), "median_base": statistics.median(base),
            "median_item": statistics.median(other), "ratio": statistics.median(other) / statistics.median(base),
            "ci95": [lo, hi]}


def threshold(base, aa_vals, expected_m, seed_key, boot, t_ref):
    """実行内の A/A（base-aa / base）から MDE_run・T_run を求める。T_used = max(T_run, T_ref)。"""
    out = {"m_base": len(base), "m_aa": len(aa_vals), "expected_m": expected_m, "t_ref": t_ref}
    if len(base) < 3 or len(aa_vals) < 3:
        out.update({"usable": False, "reason": "A/A の有効値が 3 未満"})
        return out
    m = min(len(base), len(aa_vals))
    mde = aa.mde_from_se(aa.se_log_ratio(base, aa_vals, m, random.Random(seed_key), boot))
    # 値がほぼ同一で MDE が 0 になる指標でも、閾値を 1 刻み未満にしない（0% の変化を悪化と誤判定しない）。
    t_run = max(aa.ceil_step(aa.GO_FACTOR * mde), aa.T_STEP)
    t_used = max(t_run, t_ref) if t_ref is not None else t_run
    ok = len(base) >= expected_m and len(aa_vals) >= expected_m
    out.update({"usable": ok, "mde_run": mde, "t_run": t_run, "t_used": t_used,
                "reason": "" if ok else "有効 m が予定数 %d 未満" % expected_m})
    return out


def load_t_ref(path):
    """#1073 の T を {指標: T} で返す（使用可の点・指標のみ）。読めなければ空と理由。"""
    try:
        d = read_json(path)
        st = next(s for s in d["stages"] if s["n_per_arm"] == d["chosen_stage"])
        nominal = d["analysis"]["nominal_m"]
        key = "w%dc%d" % JUDGE_POINT
        refs = {}
        for metric, v in st["points"][key].items():
            pm = d["analysis"]["per_point_m"][key][metric]
            if not v.get("insufficient") and pm is not None and pm >= nominal:
                refs[metric] = v["t"]
        return refs, ""
    except (InputError, KeyError, StopIteration, TypeError) as e:
        return {}, "T_ref を読めない: %s" % e


# --- 判定 -------------------------------------------------------------------------------------

def check_entry(name, kind, th, stat):
    """悪化の向きの比を T_used・MDE_run と比べる。評価不能は fail-closed に unevaluable。"""
    e = {"name": name, "kind": kind}
    if th is None or not th.get("usable") or stat is None or stat.get("insufficient"):
        e.update({"status": "unevaluable", "reason": "A/A または比較の有効値が不足"})
        return e
    # 腕・base の有効値が予定数に満たない指標は、少数の良い値だけで ok にしない。
    if stat["n_item"] < th["expected_m"] or stat["n_base"] < th["expected_m"]:
        e.update({"status": "unevaluable", "reason": "有効値が予定数 %d 未満" % th["expected_m"]})
        return e
    worsen = stat["ratio"] - 1.0
    e.update({"worsening": worsen, "t_used": th["t_used"], "mde_run": th["mde_run"]})
    # 悪化が 0 以下（同値・改善）は退行にしない。
    if worsen > 0 and worsen >= th["t_used"]:
        e["status"] = "regression"
    elif worsen > 0 and worsen >= th["mde_run"]:
        e["status"] = "suspect"
    else:
        e["status"] = "ok"
    return e


def decide(arm, stats, ths, manifest_arm, rounds, t_target=aa.T_TARGET, m5_pinned=True, base_arms=None):
    base_arms = base_arms or {}
    pkey = "m13:w%dc%d:%s" % (JUDGE_POINT + (M13_JUDGE[0][0],))
    reasons = []
    # 候補腕だけでなく、比較元（base）と閾値の元（base-aa）も同じ検査を通っていることを前提にする。
    for who, ma in ((arm, manifest_arm), (BASE, base_arms.get(BASE)), (BASE_AA, base_arms.get(BASE_AA))):
        ma = ma or {}
        ac18 = (ma.get("ac18") or {}).get("status")
        cfg = (ma.get("config_dump") or {}).get("status")
        # 検査（AC18・設定ダンプ）を行った成果物が、計測に使う成果物と同一であること。
        want = {"core_bench_sha256": ma.get("core_bench_sha256"), "reject_server_sha256": ma.get("reject_server_sha256")}
        if not all(want.values()) or ma.get("tested") != want:
            reasons.append("%s の検査結果が現在の成果物のものか確認できない（検査後に再ビルドされた可能性）" % who)
        if cfg != "matched":
            reasons.append("%s の設定ダンプが golden と一致していない（%s）" % (who, cfg))
        if ac18 != "pass":
            reasons.append("%s の AC18（応答バイト列の一致）が通っていない（%s）" % (who, ac18))
    th, st = ths.get(pkey), stats[arm].get(pkey)
    if th is None or not th.get("usable"):
        reasons.append("実行内 A/A から閾値を確定できない（%s）" % ((th or {}).get("reason") or "不明"))
    if st is None or st.get("insufficient"):
        reasons.append("主指標の有効値が不足している")
    elif st["n_item"] < rounds or st["n_base"] < rounds:
        reasons.append("有効セッション数 m が予定数 %d 未満（腕 %d・base %d）" % (rounds, st["n_item"], st["n_base"]))
    primary = {"metric": pkey}
    if reasons:
        return {"verdict": "undeterminable", "reasons": reasons, "primary": primary, "checks": []}
    improvement = 1.0 - st["ratio"]
    primary.update({"improvement": improvement, "ratio": st["ratio"], "t_used": th["t_used"], "t_run": th["t_run"],
                    "mde_run": th["mde_run"], "t_ref": th["t_ref"], "ci95": st["ci95"]})
    if improvement < th["t_used"]:
        if th["t_run"] <= t_target + 1e-9:
            return {"verdict": "no_go", "reasons": ["改善幅 %.2f%% が T_used %.2f%% 未満" % (improvement * 100, th["t_used"] * 100)],
                    "primary": primary, "checks": []}
        return {"verdict": "undeterminable",
                "reasons": ["改善幅 %.2f%% が T_used %.2f%% 未満で、T_run %.2f%% が目標 %.0f%% を超えるため判定不能（保留）"
                            % (improvement * 100, th["t_used"] * 100, th["t_run"] * 100, t_target * 100)],
                "primary": primary, "checks": []}
    checks = []
    for key, label, is_primary in M13_JUDGE[1:]:
        k = "m13:w%dc%d:%s" % (JUDGE_POINT + (key,))
        checks.append(check_entry(label, k, ths.get(k), stats[arm].get(k)))
    for p in M5_PATHS:
        k = "m5:%s:%s" % (p, M5_JUDGE)
        if not m5_pinned:
            # コア固定（S3_SERVER_CPUS / S3_LOADGEN_CPUS）が無いと M5 は飽和しない。未飽和の値で非退行を認めない。
            checks.append({"name": "M5 %s CPU/req" % p, "kind": k, "status": "unevaluable",
                           "reason": "S3_SERVER_CPUS / S3_LOADGEN_CPUS が未指定で M5 の飽和を保証できない"})
            continue
        checks.append(check_entry("M5 %s CPU/req" % p, k, ths.get(k), stats[arm].get(k)))
    bad = [c for c in checks if c["status"] == "regression"]
    if bad:
        return {"verdict": "no_go_regression", "reasons": ["非退行条件に反する: " + ", ".join(c["name"] for c in bad)],
                "primary": primary, "checks": checks}
    sus = [c for c in checks if c["status"] == "suspect"]
    if sus:
        return {"verdict": "hold_regression_suspect",
                "reasons": ["MDE 以上の悪化がある（T 未満）: " + ", ".join(c["name"] for c in sus)],
                "primary": primary, "checks": checks}
    un = [c for c in checks if c["status"] == "unevaluable"]
    if un:
        return {"verdict": "undeterminable", "reasons": ["非退行条件を評価できない: " + ", ".join(c["name"] for c in un)],
                "primary": primary, "checks": checks}
    return {"verdict": "go", "reasons": ["改善幅 %.2f%% が T_used %.2f%% 以上で、非退行条件に反しない"
                                         % (improvement * 100, th["t_used"] * 100)], "primary": primary, "checks": checks}


# --- M1 の飽和評価と腕ごとの v1 --------------------------------------------------------------

def m1_saturation(sessions, arm, rounds):
    """w1c256 の飽和 4 条件を条件ごとに評価する（rps_growth は単一点計測のため評価不能）。"""
    w, c = JUDGE_POINT
    pts, invalid = [], 0
    ss = sorted((s for s in sessions if s["arm"] == arm), key=lambda s: s["session"])[:rounds]
    for s in ss:
        p = next((q for q in s["points"] if q["workers"] == w and q["conns"] == c), None)
        if p is None:
            continue
        if not p.get("valid"):
            invalid += 1
        pts.append(p)
    busy = [p["machine"]["busy_pct"] for p in pts if (p.get("machine") or {}).get("busy_pct") is not None]
    return pts, invalid, busy


def cond(value, thr, op, reason):
    if value is None:
        return {"value": None, "threshold": thr, "op": op, "met": False, "unavailable_reason": reason}
    # met は出力する丸め後の値から計算する（94.999 は value=95.0・met=true。出力値からの再計算と一致させる）。
    v = round(value, 2)
    met = v >= thr if op == "ge" else v < thr
    return {"value": v, "threshold": thr, "op": op, "met": met}


def demote(sat, reason):
    """飽和と記録された条件を、結果の主張に使えない未飽和へ倒す。errors 条件を「値なし・未達」に差し替え、
    unsaturated_reasons を met=false の条件集合と一致させる（スキーマの意味検査と整合させる）。"""
    conds = dict(sat.get("conditions") or {})
    errors = conds.get("errors") or {}
    conds["errors"] = {"value": None, "threshold": errors.get("threshold", 0), "op": errors.get("op", "eq"), "met": False,
                       "unavailable_reason": reason, "non_2xx": errors.get("non_2xx", 0), "conn_errors": errors.get("conn_errors", 0)}
    unmet = sorted(k for k, v in conds.items() if not v.get("met"))
    return {"status": "unsaturated", "conditions": conds, "unsaturated_reasons": unmet}


def leaf(x, reason="S3 計測ハーネスでは採取していない"):
    if isinstance(x, dict) and x.get("status") == "ok" and x.get("value") not in (None, ""):
        return str(x["value"])
    if isinstance(x, dict) and x.get("reason"):
        return {"unavailable": {"reason": str(x["reason"])}}
    return {"unavailable": {"reason": reason}}


def v1_environment(meta):
    em = meta.get("env_manifest") or {}
    host, power, numa = em.get("host") or {}, em.get("cpu_power") or {}, (em.get("irq_numa") or {})
    env = meta.get("environment") or {}
    rustc = env.get("rustc")
    unav = {"unavailable": {"reason": "S3 計測ハーネスでは採取していない（同一機 loopback 計測）"}}
    return {
        "kernel": leaf(host.get("kernel_release")), "microcode": leaf(host.get("microcode")),
        "cpu_model": leaf(host.get("cpu_model")), "governor": leaf(power.get("governor")),
        "turbo": leaf(power.get("turbo")), "cstate": leaf(power.get("cstate_states")),
        "smt": leaf(power.get("smt_control")), "nic": unav, "numa": leaf(numa.get("numa_nodes")),
        "rustc": rustc if isinstance(rustc, str) and rustc else {"unavailable": {"reason": "rustc を採取していない"}},
        "sysctl": {},
        "tool_versions": {k: str(env[k]) for k in ("oha", "jq") if isinstance(env.get(k), str) and env.get(k)},
    }


def median_of(vals):
    return statistics.median(vals) if vals else None


def build_v1(arm, sessions, m5, meta, manifest, rounds, rounds5, run_stamp):
    h = meta.get("harness") or {}
    env = meta.get("environment") or {}
    ma = manifest["arms"][arm]
    w, c = JUDGE_POINT
    excl = {}
    ncpu = env.get("ncpu") if aa.is_int(env.get("ncpu")) and env.get("ncpu") > 0 else None
    pts, invalid, busy = m1_saturation(sessions, arm, rounds)
    lg = [100.0 * p["oha_cores"] / ncpu for p in pts if ncpu and p.get("oha_cores") is not None]
    srv = median_of(busy)
    lgv = median_of(lg)
    rps = median_of(m13_values(sessions, arm, rounds, w, c, "rps", {}))
    conds = {
        "server_cpu": cond(srv, 95, "ge", "計測窓のマシン全体 CPU を取得できない"),
        "rps_growth": dict(cond(None, 2, "lt", "接続数の比較点がない（単一点計測。#1073 と同じ手順を保つため点を足さない）"),
                           compared_with_connections=c),
        "loadgen_cpu": cond(lgv, 70, "lt", "負荷生成の CPU を取得できない"),
        # スキーマ上 errors は non_2xx + conn_errors の和で、invalid は run-probe の無効点の数。
        # 内訳を持たないため conn_errors 欄へ入れる（接続エラー数そのものではない）。
        "errors": {"value": invalid, "threshold": 0, "op": "eq", "met": invalid == 0, "non_2xx": 0, "conn_errors": invalid},
    }
    unmet = [k for k, v in conds.items() if not v["met"]]
    sat = {"status": "saturated" if not unmet else "unsaturated", "conditions": conds}
    if unmet:
        sat["unsaturated_reasons"] = unmet
    sweep = [{"connections": c, "rps": round(rps or 0.0, 2), "server_cpu_pct": round(srv or 0.0, 2),
              "loadgen_cpu_pct": round(lgv or 0.0, 2), "non_2xx": 0, "conn_errors": invalid}]
    load = {"model": "closed", "connections": c, "pipeline_depth": 1, "duration_s": float(h.get("duration_s") or 0),
            "warmup_s": float(h.get("warmup_s") or 0), "runs": rounds}
    cpu = median_of(m13_values(sessions, arm, rounds, w, c, "server_cpu_us_per_req", excl))
    p99 = median_of(m13_values(sessions, arm, rounds, w, c, "p99_ms", {}))
    rss = median_of(m13_values(sessions, arm, rounds, w, c, "rss_hwm_kib", {}))
    unav = lambda r: {"unavailable": {"reason": r}}  # noqa: E731
    cases = []
    m1res = None
    if sat["status"] == "saturated" and cpu is not None and rps is not None:
        m1res = {"rps": round(rps, 2), "cpu_per_request_us": round(cpu, 4)}
    elif sat["status"] == "saturated":
        sat = demote(sat, "M1 の CPU/req または RPS を得られない")
    cases.append({"id": "m1-" + arm, "target": arm, "metric": "M1", "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
                  "load": load, "saturation": sat, "sweep": sweep, "latency": unav("S3 項目計測は遅延分布を採取しない"),
                  "perf_stat": unav("S3 項目計測は perf stat を採取しない"), "result": m1res, "raw": []})
    if cpu is not None and p99 is not None and rss is not None:
        cases.append({"id": "m3-" + arm, "target": arm, "metric": "M3",
                      "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"}, "load": load,
                      "saturation": {"status": "not_applicable", "conditions": conds}, "sweep": sweep,
                      "latency": unav("S3 項目計測は遅延分布を採取しない"), "perf_stat": unav("S3 項目計測は perf stat を採取しない"),
                      "result": {"cpu_per_request_us": round(cpu, 4), "p99_us": round(p99 * 1000, 2), "rss_under_load_kib": rss}, "raw": []})
    for p in M5_PATHS:
        recs = [q for s in sorted((s for s in m5 if s["arm"] == arm), key=lambda s: s["session"])[:rounds5]
                for q in s["paths"] if q["path"] == p]
        cpu5 = median_of([q["cpu_per_request_us"] for q in recs if q.get("cpu_per_request_us")])
        rps5 = median_of([q["rps"] for q in recs if q.get("rps")])
        ratio = median_of([q["ratio_vs_healthy_rps"] for q in recs if q.get("ratio_vs_healthy_rps") is not None])
        last = recs[-1] if recs else None
        if last is None or not isinstance(last.get("saturation"), dict) or not isinstance(last.get("sweep"), list) or not last["sweep"]:
            continue
        # 全セッションで経路・分母とも飽和と明記されたときだけ result を出す（最終セッションだけで決めない）。
        saturated = (last["saturation"].get("status") == "saturated" and None not in (cpu5, rps5, ratio)
                     and all(m5_claimable(q) for q in recs) and len(recs) >= rounds5)
        sat5 = (last["saturation"] if saturated or last["saturation"].get("status") != "saturated"
                else demote(last["saturation"], "全セッションで経路と分母の飽和を確認できない"))
        cases.append({"id": "m5-%s-%s" % (arm, p.replace("_", "-")), "target": arm, "metric": "M5",
                      "axes": {"response_size": "plaintext_small", "connection_lifetime": "reconnect_each" if p in ("payload_too_large_413", "malformed_400") else "keep_alive"},
                      "load": {"model": "closed", "connections": last["connections"], "pipeline_depth": 1,
                               "duration_s": float(h.get("m5_duration_s") or 0), "warmup_s": float(h.get("m5_warmup_s") or 0), "runs": rounds5},
                      "saturation": sat5, "sweep": last["sweep"], "latency": unav("M5 は遅延分布を採取しない"),
                      "perf_stat": unav("S3 項目計測は perf stat を採取しない"),
                      "result": ({"path": p, "rps": round(rps5, 2), "cpu_per_request_us": round(cpu5, 4), "ratio_vs_healthy": round(ratio, 3)}
                                 if saturated and sat5["status"] == "saturated" else None), "raw": []})
    build = ma.get("build") or {}
    target = {"name": arm, "kind": "fandhe", "version": str(manifest.get("version") or "0.0.0") + "+" + manifest["base"][:12],
              "source": "S3 スパイク（BASE + パッチ）", "lockfile": {"path": "Cargo.lock", "sha256": ma.get("lock_sha256") or manifest.get("lock_sha256")},
              "build": {"profile": "release", "lto": str(build.get("lto", "fat")), "codegen_units": int(build.get("codegen_units", 16)),
                        "opt_level": str(build.get("opt_level", "3")), "panic": str(build.get("panic", "unwind")),
                        "rustflags": build.get("rustflags", ""), "target_triple": build.get("target_triple", "unknown")},
              "features": [], "limits": (ma.get("config_dump") or {}).get("limits") or {},
              "limits_golden": {"status": (ma.get("config_dump") or {}).get("status") or "mismatched"},
              "response_headers": {"date": True, "content_type": "text/plain"}}
    if target["limits_golden"]["status"] not in ("matched", "mismatched"):
        target["limits_golden"]["status"] = "mismatched"
    return {"schema": "fandhe-bench-result", "schema_version": "1.0",
            "run": {"id": "%s-%s-s3-%s" % (run_stamp["stamp"], manifest["base"][:12], arm), "started_at": run_stamp["started"],
                    "finished_at": run_stamp["finished"], "commit_sha": manifest["base"], "dirty": bool(h.get("dirty"))},
            "harness": {"script": "benches/spikes/zero-tax/s3/s3-measure.sh",
                        "load_tool": {"name": "oha", "version": str(env.get("oha") or "unknown")},
                        "args": {"rounds_m13": rounds, "rounds_m5": rounds5, "seed": str(h.get("seed", ""))}},
            "environment": v1_environment(meta), "targets": [target], "cases": cases}


# --- 解析本体 ---------------------------------------------------------------------------------

def analyze(sessions, m5, meta, manifest, sched, seed, boot, t_ref, t_ref_note):
    arms = sched["arms"]
    rounds, rounds5 = sched["rounds_m13"], sched["rounds_m5"]
    runs = check_runs(meta, sessions, m5, sched)
    h = meta.get("harness") or {}
    w, c = JUDGE_POINT
    stats = {a: {} for a in arms}
    ths = {}
    excl = {a: {} for a in arms}
    specs = []  # (key, getter)
    for key, _, _ in M13_JUDGE:
        specs.append(("m13:w%dc%d:%s" % (w, c, key), key, "m13", None))
    for key in M13_REF:
        specs.append(("m13:w%dc%d:%s" % (w, c, key), key, "m13", None))
    for p in M5_PATHS:
        specs.append(("m5:%s:%s" % (p, M5_JUDGE), M5_JUDGE, "m5", p))
        specs.append(("m5:%s:%s" % (p, M5_REF), M5_REF, "m5", p))
    # 参考として w2c256 も比を出す（判定には使わない）
    ref_points = sorted({(p["workers"], p["conns"]) for s in sessions for p in s["points"]} - {JUDGE_POINT})
    for (rw, rc) in ref_points:
        for key in ["server_cpu_us_per_req", "p99_ms", "rps"]:
            specs.append(("m13:w%dc%d:%s" % (rw, rc, key), key, "m13r", (rw, rc)))

    def vals(arm, kind, key, extra):
        if kind == "m13":
            e = excl[arm].setdefault("w%dc%d:%s" % (w, c, key), {})
            return m13_values(sessions, arm, rounds, w, c, key, e)
        if kind == "m13r":
            return m13_values(sessions, arm, rounds, extra[0], extra[1], key, {})
        return m5_values(m5, arm, rounds5, extra, key)

    for sk, key, kind, extra in specs:
        base = vals(BASE, kind, key, extra)
        aa_v = vals(BASE_AA, kind, key, extra)  # 除外計数が二重にならないよう 1 回だけ評価する
        n_expected = rounds5 if kind == "m5" else rounds
        if kind != "m13r":
            ref = t_ref.get(key) if kind == "m13" and key in t_ref else None
            ths[sk] = threshold(base, aa_v, n_expected, "%s:mde:%s" % (seed, sk), boot, ref)
        for a in arms:
            if a == BASE:
                continue
            stats[a][sk] = ratio_stats(base, aa_v if a == BASE_AA else vals(a, kind, key, extra), "%s:ci:%s:%s" % (seed, a, sk), boot)
    items = []
    for arm, issue, name in ITEMS:
        if arm not in arms:
            continue
        d = decide(arm, stats, ths, manifest["arms"][arm], rounds, m5_pinned=bool(h.get("server_cpus")) and bool(h.get("loadgen_cpus")),
                   base_arms=manifest["arms"])
        d.update({"id": arm, "issue": issue, "name": name, "arm": arm})
        items.append(d)
    items.append(dict(PRESERIALIZE))
    stamp = meta.get("run_stamp") or {"stamp": "19700101T000000Z", "started": "1970-01-01T00:00:00Z", "finished": "1970-01-01T00:00:00Z"}
    v1 = {a: build_v1(a, sessions, m5, meta, manifest, rounds, rounds5, stamp) for a in arms}
    sat_m1 = {a: v1[a]["cases"][0]["saturation"] for a in arms}
    return {
        "schema": SCHEMA,
        "analysis": {"rules_version": RULES_VERSION, "seed": seed, "boot_iters": boot, "go_factor": aa.GO_FACTOR, "t_step": aa.T_STEP,
                     "t_target": aa.T_TARGET, "worker_util_min": UTIL_MIN, "judge_point": "w%dc%d" % JUDGE_POINT,
                     "rounds_m13": rounds, "rounds_m5": rounds5, "t_ref_note": t_ref_note, "t_ref": t_ref,
                     "decision_rule": ("go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。"
                                       "T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。")},
        "arms": {a: {k: v for k, v in manifest["arms"][a].items()} for a in arms},
        "thresholds": ths, "stats": stats, "excluded": excl, "items": items, "m1_saturation": sat_m1,
        "schedule": sched, "environment": meta.get("environment", {}), "harness": h,
        **({"runs": runs} if runs is not None else {}),
        "sessions": sessions, "m5_sessions": m5, "_v1": v1,
    }


# --- md ---------------------------------------------------------------------------------------

def pct(x):
    return "%.2f%%" % (x * 100)


VERDICT_JA = {"go": "Go", "no_go": "No-Go", "no_go_regression": "No-Go（退行）", "hold_regression_suspect": "保留（退行疑い）",
              "undeterminable": "判定不能（保留）"}


def m5_saturation_rows(m5):
    """M5 の飽和を経路 x 腕で数える（主張に使えるのは saturated かつ denominator_saturated の行だけ）。"""
    agg = {}
    for s in m5:
        for p in s.get("paths", []):
            r = agg.setdefault((p["path"], s["arm"]), {"n": 0, "sat": 0, "den": 0, "claim": 0, "reasons": {}})
            r["n"] += 1
            r["sat"] += 1 if p.get("saturated") is True else 0
            r["den"] += 1 if p.get("denominator_saturated") is True else 0
            r["claim"] += 1 if m5_claimable(p) else 0
            for why in (p.get("saturation") or {}).get("unsaturated_reasons", []):
                r["reasons"][why] = r["reasons"].get(why, 0) + 1
    return [(k[0], k[1], v) for k, v in sorted(agg.items())]


def render_smoke(smoke):
    """付帯情報（smoke の位置づけ・実測時間・費用・本番見積り）を JSON の smoke から描く。数値は JSON の値をそのまま使う。"""
    L = []
    for sec in smoke.get("sections", []):
        L += ["## %s" % sec["title"], ""]
        L += ["- %s" % n for n in sec.get("notes", [])]
        if sec.get("notes"):
            L.append("")
        for t in sec.get("tables", []):
            if t.get("title"):
                L += ["**%s**" % t["title"], ""]
            L.append("| " + " | ".join(t["header"]) + " |")
            L.append("|" + "|".join("---" for _ in t["header"]) + "|")
            L += ["| " + " | ".join(str(c) for c in row) + " |" for row in t["rows"]]
            L.append("")
    return L


def render(doc):
    a = doc["analysis"]
    smoke = doc.get("smoke")
    title = "# S3 項目ごとの計測（#1107）" + ("— %s" % smoke["label"] if smoke else "")
    L = [title, "",
         "> 本ファイルは `s3-measure.sh render` が JSON（正本）から生成する。数値は手で書き写さない。", ""]
    if smoke:
        L += ["> **%s**" % smoke["caveat"], ""] + render_smoke(smoke)
    L += ["## 1. 結論", "",
         "| 項目 | イシュー | 判定 | 改善幅 | T_used | 根拠 |", "|---|---|---|---:|---:|---|"]
    for it in doc["items"]:
        if it.get("status") == "not_performed":
            L.append("| %s | #%d | 実施せず | | | %s（%s） |" % (it["name"], it["issue"], it["reason"], it["evidence"]))
            continue
        p = it["primary"]
        L.append("| %s | #%d | %s | %s | %s | %s |" % (
            it["name"], it["issue"], VERDICT_JA[it["verdict"]],
            pct(p["improvement"]) if "improvement" in p else "-", pct(p["t_used"]) if "t_used" in p else "-", "; ".join(it["reasons"])))
    L += ["", "## 2. 手順", "",
          "- 腕: %s。base-aa は base と同一バイナリ（sha256 一致を確認済み）で、実行内の A/A 対照として MDE を求める。" % ", ".join(doc["schedule"]["arms"]),
          "- 1 ラウンドで全腕を 1 回ずつシード付き無作為順に測る。毎セッションでサーバを再起動し、直前に静穏確認を通す。",
          "- M1/M3: %d ラウンド、点 %s（判定は %s のみ。他は参考）。M5: %d ラウンド。" % (a["rounds_m13"], "ワーカ x 接続の固定 2 点", a["judge_point"], a["rounds_m5"]),
          "- 閾値: T_run = ceil_0.5%%(%g x MDE_run)（最小 1 刻み）、T_used = max(T_run, T_ref)。T_ref は #1073 の同点・同指標の T（使用可のものだけ）。" % a["go_factor"],
          "- %s" % a["decision_rule"], "- 区間（95%）は記録するが判定に使わない。A/A で区間判定の偽陽性が高かったため。", ""]
    if doc.get("runs"):
        L += ["- 実行（VM）: %d 回に分けて測った。件数（M1/M3・M5）: %s。実行番号は匿名の連番で、実行ごとの環境は meta.json にある。" % (
            len(doc["runs"]), "、".join("実行 %d = %d・%d" % (r["run"], r["m13_sessions"], r["m5_sessions"]) for r in doc["runs"])), ""]
    if a.get("t_ref_note"):
        L += ["- T_ref: " + a["t_ref_note"], ""]
    L += ["## 3. 閾値（実行内 A/A）", "", "| 指標 | m(base) | m(A/A) | MDE_run | T_run | T_ref | T_used | 使用可 |", "|---|---:|---:|---:|---:|---:|---:|---|"]
    for k, t in sorted(doc["thresholds"].items()):
        if "mde_run" in t:
            L.append("| %s | %d | %d | %s | %s | %s | %s | %s |" % (k, t["m_base"], t["m_aa"], pct(t["mde_run"]), pct(t["t_run"]),
                                                              pct(t["t_ref"]) if t["t_ref"] is not None else "なし", pct(t["t_used"]), "はい" if t["usable"] else "いいえ（" + t["reason"] + "）"))
        else:
            L.append("| %s | %d | %d | - | - | - | - | いいえ（%s） |" % (k, t["m_base"], t["m_aa"], t["reason"]))
    L += ["", "## 4. 指標ごとの比（腕 / base）", "", "| 腕 | 指標 | n | 比 | 95% 区間 |", "|---|---|---:|---:|---|"]
    for arm in doc["schedule"]["arms"]:
        if arm == BASE:
            continue
        for k, s in sorted(doc["stats"][arm].items()):
            if s.get("insufficient"):
                L.append("| %s | %s | 不足 | | |" % (arm, k))
            else:
                L.append("| %s | %s | %d | %.4f | [%.4f, %.4f] |" % (arm, k, s["n_item"], s["ratio"], s["ci95"][0], s["ci95"][1]))
    L += ["", "## 5. 非退行の検査", ""]
    for it in doc["items"]:
        if it.get("status") == "not_performed" or not it.get("checks"):
            continue
        L.append("- %s: %s" % (it["name"], ", ".join("%s=%s" % (c["name"], c["status"]) for c in it["checks"])))
    L += ["", "## 6. M1 の飽和の評価", "",
          "M1 は 4 条件（サーバ全コア >= 95%%、接続数増での RPS 伸び < 2%%、負荷生成 < 70%%、エラー 0）をすべて満たさなければ「未飽和」とし、数値（result）を出さない。"
          "本ハーネスは同一機・単一点（#1073 と同じ手順）のため、RPS の伸びの比較点がなく M1 は常に未飽和になる。"
          "判定は主指標（CPU/req、worker_util >= %.1f のセッションのみ）で行い、worker_util は飽和の代理指標にすぎない。" % a["worker_util_min"], ""]
    for arm, s in sorted(doc["m1_saturation"].items()):
        L.append("- %s: %s（%s）" % (arm, s["status"], ", ".join(s.get("unsaturated_reasons", [])) or "なし"))
    rows = m5_saturation_rows(doc.get("m5_sessions", []))
    if rows:
        L += ["", "### M5 の飽和（経路 x 腕、セッション数）", "",
              "主張に使えるのは「飽和」かつ「分母飽和」（正常経路も飽和）のセッションだけ。未達の条件は bench-reject の飽和条件の名前。", "",
              "| 経路 | 腕 | n | 飽和 | 分母飽和 | 主張に使える | 未達の条件（件数） |", "|---|---|---:|---:|---:|---:|---|"]
        for path, arm, r in rows:
            L.append("| %s | %s | %d | %d | %d | %d | %s |" % (path, arm, r["n"], r["sat"], r["den"], r["claim"],
                                                         ", ".join("%s=%d" % kv for kv in sorted(r["reasons"].items())) or "なし"))
    L += ["", "## 7. 設定ダンプと AC18", "", "| 腕 | 設定ダンプ | AC18 | パッチ |", "|---|---|---|---|"]
    for arm, m in sorted(doc["arms"].items()):
        L.append("| %s | %s | %s | %s |" % (arm, (m.get("config_dump") or {}).get("status", "未記録"), (m.get("ac18") or {}).get("status", "未記録"),
                                           ", ".join(p["name"] for p in m.get("patches", [])) or "なし"))
    L += ["", "## 8. 実施しなかった項目", ""]
    for it in doc["items"]:
        if it.get("status") == "not_performed":
            L.append("- %s（#%d）: %s。出典: `%s`。%s" % (it["name"], it["issue"], it["reason"], it["source"], it["evidence"]))
    L += ["", "## 9. 限界", "",
          "- 同一機・同一物理ノードの計測で、負荷生成とサーバが CPU を奪い合う。同居する他 VM の負荷は loadavg に現れない。",
          "- T_ref は別環境（GCP）の値で、下限として使うのは安全側だが、この環境の MDE ではない。実行内 A/A の T_run が主である。",
          "- 腕ごとのビルドはコード配置が異なる。A/A（同一バイナリ）はこの差を含まないため、差が大きく出る側に偏りうる。",
          "- 上限を緩めた構成の数値は根拠に使っていない（設定ダンプが golden と一致しない腕は Go にならない）。"]
    if len(doc.get("runs") or []) > 1:
        L.append("- 複数の実行（VM）にまたがる。実行ごとに別の VM・物理ホストになり、「同じ VM での相対比較」の前提が崩れる。"
                 "実行間の差は MDE_run に混ざり、検出できない。ラウンド（全腕 1 回ずつ）は 1 つの実行の中に収める（実行をまたぐのは M1/M3 と M5 の境のみ）。")
    L.append("")
    return "\n".join(L) + "\n"


# --- CLI --------------------------------------------------------------------------------------

def get_opt(args, name, default=None):
    if name in args:
        i = args.index(name)
        if i + 1 >= len(args):
            raise SystemExit(usage())
        return args[i + 1]
    return default


def usage():
    sys.stderr.write(
        "使い方: s3_measure.py schedule --seed S --rounds N --m5-rounds N --arms a,b,...\n"
        "        s3_measure.py check-schedule --file F --arms a,b,...\n"
        "        s3_measure.py check-topology --server CPUS --loadgen CPUS --topology F   （F は lscpu -p=CPU,CORE,SOCKET の出力）\n"
        "        s3_measure.py analyze --sessions F --m5 F --meta F --manifest F --schedule F --seed S --out-dir D [--t-ref F] [--boot N]\n"
        "        s3_measure.py check-runs --meta F --sessions F --m5 F --schedule F   （実行番号の連続性・重複・順序）\n"
        "        s3_measure.py render --input F\n")
    return 2


OS_KNOWN_LINKS = ("tmp", "var", "etc")


def os_known_link(acc, name):
    """ルート直下の macOS 既知リンク（/tmp・/var・/etc -> private/<同名>）だけを許可する。"""
    if os.path.dirname(acc) != "/" or name not in OS_KNOWN_LINKS:
        return False
    try:
        return os.readlink(acc) in ("private/" + name, "/private/" + name)
    except OSError:
        return False


def check_out_path(path):
    """出力先の絶対パスを返す。".." を含む・空・経路の全要素（自身を含む）が symlink のものを拒否する。
    許可する symlink は OS 由来の固定リストだけ: ルート直下の /tmp・/var・/etc で、リンク先が
    private/<同名> または /private/<同名> に厳密一致するもの（macOS の既知のリンク）。所有者は見ない。
    シェル版は lib/safe-out.sh の safe_out_path で、同じ規則にそろえている。"""
    if not path or ".." in path.split("/"):
        raise InputError("出力先が不正（空または .. を含む）")
    ab = path if os.path.isabs(path) else os.path.join(os.getcwd(), path)
    acc = ""
    for c in ab.split("/"):
        if not c:
            continue
        acc += "/" + c
        try:
            st = os.lstat(acc)
        except FileNotFoundError:
            continue
        except OSError as e:
            raise InputError("出力先を調べられない: %s" % e)
        if os.path.islink(acc) and not os_known_link(acc, c):
            raise InputError("出力先の経路に symlink がある: " + acc)
    return ab


def open_out_dir(path):
    """出力ディレクトリを検査・作成し、symlink をたどらず開いたディレクトリ FD を返す。"""
    if not hasattr(os, "O_NOFOLLOW") or not hasattr(os, "O_DIRECTORY"):
        raise InputError("この環境は O_NOFOLLOW / O_DIRECTORY を持たず、安全に書けない")
    ab = check_out_path(path)
    try:
        os.makedirs(ab, exist_ok=True)
    except OSError as e:
        raise InputError("出力先を作れない: %s" % e)
    ab = check_out_path(ab)  # 作成後にもう一度（途中要素の差し替え対策）
    try:
        return os.open(ab, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    except OSError as e:
        raise InputError("出力先を開けない: %s" % e)


def write_in_dir(dir_fd, name, text):
    """ディレクトリ FD 基準で、既存の symlink（宛先なしを含む）をたどらず書く。"""
    if not name or "/" in name or name in (".", ".."):
        raise InputError("出力ファイル名が不正")
    flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW
    try:
        fd = os.open(name, flags, 0o644, dir_fd=dir_fd)
    except OSError as e:
        raise InputError("書けない（symlink の可能性）: %s: %s" % (name, e))
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)


def parse_cpu_list(text, name):
    """CPU リスト（例 0-3,6）を整数の集合へ展開する。形式不正・逆順の範囲・空は拒否する。"""
    if not re.fullmatch(r"[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*", text or ""):
        raise InputError("%s が CPU リスト形式でない: %r" % (name, text))
    out = set()
    for part in text.split(","):
        lo, _, hi = part.partition("-")
        lo, hi = int(lo), int(hi or lo)
        if hi < lo or hi - lo > 4095:
            raise InputError("%s の範囲が不正: %s" % (name, part))
        out.update(range(lo, hi + 1))
    return out


def parse_lscpu_topology(text):
    """`lscpu -p=CPU,CORE,SOCKET` の出力を {cpu: (socket, core)} へ読む。読めない行があれば拒否する（fail-closed）。"""
    topo = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        cols = line.split(",")
        if len(cols) != 3 or not all(re.fullmatch(r"[0-9]+", c) for c in cols):
            raise InputError("トポロジの行を読めない: %r" % line)
        cpu, core, sock = (int(c) for c in cols)
        if cpu in topo:
            raise InputError("トポロジに cpu%d が重複している" % cpu)
        topo[cpu] = (sock, core)
    if not topo:
        raise InputError("トポロジが空（lscpu の出力を読めない）")
    return topo


def check_topology(server, loadgen, topo_text):
    """サーバと負荷生成の CPU 集合が物理コアを共有しないことを検査する。

    SMT の兄弟（同じ (SOCKET, CORE) の論理 CPU）が両集合にまたがると、負荷生成がサーバの
    実行資源を食い、M5 の飽和条件（サーバ >= 95%・負荷生成 < 70%）が成立しない（#1195）。
    """
    s, l = parse_cpu_list(server, "S3_SERVER_CPUS"), parse_cpu_list(loadgen, "S3_LOADGEN_CPUS")
    both = sorted(s & l)
    if both:
        raise InputError("サーバと負荷生成の CPU が重複している: %s" % ",".join(map(str, both)))
    topo = parse_lscpu_topology(topo_text)
    missing = sorted((s | l) - set(topo))
    if missing:
        raise InputError("トポロジに無い CPU を指定している: %s" % ",".join(map(str, missing)))
    shared = sorted({topo[c] for c in s} & {topo[c] for c in l})
    if shared:
        desc = ["socket%d/core%d(%s)" % (k[0], k[1], ",".join("cpu%d" % c for c in sorted(topo) if topo[c] == k)) for k in shared]
        raise InputError("SMT の兄弟がサーバと負荷生成にまたがっている: %s" % " ".join(desc))


def main(argv):
    if len(argv) < 2:
        return usage()
    cmd, args = argv[1], argv[2:]
    try:
        if cmd == "schedule":
            seed, rounds, r5, arms = (get_opt(args, "--seed"), get_opt(args, "--rounds"), get_opt(args, "--m5-rounds"), get_opt(args, "--arms"))
            if not (seed and arms and rounds and r5 and rounds.isdigit() and r5.isdigit()) or not 1 <= int(rounds) <= 200 or not 1 <= int(r5) <= 200:
                return usage()
            sys.stdout.write(aa.dump(make_schedule(seed, int(rounds), int(r5), parse_arms(arms))))
        elif cmd == "check-schedule":
            f, arms = get_opt(args, "--file"), get_opt(args, "--arms")
            if not (f and arms):
                return usage()
            validate_schedule(read_json(f), parse_arms(arms))
        elif cmd == "analyze":
            need = {k: get_opt(args, k) for k in ("--sessions", "--m5", "--meta", "--manifest", "--schedule", "--seed", "--out-dir")}
            if not all(need.values()):
                return usage()
            boot = int(get_opt(args, "--boot", "10000"))
            if boot < 2:
                return usage()
            sched = read_json(need["--schedule"])
            arms = parse_arms(",".join(sched.get("arms", [])))
            validate_schedule(sched, arms)
            manifest = read_json(need["--manifest"])
            if not isinstance(manifest, dict) or not isinstance(manifest.get("arms"), dict) or not re.match(r"^[0-9a-f]{40}$", str(manifest.get("base", ""))):
                raise InputError("manifest が不正")
            for a in arms:
                if a not in manifest["arms"]:
                    raise InputError("manifest に腕 %s が無い" % a)
            meta = read_json(need["--meta"])
            if not isinstance(meta, dict):
                raise InputError("meta が object でない")
            sessions, m5 = load_m13(need["--sessions"], arms), load_m5(need["--m5"], arms)
            t_ref, note = ({}, "T_ref を指定していない。T_run のみを使う")
            if get_opt(args, "--t-ref"):
                t_ref, note = load_t_ref(get_opt(args, "--t-ref"))
                note = note or "#1073 の同点・同指標の T（使用可のもの）を下限として使う"
            doc = analyze(sessions, m5, meta, manifest, sched, need["--seed"], boot, t_ref, note)
            v1 = doc.pop("_v1")
            dfd = open_out_dir(need["--out-dir"])
            try:
                for a, d in v1.items():
                    write_in_dir(dfd, a + ".json", aa.dump(d))
            finally:
                os.close(dfd)
            sys.stdout.write(aa.dump(doc))
        elif cmd == "check-runs":
            need = {k: get_opt(args, k) for k in ("--meta", "--sessions", "--m5", "--schedule")}
            if not all(need.values()):
                return usage()
            sched = read_json(need["--schedule"])
            arms = parse_arms(",".join(sched.get("arms", [])))
            meta = read_json(need["--meta"])
            if not isinstance(meta, dict):
                raise InputError("meta が object でない")
            check_runs(meta, load_m13(need["--sessions"], arms), load_m5(need["--m5"], arms), sched)
        elif cmd == "check-topology":
            sc, lc, tf = get_opt(args, "--server"), get_opt(args, "--loadgen"), get_opt(args, "--topology")
            if not (sc and lc and tf):
                return usage()
            check_topology(sc, lc, read_text(tf))
        elif cmd == "render":
            f = get_opt(args, "--input")
            if not f:
                return usage()
            doc = read_json(f)
            if doc.get("schema") != SCHEMA:
                raise InputError("schema 不一致")
            sys.stdout.write(render(doc))
        else:
            return usage()
    except InputError as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 1
    except ValueError:
        return usage()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

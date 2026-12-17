#!/usr/bin/env python3
"""A/A 計測（同一バイナリ 2 系統）から比の区間・偽陽性率・MDE・Go 閾値 T を求める。

- サブコマンド: schedule / analyze / render（標準ライブラリのみ。`python3 -E` で起動する）
- 入力: sessions.jsonl（1 行 1 セッション）・schedule.json・meta.json。2 MiB まで
- 終了コード: 0 成功 / 1 入力不正 / 2 使い方の誤り
- 同じ入力・シードからはバイト単位で同じ出力になる
"""

import json
import math
import os
import random
import re
import statistics
import sys

MAX_INPUT_BYTES = 2 * 1024 * 1024
SCHEMA = "aa-mde/v1"
METRICS = ["server_cpu_us_per_req", "rps", "machine_cpu_us_per_req", "p99_ms"]
PRIMARY = "server_cpu_us_per_req"
Z_SUM = 1.959964 + 0.841621  # 両側 alpha=0.05 と検出力 80%
GO_FACTOR = 3.0
T_STEP = 0.005
T_TARGET = 0.05
SHRINK_STOP = 0.10
STAGES_N = [20, 30, 40, 50, 60]  # 系統ごとの総セッション数 N（m = N/2）

SESSION_KEYS = {"session", "arm", "order_index", "loadavg_before", "points"}
POINT_KEYS = {
    "workers", "conns", "valid", "invalid_reason", "worker_util", "oha_cores",
    "server_cpu_us_per_req", "rps", "machine_cpu_us_per_req", "p99_ms", "machine",
    "loadgen_busy_pct", "rate_ratio", "tool", "pinned_busy_pct", "pinned_topn_min_busy_pct",
}
MACHINE_KEYS = {"busy_pct", "softirq_pct", "steal_pct"}
MAX_SCHEDULE = 1000  # 予定表の総セッション数の上限（起動時検査 check_plan と共有）
ARM_RE = re.compile(r"^[A-Z][A-Z0-9]?$")
LOADGEN_BUSY_MAX = 70.0  # 生成機の CPU 使用率（%）。以上なら生成機律速として除外
RATE_MET_MIN = 0.98  # 開ループで達成率がこれ未満なら除外


class InputError(Exception):
    pass


def load_json_file(path):
    try:
        if os.path.getsize(path) > MAX_INPUT_BYTES:
            raise InputError("入力が 2 MiB を超える: " + os.path.basename(path))
        with open(path, "r", encoding="utf-8") as f:
            text = f.read()
    except OSError as e:
        raise InputError("読めない: " + str(e))
    return text


def reject_const(name):
    raise InputError("NaN/Infinity は不正")


def parse_json(text):
    try:
        return json.loads(text, parse_constant=reject_const)
    except ValueError as e:
        raise InputError("JSON 不正: " + str(e))


def check_strings(obj):
    """文字列にホームや絶対パス・親ディレクトリ参照を含めない。"""
    if isinstance(obj, str):
        if obj.startswith("/") or ".." in obj or obj.startswith("~"):
            raise InputError("絶対パスまたは .. を含む文字列は不正")
    elif isinstance(obj, dict):
        for k, v in obj.items():
            check_strings(k)
            check_strings(v)
    elif isinstance(obj, list):
        for v in obj:
            check_strings(v)


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def check_number(v, what):
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        raise InputError(what + " は数値であること")
    if math.isnan(v) or math.isinf(v) or v < 0:
        raise InputError(what + " は有限の非負値であること")


def load_sessions(path):
    sessions, seen = [], set()
    for ln, line in enumerate(load_json_file(path).splitlines(), 1):
        if not line.strip():
            continue
        s = parse_json(line)
        check_strings(s)
        if not isinstance(s, dict) or set(s) - SESSION_KEYS:
            raise InputError("sessions.jsonl:%d 未知のキー" % ln)
        if not is_int(s.get("session")) or not isinstance(s.get("arm"), str) or not ARM_RE.match(s["arm"]):
            raise InputError("sessions.jsonl:%d session/arm 不正" % ln)
        if "order_index" in s and not is_int(s["order_index"]):
            raise InputError("sessions.jsonl:%d order_index 不正" % ln)
        if s["session"] in seen:
            raise InputError("セッション重複: %d" % s["session"])
        seen.add(s["session"])
        pts = s.get("points")
        if not isinstance(pts, list):
            raise InputError("points が配列でない")
        for p in pts:
            if not isinstance(p, dict) or set(p) - POINT_KEYS:
                raise InputError("points に未知のキー")
            for k in ("workers", "conns"):
                if not is_int(p.get(k)) or p[k] < 1:
                    raise InputError(k + " 不正")
            if "valid" in p and not isinstance(p["valid"], bool):
                raise InputError("valid は真偽値であること")
            if "tool" in p and p["tool"] not in ("closed", "open", "pipeline"):
                raise InputError("tool 不正")
            for k in METRICS + ["worker_util", "oha_cores", "loadgen_busy_pct", "rate_ratio"]:
                if p.get(k) is not None:
                    check_number(p[k], k)
            if p.get("pinned_topn_min_busy_pct") is not None:
                check_number(p["pinned_topn_min_busy_pct"], "pinned_topn_min_busy_pct")
            pb = p.get("pinned_busy_pct")
            if pb is not None:
                if not isinstance(pb, list) or not 1 <= len(pb) <= 1024:
                    raise InputError("pinned_busy_pct は 1〜1024 件の配列であること")
                for v in pb:
                    check_number(v, "pinned_busy_pct")
            m = p.get("machine") or {}
            if not isinstance(m, dict) or set(m) - MACHINE_KEYS:
                raise InputError("machine に未知のキー")
            for k, v in m.items():
                if v is not None:
                    check_number(v, "machine." + k)
        sessions.append(s)
    return sessions


def make_schedule(seed, pairs, arm_list=None):
    """arm_list=None は従来の 2 系統（出力不変）。指定時は各ブロック内を無作為順にする。"""
    rng = random.Random("schedule:%s" % seed)
    order = []
    for pair in range(pairs):
        arms = list(arm_list) if arm_list else ["A", "B"]
        rng.shuffle(arms)
        for arm in arms:
            order.append({"index": len(order), "arm": arm, "pair": pair})
    return {"schema": SCHEMA + "-schedule", "seed": seed, "sessions_per_arm": pairs, "order": order}


def validate_schedule(doc):
    """予定表を検証する。index は位置と一致する整数、arm は "A" か "B" のみ（パス連結に使うため fail-closed）。"""
    if not isinstance(doc, dict) or not isinstance(doc.get("order"), list) or not doc["order"]:
        raise InputError("schedule の order が不正")
    if len(doc["order"]) > MAX_SCHEDULE:
        raise InputError("schedule の order が大きすぎる")
    for pos, e in enumerate(doc["order"]):
        if not isinstance(e, dict):
            raise InputError("schedule の要素が object でない（%d）" % pos)
        if not is_int(e.get("index")) or e["index"] != pos:
            raise InputError("schedule の index が不正（%d）" % pos)
        if not isinstance(e.get("arm"), str) or not ARM_RE.match(e["arm"]):
            raise InputError("schedule の arm が不正（%d）" % pos)
        if not is_int(e.get("pair")) or e["pair"] < 0:
            raise InputError("schedule の pair が不正（%d）" % pos)


def percentile(sorted_vals, q):
    idx = q * (len(sorted_vals) - 1)
    lo = math.floor(idx)
    hi = math.ceil(idx)
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * (idx - lo)


def boot_ci(a, b, rng, iters):
    ratios = []
    na, nb = len(a), len(b)
    for _ in range(iters):
        ma = statistics.median(rng.choices(a, k=na))
        mb = statistics.median(rng.choices(b, k=nb))
        ratios.append(mb / ma)
    ratios.sort()
    return percentile(ratios, 0.025), percentile(ratios, 0.975)


def se_log_ratio(a, b, m, rng, iters):
    logs = []
    for _ in range(iters):
        ma = statistics.median(rng.choices(a, k=m))
        mb = statistics.median(rng.choices(b, k=m))
        logs.append(math.log(mb / ma))
    return statistics.stdev(logs)


def mde_from_se(se):
    return math.exp(Z_SUM * se) - 1


def ceil_step(x):
    """x を T_STEP の倍数へ切り上げる。下限は 1 刻み（ゼロ分散で MDE=0 でも T=0 にしない）。"""
    return max(T_STEP, math.ceil(x / T_STEP - 1e-9) * T_STEP)


def saturated(p, util_min, pinned_min=None):
    """飽和の判定。pinned_min 指定時（層 3）は固定コアの上位 N（N=ワーカ数）の最小 busy で見る。
    旧データなどで pinned_topn_min_busy_pct が無いときは黙って合格にせず、worker_util へ明示的に戻す。
    戻り値: (飽和しているか, 旧条件へ戻したか)"""
    if pinned_min is not None and p.get("pinned_topn_min_busy_pct") is not None:
        return p["pinned_topn_min_busy_pct"] >= pinned_min, False
    return p.get("worker_util") is not None and p["worker_util"] >= util_min, pinned_min is not None


def usable(sessions, arm, n, workers, conns, metric, util_min, excl, tool=None, pinned_min=None):
    """arm の先頭 n セッションから、指定点・指標の有効値を順に返す。除外理由を excl に数える。
    pinned_min を渡すと飽和の判定を固定コアの busy へ差し替える（既定は従来の worker_util）。旧条件へ戻した件数は
    excl["legacy_util_fallback"] に数える。"""
    vals = []
    ss = sorted((s for s in sessions if s["arm"] == arm), key=lambda s: s.get("order_index", s["session"]))[:n]
    for s in ss:
        p = next((q for q in s["points"] if q["workers"] == workers and q["conns"] == conns
                  and (tool is None or q.get("tool", "closed") == tool)), None)
        if p is None:
            excl["missing"] = excl.get("missing", 0) + 1
        elif not p.get("valid"):
            excl["invalid"] = excl.get("invalid", 0) + 1
        elif p.get("loadgen_busy_pct") is not None and p["loadgen_busy_pct"] >= LOADGEN_BUSY_MAX:
            excl["loadgen_bound"] = excl.get("loadgen_bound", 0) + 1
        elif p.get("rate_ratio") is not None and p["rate_ratio"] < RATE_MET_MIN:
            excl["rate_unmet"] = excl.get("rate_unmet", 0) + 1
        elif tool in ("open", "pipeline"):
            if p.get(metric) is None or p[metric] <= 0:
                excl["no_value"] = excl.get("no_value", 0) + 1
            else:
                vals.append(p[metric])
        else:
            ok, legacy = saturated(p, util_min, pinned_min)
            if legacy:
                excl["legacy_util_fallback"] = excl.get("legacy_util_fallback", 0) + 1
            if not ok:
                excl["unsaturated"] = excl.get("unsaturated", 0) + 1
            elif p.get(metric) is None or p[metric] <= 0:
                excl["no_value"] = excl.get("no_value", 0) + 1
            else:
                vals.append(p[metric])
    return vals


def stage_stats(a, b, seed_key, boot, m):
    rng = random.Random(seed_key)
    ratio = statistics.median(b) / statistics.median(a)
    lo, hi = boot_ci(a, b, rng, boot)
    se = se_log_ratio(a, b, m, rng, boot)
    mde = mde_from_se(se)
    return {
        "n_a": len(a), "n_b": len(b), "median_a": statistics.median(a), "median_b": statistics.median(b),
        "ratio": ratio, "ci95": [lo, hi], "ci_contains_1": lo <= 1 <= hi,
        "m": m, "se_log_ratio": se, "mde": mde, "t": ceil_step(GO_FACTOR * mde),
    }


def false_positive(a, b, m, t, seed_key, reps, boot):
    rng = random.Random(seed_key)
    excl_ci = big = 0
    for _ in range(reps):
        sa, sb = rng.sample(a, m), rng.sample(b, m)
        ratio = statistics.median(sb) / statistics.median(sa)
        lo, hi = boot_ci(sa, sb, rng, boot)
        if not (lo <= 1 <= hi):
            excl_ci += 1
        if abs(ratio - 1) >= t:
            big += 1
    pooled = a + b
    obs = abs(math.log(statistics.median(b) / statistics.median(a)))
    ge = 0
    for _ in range(reps):
        rng.shuffle(pooled)
        pa, pb = pooled[:len(a)], pooled[len(a):]
        if abs(math.log(statistics.median(pb) / statistics.median(pa))) >= obs:
            ge += 1
    return {
        "reps": reps, "boot_iters": boot, "ci_excludes_1": excl_ci, "ci_excludes_1_rate": excl_ci / reps,
        "ratio_ge_t": big, "ratio_ge_t_rate": big / reps,
        "permutation_p": (ge + 1) / (reps + 1),
    }


def analyze(sessions, meta, seed, boot, fp_reps, fp_boot, util_min, stages, min_n=STAGES_N[0]):
    points = sorted({(p["workers"], p["conns"]) for s in sessions for p in s["points"]})
    if not points:
        raise InputError("点が無い")
    per_arm = {"A": 0, "B": 0}
    for s in sessions:
        if s["arm"] not in per_arm:
            raise InputError("v1 の analyze は系統 A/B のみ（%s は不可。3 系統は aa_mde_v2 を使う）" % s["arm"])
        per_arm[s["arm"]] += 1
    avail = min(per_arm.values())
    if avail < min_n:
        raise InputError("系統あたりセッション数 %d が最低 N=%d に未達（未完了。計測を続けること）" % (avail, min_n))
    # 評価する段は min_n <= n <= avail のみ（min_n は解析段の下限。該当が無ければ fail-closed）。
    stages = [n for n in stages if min_n <= n <= avail]
    if not stages:
        raise InputError("min_n=%d 以上かつ系統あたり %d 以下の評価段が無い（未完了。計測を続けるか --min-n を見直すこと）" % (min_n, avail))
    result_stages = []
    prev_mde = {}
    chosen = None
    final_reached = False
    for n in stages:
        m = max(2, n // 2)
        entry = {"n_per_arm": n, "m": m, "points": {}}
        t_ok = True
        shrink_ok = bool(prev_mde)
        for (w, c) in points:
            key = "w%dc%d" % (w, c)
            entry["points"][key] = {}
            for metric in METRICS:
                excl, excl_b = {}, {}
                a = usable(sessions, "A", n, w, c, metric, util_min, excl)
                b = usable(sessions, "B", n, w, c, metric, util_min, excl_b)
                if len(a) < 3 or len(b) < 3:
                    entry["points"][key][metric] = {"insufficient": True, "n_a": len(a), "n_b": len(b), "excluded_a": excl, "excluded_b": excl_b}
                    if metric == PRIMARY:
                        t_ok = False
                        shrink_ok = False
                    continue
                st = stage_stats(a, b, "%s:%d:%s:%s" % (seed, n, key, metric), boot, min(m, len(a), len(b)))
                st["excluded_a"] = excl
                st["excluded_b"] = excl_b
                entry["points"][key][metric] = st
                if metric == PRIMARY:
                    if st["m"] < m:  # 除外で有効値が足りない点は確定させない
                        t_ok = False
                        shrink_ok = False
                    if st["t"] > T_TARGET + 1e-9:
                        t_ok = False
                    pm = prev_mde.get(key)
                    if pm is None or pm <= 0 or (pm - st["mde"]) / pm >= SHRINK_STOP:
                        shrink_ok = False
                    prev_mde[key] = st["mde"]
        entry["target_met"] = t_ok
        entry["shrink_below_10pct"] = shrink_ok
        result_stages.append(entry)
        if chosen is None and (t_ok or shrink_ok):
            chosen = entry
            final_reached = t_ok
            break
    if chosen is None:
        chosen = result_stages[-1]
    per_point_m = {k: {mt: (None if v.get("insufficient") else v["m"]) for mt, v in ms.items()}
                   for k, ms in chosen["points"].items()}
    all_m = [x for ms in per_point_m.values() for x in ms.values()]
    chosen_m = min(all_m) if all_m and None not in all_m else 0  # 0 = 一部の点・指標で未確定
    # 偽陽性率は確定した段でだけ求める（計算量のため）。
    n = chosen["n_per_arm"]
    for (w, c) in points:
        key = "w%dc%d" % (w, c)
        for metric in METRICS:
            st = chosen["points"][key][metric]
            if st.get("insufficient"):
                continue
            a = usable(sessions, "A", n, w, c, metric, util_min, {})
            b = usable(sessions, "B", n, w, c, metric, util_min, {})
            st["false_positive"] = false_positive(
                a, b, st["m"], st["t"], "%s:fp:%d:%s:%s" % (seed, n, key, metric), fp_reps, fp_boot)
            st["raw_a"] = a
            st["raw_b"] = b
    # 静穏未達は blocked.jsonl に残り、analyze 側（aa-mde.sh）が件数を meta.harness へ渡す。
    be = (meta.get("harness") or {}).get("blocked_events", 0)
    blocked = be if isinstance(be, int) and not isinstance(be, bool) and be >= 0 else 0
    return {
        "schema": SCHEMA,
        "analysis": {
            "seed": seed, "boot_iters": boot, "fp_reps": fp_reps, "fp_boot_iters": fp_boot,
            "worker_util_min": util_min, "go_factor": GO_FACTOR, "t_step": T_STEP, "t_target": T_TARGET,
            "stop_rule": {"stages_n_per_arm": STAGES_N, "shrink_stop": SHRINK_STOP,
                          "primary_metric": PRIMARY, "provisional": True},
            "sessions_per_arm": per_arm, "blocked_sessions": blocked,
            "chosen_n_per_arm": n, "chosen_m": chosen_m, "per_point_m": per_point_m, "nominal_m": chosen["m"], "target_reached": final_reached,
            "notes": [
                "偽陽性率の部分標本は互いに重なるため、k/R は独立な試行の率ではない。",
                "同一機・同一物理ノードの A/A であり、別ビルドのコード配置差は含まない。",
            ],
        },
        "stages": result_stages,
        "chosen_stage": n,
        "environment": meta.get("environment", {}),
        "harness": meta.get("harness", {}),
        "schedule": meta.get("schedule", {}),
        "sessions": sessions,
    }


def pct(x):
    return "%.2f%%" % (x * 100)


def render(doc):
    a = doc["analysis"]
    st = next((s for s in doc["stages"] if s["n_per_arm"] == doc["chosen_stage"]), None)
    if st is None:
        raise InputError("chosen_stage に対応する段が JSON に無い")
    env = doc.get("environment", {})
    nominal = a.get("nominal_m")
    # 想定 m に満たない（除外で減った）か有効値が不足した点は、全指標を S3 の判定に使わない参考値として扱う
    ref_only = set()
    for k, ms in a.get("per_point_m", {}).items():
        if any(mv is None or (nominal is not None and mv < nominal) for mv in ms.values()):
            ref_only.add(k)
    L = []
    L.append("# A/A による MDE と S3 の Go 閾値（同一機 A/A）")
    L.append("")
    L.append("> 本ファイルは `aa-mde.sh render` が JSON（正本）から生成する。数値は手で書き写さない。")
    L.append("")
    L.append("## 1. 結論")
    L.append("")
    L.append("- 確定した系統あたりセッション数 N = %d（点・指標ごとの m は 7 節）。目標 T <= %s は%s。"
             % (a["chosen_n_per_arm"], pct(a["t_target"]), "達成" if a["target_reached"] else "未達（5 節参照）"))
    if ref_only:
        L.append("- 判定対象外（参考値）の点: %s。除外で有効 m が想定に満たず T を確定できないため、全指標とも S3 の判定に使わない（保留。7 節）。"
                 % ", ".join(sorted(ref_only)))
    L.append("")
    L.append("| 点 | 指標 | m | 比 B/A | 95% 区間 | MDE_m | T（>=3xMDE） | 区間が 1 を除く率 (a) | 比が T 以上の率 (b) | S3 判定 |")
    L.append("|---|---|---:|---:|---|---:|---:|---:|---:|---|")
    for key, ms in st["points"].items():
        for metric in METRICS:
            s = ms[metric]
            if s.get("insufficient"):
                L.append("| %s | %s | | 有効データ不足 (A=%d, B=%d) | | | | | | 対象外 |" % (key, metric, s["n_a"], s["n_b"]))
                continue
            fp = s["false_positive"]
            L.append("| %s | %s | %d | %.4f | [%.4f, %.4f] | %s | %s | %d/%d | %d/%d | %s |" % (
                key, metric, s["m"], s["ratio"], s["ci95"][0], s["ci95"][1], pct(s["mde"]), pct(s["t"]),
                fp["ci_excludes_1"], fp["reps"], fp["ratio_ge_t"], fp["reps"],
                "対象外（参考値）" if key in ref_only else "使用可"))
    L.append("")
    L.append("## 2. 手順")
    L.append("")
    L.append("- 同一バイナリ（sha256 一致を確認）を 2 系統（A/B）として、毎回サーバを再起動する独立セッションを交互順（シード付きペア内無作為）で測る。")
    L.append("- 点: ワーカ x 接続の固定 2 点。S3（#1107）も同じ点・同じ手順で測ること。")
    L.append("- 各セッションの直前に静穏確認（loadavg 閾値 %s）を通す。" % env.get("quiesce_load1_max", "未記録"))
    L.append("- 除外: `valid=false`、または worker_util < %s（未飽和）。理由と件数は 4 節。" % a["worker_util_min"])
    L.append("- 比は median(B)/median(A)。区間はセッション単位の復元抽出（反復 %d、シード %s）の 95%% パーセンタイル。"
             % (a["boot_iters"], a["seed"]))
    L.append("- MDE_m = exp(2.80 x SE_m) - 1（両側 alpha=0.05、検出力 80%%）。偽陽性率は各系統 N 件から m 件を非復元で %d 回抜き（区間の反復 %d）、k/R で記録する。"
             % (a["fp_reps"], a["fp_boot_iters"]))
    L.append("- 停止則（計測前に固定・暫定）: N=20 から 10 ずつ上限 60。主指標の全点で T <= %s、または MDE の縮みが 10%% 未満で確定。" % pct(a["t_target"]))
    L.append("- 生データ（セッションごとの抜き出し値）は JSON に含む。oha の生 JSON・サーバログはコミット対象外。")
    L.append("")
    L.append("## 3. MDE の推移（主指標 %s）" % PRIMARY)
    L.append("")
    L.append("| N | m | 点 | MDE_m | T |")
    L.append("|---:|---:|---|---:|---:|")
    for s in doc["stages"]:
        for key, ms in s["points"].items():
            p = ms[PRIMARY]
            if p.get("insufficient"):
                L.append("| %d | %d | %s | 不足 | |" % (s["n_per_arm"], s["m"], key))
            else:
                L.append("| %d | %d | %s | %s | %s |" % (s["n_per_arm"], s["m"], key, pct(p["mde"]), pct(p["t"])))
    L.append("")
    L.append("## 4. 除外と BLOCKED")
    L.append("")
    L.append("- BLOCKED（静穏未達）発生回数: %d" % a["blocked_sessions"])
    for key, ms in st["points"].items():
        for arm in ("a", "b"):
            e = ms[PRIMARY].get("excluded_" + arm, {})
            L.append("- %s の %s 系統の除外: %s" % (key, arm.upper(), ", ".join("%s=%d" % kv for kv in sorted(e.items())) or "なし"))
    L.append("")
    L.append("## 5. 届かない場合の方針")
    L.append("")
    if a["target_reached"]:
        L.append("目標に到達したため追加措置なし。")
    else:
        L.append("1. N を最大 60 まで増やす。2. 環境を締める（サーバと oha を taskset で別 CPU に固定。同居する他 VM の負荷停止は人の作業）。"
                 "3. それでも届かなければ実測した 3xMDE を T とし、T 未満の項目は「判定不能（保留）」として No-Go と区別し、2 台構成（#1090・#1100）で再判定する。")
    L.append("")
    L.append("## 6. 同一機・同一物理ノードの限界")
    L.append("")
    L.append("- 計測機は物理ノードを他 VM と共有しうる VM。負荷生成とサーバが CPU・L3・メモリ帯域を奪い合い、VM 間通信は物理 NIC を通らず、PMU は制限される（`docs/design/bench-two-host-environment.md` 3 節）。")
    L.append("- 同居する他 VM の負荷は計測機の loadavg に現れない。手がかりは steal_pct だけ。")
    L.append("- この MDE は計測した環境（同一機・同一構成）でだけ有効。2 台構成では #1090 で求め直す。別ビルドのコード配置差は含まれないため、S3 の A/B では差が大きく出る側に偏りうる。")
    L.append("")
    L.append("## 7. S3 への引き継ぎ")
    L.append("")
    L.append("- 各指標・点の T は上表のとおり（>=3xMDE、0.5% 刻み）。ただし 1 節の表で「使用可」の点だけが S3 の判定に使える。")
    L.append("- 「使用可」の点の T が有効なのは、同じ点・同じ手順で、系統ごとに点・指標別の m セッション（下記）・交互順・静穏確認・飽和による除外を守って #1107 を測る場合だけ。")
    for k in sorted(ref_only):
        L.append("- %s は判定対象外（参考値）。全指標の T・MDE を S3 の判定に使わない。m を満たしても同点を測り直すまで保留し、2 台構成（#1090）で求め直す。" % k)
    for k, ms in sorted(a.get("per_point_m", {}).items()):
        for mt, mv in sorted(ms.items()):
            if mv is None:
                L.append("  - %s / %s: 有効な値が不足し T は無効（判定対象外）" % (k, mt))
            elif nominal is not None and mv < nominal:
                L.append("  - %s / %s: m=%d（想定 %d 未満。判定対象外）" % (k, mt, mv, nominal))
            else:
                L.append("  - %s / %s: m=%d" % (k, mt, mv))
    if a["chosen_m"] == 0:
        L.append("- 一部の点・指標で m を確定できないため、全体として T は引き継がない。")
    L.append("")
    L.append("## 環境")
    L.append("")
    for k in sorted(env):
        L.append("- %s: %s" % (k, env[k]))
    for k, v in sorted(doc.get("harness", {}).items()):
        L.append("- harness.%s: %s" % (k, v))
    return "\n".join(L) + "\n"


def dump(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, indent=2) + "\n"


def get_opt(args, name, default):
    if name in args:
        i = args.index(name)
        if i + 1 >= len(args):
            raise SystemExit(usage())
        return args[i + 1]
    return default


def usage():
    sys.stderr.write(
        "使い方: aa_mde.py schedule --seed S --pairs N [--arms A,A2,B]\n"
        "        aa_mde.py analyze --sessions F --meta F --seed S [--boot N] [--fp-reps N] [--fp-boot N] [--util-min X] [--min-n N]\n"
        "        aa_mde.py check-schedule --file F\n"
        "        aa_mde.py render --input F\n")
    return 2


def main(argv):
    if len(argv) < 2:
        return usage()
    cmd, args = argv[1], argv[2:]
    try:
        if cmd == "schedule":
            seed, pairs = get_opt(args, "--seed", None), get_opt(args, "--pairs", None)
            if seed is None or pairs is None or not (pairs.isascii() and pairs.isdigit()) or len(pairs) > 9 or int(pairs) < 1:
                return usage()
            arms = get_opt(args, "--arms", None)
            arm_list = arms.split(",") if arms else None
            if arm_list and (len(set(arm_list)) != len(arm_list) or not all(ARM_RE.match(a) for a in arm_list)):
                return usage()
            # 生成前に総数（pairs × 系統数）を MAX_SCHEDULE と照合し、生成後も validate_schedule を通す
            if int(pairs) * len(arm_list or ("A", "B")) > MAX_SCHEDULE:
                return usage()
            doc = make_schedule(seed, int(pairs), arm_list)
            validate_schedule(doc)
            sys.stdout.write(dump(doc))
        elif cmd == "analyze":
            sp, mp, seed = get_opt(args, "--sessions", None), get_opt(args, "--meta", None), get_opt(args, "--seed", None)
            if not (sp and mp and seed):
                return usage()
            try:
                boot = int(get_opt(args, "--boot", "10000"))
                fpr = int(get_opt(args, "--fp-reps", "500"))
                fpb = int(get_opt(args, "--fp-boot", "2000"))
                util = float(get_opt(args, "--util-min", "0.9"))
                min_n = int(get_opt(args, "--min-n", str(STAGES_N[0])))
            except ValueError:
                return usage()
            if boot < 2 or fpr < 1 or fpb < 2 or min_n < 2 or not math.isfinite(util) or util < 0:
                return usage()
            meta = parse_json(load_json_file(mp))
            check_strings(meta)
            if not isinstance(meta, dict):
                raise InputError("meta が object でない")
            sessions = load_sessions(sp)
            sys.stdout.write(dump(analyze(sessions, meta, seed, boot, fpr, fpb, util, STAGES_N, min_n)))
        elif cmd == "check-schedule":
            path = get_opt(args, "--file", None)
            if not path:
                return usage()
            doc = parse_json(load_json_file(path))
            check_strings(doc)
            validate_schedule(doc)
        elif cmd == "render":
            path = get_opt(args, "--input", None)
            if not path:
                return usage()
            doc = parse_json(load_json_file(path))
            check_strings(doc)
            if doc.get("schema") != SCHEMA:
                raise InputError("schema 不一致")
            sys.stdout.write(render(doc))
        else:
            return usage()
    except InputError as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

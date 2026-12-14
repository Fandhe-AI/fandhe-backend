#!/usr/bin/env python3
"""world-fastest-spikes（スパイク結果の集約）の JSON 生成と md 描画。

- サブコマンド: build-s3 / render（標準ライブラリのみ。`python3 -E` で起動する）
- JSON が正本。数値は出典 JSON から写し、手で書かない。md は JSON から決定的に生成する
- 出典パスは --root 配下の相対パスに限る。各出典は sha256 を記録する
- 未飽和・不足の計測は引用しない（check_citations で機械検査、違反は終了コード 1）
- 同じ入力からはバイト単位で同じ出力になる
- 終了コード: 0 成功 / 1 入力不正・検査違反 / 2 使い方の誤り
"""

import hashlib
import json
import os
import math
import re
import sys

MAX_INPUT_BYTES = 8 * 1024 * 1024
SCHEMA = "world-fastest-spikes/v1"
PRIMARY = "m13:w1c256:server_cpu_us_per_req"
PROD = "benches/reports/issue1107-s3-production.json"
DATA_DIR = "benches/reports/data/issue1107-s3-production"
ARMS = ["base", "base-aa", "derived-flags", "sync-direct", "s3-time"]
ITEM_ARMS = ["derived-flags", "sync-direct", "s3-time"]
PRESERIALIZE_MD = "benches/reports/issue1106-s3-preserialize-decision.md"
TREF_SRC = "benches/reports/issue1073-aa-mde.json"
M5_PATHS = ["gate_401", "gate_403", "gate_429", "not_found_404", "payload_too_large_413", "malformed_400"]
M5_METRIC = "cpu_per_request_us"
OK_SATURATION = {"proxy_worker_util>=0.9", "saturated", "profile_provisional"}
GENERATED_BY = "python3 -E benches/lib/world_fastest_spikes.py build-s3 --root ."


class Fail(Exception):
    pass


def safe_path(root, rel):
    if not isinstance(rel, str) or not rel or os.path.isabs(rel) or ".." in rel.split("/"):
        raise Fail(f"出典パスが不正: {rel!r}")
    real_root = os.path.realpath(root)
    real = os.path.realpath(os.path.join(real_root, rel))
    if real != real_root and not real.startswith(real_root + os.sep):
        raise Fail(f"出典パスが root の外: {rel}")
    return real


def read_bytes(root, rel):
    p = safe_path(root, rel)
    try:
        if os.path.getsize(p) > MAX_INPUT_BYTES:
            raise Fail(f"入力が大きすぎる: {rel}")
        with open(p, "rb") as f:
            return f.read()
    except OSError as e:
        raise Fail(f"読めない: {rel}: {e.strerror}")


def load_json(root, rel):
    raw = read_bytes(root, rel)
    try:
        return loads(raw), hashlib.sha256(raw).hexdigest()
    except ValueError:
        raise Fail(f"JSON が不正: {rel}")


def _reject_constant(name):
    raise Fail(f"JSON に非有限の数値（{name}）がある")


def loads(raw):
    return json.loads(raw, parse_constant=_reject_constant)


def dump(obj):
    return json.dumps(obj, ensure_ascii=False, indent=2, sort_keys=True, allow_nan=False) + "\n"


def need(cond, msg):
    if not cond:
        raise Fail(msg)


def num(x, what):
    need(isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x), f"有限の数値でない: {what}")
    return x


def is_count(x):
    return isinstance(x, int) and not isinstance(x, bool)


def session_counts_ok(claimable, n):
    """claimable と n がともに int で n > 0 かつ claimable == n のときだけ真（欠落・非数値は偽）。"""
    return is_count(claimable) and is_count(n) and n > 0 and claimable == n


def pos_int(x, what):
    need(is_count(x) and x > 0, f"正の整数でない: {what}")
    return x


def sha_hex(x, what):
    need(isinstance(x, str) and re.fullmatch(r"[0-9a-f]{64}", x) is not None, f"sha256（64 桁 hex）でない: {what}")
    return x


def basis(rel, path, saturation):
    return {"source": {"file": rel, "json_path": path}, "saturation": saturation}


def build_s3(root, base_doc=None):
    prod, prod_sha = load_json(root, PROD)
    need(prod.get("schema") == "s3-items/v1", "出典の schema が s3-items/v1 でない")
    sources = [{"path": PROD, "sha256": prod_sha}]
    th = prod.get("thresholds", {}).get(PRIMARY)
    need(isinstance(th, dict), "主指標の閾値がない")
    need(th.get("usable") is True, "主指標の閾値が usable でない")
    expected_m = pos_int(th.get("expected_m"), "expected_m")
    need(pos_int(th.get("m_base"), "m_base") == expected_m == pos_int(th.get("m_aa"), "m_aa"), "m_base/m_aa が expected_m と一致しない")
    an = prod.get("analysis", {})
    arms_src = prod.get("arms", {})

    # 腕ごとの証跡。判定根拠に使えない腕（設定ダンプ不一致・AC18 不合格）はエラーにする
    arm_ev = {}
    commits = set()
    for arm in ARMS:
        a = arms_src.get(arm)
        need(isinstance(a, dict), f"腕がない: {arm}")
        need(a.get("config_dump", {}).get("status") == "matched", f"設定ダンプが golden と不一致: {arm}")
        need(a.get("ac18", {}).get("status") == "pass", f"AC18 が pass でない: {arm}")
        rel = f"{DATA_DIR}/{arm}.json"
        res, res_sha = load_json(root, rel)
        sources.append({"path": rel, "sha256": res_sha})
        locks = [t.get("lockfile", {}).get("sha256") for t in res.get("targets", [])]
        need(len(locks) == 1 and sha_hex(locks[0], f"結果ファイルの lock: {arm}") == sha_hex(a.get("lock_sha256"), f"出典の lock_sha256: {arm}"), f"lock の sha256 が結果ファイルと不一致: {arm}")
        commit = res.get("run", {}).get("commit_sha")
        need(isinstance(commit, str) and commit, f"run.commit_sha がない: {arm}")
        commits.add(commit)
        env = res.get("environment", {})
        arm_ev[arm] = {
            "config_dump": {
                "status": a["config_dump"]["status"],
                "golden_sha256": a["config_dump"].get("golden_sha256"),
            },
            "ac18": a["ac18"]["status"],
            "lock_sha256": a["lock_sha256"],
            "core_bench_sha256": a.get("core_bench_sha256"),
            "patches": [{"name": p.get("name"), "sha256": p.get("sha256")} for p in a.get("patches", [])],
            "result_file": {"path": rel, "sha256": res_sha},
            "env_manifest": {"file": rel, "json_path": "environment", "cpu_model": env.get("cpu_model"), "kernel": env.get("kernel")},
            "measured_build_commit": commit,
        }
    need(len(commits) == 1, "腕ごとの計測対象ビルドの commit が一致しない")

    tref_doc, tref_sha = load_json(root, TREF_SRC)
    need(tref_doc.get("schema") == "aa-mde/v1", "T_ref の出典が aa-mde/v1 でない")
    sources.append({"path": TREF_SRC, "sha256": tref_sha})

    md_raw = read_bytes(root, PRESERIALIZE_MD)
    sources.append({"path": PRESERIALIZE_MD, "sha256": hashlib.sha256(md_raw).hexdigest()})
    md_text = md_raw.decode("utf-8", "replace")

    # 飽和の代理（worker_util）を出典の値で検査してからラベルを付ける（fail-closed）
    need(num(an.get("worker_util_min"), "worker_util_min") >= 0.9, "worker_util_min が 0.9 未満（未飽和）の計測は引用できない")
    items = []
    sat = "proxy_worker_util>=0.9"
    for idx, it in enumerate(prod.get("items", [])):
        if it.get("status") == "not_performed":
            continue
        arm = it.get("arm")
        need(arm in ITEM_ARMS, f"未知の腕: {arm}")
        p = it.get("primary", {})
        need(p.get("metric") == PRIMARY, f"主指標が一致しない: {arm}")
        need(num(p.get("t_used"), "t_used") == num(th.get("t_used"), "閾値の t_used"), f"t_used が閾値と不一致: {arm}")
        need(it.get("verdict") in ("go", "no_go", "no_go_regression", "hold_regression_suspect", "undeterminable"), f"verdict が不正: {arm}")
        st = prod.get("stats", {}).get(arm, {}).get(PRIMARY)
        need(isinstance(st, dict) and not st.get("insufficient"), f"主指標の統計が不足: {arm}")
        need(pos_int(st.get("n_item"), f"n_item: {arm}") == th["expected_m"] and pos_int(st.get("n_base"), f"n_base: {arm}") == th["expected_m"], f"m が予定数と一致しない: {arm}")
        items.append({
            "id": it["id"],
            "issue": it["issue"],
            "name": it["name"],
            "arm": arm,
            "verdict": it["verdict"],
            "improvement": num(p["improvement"], "improvement"),
            "ratio": num(p["ratio"], "ratio"),
            "ci95": [num(v, "ci95") for v in p["ci95"]],
            "t_used": num(p["t_used"], "t_used"),
            "mde_run": num(p["mde_run"], "mde_run"),
            "m": {"n_item": st["n_item"], "n_base": st["n_base"], "expected": th["expected_m"]},
            "reasons": list(it.get("reasons", [])),
            "basis": basis(PROD, f"items[{idx}].primary", sat),
        })
    need([i["arm"] for i in items] == ITEM_ARMS, "3 項目が揃っていない")

    not_performed = []
    for idx, it in enumerate(prod.get("items", [])):
        if it.get("status") != "not_performed":
            continue
        ev = it.get("evidence", "")
        need(it.get("source") == PRESERIALIZE_MD, "#1106 の出典パスが想定と違う")
        row = [ln for ln in md_text.splitlines() if ln.startswith("| 取り分の上限 ÷ CPU/req |")]
        need(len(row) == 1 and "0.67%" in row[0] and "0.89%" in row[0], "#1106 の判断メモの表に「取り分の上限 ÷ CPU/req」の行（0.67% / 0.89%）がない")
        need("0.67%" in ev and "0.89%" in ev, "#1106 の根拠が出典 JSON にない")
        not_performed.append({
            "id": it["id"], "issue": it["issue"], "name": it["name"],
            "reason": it["reason"], "evidence": ev, "source": it["source"],
            "note": "arm64 の Docker VM での暫定プロファイル由来。飽和スループットの計測ではない。x86_64 での再採取は #1178",
            "basis": basis(PRESERIALIZE_MD, "表の行「取り分の上限 ÷ CPU/req」", "profile_provisional"),
        })
    need(len(not_performed) == 1, "#1106 の記録がない")

    # M5 の参考（判定外）。経路ごとに claimable == n のときだけ載せる
    m5by = prod.get("smoke", {}).get("data", {}).get("m5", {}).get("by_path", {})
    m5 = []
    for path in M5_PATHS:
        bp = m5by.get(path, {})
        if not isinstance(bp, dict) or not session_counts_ok(bp.get("claimable"), bp.get("n")):
            continue
        for arm in ITEM_ARMS:
            st = prod.get("stats", {}).get(arm, {}).get(f"m5:{path}:{M5_METRIC}")
            if not isinstance(st, dict) or st.get("insufficient") or not is_count(st.get("n_item")):
                continue
            m5.append({
                "path": path, "arm": arm, "metric": M5_METRIC,
                "ratio": num(st["ratio"], "m5 ratio"), "ci95": [num(v, "m5 ci95") for v in st["ci95"]],
                "n_item": st["n_item"], "sessions": {"claimable": bp["claimable"], "n": bp["n"]},
                "basis": basis(PROD, f"stats.{arm}.m5:{path}:{M5_METRIC}", "saturated"),
            })

    lay = prod.get("smoke", {}).get("data", {}).get("layout", {})
    h = prod.get("harness", {})
    e = prod.get("environment", {})
    s3 = {
        "title": "フレームワーク税",
        "issues": [1103, 1104, 1105, 1106, 1107],
        "decision_rule": an.get("decision_rule"),
        "analysis": {k: an.get(k) for k in ("judge_point", "rounds_m13", "go_factor", "t_step", "t_target", "worker_util_min")},
        "primary_metric": PRIMARY,
        "threshold": {
            "mde_run": th["mde_run"], "t_run": th["t_run"], "t_ref": th["t_ref"], "t_used": th["t_used"],
            "m_base": th["m_base"], "m_aa": th["m_aa"], "expected_m": th["expected_m"],
            "t_ref_source": {"issue": 1073, "path": TREF_SRC, "sha256": tref_sha},
            "basis": basis(PROD, f"thresholds.{PRIMARY}", "proxy_worker_util>=0.9"),
        },
        "items": items,
        "not_performed": not_performed,
        "arms": arm_ev,
        "environment": {
            "cpu_model": e.get("cpu_model"), "arch": e.get("arch"), "ncpu": e.get("ncpu"), "kernel": e.get("kernel"),
            "rustc": e.get("rustc"), "tokio": e.get("tokio"), "oha": e.get("oha"),
            "machine": lay.get("machine"), "zone": lay.get("zone"), "topology_sha256_16": lay.get("topology_sha256_16"),
            "commits": {"harness": h.get("commit"), "measured_build": sorted(commits)[0]},
            "harness_dirty": h.get("dirty"),
        },
        "not_cited": [
            {"what": "M1 の単一点計測", "reason": "飽和 4 条件のうち RPS の伸びを評価できず常に未飽和（result は null）。数値を引用しない"},
            {"what": "w2c256（ワーカ 2）の各指標", "reason": "worker_util の条件を満たすセッションが不足し、比が出ていない"},
            {"what": "m13 系の rps", "reason": "M1 スループットにあたり、未飽和のため引用しない"},
            {"what": "判定の根拠の飽和", "reason": "判定の CPU/req は worker_util >= 0.9 のセッションを飽和の代理として使う（M1 の飽和判定ではない）"},
            {"what": "M1・w2c256 を受け入れ条件の充足とみなすか", "reason": "人の判断に残す（出典 0 節）。本ファイルは確定しない"},
        ],
        "m5_reference": {"note": "判定に入らない参考値。claimable が n と一致した経路だけを載せる", "rows": m5},
        "limitations": [
            "同一機の loopback 計測（負荷生成とサーバが同じ VM）",
            "T_ref は別の計測（#1073）由来の下限で、本計測の A/A とは独立",
            "複数回の VM 実行にまたがる（持ち越して結合。実行ごとのセッション数は出典 issue1107-s3-production.md を参照）。VM 間差は個別に検証していない",
            "実行（VM）ごとの meta.json は未収録のため、実行ごとの環境マニフェストは紐付けていない",
            "95% 区間は記録のみで判定に使わない",
        ],
        "sources": sorted(sources, key=lambda s: s["path"]),
    }
    check_citations({"spikes": {"s3": s3}})
    doc = {"schema": SCHEMA, "generated_by": GENERATED_BY, "spikes": {}}
    if base_doc is not None:
        need(isinstance(base_doc, dict) and base_doc.get("schema") == SCHEMA, "--base の schema が不正")
        doc["spikes"] = dict(base_doc.get("spikes", {}))
    doc["spikes"]["s3"] = s3
    return doc


def _has_number(o):
    if isinstance(o, bool):
        return False
    if isinstance(o, (int, float)):
        return True
    if isinstance(o, dict):
        return any(_has_number(v) for v in o.values())
    if isinstance(o, list):
        return any(_has_number(v) for v in o)
    return False


def check_citations(doc):
    """引用する数値が飽和済みの計測に基づくことを機械検査する。"""
    need(isinstance(doc, dict) and isinstance(doc.get("spikes"), dict), "spikes がない")
    s3 = doc["spikes"].get("s3")
    if s3 is None:
        return
    rows = [("items", i) for i in s3.get("items", [])] + [("not_performed", i) for i in s3.get("not_performed", [])]
    rows += [("m5_reference", r) for r in s3.get("m5_reference", {}).get("rows", [])]
    rows.append(("threshold", s3.get("threshold", {})))
    for where, r in rows:
        b = r.get("basis")
        need(isinstance(b, dict) and isinstance(b.get("source"), dict) and b["source"].get("file"), f"basis がない: {where}")
        need(b.get("saturation") in OK_SATURATION, f"未飽和・不足の計測は引用できない: {where} saturation={b.get('saturation')!r}")
        for key in ("metric", "id"):
            v = r.get(key)
            if isinstance(v, str):
                need(":rps" not in v and "w2c256" not in v, f"引用禁止の指標: {where} {v}")
    need(PRIMARY == s3.get("primary_metric"), "主指標が想定と違う")
    for ref in s3.get("m5_reference", {}).get("rows", []):
        s = ref.get("sessions", {})
        need(session_counts_ok(s.get("claimable"), s.get("n")), f"M5 の飽和が不足した経路は載せられない: {ref.get('path')}")
    for nc in s3.get("not_cited", []):
        need(not _has_number(nc), "not_cited に数値を載せない")


def esc(v):
    s = "" if v is None else str(v)
    return s.replace("\\", "\\\\").replace("|", "\\|").replace("`", "'").replace("\r", " ").replace("\n", " ")


def pct(x):
    return "%.2f%%" % (x * 100)


def short(h):
    return esc(h)[:16] if h else ""


def table(head, rows):
    out = ["| " + " | ".join(head) + " |", "|" + "|".join("---" for _ in head) + "|"]
    out += ["| " + " | ".join(esc(c) for c in r) + " |" for r in rows]
    return out


VERDICT_LABEL = {"go": "Go", "no_go": "No-Go", "no_go_regression": "No-Go（退行）", "hold_regression_suspect": "保留（退行の疑い）", "undeterminable": "判定不能"}


def render_s3(s3):
    t = s3["threshold"]
    L = [f"## S3 {esc(s3['title'])}", ""]
    L += ["### 結論", ""]
    rows = []
    for i in s3["items"]:
        rows.append([f"{i['name']}", f"#{i['issue']}", VERDICT_LABEL.get(i["verdict"], i["verdict"]), pct(i["improvement"]), pct(i["t_used"]), pct(i["mde_run"]), f"{i['m']['n_item']} / {i['m']['expected']}", "; ".join(i["reasons"])])
    for n in s3["not_performed"]:
        rows.append([n["name"], f"#{n['issue']}", "実施せず", "-", "-", "-", "-", n["reason"]])
    L += table(["項目", "イシュー", "判定", "改善幅", "T_used", "MDE_run", "m（有効 / 予定）", "根拠"], rows)
    L += ["", f"- 主指標: `{esc(s3['primary_metric'])}`（改善幅 = 1 - 比。正が改善）", f"- 判定規則: {esc(s3['decision_rule'])}", ""]
    L += ["### 閾値", ""]
    L += table(["項目", "値"], [
        ["MDE_run（実行内 A/A）", pct(t["mde_run"])],
        ["T_run（3 x MDE_run、0.5% 刻み）", pct(t["t_run"])],
        ["T_ref（#1073、出典: %s、sha256 %s）" % (t["t_ref_source"]["path"], short(t["t_ref_source"]["sha256"])), pct(t["t_ref"])],
        ["T_used = max(T_run, T_ref)", pct(t["t_used"])],
        ["m（base / A/A / 予定）", f"{t['m_base']} / {t['m_aa']} / {t['expected_m']}"],
    ])
    L += ["", "### 紐付け（腕ごと）", ""]
    rows = []
    for arm, a in s3["arms"].items():
        rows.append([arm, a["config_dump"]["status"], short(a["config_dump"]["golden_sha256"]), a["ac18"], short(a["lock_sha256"]),
                     ", ".join(p["name"] for p in a["patches"]) or "なし", "%s（%s）" % (a["result_file"]["path"], short(a["result_file"]["sha256"]))])
    L += table(["腕", "設定ダンプ", "golden sha256（先頭 16 桁）", "AC18", "lock sha256（先頭 16 桁）", "パッチ", "結果ファイル（sha256 先頭 16 桁）"], rows)
    locks = {}
    for arm, a in s3["arms"].items():
        locks.setdefault(a["lock_sha256"], []).append(arm)
    if len(locks) == 1:
        lock_note = "lock の sha256 は全腕で同一。"
    else:
        lock_note = "lock の sha256 は腕によって異なる: " + "; ".join("%s = %s" % (short(h), ", ".join(v)) for h, v in locks.items()) + "。"
    L += ["", lock_note + "（腕ごとに紐付ける）", ""]
    e = s3["environment"]
    L += ["### 環境マニフェスト", ""]
    L += table(["項目", "値"], [
        ["CPU", f"{e['cpu_model']}（{e['arch']}、{e['ncpu']} コア）"], ["カーネル", e["kernel"]], ["rustc", e["rustc"]],
        ["tokio / oha", f"{e['tokio']} / {e['oha']}"], ["マシン・zone", f"{e['machine']} / {e['zone']}"],
        ["トポロジ hash", e["topology_sha256_16"]],
        ["計測ハーネスの commit", e["commits"]["harness"]], ["計測対象ビルドの commit（結果ファイルの run.commit_sha）", e["commits"]["measured_build"]],
        ["ハーネスの dirty", str(e["harness_dirty"]).lower()],
    ])
    L += ["", "腕ごとの環境マニフェストは各結果ファイルの `environment` を参照する。", ""]
    L += ["### 実施しなかった項目", ""]
    for n in s3["not_performed"]:
        L += [f"- {esc(n['name'])}（#{n['issue']}）: {esc(n['reason'])}",
              f"  - 根拠（暫定・プロファイル由来）: {esc(n['evidence'])}", f"  - 注記: {esc(n['note'])}", f"  - 出典: {esc(n['source'])}"]
    L += ["", "### 引用しなかった計測", ""]
    L += [f"- {esc(c['what'])}: {esc(c['reason'])}" for c in s3["not_cited"]]
    L += ["", "### M5 の参考（判定に入らない）", "", esc(s3["m5_reference"]["note"]) + "。", ""]
    L += table(["経路", "腕", "CPU/req の比", "95% 区間", "n", "claimable / n"],
               [[r["path"], r["arm"], "%.4f" % r["ratio"], "%.4f〜%.4f" % tuple(r["ci95"]), r["n_item"], f"{r['sessions']['claimable']} / {r['sessions']['n']}"] for r in s3["m5_reference"]["rows"]])
    L += ["", "### 限界", ""] + [f"- {esc(x)}" for x in s3["limitations"]]
    L += ["", "### 出典", ""] + table(["パス", "sha256"], [[x["path"], x["sha256"]] for x in s3["sources"]])
    return L


SECTIONS = [("s3", render_s3)]


def render(doc):
    need(isinstance(doc, dict) and doc.get("schema") == SCHEMA, "schema が world-fastest-spikes/v1 でない")
    spikes = doc.get("spikes")
    need(isinstance(spikes, dict), "spikes がない")
    known = dict(SECTIONS)
    for k in spikes:
        need(k in known, f"未知の節: {k}")
    check_citations(doc)
    L = ["# world-fastest スパイク結果", "",
         "> 本ファイルは `benches/lib/world_fastest_spikes.py render` が `world-fastest-spikes.json`（正本）から生成する。数値は手で書き写さない。",
         "> 再生成: `python3 -E benches/lib/world_fastest_spikes.py render --input benches/reports/world-fastest-spikes.json > benches/reports/world-fastest-spikes.md`", ""]
    have = [k for k, _ in SECTIONS if k in spikes]
    L += ["収録: " + ("、".join(k.upper() for k in have) if have else "なし") + "。S1 は未収録（#1108 で追記）。" if "s1" not in spikes else "収録: " + "、".join(k.upper() for k in have) + "。", ""]
    for k, fn in SECTIONS:
        if k in spikes:
            L += fn(spikes[k]) + [""]
    return "\n".join(L).rstrip("\n") + "\n"


def main(argv):
    if len(argv) < 2 or argv[1] not in ("build-s3", "render"):
        sys.stderr.write("使い方: world_fastest_spikes.py build-s3 --root DIR [--base FILE] | render --input FILE\n")
        return 2
    opts, args = {}, argv[2:]
    allowed = {"build-s3": ("--root", "--base"), "render": ("--input",)}[argv[1]]
    if len(args) % 2 or any(a not in allowed for a in args[::2]):
        sys.stderr.write("引数が不正\n")
        return 2
    opts = dict(zip(args[::2], args[1::2]))
    try:
        if argv[1] == "build-s3":
            if "--root" not in opts:
                sys.stderr.write("--root が必要\n")
                return 2
            base = None
            if "--base" in opts:
                raw = open(opts["--base"], "rb").read(MAX_INPUT_BYTES + 1)
                need(len(raw) <= MAX_INPUT_BYTES, "--base が大きすぎる")
                base = loads(raw)
            sys.stdout.write(dump(build_s3(opts["--root"], base)))
        else:
            if "--input" not in opts:
                sys.stderr.write("--input が必要\n")
                return 2
            raw = open(opts["--input"], "rb").read(MAX_INPUT_BYTES + 1)
            need(len(raw) <= MAX_INPUT_BYTES, "入力が大きすぎる")
            sys.stdout.write(render(loads(raw)))
    except (Fail, ValueError, OSError, KeyError, TypeError, AttributeError, IndexError) as e:
        sys.stderr.write(f"エラー: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

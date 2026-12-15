#!/usr/bin/env python3
"""world-fastest-spikes（スパイク結果の集約）の JSON 生成と md 描画。

- サブコマンド: build / build-s1 / build-s3 / render（標準ライブラリのみ。`python3 -E` で起動する）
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
GENERATED_BY = "python3 -E benches/lib/world_fastest_spikes.py build --root ."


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


def build_s3_section(root):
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
    return s3


def compose(sections, base_doc=None):
    """節の dict を 1 つの文書へ合成する。--base の他の節は保持し、同名の節は置き換える。"""
    doc = {"schema": SCHEMA, "generated_by": GENERATED_BY, "spikes": {}}
    if base_doc is not None:
        need(isinstance(base_doc, dict) and base_doc.get("schema") == SCHEMA, "--base の schema が不正")
        need(isinstance(base_doc.get("spikes", {}), dict), "--base の spikes が不正")
        doc["spikes"] = dict(base_doc.get("spikes", {}))
    doc["spikes"].update(sections)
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
    if "s1" in doc["spikes"]:
        check_s1(doc["spikes"]["s1"])
    if "s3" in doc["spikes"]:
        check_s3(doc["spikes"]["s3"])


def check_s3(s3):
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


# ---- S1（実行モデル） ----

S1_DIR = "benches/reports/issue1100"
S1_FILES = ["main", "compress", "ctrl", "ws", "c16384", "slow", "skew", "skew2", "perf"]
S1_MD = "benches/reports/issue1100-s1-2host.md"
MDE_SRC = "benches/reports/issue1090-aa-mde-2host-w2-pin12.json"
MDE_CELL = "closed:w2c256"
BASE_1091 = "benches/reports/issue1091-baseline.json"
DECISION_MD = "docs/design/per-core-runtime-decision.md"
PREFLIGHT_MD = "benches/reports/issue1097-s1-handoff-preflight.md"
PLAN_MD = "docs/design/world-fastest-plan.md"
IMPLS = ["tokio", "arm-a", "arm-b"]
ARM_LABEL = {"tokio": "基準（tokio multi-thread）", "arm-a": "腕 (a)", "arm-b": "腕 (b)"}
LIFETIMES = [("ka", "keep_alive"), ("rc", "reconnect_each")]
TIER_OLD = {"actix": 540000, "hyper": 351000, "fandhe": 317000, "axum": 326000}
TIER_OLD_LINES = [
    "| tier(1) | actix-web / ntex | 約 54 万 |",
    "| tier(2) | hyper 素実装 | 35.1 万 |",
    "| tier(2) 相当 | fandhe-backend / axum / poem / salvo | 31.7 万〜32.6 万 |",
    "fandhe-backend は `/health` エンドポイントで 31.7 万 RPS",
    "axum（32.6 万）",
]
S1_LABELS = {"saturated", "saturated_point", "open_loop_ref_saturated", "saturated_slice", "preflight", "text_only", "superseded", "mde_determined"}


def s1_load(root, name):
    rel = f"{S1_DIR}/{name}.json"
    doc, sha = load_json(root, rel)
    need(isinstance(doc, dict) and doc.get("schema") == "fandhe-bench-result" and doc.get("schema_version") == "1.0", f"結果 JSON の schema が想定外: {rel}")
    targets = doc.get("targets")
    need(isinstance(targets, list) and [t.get("name") for t in targets] == IMPLS, f"targets が 3 者でない: {rel}")
    locks = {sha_hex(t.get("lockfile", {}).get("sha256"), f"lock: {rel}") for t in targets}
    need(len(locks) == 1, f"lock の sha256 が 3 者で一致しない: {rel}")
    for t in targets:
        need(t.get("limits_golden", {}).get("status") == "matched", f"設定ダンプが golden と不一致: {rel} {t.get('name')}")
    versions = {t.get("version") for t in targets}
    need(len(versions) == 1 and all(isinstance(v, str) and v for v in versions), f"version が 3 者で一致しない: {rel}")
    run = doc.get("run", {})
    need(isinstance(run.get("commit_sha"), str) and run["commit_sha"], f"run.commit_sha がない: {rel}")
    cases = {}
    for c in doc.get("cases", []):
        need(c["id"] not in cases, f"case id が重複: {rel} {c['id']}")
        cases[c["id"]] = c
    return {"rel": rel, "doc": doc, "sha": sha, "cases": cases, "lock": next(iter(locks)), "version": next(iter(versions))}


def sat_case(src, cid):
    c = src["cases"].get(cid)
    need(isinstance(c, dict), f"case がない: {src['rel']} {cid}")
    need(c.get("saturation", {}).get("status") == "saturated", f"未飽和の case は引用できない: {src['rel']} {cid}")
    return c


def sat_point(src, cid, conns):
    """case が飽和し、sweep の指定点が飽和 4 条件を満たすときだけ点を返す。"""
    c = sat_case(src, cid)
    args = src["doc"].get("harness", {}).get("args", {})
    thr_s = num(args.get("thr_server_cpu_pct"), "thr_server_cpu_pct")
    thr_g = num(args.get("thr_loadgen_cpu_pct"), "thr_loadgen_cpu_pct")
    thr_r = num(args.get("thr_rps_growth_pct"), "thr_rps_growth_pct")
    sw = sorted(c.get("sweep", []), key=lambda p: p["connections"])
    idx = [i for i, p in enumerate(sw) if p["connections"] == conns]
    need(len(idx) == 1 and idx[0] > 0, f"sweep に直前の点を持つ接続数 {conns} がない: {src['rel']} {cid}")
    p, prev = sw[idx[0]], sw[idx[0] - 1]
    where = f"{src['rel']} {cid} c={conns}"
    need(num(p["server_cpu_pct"], "server_cpu_pct") >= thr_s, f"サーバ CPU が未達の点は引用できない: {where}")
    need(num(p["loadgen_cpu_pct"], "loadgen_cpu_pct") < thr_g, f"生成機 CPU が過大な点は引用できない: {where}")
    need(is_count(p["non_2xx"]) and is_count(p["conn_errors"]) and p["non_2xx"] + p["conn_errors"] == 0, f"エラーのある点は引用できない: {where}")
    need((num(p["rps"], "rps") / num(prev["rps"], "rps") - 1) * 100 < thr_r, f"RPS がまだ伸びている点は引用できない: {where}")
    return p


def pt_basis(src, cid, conns):
    return basis(src["rel"], f"cases[id={cid}].sweep[connections={conns}]", "saturated_point")


def md_section(text, prefix):
    lines = text.splitlines()
    starts = [i for i, ln in enumerate(lines) if ln.startswith(prefix)]
    need(len(starts) == 1, f"md の節が 1 つに定まらない: {prefix}")
    out = []
    for ln in lines[starts[0] + 1:]:
        if ln.startswith("## ") or ln.startswith("### "):
            break
        out.append(ln)
    return out


def md_tables(lines):
    tables, cur = [], None
    for ln in lines:
        if not ln.startswith("|"):
            cur = None
            continue
        cells = [c.strip() for c in ln.strip().strip("|").split("|")]
        if cur is None:
            cur = {"head": cells, "rows": []}
            tables.append(cur)
        elif not all(re.fullmatch(r":?-{3,}:?", c) for c in cells):
            cur["rows"].append(cells)
    return tables


def md_first_table(lines, head_prefix, what):
    for t in md_tables(lines):
        if t["head"][:len(head_prefix)] == head_prefix:
            return t
    raise Fail(f"md に表がない: {what}")


def md_num(cell, what):
    try:
        v = float(cell)
    except ValueError:
        raise Fail(f"md の数値が読めない: {what}={cell!r}")
    need(math.isfinite(v), f"md の数値が非有限: {what}")
    return v


CLOSED_HEAD = ["実装", "応答", "寿命", "接続数", "RPS"]
ACCEPT_HEAD = ["実装", "ワーカ別 accepted"]


def md_c256(md_lines, heading, src, cid_of, section_name):
    """md の閉ループ表から接続数 256 の行を取り、RPS が JSON の sweep と一致することを検査して値を返す。"""
    sec = md_section("\n".join(md_lines), heading)
    t = md_first_table(sec, CLOSED_HEAD, section_name)
    col = {h: i for i, h in enumerate(t["head"])}
    for need_col in ("p99（µs）", "負荷時 RSS（MiB）", "エラー"):
        need(need_col in col, f"md の列がない: {section_name} {need_col}")
    out = {}
    for impl in IMPLS:
        rows = [r for r in t["rows"] if r[0] == impl and r[3] == "256"]
        need(len(rows) == 1, f"md の行が 1 つに定まらない: {section_name} {impl} c=256")
        r = rows[0]
        p = sat_point(src, cid_of(impl), 256)
        need(abs(md_num(r[col["RPS"]], "RPS") - p["rps"]) <= 0.5 + 1e-9, f"md の RPS が JSON の sweep と一致しない: {section_name} {impl}")
        need(md_num(r[col["エラー"]], "エラー") == 0, f"md のエラーが 0 でない: {section_name} {impl}")
        out[impl] = {"rps": p["rps"], "p99_us": md_num(r[col["p99（µs）"]], "p99"), "rss_mib": md_num(r[col["負荷時 RSS（MiB）"]], "RSS"), "p99_source": f"{S1_MD} の「{heading}」の表（{impl}、接続 256）"}
    return out, sec


def md_accepted(sec, section_name):
    t = md_first_table(sec, ACCEPT_HEAD, section_name)
    out = {}
    for r in t["rows"]:
        if r[0] not in ("arm-a", "arm-b"):
            continue
        try:
            xs = json.loads(r[1])
        except ValueError:
            raise Fail(f"md の accepted が読めない: {section_name} {r[0]}")
        need(isinstance(xs, list) and len(xs) >= 2 and all(is_count(x) and x > 0 for x in xs), f"accepted が不正: {section_name} {r[0]}")
        ratio = max(xs) / (sum(xs) / len(xs))
        need(abs(round(ratio, 3) - md_num(r[2], "max/mean")) < 1e-9, f"md の max/mean が accepted から再計算した値と一致しない: {section_name} {r[0]}")
        out[r[0]] = {"accepted": xs, "max_over_mean": ratio}
    need(set(out) == {"arm-a", "arm-b"}, f"accepted の行が足りない: {section_name}")
    return out


def md_line(text, prefix, words, what):
    rows = [ln for ln in text.splitlines() if ln.startswith(prefix)]
    need(len(rows) == 1, f"md の行が 1 つに定まらない: {what}")
    for w in words:
        need(w in rows[0], f"md の行に想定の記述がない: {what} {w}")


def raw_shas(doc):
    out = {}
    for c in doc.get("cases", []):
        for r in c.get("raw", []):
            if r.get("path") in ("build.json", "env-manifest-server.json", "env-manifest-client.json"):
                out.setdefault(r["path"], set()).add(sha_hex(r.get("sha256"), f"raw sha256: {r['path']}"))
    return {k: sorted(v) for k, v in sorted(out.items())}


def env_summary(env):
    e = env if isinstance(env, dict) else {}
    lg = e.get("loadgen") if isinstance(e.get("loadgen"), dict) else {}
    return {
        "server": {k: e.get(k) for k in ("cpu_model", "kernel", "nic")},
        "loadgen": {k: lg.get(k) for k in ("cpu_model", "kernel", "nic")},
        "machine_types": e.get("machine_types"),
    }


def prov_of(src):
    d = src["doc"]
    t0 = d["targets"][0]
    return {
        "file": src["rel"], "sha256": src["sha"],
        "run_commit_sha": d["run"]["commit_sha"], "run_dirty": d["run"].get("dirty"),
        "version": src["version"], "lock_sha256": src["lock"],
        "limits_golden": "matched", "features": t0.get("features"), "build": t0.get("build"),
        "raw_sha256": raw_shas(d),
    }


def build_s1_section(root):
    sources = []
    src = {}
    for name in S1_FILES:
        src[name] = s1_load(root, name)
        sources.append({"path": src[name]["rel"], "sha256": src[name]["sha"]})
    main = src["main"]
    need(main["doc"]["harness"]["args"].get("topology") == "two_host", "main.json が 2 台構成でない")
    need(main["doc"]["harness"]["args"].get("server_cpus") == "1,2", "サーバ固定 CPU が 1,2 でない")
    md_raw = read_bytes(root, S1_MD)
    sources.append({"path": S1_MD, "sha256": hashlib.sha256(md_raw).hexdigest()})
    md = md_raw.decode("utf-8", "replace")

    # MDE（別の VM 組の A/A）
    mde_doc, mde_sha = load_json(root, MDE_SRC)
    sources.append({"path": MDE_SRC, "sha256": mde_sha})
    cell = mde_doc.get("cells", {}).get(MDE_CELL)
    need(isinstance(cell, dict), f"MDE のセルがない: {MDE_CELL}")
    ts = {}
    for m in ("rps", "server_cpu_us_per_req", "machine_cpu_us_per_req", "p99_ms"):
        x = cell.get(m)
        need(isinstance(x, dict) and x.get("verdict") == "determined", f"MDE が確定していない: {m}")
        ts[m] = num(x.get("t"), f"MDE t: {m}")
        need(ts[m] > 0, f"MDE t が正でない: {m}")
    go_factor = num(mde_doc.get("analysis", {}).get("go_factor"), "go_factor")
    need(go_factor == 3, "go_factor が 3 でない")
    t_rps, t_p99 = ts["rps"], ts["p99_ms"]
    mde = {
        "cell": MDE_CELL, "t": ts, "go_factor": go_factor, "go_threshold_rps": go_factor * t_rps,
        "source": {"file": MDE_SRC, "sha256": mde_sha},
        "note": "別の VM 組で測った A/A（同じ条件: ワーカ 2・サーバ CPU 1,2 固定）。#1100 の計測内に A2 の番兵はない",
        "basis": basis(MDE_SRC, f"cells[{MDE_CELL}]", "mde_determined"),
    }

    # M1（飽和）
    rows, c128, byk = [], [], {}
    for lt, lt_name in LIFETIMES:
        for impl in IMPLS:
            cid = f"m1-{impl}-small-{lt}"
            c = sat_case(main, cid)
            need(c.get("axes", {}).get("connection_lifetime") == lt_name, f"接続寿命が想定と違う: {cid}")
            r = c["result"]
            row = {"impl": impl, "lifetime": lt_name, "connections": c["load"]["connections"], "rps": num(r["rps"], "rps"), "cpu_per_request_us": num(r["cpu_per_request_us"], "cpu"), "basis": basis(main["rel"], f"cases[id={cid}].result", "saturated")}
            rows.append(row)
            p = sat_point(main, cid, 128)
            c128.append({"impl": impl, "lifetime": lt_name, "connections": 128, "rps": p["rps"], "basis": pt_basis(main, cid, 128)})
            byk[(impl, lt_name)] = (row, c128[-1])
    gains = []
    for lt, lt_name in LIFETIMES:
        base, base128 = byk[("tokio", lt_name)]
        for impl in ("arm-a", "arm-b"):
            r, r128 = byk[(impl, lt_name)]
            g = r["rps"] / base["rps"] - 1
            gains.append({"impl": impl, "lifetime": lt_name, "rps_gain": g, "cpu_per_request_change": r["cpu_per_request_us"] / base["cpu_per_request_us"] - 1,
                          "rps_gain_c128": r128["rps"] / base128["rps"] - 1, "meets_go": g >= go_factor * t_rps})
    arm_diff = []
    for lt, lt_name in LIFETIMES:
        a, b = byk[("arm-a", lt_name)][0]["rps"], byk[("arm-b", lt_name)][0]["rps"]
        d = a / b - 1
        arm_diff.append({"lifetime": lt_name, "a_over_b": d, "within_t": abs(d) <= t_rps, "beyond_go_threshold": abs(d) >= go_factor * t_rps,
                         "rule_result": "arm-b" if abs(d) <= t_rps else "undecided"})

    # M1'（参考）
    m1p = []
    for impl in IMPLS:
        for lt, lt_name in LIFETIMES:
            for f in ("f50", "f70", "f90"):
                cid = f"m1p-{impl}-small-{lt}-{f}"
                c = main["cases"].get(cid)
                need(isinstance(c, dict), f"M1' の case がない: {cid}")
                r = c.get("result", {})
                ref = main["cases"].get(r.get("reference_case"))
                need(isinstance(ref, dict) and ref.get("saturation", {}).get("status") == "saturated", f"M1' の基準 case が飽和していない: {cid}")
                ach, tgt = num(r.get("achieved_rate_rps"), "achieved"), num(r.get("target_rate_rps"), "target")
                if ach / tgt < 0.98:
                    continue
                m1p.append({"impl": impl, "lifetime": lt_name, "load_fraction": r["load_fraction"], "target_rate_rps": tgt, "achieved_rate_rps": ach,
                            "p50_us": num(r["p50_us"], "p50"), "p99_us": num(r["p99_us"], "p99"),
                            "basis": basis(main["rel"], f"cases[id={cid}].result", "open_loop_ref_saturated")})

    # AC13（c=256 の点。p99・RSS は md の表が出典）
    comp, comp_sec = md_c256(md.splitlines(), "### compress（", src["compress"], lambda i: f"m1-{i}-compress-ka", "compress")
    ctrl, _ = md_c256(md.splitlines(), "### 対照（", src["ctrl"], lambda i: f"m1-{i}-small-ka", "対照")
    wsd, _ = md_c256(md.splitlines(), "### 長時間 WebSocket", src["ws"], lambda i: f"m1-{i}-small-ka", "長時間 WebSocket")
    ac_sec = "\n".join(md_section(md, "## AC13（退行条件）の結果"))
    comp_arms, ws_arms = {}, {}
    for impl in IMPLS:
        cb = comp[impl]
        comp_arms[impl] = {"rps": cb["rps"], "p99_us": cb["p99_us"], "rss_mib": cb["rss_mib"], "p99_source": cb["p99_source"],
                           "p99_ratio_vs_base": cb["p99_us"] / comp["tokio"]["p99_us"], "rss_ratio_vs_base": cb["rss_mib"] / comp["tokio"]["rss_mib"],
                           "basis": pt_basis(src["compress"], f"m1-{impl}-compress-ka", 256)}
        comp_arms[impl]["worse"] = impl != "tokio" and comp_arms[impl]["p99_ratio_vs_base"] > 1 + t_p99
        w, k = wsd[impl], ctrl[impl]
        ws_arms[impl] = {"rps": w["rps"], "p99_us": w["p99_us"], "rss_mib": w["rss_mib"], "ctrl_p99_us": k["p99_us"], "ctrl_rss_mib": k["rss_mib"],
                         "p99_ratio_vs_ctrl": w["p99_us"] / k["p99_us"], "p99_source": w["p99_source"], "ctrl_p99_source": k["p99_source"],
                         "basis": pt_basis(src["ws"], f"m1-{impl}-small-ka", 256), "control_basis": pt_basis(src["ctrl"], f"m1-{impl}-small-ka", 256)}
        ws_arms[impl]["worse"] = ws_arms[impl]["p99_ratio_vs_ctrl"] > 1 + t_p99
    # md の判定文と生成器の導出が一致することを検査する（食い違いは Fail）
    md_line(ac_sec, "| `spawn_blocking` 圧縮", ["**悪化**"], "AC13 圧縮の判定")
    need(comp_arms["arm-a"]["worse"] and comp_arms["arm-b"]["worse"] and not comp_arms["tokio"]["worse"], "圧縮の p99 が両腕で悪化と導出されない")
    md_line(ac_sec, "| 長時間の WebSocket", ["(b) は悪化なし", "(a) は c=256 の p99", "悪化の可能性あり"], "AC13 WebSocket の判定")
    need(ws_arms["arm-a"]["worse"] and not ws_arms["arm-b"]["worse"] and not ws_arms["tokio"]["worse"], "WebSocket 保持時の p99 の導出が md の判定と一致しない")
    md_line(ac_sec, "| c=16384", ["**悪化**", "3 者とも既定の同時接続上限"], "AC13 大量接続の判定")
    md_line(ac_sec, "| 遅い非同期ハンドラ", ["悪化なし"], "AC13 遅いハンドラの判定")
    ac13_worse = {"arm-a": {"c16384": True, "ws": ws_arms["arm-a"]["worse"], "slow": False, "compress": True},
                  "arm-b": {"c16384": True, "ws": False, "slow": False, "compress": True}}
    ac13 = {
        "t_p99": t_p99,
        "compress": {"name": "spawn_blocking 圧縮（128 KiB の gzip）の c=256", "arms": comp_arms},
        "ws": {"name": "長時間 WebSocket 保持中の c=256（対照は WebSocket なしの同構成）", "arms": ws_arms},
        "c16384": {"name": "c=16384 の大量接続", "verdict": "悪化（RPS・CPU/req。出典 md の判定）",
                   "reason": "3 者とも既定の同時接続上限に当たり、クライアント側のエラーが出て飽和 4 条件を満たさない。数値を主張に使わない", "worse": {"arm-a": True, "arm-b": True}},
        "slow": {"name": "遅い非同期ハンドラ（25 ms）", "verdict": "悪化なし（出典 md の判定）",
                 "reason": "サーバ CPU が低く飽和していない。数値を主張に使わない", "worse": {"arm-a": False, "arm-b": False}},
    }

    # 偏り（飽和したスライスのワーカ別 accepted）
    skew_rows = []
    for name, heading in (("compress", "### compress（"), ("ctrl", "### 対照（"), ("ws", "### 長時間 WebSocket")):
        for cid, c in src[name]["cases"].items():
            if cid.startswith("m1-"):
                need(c.get("saturation", {}).get("status") == "saturated", f"偏りの出典のスライスが飽和していない: {name} {cid}")
        acc = md_accepted(md_section(md, heading), name)
        for impl in ("arm-a", "arm-b"):
            skew_rows.append({"slice": name, "impl": impl, "accepted": acc[impl]["accepted"], "max_over_mean": acc[impl]["max_over_mean"],
                              "basis": {"source": {"file": S1_MD, "row": f"「{heading}」の節の「ワーカ別 accepted」の表（{impl}）"}, "saturation": "saturated_slice", "slice_json": src[name]["rel"]}})

    # 引用しない計測
    unsat = {}
    for name in ("c16384", "slow", "skew", "skew2", "perf"):
        unsat[name] = sorted({c["saturation"]["status"] for cid, c in src[name]["cases"].items() if cid.startswith("m1-")})
    for n, v in unsat.items():
        need(v and "saturated" not in v, f"引用しない前提のスライスが飽和している: {n}")
    not_cited = [{"what": f"{n}.json の M1 case", "reason": "飽和 4 条件を満たさない（status: %s）ため RPS・CPU/req・p99 を引用しない" % "/".join(v)} for n, v in unsat.items()]
    not_cited += [
        {"what": "少接続（2・4 本）の RPS の散らばりと accepted の偏りの比（skew / skew2）", "reason": "サーバ CPU が低く未飽和。偏りは意図して作れていない"},
        {"what": "開ループ（M1'）の p99 の腕間比較", "reason": "開ループの p99 は T を確定できていない（#1090）。参考行として載せるが比較しない"},
        {"what": "#1091 の axum・hyper の再接続セル", "reason": "未飽和"},
    ]

    # 確認結果
    pre = read_bytes(root, PREFLIGHT_MD)
    sources.append({"path": PREFLIGHT_MD, "sha256": hashlib.sha256(pre).hexdigest()})
    pre_t = pre.decode("utf-8", "replace")
    plan = read_bytes(root, PLAN_MD)
    sources.append({"path": PLAN_MD, "sha256": hashlib.sha256(plan).hexdigest()})
    plan_t = plan.decode("utf-8", "replace")
    for ph in ("`SO_REUSEPORT` の振り分けを、攻撃者が特定のコアへ寄せられるか", "標準ライブラリの `available_parallelism` が、cgroup の quota を考慮するか",
               "腕 (b) で、accept したソケットを別のランタイムへ移して登録できるか", "`tokio_util::task::LocalPoolHandle` を安定 API として扱えるか",
               "利用者のランタイム上の資源、ハンドラ内の `tokio::spawn`、接続を張り直す負荷での共有セマフォの費用"):
        need(ph in plan_t, f"計画に項目がない: {ph}")
    md_line(pre_t, "| ソケットの受け渡し |", ["**可**"], "#1097 ソケットの受け渡し")
    md_line(pre_t, "| `LocalRuntime` |", ["**採用可**"], "#1097 LocalRuntime")
    md_line(pre_t, "| `LocalPoolHandle` |", ["**条件付き**"], "#1097 LocalPoolHandle")
    md_line(pre_t, "| #589 の `LocalSet` 案 |", ["腕 (b) に帰着"], "#1097 LocalSet 案")
    for ph in ("意図的な偏りは作れていない", "ハンドラ内の `tokio::spawn`: 今回の計測用ハンドラは `tokio::spawn` を使わないため", "共有セマフォが律速になった証拠は出ていない"):
        need(ph in md, f"#1100 の md に記述がない: {ph}")
    need("available_parallelism" not in md and "cgroup" not in md, "#1100 の md が available_parallelism / cgroup を扱っている（前提が変わった）")
    pf = lambda ref: {"file": PREFLIGHT_MD, "row": ref}
    confirmations = [
        {"item": "腕 (b) で accept したソケットを別のランタイムへ移して登録できるか", "status": "確認済み（可）", "source": pf("結論の表「ソケットの受け渡し」"), "basis": {"source": pf("結論の表"), "saturation": "preflight"}},
        {"item": "`LocalRuntime` を安定 API として扱えるか", "status": "確認済み（採用可。tokio の最低版を 1.51 以上にする条件付き）", "source": pf("結論の表「`LocalRuntime`」"), "basis": {"source": pf("結論の表"), "saturation": "preflight"}},
        {"item": "`tokio_util::task::LocalPoolHandle` を安定 API として扱えるか", "status": "条件付き（スパイクでは使用可。本実装は tokio-util が 0.7 系のため新規依存になる）", "source": pf("結論の表「`LocalPoolHandle`」"), "basis": {"source": pf("結論の表"), "saturation": "preflight"}},
        {"item": "#589 の `LocalSet` 案", "status": "腕 (b) に帰着", "source": pf("結論の表「#589 の `LocalSet` 案」、6 節"), "basis": {"source": pf("結論の表"), "saturation": "preflight"}},
        {"item": "`SO_REUSEPORT` の振り分けを特定のコアへ寄せられるか", "status": "未確認（寄せる手段が無く、意図的な偏りは作れていない）", "source": {"file": S1_MD, "row": "「偏り」の節"}, "basis": {"source": {"file": S1_MD, "row": "「偏り」の節"}, "saturation": "text_only"}},
        {"item": "ハンドラ内の `tokio::spawn`", "status": "未実施（計測用ハンドラが使わない）", "source": {"file": S1_MD, "row": "「確かめたこと」の節"}, "basis": {"source": {"file": S1_MD, "row": "「確かめたこと」の節"}, "saturation": "text_only"}},
        {"item": "接続を張り直す負荷での共有セマフォの費用", "status": "律速になった証拠は出ていない（perf の上位 user シンボルにも出ない）", "source": {"file": S1_MD, "row": "「確かめたこと」の節"}, "basis": {"source": {"file": S1_MD, "row": "「確かめたこと」の節"}, "saturation": "text_only"}},
        {"item": "利用者のランタイム上の資源", "status": "未実施（#1100 の計測は扱っていない）", "source": {"file": PLAN_MD, "row": "S1 の「あわせて確かめるもの」"}, "basis": {"source": {"file": PLAN_MD, "row": "S1 の「あわせて確かめるもの」"}, "saturation": "text_only"}},
        {"item": "`available_parallelism` が cgroup の quota を考慮するか", "status": "未確認（S1 の範囲外）", "source": {"file": PLAN_MD, "row": "13 節"}, "basis": {"source": {"file": PLAN_MD, "row": "13 節"}, "saturation": "text_only"}},
    ]

    # 結論
    md_hold = "どちらも現状では採れない（判定保留）" in md
    arms_go = {}
    for impl in ("arm-a", "arm-b"):
        m1_ok = all(g["meets_go"] for g in gains if g["impl"] == impl)
        no_worse = not any(ac13_worse[impl].values())
        arms_go[impl] = {"m1_meets_go_all_lifetimes": m1_ok, "ac13_no_regression": no_worse, "go": m1_ok and no_worse}
    derived_hold = not any(v["go"] for v in arms_go.values())
    need(derived_hold == md_hold, "導出した総合判定が出典 md の結論文と食い違う")
    conclusion = {
        "decision": "hold" if derived_hold else "go_candidate",
        "label": "判定保留（どちらの腕も現状では採れない）" if derived_hold else "候補あり",
        "arms": arms_go,
        "rule_arm_b_if_difference_within_t": {d["lifetime"]: d["rule_result"] for d in arm_diff},
        "note": "規則「(a)-(b) の差が MDE 以下なら (b)」は寿命ごとに評価した。keep-alive は (b)、接続を張り直すセルでは (a) が (b) を上回り単一の腕を指さない",
        "source": {"file": S1_MD, "row": "「結論（採る腕の判定）」"},
    }

    # tier 比較の置き換え（#1091 の飽和値）
    base91, sha91 = load_json(root, BASE_1091)
    need(base91.get("schema") == "fandhe-bench-result" and base91.get("schema_version") == "1.0", "#1091 の schema が想定外")
    sources.append({"path": BASE_1091, "sha256": sha91})
    dec = read_bytes(root, DECISION_MD)
    sources.append({"path": DECISION_MD, "sha256": hashlib.sha256(dec).hexdigest()})
    dec_t = dec.decode("utf-8", "replace")
    for ln in TIER_OLD_LINES:
        need(ln in dec_t, f"#589 の文書に旧値の記述がない: {ln}")
    cases91 = {c["id"]: c for c in base91.get("cases", [])}
    tg91 = {t["name"]: t for t in base91.get("targets", [])}
    for name in ("ntex", "poem", "salvo"):
        need(name not in tg91, f"#1091 に {name} が含まれている（未計測の前提が変わった）")

    def new_of(impl, lt):
        cid = f"m1-{impl}-small-{lt}"
        c = cases91.get(cid)
        need(isinstance(c, dict), f"#1091 に case がない: {cid}")
        need(c.get("saturation", {}).get("status") == "saturated", f"未飽和の case は引用できない: {BASE_1091} {cid}")
        return {"rps": num(c["result"]["rps"], "rps"), "cpu_per_request_us": num(c["result"]["cpu_per_request_us"], "cpu"), "connections": c["load"]["connections"],
                "basis": basis(BASE_1091, f"cases[id={cid}].result", "saturated")}

    order = [("actix", "actix-web（tier 1 の代表）", "約 54 万"), ("hyper", "hyper 素実装", "35.1 万"), ("fandhe", "fandhe-backend", "31.7 万"), ("axum", "axum", "32.6 万")]
    tier_rows = []
    new_actix = new_of("actix", "ka")["rps"]
    for impl, label, old_txt in order:
        new = new_of(impl, "ka")
        old = TIER_OLD[impl]
        tier_rows.append({"impl": impl, "label": label,
                          "old": {"rps": old, "text": old_txt + " RPS（概数）", "source": {"file": DECISION_MD, "row": "1 節の表・本文"}, "basis": {"source": {"file": DECISION_MD, "row": "1 節の表・本文"}, "saturation": "superseded"}},
                          "new": new, "change": new["rps"] / old - 1,
                          "old_vs_actix": old / TIER_OLD["actix"], "new_vs_actix": new["rps"] / new_actix})
    new_only = []
    for impl in ("fandhe", "actix"):
        n = new_of(impl, "rc")
        new_only.append({"impl": impl, "lifetime": "reconnect_each", **n})
    unsat91 = sorted(impl for impl in ("axum", "hyper") if cases91.get(f"m1-{impl}-small-rc", {}).get("saturation", {}).get("status") != "saturated")
    need(unsat91 == ["axum", "hyper"], "#1091 の axum・hyper の再接続セルの飽和状況が前提と違う")
    tier = {
        "title": "#589 の tier 比較（#579 の localhost 値）を飽和時の 2 台構成の値で置き換える",
        "rows": tier_rows, "new_only_rows": new_only,
        "not_replaced": ["ntex・poem・salvo は #1091 の計測対象外で未計測（旧値のまま置き換えない）", "axum・hyper の再接続セルは未飽和のため新値なし", "旧値に再接続の値はなく、再接続の置き換え対象はない"],
        "conditions": {
            "old": "#579: 同一機の localhost・12 コア・oha 64 接続・閉ループ。飽和判定なし。概数",
            "new": "#1091: 2 台構成（サーバ c3-standard-8・生成機 c4-standard-16）・サーバ CPU 2 コア固定・oha・各セルの評価点（飽和 4 条件を満たす点。接続数は表のとおり）",
            "reading": "条件が違うため絶対値の差ではなく actix 比で読む。固定 CPU が 2 コアのため、12 コアの旧値との絶対比較は意味を持たない",
        },
        "separate_from_s1_arms": "S1 の 3 者（#1100）は別の VM 組の計測なので、本表と同じ表に混ぜない",
        "provenance": {"file": BASE_1091, "sha256": sha91, "run_commit_sha": base91["run"]["commit_sha"], "run_dirty": base91["run"].get("dirty"),
                       "targets": {n: {"version": t.get("version"), "lock_sha256": sha_hex(t["lockfile"]["sha256"], f"lock: {n}"), "limits_golden": t["limits_golden"]["status"]} for n, t in sorted(tg91.items()) if n in TIER_OLD},
                       "raw_sha256": raw_shas(base91), "environment": env_summary(base91.get("environment"))},
    }

    topology = {
        "kind": "two_host", "server": main["doc"]["environment"]["machine_types"]["server"], "loadgen": main["doc"]["environment"]["machine_types"]["client"],
        "server_cpus": "1,2", "workers": 2, "load_tool": main["doc"]["harness"]["load_tool"],
        "connections": main["doc"]["harness"]["args"]["conns"],
        "note": "2 台構成（GCP 内部 IP 経由）。S3（同一機の loopback）の数値とは条件が違うため比較しない",
    }
    s1 = {
        "title": "実行モデル",
        "issues": [1097, 1098, 1099, 1100],
        "topology": topology,
        "mde": mde,
        "m1": {"rows": rows, "c128_rows": c128, "gains": gains},
        "arm_diff": arm_diff,
        "m1p": {"note": "開ループの参考行（判定に使わない）。達成率が 98% 以上の点だけを載せる", "rows": m1p},
        "ac13": ac13,
        "skew": {"rows": skew_rows},
        "targeted_worker_p99": {"status": "not_performed", "reason": "特定のワーカへ接続を寄せる手段がなく、意図的な偏りを作れていない（出典 md）"},
        "conclusion": conclusion,
        "confirmations": confirmations,
        "provenance": {"files": [prov_of(src[n]) for n in S1_FILES], "environment": env_summary(main["doc"].get("environment")),
                       "mde": {"file": MDE_SRC, "sha256": mde_sha, "harness": {k: mde_doc.get("harness", {}).get(k) for k in ("topology", "points", "sessions_per_arm", "tool")}}},
        "tier_replacement": tier,
        "not_cited": not_cited,
        "limitations": [
            "単発の計測で、1 つの VM 組・1 日。腕の差は同日・同 VM 組の相対比較としてだけ読む",
            "MDE（T）は別の VM 組の A/A で、#1100 の計測内に A/A はない",
            "基準は `core-bench` ではなく、スパイクの `--arm baseline`（同じバイナリ・同じ接続処理）",
            "結果ファイルの run.commit_sha は 2 種ある（同じ lock・同じ version のビルドを使う）",
            "生データは git になく、AC13 の c=256 の p99・RSS とワーカ別の偏りは出典 md の表から取った（RPS は JSON の sweep と照合）",
            "`build.json` は上限・feature の項目を再評価して差し替えたもので、各結果ファイルの raw の sha256 は差し替え後を指す",
            "ワーカ 2 の比較で、コア数を増やしたときの傾向（#579 の 12 コア）は未計測",
            "tier の旧値は概数で、新値とは条件が違う",
        ],
        "sources": sorted(sources, key=lambda s: s["path"]),
    }
    check_s1(s1)
    return s1


def _walk(o, path, fn):
    fn(o, path)
    if isinstance(o, dict):
        for k, v in o.items():
            _walk(v, f"{path}.{k}", fn)
    elif isinstance(o, list):
        for i, v in enumerate(o):
            _walk(v, f"{path}[{i}]", fn)


def check_s1(s1):
    """S1 の数値が飽和済みの計測に基づくことを検査する（許可ラベル以外・位置違いは拒否）。"""
    need(isinstance(s1, dict), "s1 が不正")

    def chk(where, r, allowed):
        b = r.get("basis") if isinstance(r, dict) else None
        need(isinstance(b, dict) and isinstance(b.get("source"), dict) and (b["source"].get("file")), f"basis がない: {where}")
        need(b.get("saturation") in allowed, f"未飽和・不足の計測は引用できない: {where} saturation={b.get('saturation')!r}")

    chk("mde", s1.get("mde"), {"mde_determined"})
    for r in s1["m1"]["rows"]:
        chk("m1", r, {"saturated"})
    for r in s1["m1"]["c128_rows"]:
        chk("m1.c128", r, {"saturated_point"})
    for r in s1["m1p"]["rows"]:
        chk("m1p", r, {"open_loop_ref_saturated"})
        need(r["achieved_rate_rps"] / r["target_rate_rps"] >= 0.98, "M1' の達成率が 98% 未満の点は載せられない")
    for key in ("compress", "ws"):
        for impl, r in s1["ac13"][key]["arms"].items():
            chk(f"ac13.{key}.{impl}", r, {"saturated_point"})
    ws_ctrl_ok = all(r.get("control_basis", {}).get("saturation") == "saturated_point" for r in s1["ac13"]["ws"]["arms"].values())
    need(ws_ctrl_ok, "対照の基準が飽和していない")
    for r in s1["skew"]["rows"]:
        chk("skew", r, {"saturated_slice"})
    for r in s1["confirmations"]:
        chk("confirmations", r, {"preflight", "text_only"})
        need(not _has_number(r), "confirmations に数値を載せない")
    tr = s1["tier_replacement"]
    for r in tr["rows"]:
        chk("tier.old", r["old"], {"superseded"})
        chk("tier.new", r["new"], {"saturated"})
    for r in tr["new_only_rows"]:
        chk("tier.new_only", r, {"saturated"})
    for key in ("c16384", "slow"):
        need(not _has_number(s1["ac13"][key]), f"数値を載せない項目に数値がある: ac13.{key}")
    need(not _has_number(s1["not_cited"]) and not _has_number(s1["targeted_worker_p99"]) and not _has_number(s1["conclusion"]), "数値を載せない項目に数値がある")
    need(not _has_number(tr["not_replaced"]), "tier.not_replaced に数値を載せない")

    def walk_label(o, path):
        if isinstance(o, dict) and "saturation" in o and isinstance(o["saturation"], str):
            need(o["saturation"] in S1_LABELS, f"許可されないラベル: {path}={o['saturation']!r}")
            if o["saturation"] == "superseded":
                need(path.endswith(".old.basis"), f"superseded は tier の旧値にだけ使える: {path}")

    _walk(s1, "s1", walk_label)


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


def yn(b):
    return "はい" if b else "いいえ"


def ordered(arms):
    return [(k, arms[k]) for k in IMPLS]


def spct(x):
    return "%+.1f%%" % (x * 100)


def render_s1(s1):
    tp, mde = s1["topology"], s1["mde"]
    t_rps, go = mde["t"]["rps"], mde["go_threshold_rps"]
    L = [f"## S1 {esc(s1['title'])}", ""]
    c = s1["conclusion"]
    L += ["### 結論", "", f"- 判定: **{esc(c['label'])}**（総合判定コード `{esc(c['decision'])}`）", f"- {esc(c['note'])}"]
    L += [f"- Go 条件: M1 の RPS が基準比で T の {mde['go_factor']} 倍（{pct(go)}）以上（接続寿命ごと）かつ AC13 の 4 条件で悪化なし。T = {pct(t_rps)}（MDE、別の VM 組の A/A）", ""]
    L += table(["腕", "M1 が全寿命で Go 閾値以上", "AC13 で悪化なし", "Go"], [[ARM_LABEL[k], yn(c["arms"][k]["m1_meets_go_all_lifetimes"]), yn(c["arms"][k]["ac13_no_regression"]), yn(c["arms"][k]["go"])] for k in ("arm-a", "arm-b")])
    L += ["", "### 構成", ""]
    L += table(["項目", "値"], [["構成", "2 台構成（同一機ではない）"], ["サーバ / 負荷生成", f"{tp['server']} / {tp['loadgen']}"], ["サーバ固定 CPU・ワーカ数", f"{tp['server_cpus']}・{tp['workers']}"],
                              ["負荷ツール", f"{tp['load_tool']['name']} {tp['load_tool']['version']}"], ["接続数の掃引", tp["connections"]]])
    L += ["", esc(tp["note"]) + "。", ""]
    L += ["### M1（飽和）と基準比", "", "基準は同じバイナリの `--arm baseline`。飽和 4 条件を満たす評価点だけを載せる。", ""]
    g = {(x["impl"], x["lifetime"]): x for x in s1["m1"]["gains"]}
    rows = []
    for r in s1["m1"]["rows"]:
        gx = g.get((r["impl"], r["lifetime"]))
        rows.append([ARM_LABEL[r["impl"]], r["lifetime"], r["connections"], "%.0f" % r["rps"], "%.2f" % r["cpu_per_request_us"],
                     spct(gx["rps_gain"]) if gx else "-", spct(gx["cpu_per_request_change"]) if gx else "-", ("はい" if gx["meets_go"] else "いいえ") if gx else "-"])
    L += table(["実装", "接続寿命", "評価点の接続数", "RPS", "CPU/req（µs、マシン全体）", "RPS 基準比", "CPU/req 基準比", f"RPS 基準比が {pct(go)} 以上"], rows)
    L += ["", "接続数 128 の点（飽和 4 条件を満たす点）で比べた RPS の基準比:", ""]
    c128 = {(r["impl"], r["lifetime"]): r for r in s1["m1"]["c128_rows"]}
    L += table(["実装", "接続寿命", "RPS（c=128）", "基準比"], [[ARM_LABEL[r["impl"]], r["lifetime"], "%.0f" % r["rps"], spct(r["rps"] / c128[("tokio", r["lifetime"])]["rps"] - 1) if r["impl"] != "tokio" else "-"] for r in s1["m1"]["c128_rows"]])
    L += ["", "### 腕 (a) と腕 (b) の差", ""]
    L += table(["接続寿命", "(a)/(b) - 1", "T（%s）以内" % pct(t_rps), "%s 倍（%s）以上" % (mde["go_factor"], pct(go)), "規則「差が MDE 以下なら (b)」の結果"],
               [[d["lifetime"], spct(d["a_over_b"]), yn(d["within_t"]), yn(d["beyond_go_threshold"]), "(b)" if d["rule_result"] == "arm-b" else "決まらない"] for d in s1["arm_diff"]])
    L += ["", "### AC13（退行条件）", ""]
    a = s1["ac13"]
    L += [f"p99 の悪化の閾値は T（p99）= {pct(a['t_p99'])}（別の VM 組の A/A）。c=256 の点（飽和 4 条件を満たす）を使う。p99・RSS は出典 md の表から取り、RPS は JSON の sweep と照合した。", ""]
    L += [f"#### {esc(a['compress']['name'])}", ""]
    L += table(["実装", "RPS", "p99（µs）", "p99 基準比", "RSS（MiB）", "RSS 基準比", "悪化"], [[ARM_LABEL[k], "%.0f" % v["rps"], "%.0f" % v["p99_us"], "x%.2f" % v["p99_ratio_vs_base"], "%.1f" % v["rss_mib"], "x%.2f" % v["rss_ratio_vs_base"], "悪化" if v["worse"] else "-"] for k, v in ordered(a["compress"]["arms"])])
    L += ["", f"#### {esc(a['ws']['name'])}", ""]
    L += table(["実装", "p99（µs）", "対照の p99（µs）", "対照比", "RSS（MiB）", "対照の RSS（MiB）", "悪化"], [[ARM_LABEL[k], "%.0f" % v["p99_us"], "%.0f" % v["ctrl_p99_us"], "x%.3f" % v["p99_ratio_vs_ctrl"], "%.1f" % v["rss_mib"], "%.1f" % v["ctrl_rss_mib"], "悪化の可能性あり（単発・要追試）" if v["worse"] else "-"] for k, v in ordered(a["ws"]["arms"])])
    L += ["", "#### 数値を引用しない 2 条件", ""]
    L += [f"- {esc(a[k]['name'])}: {esc(a[k]['verdict'])}。{esc(a[k]['reason'])}" for k in ("c16384", "slow")]
    L += ["", "### 偏り（飽和したスライスのワーカ別 accepted）", ""]
    L += table(["スライス", "実装", "ワーカ別 accepted", "max/mean"], [[r["slice"], ARM_LABEL[r["impl"]], str(r["accepted"]), "%.3f" % r["max_over_mean"]] for r in s1["skew"]["rows"]])
    L += ["", "特定のワーカへ寄せた負荷の p99: 実施せず。" + esc(s1["targeted_worker_p99"]["reason"]) + "。", ""]
    L += ["### M1'（開ループ、参考）", "", esc(s1["m1p"]["note"]) + "。腕どうしの p99 は比較しない。", ""]
    L += table(["実装", "接続寿命", "負荷率", "到着率", "達成", "p50（µs）", "p99（µs）"], [[ARM_LABEL[r["impl"]], r["lifetime"], "%.0f%%" % (r["load_fraction"] * 100), "%.0f" % r["target_rate_rps"], "%.0f" % r["achieved_rate_rps"], "%.0f" % r["p50_us"], "%.0f" % r["p99_us"]] for r in s1["m1p"]["rows"]])
    tr = s1["tier_replacement"]
    L += ["", f"### {esc(tr['title'])}", ""]
    L += table(["実装", "旧値（#579）", "新値（#1091、飽和）", "新値の接続数", "新 / 旧 - 1", "旧の actix 比", "新の actix 比"],
               [[r["label"], r["old"]["text"], "%.0f RPS" % r["new"]["rps"], r["new"]["connections"], spct(r["change"]), "%.1f%%" % (r["old_vs_actix"] * 100), "%.1f%%" % (r["new_vs_actix"] * 100)] for r in tr["rows"]])
    L += ["", "- 旧値の条件: " + esc(tr["conditions"]["old"]), "- 新値の条件: " + esc(tr["conditions"]["new"]), "- 読み方: " + esc(tr["conditions"]["reading"]), "- " + esc(tr["separate_from_s1_arms"]), ""]
    L += ["置き換えていないもの:", ""] + [f"- {esc(x)}" for x in tr["not_replaced"]]
    L += ["", "旧値がない参考（再接続、飽和）:", ""]
    L += table(["実装", "接続寿命", "RPS", "CPU/req（µs）", "接続数"], [[r["impl"], r["lifetime"], "%.0f" % r["rps"], "%.2f" % r["cpu_per_request_us"], r["connections"]] for r in tr["new_only_rows"]])
    L += ["", "### 推測・未確認の確認結果", ""]
    L += table(["項目", "結果", "出典"], [[x["item"], x["status"], f"{x['source']['file']}（{x['source']['row']}）"] for x in s1["confirmations"]])
    L += ["", "### 紐付け", ""]
    L += table(["結果ファイル", "run.commit_sha", "dirty", "version", "lock sha256（先頭 16 桁）", "設定ダンプ", "build", "raw の sha256（build.json / env-manifest）"],
               [[p["file"], short(p["run_commit_sha"]), str(p["run_dirty"]).lower(), p["version"], short(p["lock_sha256"]), p["limits_golden"],
                 "%s lto=%s cgu=%s" % (p["build"].get("profile"), p["build"].get("lto"), p["build"].get("codegen_units")),
                 "; ".join("%s=%s" % (k, ",".join(short(x) for x in v)) for k, v in p["raw_sha256"].items())] for p in s1["provenance"]["files"]])
    pv = tr["provenance"]
    L += ["", "tier の新値（#1091）の出典:", ""]
    L += table(["項目", "値"], [["ファイル", f"{pv['file']}（sha256 {short(pv['sha256'])}）"], ["run.commit_sha", pv["run_commit_sha"]]] +
               [[f"target {n}", f"{t['version']}、lock {short(t['lock_sha256'])}、limits_golden={t['limits_golden']}"] for n, t in sorted(pv["targets"].items())] +
               [["raw の sha256", "; ".join("%s=%s" % (k, ",".join(short(x) for x in v)) for k, v in pv["raw_sha256"].items())]])
    env = s1["provenance"]["environment"]
    L += ["", "環境マニフェストの要約（S1・#1100）:", ""]
    L += table(["役割", "CPU", "カーネル", "NIC"], [["サーバ", env["server"]["cpu_model"], env["server"]["kernel"], env["server"]["nic"]], ["負荷生成", env["loadgen"]["cpu_model"], env["loadgen"]["kernel"], env["loadgen"]["nic"]]])
    L += ["", f"MDE の出典: {esc(s1['mde']['source']['file'])}（sha256 {short(s1['mde']['source']['sha256'])}）。{esc(s1['mde']['note'])}。", ""]
    L += ["### 引用しなかった計測", ""] + [f"- {esc(x['what'])}: {esc(x['reason'])}" for x in s1["not_cited"]]
    L += ["", "### 限界", ""] + [f"- {esc(x)}" for x in s1["limitations"]]
    L += ["", "### 出典", ""] + table(["パス", "sha256"], [[x["path"], x["sha256"]] for x in s1["sources"]])
    return L


SECTIONS = [("s1", render_s1), ("s3", render_s3)]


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
    note = "" if "s1" in spikes else " S1 は未収録（#1108 で追記）。"
    L += ["収録: " + ("、".join(k.upper() for k in have) if have else "なし") + "。" + note, ""]
    for k, fn in SECTIONS:
        if k in spikes:
            L += fn(spikes[k]) + [""]
    return "\n".join(L).rstrip("\n") + "\n"


def main(argv):
    cmds = ("build", "build-s1", "build-s3", "render")
    if len(argv) < 2 or argv[1] not in cmds:
        sys.stderr.write("使い方: world_fastest_spikes.py build|build-s1|build-s3 --root DIR [--base FILE] | render --input FILE\n")
        return 2
    cmd, args = argv[1], argv[2:]
    allowed = ("--input",) if cmd == "render" else ("--root", "--base")
    if len(args) % 2 or any(a not in allowed for a in args[::2]):
        sys.stderr.write("引数が不正\n")
        return 2
    opts = dict(zip(args[::2], args[1::2]))
    need_opt = "--input" if cmd == "render" else "--root"
    if need_opt not in opts:
        sys.stderr.write(f"{need_opt} が必要\n")
        return 2
    try:
        if cmd == "render":
            raw = open(opts["--input"], "rb").read(MAX_INPUT_BYTES + 1)
            need(len(raw) <= MAX_INPUT_BYTES, "入力が大きすぎる")
            sys.stdout.write(render(loads(raw)))
        else:
            base = None
            if "--base" in opts:
                raw = open(opts["--base"], "rb").read(MAX_INPUT_BYTES + 1)
                need(len(raw) <= MAX_INPUT_BYTES, "--base が大きすぎる")
                base = loads(raw)
            builders = {"build": [("s1", build_s1_section), ("s3", build_s3_section)], "build-s1": [("s1", build_s1_section)], "build-s3": [("s3", build_s3_section)]}[cmd]
            sys.stdout.write(dump(compose({k: fn(opts["--root"]) for k, fn in builders}, base)))
    except (Fail, ValueError, OSError, KeyError, TypeError, AttributeError, IndexError, ZeroDivisionError) as e:
        sys.stderr.write(f"エラー: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

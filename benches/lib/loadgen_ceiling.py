#!/usr/bin/env python3
"""負荷生成機の天井較正（イシュー #1089）の組み立て・描画。入口は benches/loadgen-ceiling.sh。

- assemble: client.out / server.log の `LGC-*` 行と環境マニフェストから結果 JSON（スキーマ v1）を作る
- render:   結果 JSON から Markdown を stdout へ出す（数値は JSON から生成し手で写さない）
- profile:  probe-null の Cargo.toml から [profile.release] のビルド設定を JSON で出す
- 標準ライブラリのみ。終了コード: 0 成功 / 1 入力不正・機密混入 / 2 使い方の誤り
- 機密（IP・ホームのパス・VM 名）が出力に混ざったら fail-closed で出力しない。
"""
import argparse
import hashlib
import json
import math
import os
import re
import statistics
import sys
import tempfile
from pathlib import Path

THRESHOLDS = {"server_cpu": 95.0, "rps_growth": 3.0, "loadgen_cpu": 70.0}
MARK = re.compile(r"^LGC-([A-Z]+) (.*)$")
DEADLINE_ERR = "aborted due to deadline"
LEAK = [
    re.compile(r"(?<![\d.])\d{1,3}(?:\.\d{1,3}){3}(?![\d.])"),
    re.compile(r"/(?:home|Users)/"),
    re.compile(r"fandhe-bench-(?!result)"),
]
# 固定応答サーバ（probe-null の RESPONSE。Date・Content-Type なし）
RESPONSE_HEADERS = {"date": False, "content_type": "(none)"}


class Fail(Exception):
    pass


def _reject_const(name):
    raise ValueError("JSON 仕様外の定数 %s" % name)


def _no_dup(pairs):
    d = {}
    for k, v in pairs:
        if k in d:
            raise ValueError("重複キー %r" % k)
        d[k] = v
    return d


def loads(text):
    return json.loads(text, parse_constant=_reject_const, object_pairs_hook=_no_dup)


def num(v, what, nonneg=True):
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or (nonneg and v < 0):
        raise Fail("数値でない値: %s" % what)
    return v


def r2(v):
    return None if v is None else round(v * 100) / 100


def sha256_of(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


# --- マーカー解析 ---------------------------------------------------------------------------


def parse_markers(path):
    out = {"META": [], "POINT": [], "CPU": []}
    if not Path(path).is_file():
        raise Fail("ファイルが無い: %s" % Path(path).name)
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = MARK.match(line.rstrip())
        if not m or m.group(1) not in out:
            continue
        kind, body = m.groups()
        try:
            if kind == "CPU":
                f = [int(x) for x in body.split()]
                if len(f) != 9 or min(f) < 0:
                    raise ValueError("CPU 行の列数")
                out[kind].append(tuple(f))
            else:
                out[kind].append(loads(body))
        except ValueError as e:
            raise Fail("LGC-%s 行が不正: %s" % (kind, e))
    return out


def meta_of(markers, kind):
    for m in markers["META"]:
        if isinstance(m, dict) and m.get("kind") == kind:
            return m
    raise Fail("LGC-META（%s）が無い" % kind)


def clean_point(p):
    if p.get("model") not in ("closed", "open"):
        raise Fail("model が closed/open でない")
    lat = p.get("lat") or {}
    if p["model"] == "open" and p.get("rate") is None:
        raise Fail("open モデルの点に rate がない")
    return {
        "workers": int(num(p["workers"], "workers")),
        "model": p["model"],
        "conns": int(num(p["conns"], "conns")),
        "rate": None if p.get("rate") is None else num(p["rate"], "rate"),
        "t0": int(num(p["t0_ms"], "t0_ms")),
        "t1": int(num(p["t1_ms"], "t1_ms")),
        "rps": num(p["rps"], "rps"),
        "non_2xx": int(num(p["non_2xx"], "non_2xx")),
        "conn_errors": int(num(p["conn_errors"], "conn_errors")),
        "lg_cpu": None if p.get("lg_cpu_pct") is None else num(p["lg_cpu_pct"], "lg_cpu_pct"),
        "lg_max_core": None if p.get("lg_max_core_pct") is None else num(p["lg_max_core_pct"], "lg_max_core_pct"),
        "lat": {k: num(lat[k], "lat." + k) for k in ("p50_us", "p90_us", "p99_us", "p999_us", "max_us", "count")},
    }


def server_cpu_pct(samples, t0, t1):
    """窓の両端を 1 秒ずつ削り、窓内の最初と最後のサンプルの差から全コア busy% を出す。"""
    w = [s for s in samples if t0 + 1000 <= s[0] <= t1 - 1000]
    if len(w) < 2:
        return None
    a, b = w[0], w[-1]
    total = sum(b[1:9]) - sum(a[1:9])
    if total <= 0:
        return None
    busy = sum(b[i] - a[i] for i in (1, 2, 3, 6, 7))
    return 100.0 * busy / total


# --- 飽和判定 -------------------------------------------------------------------------------


def cond(value, thr, op, reason):
    v = r2(value)
    if v is None:
        return {"value": None, "threshold": thr, "op": op, "met": False, "unavailable_reason": reason}
    met = {"ge": v >= thr, "lt": v < thr, "eq": v == thr}[op]
    return {"value": v, "threshold": thr, "op": op, "met": met}


def med(vals):
    return None if any(v is None for v in vals) else statistics.median(vals)


def aggregate_point(runs, samples):
    srv = med([server_cpu_pct(samples, r["t0"], r["t1"]) for r in runs])
    order = sorted(runs, key=lambda r: r["rps"])
    rep = order[(len(order) - 1) // 2]
    return {
        "connections": runs[0]["conns"],
        "rps": statistics.median([r["rps"] for r in runs]),
        "server_cpu": srv,
        "loadgen_cpu": med([r["lg_cpu"] for r in runs]),
        "non_2xx": sum(r["non_2xx"] for r in runs),
        "conn_errors": sum(r["conn_errors"] for r in runs),
        "lat": rep["lat"],
    }


def pick_eval_point(pts, thr):
    """次の点への RPS の伸びが閾値未満になる最初の点。無ければ最後の 2 点で評価する。"""
    n = len(pts)
    if n < 2:
        return 0, None
    growth = [((pts[i + 1]["rps"] / pts[i]["rps"]) - 1) * 100 if pts[i]["rps"] > 0 else None for i in range(n - 1)]
    for i, g in enumerate(growth):
        if g is not None and r2(g) < thr:
            return i, g
    return n - 2, growth[-1]


def conditions(P, growth, cmp_conns, thr, reasons, growth_reason, Q=None):
    # 伸びの比較先 Q（次の接続数の点）がエラーや生成機の飽和を抱えていると、それによる RPS の頭打ちを
    # サーバの飽和と取り違えるため、エラー件数は P と Q の合算、生成機 CPU は P と Q の大きい方で判定する
    # （どちらかが取得不可なら取得不可）。
    non_2xx = P["non_2xx"] + (Q["non_2xx"] if Q else 0)
    conn_errors = P["conn_errors"] + (Q["conn_errors"] if Q else 0)
    lg = P["loadgen_cpu"]
    if Q is not None:
        lg = None if lg is None or Q["loadgen_cpu"] is None else max(lg, Q["loadgen_cpu"])
    errs = non_2xx + conn_errors
    return {
        "server_cpu": cond(P["server_cpu"], thr["server_cpu"], "ge", reasons["server"]),
        "rps_growth": dict(cond(growth, thr["rps_growth"], "lt", growth_reason), compared_with_connections=cmp_conns),
        "loadgen_cpu": cond(lg, thr["loadgen_cpu"], "lt", reasons["loadgen"]),
        "errors": {"value": errs, "threshold": 0, "op": "eq", "met": errs == 0, "non_2xx": non_2xx, "conn_errors": conn_errors},
    }


def saturation_of(conds):
    unmet = [k for k, c in conds.items() if not c["met"]]
    sat = {"status": "unsaturated" if unmet else "saturated", "conditions": conds}
    if unmet:
        sat["unsaturated_reasons"] = unmet
    return sat


def latency_of(lat, corrected):
    return {"summary": {k: lat[k] for k in ("p50_us", "p90_us", "p99_us", "p999_us", "max_us")} | {"count": int(lat["count"])},
            "corrected_for_coordinated_omission": corrected,
            "hdr": {"unavailable": {"reason": "oha 1.14.0 は HDR ヒストグラムを出力しない"}}}


def sweep_pt(p):
    return {"connections": p["connections"], "rps": r2(p["rps"]),
            "server_cpu_pct": r2(p["server_cpu"] or 0), "loadgen_cpu_pct": r2(p["loadgen_cpu"] or 0),
            "non_2xx": p["non_2xx"], "conn_errors": p["conn_errors"]}


def build_cases(points, samples, ctx, thr):
    cases = []
    reasons = {"server": "計測窓内のサーバ CPU サンプルが 2 点未満（窓の両端 1 秒を除く）",
               "loadgen": "負荷生成機の CPU を採取できない"}
    perf = {"unavailable": {"reason": "perf stat は本較正の範囲外（VM では PMU が制限される）"}}
    closed = {}
    for p in points:
        if p["model"] == "closed":
            closed.setdefault(p["workers"], {}).setdefault(p["conns"], []).append(p)
    for w in sorted(closed):
        pts = [aggregate_point(closed[w][c], samples) for c in sorted(closed[w])]
        i, g = pick_eval_point(pts, thr["rps_growth"])
        P = pts[i]
        cmp_conns = pts[i + 1]["connections"] if i + 1 < len(pts) else P["connections"]
        conds = conditions(P, g, cmp_conns, thr, reasons, "接続数の比較点がない", pts[i + 1] if i + 1 < len(pts) else None)
        sat = saturation_of(conds)
        result = None
        if sat["status"] == "saturated":
            result = {"rps": r2(P["rps"]),
                      "cpu_per_request_us": r2(P["server_cpu"] / 100 * ctx["server_nproc"] / P["rps"] * 1e6)}
        cases.append({
            "id": "epoll-w%d" % w, "target": "probe-epoll", "metric": "M1",
            "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
            "load": {"model": "closed", "connections": P["connections"], "pipeline_depth": 1,
                     "duration_s": ctx["duration"], "warmup_s": ctx["warmup"], "runs": ctx["runs"]},
            "saturation": sat, "sweep": [sweep_pt(x) for x in pts],
            "latency": latency_of(P["lat"], False), "perf_stat": perf, "result": result, "raw": ctx["raw"]})
    for p in sorted((p for p in points if p["model"] == "open"), key=lambda p: (p["workers"], p["rate"])):
        P = aggregate_point([p], samples)
        conds = conditions(P, None, P["connections"], thr, reasons, "開ループの段は接続数を変えないため RPS の伸びを測らない")
        cases.append({
            "id": "epoll-w%d-open-r%d" % (p["workers"], int(p["rate"])), "target": "probe-epoll", "metric": "M1",
            "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
            "load": {"model": "open", "connections": P["connections"], "rate_rps": p["rate"], "pipeline_depth": 1,
                     "duration_s": ctx["duration"], "warmup_s": ctx["warmup"], "runs": 1},
            "saturation": saturation_of(conds), "sweep": [sweep_pt(P)],
            "latency": latency_of(P["lat"], True), "perf_stat": perf, "result": None, "raw": ctx["raw"]})
    return cases


# --- 環境マニフェストの写像 -----------------------------------------------------------------


def na(reason):
    return {"unavailable": {"reason": reason}}


def leaf(m, *path):
    """('ok', 値) か ('na', 理由)。マニフェストの {status,value|reason} 形式の葉を読む。"""
    if not isinstance(m, dict):
        return ("na", "マニフェストがない")
    if isinstance(m.get("unavailable"), dict):
        return ("na", str(m["unavailable"].get("reason", "取得不可")))
    cur = m
    for k in path:
        if not isinstance(cur, dict) or k not in cur:
            return ("na", "マニフェストに項目なし: " + ".".join(path))
        cur = cur[k]
    if isinstance(cur, dict) and cur.get("status") == "ok":
        return ("ok", cur.get("value"))
    if isinstance(cur, dict) and cur.get("status") == "unavailable":
        return ("na", str(cur.get("reason", "取得不可")))
    return ("na", "葉の形式が不正: " + ".".join(path))


def to_str(v):
    if isinstance(v, list):
        return ",".join(to_str(x) for x in v)
    if isinstance(v, dict):
        return " ".join("%s=%s" % (k, to_str(v[k])) for k in sorted(v))
    return str(v)


def item(m, *path):
    st, v = leaf(m, *path)
    s = to_str(v) if st == "ok" else None
    return s if s else na(v if st == "na" else "値が空")


def join_items(m, paths, label):
    parts, reasons = [], []
    for name, path in paths:
        st, v = leaf(m, *path)
        if st == "ok":
            parts.append("%s=%s" % (name, to_str(v)))
        else:
            reasons.append(v)
    return " ".join(parts) if parts else na("%s: %s" % (label, reasons[0] if reasons else "取得不可"))


def map_env(m):
    sysctl = {}
    if isinstance(m.get("sysctl"), dict):
        for k in sorted(m["sysctl"]):
            sysctl[k] = item(m, "sysctl", k)
    if isinstance(m.get("limits"), dict):
        for k in sorted(m["limits"]):
            sysctl["limits." + k] = item(m, "limits", k)
    tools = {}
    if isinstance(m.get("tools"), dict):
        for k in sorted(m["tools"]):
            tools[k] = item(m, "tools", k)
    return {
        "kernel": item(m, "host", "kernel_release"),
        "microcode": item(m, "host", "microcode"),
        "cpu_model": item(m, "host", "cpu_model"),
        "governor": item(m, "cpu_power", "governor"),
        "turbo": item(m, "cpu_power", "turbo"),
        "cstate": join_items(m, [("args", ("cpu_power", "cstate_kernel_args")), ("states", ("cpu_power", "cstate_states"))], "cstate"),
        "smt": join_items(m, [("control", ("cpu_power", "smt_control")), ("active", ("cpu_power", "smt_active"))], "smt"),
        "nic": join_items(m, [(k, ("nic", k)) for k in ("driver", "firmware", "speed", "mtu", "rx_queues", "tx_queues")], "nic"),
        "numa": item(m, "irq_numa", "numa_nodes"),
        "rustc": item(m, "build", "rustc"),
        "sysctl": sysctl,
        "tool_versions": tools,
    }


def build_env(server_m, client_m, smeta, cmeta):
    env = map_env(server_m)
    ctools = map_env(client_m)["tool_versions"]
    for k, v in ctools.items():
        if isinstance(v, str) or k not in env["tool_versions"]:
            env["tool_versions"][k] = v
    env["tool_versions"].setdefault("oha", cmeta.get("oha_version") or na("oha の版を取得できない"))
    env["loadgen"] = map_env(client_m)
    env["machine_types"] = {"server": smeta.get("machine_type") or na("metadata から取得できない"),
                            "client": cmeta.get("machine_type") or na("metadata から取得できない")}
    env["server_nproc"] = int(num(smeta["nproc"], "server nproc"))
    env["client_nproc"] = int(num(cmeta["nproc"], "client nproc"))
    env["clock"] = {"server_offset_s": smeta.get("clock_offset_s"), "client_offset_s": cmeta.get("clock_offset_s"),
                    "note": "NTP との差。null は chronyc で取得できなかったことを表す"}
    return env


# --- assemble -------------------------------------------------------------------------------


def read_json_file(path):
    p = Path(path)
    if not p.is_file():
        return {"unavailable": {"reason": "ファイルがない: " + p.name}}
    try:
        return loads(p.read_text(encoding="utf-8"))
    except ValueError as e:
        raise Fail("%s が JSON でない: %s" % (p.name, e))


def assemble(run_dir, out, thr):
    d = Path(run_dir)
    cm, sm = parse_markers(d / "client.out"), parse_markers(d / "server.log")
    cmeta, smeta = meta_of(cm, "client"), meta_of(sm, "server")
    points = [clean_point(p) for p in cm["POINT"]]
    if not points:
        raise Fail("LGC-POINT が 1 件も無い")
    args = cmeta.get("args") or {}
    ctx = {"server_nproc": int(num(smeta["nproc"], "server nproc")),
           "duration": num(args.get("duration_s"), "duration_s"), "warmup": num(args.get("warmup_s"), "warmup_s"),
           "runs": int(num(args.get("runs"), "runs"))}
    raw = []
    for name in ("client.out", "server.log", "env-manifest-server.json", "env-manifest-client.json"):
        if (d / name).is_file():
            raw.append({"path": name, "sha256": sha256_of(d / name), "bytes": (d / name).stat().st_size})
    ctx["raw"] = raw
    env = build_env(read_json_file(d / "env-manifest-server.json"), read_json_file(d / "env-manifest-client.json"), smeta, cmeta)
    cases = build_cases(points, sm["CPU"], ctx, thr)
    started = cmeta["started_at"]
    finished = next((m["finished_at"] for m in cm["META"] if m.get("kind") == "client_done"), None)
    if finished is None:
        raise Fail("LGC-META（client_done）が無い。クライアントが完了していない")
    commit = cmeta["commit"]
    if not re.fullmatch(r"[0-9a-f]{40}", str(commit)):
        raise Fail("commit が 40 桁の SHA でない")
    profile = smeta.get("profile") or {}
    lock = smeta.get("cargo_lock_sha256")
    if not re.fullmatch(r"[0-9a-f]{64}", str(lock)):
        raise Fail("サーバ META の cargo_lock_sha256 が 64 桁の hex でない")
    for k in ("lto", "codegen_units", "opt_level", "panic"):
        if profile.get(k) is None:
            raise Fail("サーバ META の profile.%s が無い" % k)
    srv_w = str(smeta.get("workers_list", "")).split()
    cli_w = str(args.get("workers_list", "")).split()
    if sorted(srv_w) != sorted(cli_w):
        raise Fail("サーバとクライアントの workers_list が食い違う（server=%s client=%s）" % (" ".join(srv_w), " ".join(cli_w)))
    if str(ctx["server_nproc"]) not in srv_w:
        raise Fail("workers_list にサーバ全コア（%d）のケースが無い" % ctx["server_nproc"])
    doc = {
        "schema": "fandhe-bench-result", "schema_version": "1.0",
        "run": {"id": "%s-%s-loadgen-ceiling" % (re.sub(r"[-:]", "", started), commit[:12]),
                "started_at": started, "finished_at": finished, "commit_sha": commit, "dirty": bool(cmeta.get("dirty"))},
        "harness": {"script": "benches/loadgen-ceiling.sh", "load_tool": {"name": "oha", "version": str(cmeta.get("oha_version", "1.14.0")).replace("oha ", "")},
                    "args": {"conns_list": str(args.get("conns_list", "")), "duration_s": ctx["duration"], "warmup_s": ctx["warmup"],
                             "runs": ctx["runs"], "open_connections": num(args.get("open_connections", 0), "open_connections"),
                             "workers_list": str(args.get("workers_list", "")), "topology": "two_host",
                             "thr_server_cpu_pct": thr["server_cpu"], "thr_rps_growth_pct": thr["rps_growth"],
                             "thr_loadgen_cpu_pct": thr["loadgen_cpu"]}},
        "environment": env,
        "targets": [{"name": "probe-epoll", "kind": "fixed_response", "version": "0.0.0+" + commit[:12],
                     "source": "benches/spikes/probe-null",
                     "lockfile": {"path": "benches/spikes/probe-null/Cargo.lock", "sha256": lock},
                     "build": {"profile": "release", "lto": str(profile["lto"]), "codegen_units": int(profile["codegen_units"]),
                               "opt_level": str(profile["opt_level"]), "panic": str(profile["panic"]),
                               "rustflags": str(smeta.get("rustflags", "")), "target_triple": str(smeta.get("target_triple", "unknown"))},
                     "features": [], "limits": {},
                     "limits_golden": {"status": "not_applicable", "reason": "固定応答サーバで fandhe の limits を持たない"},
                     "response_headers": RESPONSE_HEADERS}],
        "cases": cases,
    }
    text = json.dumps(doc, ensure_ascii=False, indent=2) + "\n"
    for pat in LEAK:
        m = pat.search(text)
        if m:
            raise Fail("出力に機密らしい文字列が混入している（%s）。出力しない" % pat.pattern[:30])
    outp = Path(out)
    outp.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=str(outp.parent), prefix=".lgc-")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(tmp, outp)


# --- render ---------------------------------------------------------------------------------


def md(s):
    return re.sub(r"([|`<>\\])", r"\\\1", str(s))


def fmt(v, nd=0):
    return "-" if v is None else ("%.*f" % (nd, v))


def render(doc):
    args = doc["harness"]["args"]
    thr_lg, thr_srv = args["thr_loadgen_cpu_pct"], args["thr_server_cpu_pct"]
    env = doc["environment"]
    nproc = env.get("server_nproc")
    closed = [c for c in doc["cases"] if c["load"]["model"] == "closed"]
    openc = [c for c in doc["cases"] if c["load"]["model"] == "open"]
    pts = [(c["id"], p) for c in doc["cases"] for p in c["sweep"]]
    L = ["# 負荷生成機の天井較正（%s）" % md(doc["run"]["id"]), "",
         "> 数値は結果 JSON から生成した。同日・同 VM の相対比較としてだけ読む。", ""]
    best = max(pts, key=lambda x: x[1]["rps"]) if pts else None
    L += ["## (a) 生成機で観測した天井", ""]
    if best:
        L.append("- 最大 RPS: %s（ケース %s、接続数 %d、%s）" % (fmt(best[1]["rps"]), md(best[0]), best[1]["connections"], ("生成機 CPU %s%%" % fmt(best[1]["loadgen_cpu_pct"], 1)) if best[1]["loadgen_cpu_pct"] > 0 else "生成機 CPU は取得不可（0 は未取得の意味）"))
    L += ["", "## (b) 有効範囲（生成機 CPU < %s%%）" % fmt(thr_lg), "",
          "| ケース | 接続数 | RPS | 生成機 CPU %% | サーバ CPU %% |", "|---|---|---|---|---|"]  # サーバ CPU の「-」は未取得（結果 JSON では 0）
    ok = [(i, p) for i, p in pts if 0 < p["loadgen_cpu_pct"] < thr_lg]
    for i, p in ok:
        L.append("| %s | %d | %s | %s | %s |" % (md(i), p["connections"], fmt(p["rps"]), fmt(p["loadgen_cpu_pct"], 1), fmt(p["server_cpu_pct"], 1) if p["server_cpu_pct"] > 0 else "-"))
    if ok:
        b = max(ok, key=lambda x: x[1]["rps"])
        L += ["", "有効範囲内の最大 RPS: %s（ケース %s、接続数 %d）" % (fmt(b[1]["rps"]), md(b[0]), b[1]["connections"])]
    else:
        L += ["", "有効範囲内の点はない。"]
    L += ["", "## (c) 生成機 CPU %s%% での RPS（線形推定）" % fmt(thr_lg), ""]
    cand = [(i, p) for i, p in pts if p["loadgen_cpu_pct"] > 0]
    if cand:
        b = max(cand, key=lambda x: x[1]["rps"])
        L.append("- 推定値: %s RPS（ケース %s の最大 RPS 点を CPU 比で線形換算した推定で、実測ではない）" % (fmt(b[1]["rps"] * thr_lg / b[1]["loadgen_cpu_pct"]), md(b[0])))
    else:
        L.append("- 生成機 CPU を採取できた点がなく、推定できない。")
    L += ["", "## (d) 判定", ""]
    key = next((c for c in closed if c["id"] == "epoll-w%s" % nproc), None)
    verdict = "unknown"
    if key is None:
        L.append("- 判定不能: サーバ全コアを使うケース（ワーカ = %s）が結果にない。" % nproc)
    else:
        sat = key["saturation"]
        if sat["status"] == "saturated":
            verdict = "headroom"
            L.append("- サーバ飽和まで生成機に余裕あり（%s: サーバ CPU %s%% ≥ %s%%、生成機 CPU %s%% < %s%%）。" % (
                md(key["id"]), fmt(sat["conditions"]["server_cpu"]["value"], 1), fmt(thr_srv),
                fmt(sat["conditions"]["loadgen_cpu"]["value"], 1), fmt(thr_lg)))
        elif "loadgen_cpu" in sat["unsaturated_reasons"] and sat["conditions"]["loadgen_cpu"]["value"] is not None:
            verdict = "loadgen"
            L.append("- 生成機律速（%s: 生成機 CPU %s%% ≥ %s%%、サーバ CPU %s%%）。" % (
                md(key["id"]), fmt(sat["conditions"]["loadgen_cpu"]["value"], 1), fmt(thr_lg), fmt(sat["conditions"]["server_cpu"]["value"], 1)))
        else:
            L.append("- 判定不能（未達の条件: %s）。" % ", ".join(sat["unsaturated_reasons"]))
    if openc:
        L.append("- 開ループ: %d 段。最大の到着率 %s RPS に対し達成 %s RPS。" % (
            len(openc), fmt(max(c["load"]["rate_rps"] for c in openc)), fmt(max(c["sweep"][0]["rps"] for c in openc))))
    L += ["", "## (e) 提案", ""]
    if verdict == "loadgen":
        L += ["- まず承認範囲内でクライアントを 16 vCPU に上げて再ランする（`BENCH_GCP_CLIENT_MACHINE=c3-standard-16`）。",
              "- それでも生成機律速なら、生成機 2 台構成を検討する。承認範囲（#1076）外のため再承認と `benches/infra/run.sh` の改修（別イシュー）が要る。"]
    elif verdict == "headroom":
        L.append("- 構成変更は不要。")
    else:
        L.append("- 判定できていない。理由を解消して再ランする。")
    L += ["", "## (f) 環境マニフェストの要約", "",
          "- マシン種別: server=%s / client=%s" % (md(env["machine_types"]["server"]) if isinstance(env["machine_types"]["server"], str) else "取得不可",
                                                    md(env["machine_types"]["client"]) if isinstance(env["machine_types"]["client"], str) else "取得不可"),
          "- nproc: server=%s / client=%s" % (env.get("server_nproc"), env.get("client_nproc"))]
    unav = sorted(k for k, v in env.items() if isinstance(v, dict) and "unavailable" in v)
    unav += sorted("sysctl." + k for k, v in env["sysctl"].items() if isinstance(v, dict))
    L.append("- 取得不可の項目: %s" % (", ".join(md(x) for x in unav) if unav else "なし"))
    return "\n".join(L) + "\n"


def profile(path):
    import tomllib
    with open(path, "rb") as f:
        rel = (tomllib.load(f).get("profile") or {}).get("release") or {}
    lto = rel.get("lto", False)
    lto_s = "fat" if lto is True or lto == "fat" else ("off" if lto is False else str(lto))
    return {"lto": lto_s, "codegen_units": rel.get("codegen-units", 16), "opt_level": str(rel.get("opt-level", 3)),
            "panic": str(rel.get("panic", "unwind"))}


def main(argv):
    ap = argparse.ArgumentParser(prog="loadgen_ceiling.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("assemble")
    a.add_argument("--run-dir", required=True)
    a.add_argument("--out", required=True)
    a.add_argument("--thr-server-cpu", type=float, default=THRESHOLDS["server_cpu"])
    a.add_argument("--thr-rps-growth", type=float, default=THRESHOLDS["rps_growth"])
    a.add_argument("--thr-loadgen-cpu", type=float, default=THRESHOLDS["loadgen_cpu"])
    r = sub.add_parser("render")
    r.add_argument("--input", required=True)
    p = sub.add_parser("profile")
    p.add_argument("path")
    ns = ap.parse_args(argv)
    try:
        if ns.cmd == "assemble":
            assemble(ns.run_dir, ns.out, {"server_cpu": ns.thr_server_cpu, "rps_growth": ns.thr_rps_growth, "loadgen_cpu": ns.thr_loadgen_cpu})
        elif ns.cmd == "render":
            sys.stdout.write(render(loads(Path(ns.input).read_text(encoding="utf-8"))))
        else:
            print(json.dumps(profile(ns.path)))
    except (Fail, KeyError, ValueError, OSError) as e:
        print("エラー: %s" % (e if isinstance(e, Fail) else "%s: %s" % (type(e).__name__, e)), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

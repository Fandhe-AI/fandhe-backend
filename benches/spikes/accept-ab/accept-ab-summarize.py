#!/usr/bin/env python3
"""accept-ab.sh の出力ディレクトリを集計し、要約 JSON を標準出力へ出す（#1203）。

- 判定（事前に固定）: reconnect_each の各ラウンドの B/A-1 の中央値が 0 以上、全条件の全セッションで
  conn_errors・unexpected_status が 0、全条件の全ラウンドが A・B の対になっていれば pass
- main スレッドの割合（main の CPU 時間 / サーバ全スレッドの CPU 時間）で accept の実行スレッドを推定する
- 出力にホスト名・パス・IP は含めない
使い方: accept-ab-summarize.py <出力ディレクトリ> | --self-test
"""
import json
import os
import re
import shutil
import statistics
import sys
import tempfile

SESSION_RE = re.compile(r"^r(\d+)-(reconnect_each|keep_alive)-(a|b)$")


def _read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def _cpu_busy(d):
    """サーバ CPU の busy 割合（idle・iowait 以外 / 全体）。"""
    def tot(tag):
        busy = total = 0
        for line in _read(os.path.join(d, f"stat.{tag}")).splitlines():
            v = [int(x) for x in line.split()[1:9]]
            total += sum(v)
            busy += sum(v) - v[3] - v[4]
        return busy, total
    b0, t0 = tot(0)
    b1, t1 = tot(1)
    return (b1 - b0) / (t1 - t0) if t1 > t0 else None


def _threads(d, pid):
    """main スレッドの割合と、CPU を最も使ったスレッドの comm。"""
    def load(tag):
        out = {}
        for line in _read(os.path.join(d, f"threads.{tag}")).splitlines():
            tid, comm, ticks = line.split()
            out[tid] = (comm, int(ticks))
        return out
    t0, t1 = load(0), load(1)
    delta = {tid: (c, t - t0.get(tid, (c, 0))[1]) for tid, (c, t) in t1.items()}
    total = sum(t for _, t in delta.values())
    main = delta.get(pid, ("?", 0))[1]
    return (main / total if total else None), total


def _listen_overflows(d):
    def val(tag):
        head, vals = _read(os.path.join(d, f"netstat.{tag}")).splitlines()[:2]
        return int(dict(zip(head.split()[1:], vals.split()[1:])).get("ListenOverflows", 0))
    return val(1) - val(0)


def load_sessions(root):
    rows = []
    sdir = os.path.join(root, "sessions")
    for name in sorted(os.listdir(sdir)):
        m = SESSION_RE.match(name)
        if not m:
            continue
        d = os.path.join(sdir, name)
        load = json.loads(_read(os.path.join(d, "load.json")))
        pid = _read(os.path.join(d, "pid")).strip()
        main_share, ticks = _threads(d, pid)
        rows.append({
            "round": int(m.group(1)), "lifetime": m.group(2), "arm": m.group(3),
            "rps": load["rps"], "conn_errors": load["conn_errors"],
            "unexpected_status": load["unexpected_status"],
            "server_cpu_busy": _cpu_busy(d), "main_thread_share": main_share,
            "server_ticks": ticks, "listen_overflows": _listen_overflows(d),
        })
    return rows


def _stats(xs):
    xs = [x for x in xs if x is not None]
    if not xs:
        return None
    return {"n": len(xs), "median": statistics.median(xs), "min": min(xs), "max": max(xs)}


def summarize(rows):
    out = {"conditions": {}, "verdict": None}
    for lt in sorted({r["lifetime"] for r in rows}):
        cond = {}
        for arm in ("a", "b"):
            rs = [r for r in rows if r["lifetime"] == lt and r["arm"] == arm]
            cond[arm] = {
                "rps": _stats([r["rps"] for r in rs]),
                "server_cpu_busy": _stats([r["server_cpu_busy"] for r in rs]),
                "main_thread_share": _stats([r["main_thread_share"] for r in rs]),
                "conn_errors": sum(r["conn_errors"] for r in rs),
                "unexpected_status": sum(r["unexpected_status"] for r in rs),
                "listen_overflows": _stats([r["listen_overflows"] for r in rs]),
            }
        by_round = {}
        for r in rows:
            if r["lifetime"] == lt:
                by_round.setdefault(r["round"], {})[r["arm"]] = r["rps"]
        paired = [v["b"] / v["a"] - 1 for _, v in sorted(by_round.items()) if "a" in v and "b" in v and v["a"] > 0]
        # 対にならないラウンド（片方の腕の欠落・A の rps 0）は除外せず数えて判定に使う
        cond["unpaired_rounds"] = sorted(k for k, v in by_round.items() if not ("a" in v and "b" in v and v["a"] > 0))
        cond["paired_b_over_a_minus_1"] = _stats(paired)
        cond["paired_values"] = paired
        cond["pooled_median_b_over_a_minus_1"] = (
            cond["b"]["rps"]["median"] / cond["a"]["rps"]["median"] - 1
            if cond["a"]["rps"] and cond["b"]["rps"] else None)
        out["conditions"][lt] = cond
    if not rows:
        return out
    # エラーと対の欠落は全条件の全セッションから数える（主条件だけを見ない）
    errors = sum(r["conn_errors"] + r["unexpected_status"] for r in rows)
    unpaired = sum(len(c["unpaired_rounds"]) for c in out["conditions"].values())
    paired = (out["conditions"].get("reconnect_each") or {}).get("paired_b_over_a_minus_1")
    out["verdict"] = {
        "rule": "reconnect_each の各ラウンドの B/A-1 の中央値 >= 0、全条件の全セッションで"
                " conn_errors・unexpected_status が 0、全条件の全ラウンドが A・B の対",
        "pass": bool(paired) and paired["median"] >= 0 and errors == 0 and unpaired == 0,
        "errors": errors, "unpaired_rounds": unpaired,
    }
    return out


def _write(path, text):
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        for rnd in (1, 2, 3):
            for lt, base in (("reconnect_each", 100000.0), ("keep_alive", 300000.0)):
                for arm, gain, main_t in (("a", 1.0, 25), ("b", 1.03, 0)):
                    d = os.path.join(tmp, "sessions", f"r{rnd:02d}-{lt}-{arm}")
                    os.makedirs(d)
                    _write(os.path.join(d, "pid"), "100\n")
                    _write(os.path.join(d, "load.json"), json.dumps({
                        "rps": base * gain + rnd, "conn_errors": 0, "unexpected_status": 0}))
                    _write(os.path.join(d, "stat.0"), "cpu0 0 0 0 0 0 0 0 0\ncpu4 0 0 0 0 0 0 0 0\n")
                    _write(os.path.join(d, "stat.1"), "cpu0 90 0 5 5 0 0 0 0\ncpu4 90 0 5 5 0 0 0 0\n")
                    _write(os.path.join(d, "threads.0"), "100 core-bench 0\n101 tokio-runtime-w 0\n102 tokio-runtime-w 0\n")
                    _write(os.path.join(d, "threads.1"),
                           f"100 core-bench {main_t}\n101 tokio-runtime-w 50\n102 tokio-runtime-w {50 - main_t}\n")
                    _write(os.path.join(d, "netstat.0"), "TcpExt: ListenOverflows X\nTcpExt: 10 1\n")
                    _write(os.path.join(d, "netstat.1"), "TcpExt: ListenOverflows X\nTcpExt: 13 1\n")
        s = summarize(load_sessions(tmp))
        re_ = s["conditions"]["reconnect_each"]
        assert abs(re_["paired_b_over_a_minus_1"]["median"] - 0.03) < 1e-3, re_
        assert re_["a"]["main_thread_share"]["median"] == 0.25, re_
        assert re_["b"]["main_thread_share"]["median"] == 0.0, re_
        assert abs(re_["a"]["server_cpu_busy"]["median"] - 0.95) < 1e-9, re_
        assert re_["a"]["listen_overflows"]["median"] == 3, re_
        assert s["verdict"]["pass"] is True, s
        # 退行またはエラーがあれば pass しない
        p = os.path.join(tmp, "sessions", "r01-reconnect_each-b", "load.json")
        _write(p, json.dumps({"rps": 50000.0, "conn_errors": 0, "unexpected_status": 0}))
        p2 = os.path.join(tmp, "sessions", "r02-reconnect_each-b", "load.json")
        _write(p2, json.dumps({"rps": 50000.0, "conn_errors": 0, "unexpected_status": 0}))
        assert summarize(load_sessions(tmp))["verdict"]["pass"] is False
        _write(p, json.dumps({"rps": 200000.0, "conn_errors": 1, "unexpected_status": 0}))
        _write(p2, json.dumps({"rps": 200000.0, "conn_errors": 0, "unexpected_status": 0}))
        v = summarize(load_sessions(tmp))["verdict"]
        assert v["pass"] is False and v["errors"] == 1, v
        _write(p, json.dumps({"rps": 200000.0, "conn_errors": 0, "unexpected_status": 0}))
        assert summarize(load_sessions(tmp))["verdict"]["pass"] is True
        # 参考条件（keep_alive）のエラーも判定に入る
        pk = os.path.join(tmp, "sessions", "r03-keep_alive-a", "load.json")
        _write(pk, json.dumps({"rps": 300000.0, "conn_errors": 0, "unexpected_status": 2}))
        v = summarize(load_sessions(tmp))["verdict"]
        assert v["pass"] is False and v["errors"] == 2, v
        _write(pk, json.dumps({"rps": 300000.0, "conn_errors": 0, "unexpected_status": 0}))
        # 片方の腕が欠けたラウンドは除外せず不合格にする
        shutil.rmtree(os.path.join(tmp, "sessions", "r02-keep_alive-b"))
        s = summarize(load_sessions(tmp))
        assert s["conditions"]["keep_alive"]["unpaired_rounds"] == [2], s
        assert s["verdict"]["pass"] is False and s["verdict"]["unpaired_rounds"] == 1, s
    print("self-test: ok")


def main():
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    if sys.argv[1] == "--self-test":
        self_test()
        return 0
    rows = load_sessions(sys.argv[1])
    out = summarize(rows)
    out["sessions"] = rows
    json.dump(out, sys.stdout, ensure_ascii=False, indent=1)
    print()
    return 0


if __name__ == "__main__":
    sys.exit(main())

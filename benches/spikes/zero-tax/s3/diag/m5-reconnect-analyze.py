"""m5-reconnect-diag.sh の生データ（実験ディレクトリ群）から要約 JSON を作り、表を標準出力へ出す。

使い方: python3 -I m5-reconnect-analyze.py <出力ディレクトリ> <要約 json>
生データにはホスト名・ホームのパスが入りうるのでコミットしない（要約 JSON だけを使う）。
"""
import json
import os
import re
import sys

FIELDS = ["user", "nice", "system", "idle", "iowait", "irq", "softirq", "steal"]


def expand(lst):
    out = []
    for part in lst.split(","):
        if "-" in part:
            a, b = part.split("-")
            out += list(range(int(a), int(b) + 1))
        else:
            out.append(int(part))
    return sorted(set(out))


def read_lg_cpus(d):
    """負荷生成の CPU リスト（実験時の LG_CPUS）を生データから読む。記録がなければ失敗させる（既定値を仮定しない）。

    優先順: 実験ディレクトリの lg_cpus.txt → 出力ディレクトリ（実験の 1 つ上）の env.txt の `lg_cpus=`。
    戻り値は (CPU リスト文字列, 出典)。
    """
    p = os.path.join(d, "lg_cpus.txt")
    if os.path.exists(p):
        v = open(p).read().strip()
        if v:
            return v, "lg_cpus.txt"
    p = os.path.join(os.path.dirname(os.path.abspath(d)), "env.txt")
    if os.path.exists(p):
        m = re.search(r"\blg_cpus=(\S+)", open(p).read())
        if m:
            return m.group(1), "env.txt"
    raise SystemExit(f"{d}: 負荷生成の CPU（LG_CPUS）の記録がない（lg_cpus.txt も親の env.txt の lg_cpus= もない）")


def read_stat(p):
    cpus = {}
    for line in open(p):
        f = line.split()
        if f and f[0].startswith("cpu") and f[0] != "cpu":
            cpus[int(f[0][3:])] = [int(x) for x in f[1:9]]
    return cpus


def read_table(p):
    """/proc/softirqs・/proc/interrupts 形式: 1 行目が CPU 名、以降は 名前: 値..."""
    lines = open(p).read().splitlines()
    ncpu = len(lines[0].split())
    t = {}
    for line in lines[1:]:
        f = line.split()
        if not f:
            continue
        name = f[0].rstrip(":")
        vals = []
        for x in f[1 : 1 + ncpu]:
            if x.isdigit():
                vals.append(int(x))
            else:
                break
        if len(vals) == ncpu:
            t[name] = vals
    return t


def read_net(p):
    lines = open(p).read().splitlines()
    out = {}
    for i in range(0, len(lines) - 1, 2):
        h, v = lines[i].split(), lines[i + 1].split()
        if h[0] != v[0]:
            continue
        for k, x in zip(h[1:], v[1:]):
            try:
                out[h[0].rstrip(":") + "." + k] = int(x)
            except ValueError:
                pass
    return out


def read_status(p):
    d = {}
    for line in open(p):
        k, v = line.split(":")
        d[k.strip()] = int(v)
    return d


def read_threads(p):
    d = {}
    for line in open(p):
        f = line.split()
        # tid comm utime stime processor run_ns wait_ns slices
        d[f[0]] = {"comm": f[1], "jiffies": int(f[2]) + int(f[3]), "cpu": int(f[4]), "run_ns": int(f[5]), "wait_ns": int(f[6]), "slices": int(f[7])}
    return d


def read_schedstat(p):
    d = {}
    for line in open(p):
        f = line.split()
        if f and f[0].startswith("cpu"):
            d[int(f[0][3:])] = {"run_ns": int(f[7]), "wait_ns": int(f[8]), "slices": int(f[9])}
    return d


def pct_breakdown(s0, s1, cpus):
    agg = [0] * 8
    for c in cpus:
        for i in range(8):
            agg[i] += s1[c][i] - s0[c][i]
    tot = sum(agg)
    br = {FIELDS[i]: round(agg[i] / tot * 100, 2) for i in range(8)} if tot else {}
    busy = agg[0] + agg[1] + agg[2] + agg[5] + agg[6]
    br["busy"] = round(busy / tot * 100, 2) if tot else None
    return br


def per_cpu(s0, s1, cpus):
    return {str(c): pct_breakdown(s0, s1, [c]) for c in cpus}


def analyze(d, name):
    srv = expand(open(os.path.join(d, "srv_cpus.txt")).read().strip())
    load = json.load(open(os.path.join(d, "load.json")))
    s0, s1 = read_stat(os.path.join(d, "stat.0")), read_stat(os.path.join(d, "stat.1"))
    allc = sorted(s0)
    lg_spec, lg_source = read_lg_cpus(d)
    lg = expand(lg_spec)
    missing = [c for c in lg if c not in allc]
    if missing or not lg or set(lg) & set(srv):
        raise SystemExit(f"{d}: LG_CPUS={lg_spec} が不正（/proc/stat にない CPU {missing}、またはサーバの CPU {srv} と重なる）")
    idle_other = [c for c in allc if c not in srv and c not in lg]
    done = load["completed"]
    res = {
        "name": name,
        "path": load["path"],
        "lifetime": load["lifetime"],
        "connections": load["connections"],
        "server_cpus": srv,
        "loadgen_cpus": lg_spec,
        "loadgen_cpu_count": len(lg),
        "loadgen_cpus_source": lg_source,
        "rps": round(done / load["duration_s"], 1),
        "completed": done,
        "conn_errors": load["conn_errors"],
        "unexpected_status": load["unexpected_status"],
        "server_cores": pct_breakdown(s0, s1, srv),
        "server_per_cpu": per_cpu(s0, s1, srv),
        "loadgen_cores": pct_breakdown(s0, s1, lg),
        "loadgen_per_cpu": per_cpu(s0, s1, lg),
    }
    if idle_other:
        res["other_cores"] = pct_breakdown(s0, s1, idle_other)
    # 負荷生成プロセス（ハーネスの loadgen_cpu_pct と同じ定義: jiffies / (elapsed x 負荷生成の CPU 数)）
    if load.get("cpu_jiffies") is not None:
        res["loadgen_proc_pct"] = round(load["cpu_jiffies"] / 100 / (load["elapsed_s"] * len(lg)) * 100, 2)
    t0, t1 = read_threads(os.path.join(d, "threads.0")), read_threads(os.path.join(d, "threads.1"))
    sj = sum(t1[k]["jiffies"] - t0[k]["jiffies"] for k in t1 if k in t0)
    res["server_proc_cpu_us_per_req"] = round(sj / 100 / done * 1e6, 3) if done else None
    res["server_active_threads"] = [
        {
            "comm": t1[k]["comm"],
            "jiffies": t1[k]["jiffies"] - t0[k]["jiffies"],
            "run_ms": round((t1[k]["run_ns"] - t0[k]["run_ns"]) / 1e6, 1),
            "runq_wait_ms": round((t1[k]["wait_ns"] - t0[k]["wait_ns"]) / 1e6, 1),
            "slices": t1[k]["slices"] - t0[k]["slices"],
        }
        for k in sorted(t1)
        if k in t0 and (t1[k]["jiffies"] - t0[k]["jiffies"]) > 0
    ]
    st0, st1 = read_status(os.path.join(d, "status.0")), read_status(os.path.join(d, "status.1"))
    res["server_threads_n"] = st1["Threads"]
    res["vol_ctxsw_per_req"] = round((st1["voluntary_ctxt_switches"] - st0["voluntary_ctxt_switches"]) / done, 4) if done else None
    res["nonvol_ctxsw_per_req"] = round((st1["nonvoluntary_ctxt_switches"] - st0["nonvoluntary_ctxt_switches"]) / done, 4) if done else None
    # softirq・割り込み（リクエストあたり、サーバのコア / 負荷生成のコア別）
    for kind, fn in (("softirqs", read_table), ("interrupts", read_table)):
        a, b = fn(os.path.join(d, f"{kind}.0")), fn(os.path.join(d, f"{kind}.1"))
        out = {}
        for k in b:
            if k not in a:
                continue
            dsrv = sum(b[k][c] - a[k][c] for c in srv)
            dlg = sum(b[k][c] - a[k][c] for c in lg)
            if dsrv + dlg == 0:
                continue
            out[k] = {"server_per_req": round(dsrv / done, 4), "loadgen_per_req": round(dlg / done, 4)}
        res[kind] = out
    n0, n1 = read_net(os.path.join(d, "net.0")), read_net(os.path.join(d, "net.1"))
    keys = [
        "TcpExt.ListenOverflows", "TcpExt.ListenDrops", "TcpExt.TW", "TcpExt.TWRecycled", "TcpExt.TCPTimeWaitOverflow",
        "TcpExt.TCPAbortOnClose", "TcpExt.TCPAbortOnData", "TcpExt.TCPBacklogDrop", "TcpExt.TCPReqQFullDrop",
        "TcpExt.SyncookiesSent", "Tcp.ActiveOpens", "Tcp.PassiveOpens", "Tcp.AttemptFails", "Tcp.EstabResets", "Tcp.OutRsts",
    ]
    res["net_delta"] = {k: n1.get(k, 0) - n0.get(k, 0) for k in keys if k in n1}
    q0, q1 = read_schedstat(os.path.join(d, "schedstat.0")), read_schedstat(os.path.join(d, "schedstat.1"))
    res["runq_wait_ms_server_cpus"] = round(sum(q1[c]["wait_ns"] - q0[c]["wait_ns"] for c in srv) / 1e6, 1)
    p = os.path.join(d, "sockstat.mid")
    if os.path.exists(p):
        for line in open(p):
            if line.startswith("TCP:"):
                f = line.split()
                res["sockstat_mid_tcp"] = {f[i]: int(f[i + 1]) for i in range(1, len(f) - 1, 2)}
    return res


def main():
    root, outp = sys.argv[1], sys.argv[2]
    rows = []
    for name in sorted(os.listdir(root)):
        d = os.path.join(root, name)
        if os.path.isdir(d) and os.path.exists(os.path.join(d, "load.json")) and os.path.getsize(os.path.join(d, "load.json")) > 0:
            rows.append(analyze(d, name))
    json.dump({"experiments": rows}, open(outp, "w"), ensure_ascii=False, indent=1)
    hdr = f"{'name':24} {'rps':>8} {'srv_busy':>8} {'srv_idle':>8} {'srv_stl':>7} {'srv_sirq':>8} {'lg_busy':>7} {'lg_idle':>7} {'lg_sirq':>7} {'lgproc':>6} {'us/req':>7} {'vcs/r':>6} {'err':>5}"
    print(hdr)
    for r in rows:
        s, l = r["server_cores"], r["loadgen_cores"]
        print(
            f"{r['name']:24} {r['rps']:8.0f} {s['busy']:8.2f} {s['idle']:8.2f} {s['steal']:7.2f} {s['softirq']:8.2f} {l['busy']:7.2f} {l['idle']:7.2f} {l['softirq']:7.2f} {r.get('loadgen_proc_pct', 0):6.1f} {r['server_proc_cpu_us_per_req']:7.2f} {r['vol_ctxsw_per_req']:6.3f} {r['conn_errors']:5d}"
        )


if __name__ == "__main__":
    main()

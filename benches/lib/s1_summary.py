#!/usr/bin/env python3
"""S1（イシュー #1100）の計測ログから、接続数ごとの閉ループの表（RPS・CPU/req・p50/p99・負荷時 RSS）を作る。標準ライブラリのみ。

`baseline_2host.py` の `aggregate` を再利用する。M1 の飽和判定は結果 JSON（`baseline-2host.sh assemble`）が担い、
本スクリプトは AC13 のように「同じ接続数での p99・CPU/req・RSS を実装間で比べる」表を出す。
使い方: python3 -I benches/lib/s1_summary.py --client client.out --server server.log [--stats stats.txt]
"""
import argparse
import json
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import baseline_2host as b  # noqa: E402


def stats_skew(path):
    """serve 側の統計ファイルの写しから、実装ごとのワーカ別 accepted と max/mean の比を取り出す（パス等は出力しない）。"""
    out = {}
    if not path or not Path(path).is_file():
        return out
    name = None
    for ln in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = re.match(r"== .*s1-stats-([a-z-]+)\.json", ln)
        if m:
            name = m.group(1)
            continue
        if ln.startswith("{") and name:
            try:
                j = json.loads(ln)
            except ValueError:
                continue
            if j.get("kind") != "stats":
                continue
            pw = j.get("per_worker") or []
            out[name] = {"accepted": [w.get("accepted") for w in pw], "skew": (j.get("skew") or {}).get("accepted_max_over_mean"),
                         "peak_active": [w.get("peak_active") for w in pw]}
    return out


def open_title(opens):
    """開ループ表の見出し。接続数は POINT に記録された実測値から出す（`--open-conns` の変更に追随する）。"""
    conns = "・".join(str(c) for c in sorted({p["conns"] for p in opens}))
    return "開ループ（到着率は各セルの閉ループ基準 RPS の 50/70/90%%、接続 %s、p50 / p99 は CO 補正あり）" % conns


def open_row(runs, server_log, pinned, impl):
    """開ループの 1 行。代表試行の選び方は結果 JSON と同じ `aggregate`（RPS の中央の試行の遅延、RPS は中央値）に揃える。"""
    return b.aggregate(runs, server_log["CPU"], server_log["PROC"], pinned, impl)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--client", required=True)
    ap.add_argument("--server", required=True)
    ap.add_argument("--stats", default="")
    a = ap.parse_args()
    c, s = b.parse_log(a.client), b.parse_log(a.server)
    smeta = [m for m in s["META"] if m.get("kind") == "server"][0]
    pinned = ["cpu%d" % x for x in b.parse_cpus(smeta["cpus"])]
    pts = [b.clean(p) for p in c["POINT"]]
    groups = {}
    for p in pts:
        if p["model"] == "closed":
            groups.setdefault((p["impl"], p["size"], p["life"], p["conns"]), []).append(p)
    # warmup は emit しない設計なので、残りは計測窓のみ
    print("| 実装 | 応答 | 寿命 | 接続数 | RPS | CPU/req（µs） | p50（µs） | p99（µs） | p99.9（µs） | 負荷時 RSS（MiB） | エラー | サーバ最小コア% |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for (impl, size, life, conns), runs in sorted(groups.items(), key=lambda kv: (kv[0][1], kv[0][2], kv[0][3], b.IMPLS.index(kv[0][0]))):
        g = b.aggregate(runs, s["CPU"], s["PROC"], pinned, impl)
        f = lambda v, n=1: "-" if v is None else ("%.*f" % (n, v))  # noqa: E731
        rss = None if g["rss_kb"] is None else g["rss_kb"] / 1024.0
        print("| %s | %s | %s | %d | %s | %s | %s | %s | %s | %s | %d | %s |" % (
            impl, b.SIZES[size][0], b.LIFES[life], conns, f(g["rps"], 0), f(g["cpu_us"], 2), f(g["lat"]["p50_us"], 0), f(g["lat"]["p99_us"], 0),
            f(g["lat"]["p999_us"], 0), f(rss, 1), g["non_2xx"] + g["conn_errors"], f(g["server_cpu"], 1)))
    opens = [p for p in pts if p["model"] == "open"]
    if opens:
        print("\n%s:\n" % open_title(opens))
        print("| 実装 | 応答 | 寿命 | 到着率 | 達成 | p50（µs） | p99（µs） |")
        print("|---|---|---|---|---|---|---|")
        og = {}
        for p in opens:
            og.setdefault((p["impl"], p["size"], p["life"], p["rate"]), []).append(p)
        for (impl, size, life, rate), runs in sorted(og.items(), key=lambda kv: (kv[0][1], kv[0][2], b.IMPLS.index(kv[0][0]), kv[0][3])):
            r = open_row(runs, s, pinned, impl)
            print("| %s | %s | %s | %d | %.0f | %.0f | %.0f |" % (impl, b.SIZES[size][0], b.LIFES[life], rate, r["rps"], r["lat"]["p50_us"], r["lat"]["p99_us"]))
    sk = stats_skew(a.stats)
    if sk:
        print("\nワーカ別の accepted（接続の偏り。max/mean = 1 が均等）:\n")
        print("| 実装 | ワーカ別 accepted | max/mean | ワーカ別ピーク同時接続 |")
        print("|---|---|---|---|")
        for n in sorted(sk):
            v = sk[n]
            print("| %s | %s | %s | %s |" % (n, v["accepted"], "-" if v["skew"] is None else "%.3f" % v["skew"], v["peak_active"]))
    for m in c["META"]:
        if m.get("kind") in ("ws_hold", "ws_hold_done"):
            print("\nWebSocket 保持: %s" % json.dumps({k: v for k, v in m.items() if k != "kind"}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except b.Fail as e:
        print("エラー: %s" % e, file=sys.stderr)
        sys.exit(1)

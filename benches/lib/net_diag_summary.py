#!/usr/bin/env python3
"""窓ごとの接続エラーと kernel カウンタの対応表を作る（イシュー #1260）。標準ライブラリのみ。

入力は `baseline_2host.py drive` の出力（client.out、`BL-POINT`）と `serve` のログ（server.log、`BL-NET`）。
各窓（`t0_ms`〜`t1_ms`）について、窓を含む最小の 1 秒区間の NET の差分をサーバ側の増分とし、
クライアント側の増分（`lg_net`）・エラー種別（`err_kinds`）・p99.9 と並べる。

- サーバの NET は 1 秒間隔のため、窓の前後で最大 1 秒ずつ広く数える（隣の窓・ウォームアップの分が混ざりうる）。
  窓が連続する掃引では、ListenOverflows 等の増分は窓との「対応」を見る材料で、厳密な件数ではない。
- 時計はサーバと負荷生成機で数 ms ずれうる（META の clock_offset_s）。ここでは補正しない。
- 出力は Markdown の表（stdout）。`--json PATH` で行ごとの値も書く。

使い方: net_diag_summary.py --client client.out --server server.log [--impl fandhe] [--conns 512] [--json out.json]
"""

import argparse
import bisect
import json
import re
import sys
from pathlib import Path

MARK = re.compile(r"^BL-([A-Z]+) (.*)$")
# 表に出すサーバ側のカウンタ（増分が 0 の窓では空欄）
SERVER_COLS = ("ListenOverflows", "ListenDrops", "TCPReqQFullDrop", "TCPReqQFullDoCookies", "TCPTimeWaitOverflow", "TWRecycled",
               "PAWSEstab", "TCPAbortOnData", "TCPAbortOnClose", "OutRsts", "AttemptFails", "EstabResets")
CLIENT_COLS = ("TCPSynRetrans", "TCPTimeouts", "TCPTimeWaitOverflow", "TWRecycled", "PAWSActive", "AttemptFails", "OutRsts", "EstabResets")


def read_marked(path, kind):
    out = []
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = MARK.match(line.rstrip())
        if m and m.group(1) == kind:
            try:
                out.append(json.loads(m.group(2)))
            except ValueError:
                continue
    return out


def server_delta(nets, t0, t1):
    """窓 [t0, t1] を含む最小の NET 区間の差分と、その区間の TIME_WAIT 数（窓の終わり）。NET が足りなければ None。"""
    ts = [n["ts"] for n in nets]
    i = bisect.bisect_right(ts, t0) - 1
    j = bisect.bisect_left(ts, t1)
    if i < 0 or j >= len(nets):
        return None, None
    a, b = nets[i]["net"], nets[j]["net"]
    delta = {k: b[k] - a[k] for k in a if k in b}
    return delta, nets[j].get("sock", {})


def summarize(points, nets, impl=None, conns=None):
    rows = []
    for p in points:
        if (impl and p.get("impl") != impl) or (conns and p.get("conns") != conns):
            continue
        sd, sock = server_delta(nets, p["t0_ms"], p["t1_ms"])
        rows.append({
            "impl": p["impl"], "cell": "%s-%s" % (p["size"], p["life"]), "conns": p["conns"], "round": p.get("round"),
            "rps": p["rps"], "conn_errors": p["conn_errors"], "err_kinds": p.get("err_kinds", {}),
            "p999_ms": p["lat"]["p999_us"] / 1000.0, "max_ms": p["lat"]["max_us"] / 1000.0,
            "server": sd, "server_timewait": (sock or {}).get("tw"), "client": p.get("lg_net", {}),
        })
    return rows


def fmt_cols(d, cols):
    if d is None:
        return "NET 欠測"
    return " ".join("%s=%d" % (k, d[k]) for k in cols if d.get(k)) or "-"


def render(rows):
    lines = ["| 実装 | セル | c | 窓 | RPS | conn_errors | 種別 | p99.9 ms | max ms | サーバ増分 | 生成機増分 |", "|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        kinds = ", ".join("%s x%d" % (k, v) for k, v in r["err_kinds"].items()) or "-"
        lines.append("| %s | %s | %d | %s | %.0f | %d | %s | %.1f | %.0f | %s | %s |" % (
            r["impl"], r["cell"], r["conns"], r["round"], r["rps"], r["conn_errors"], kinds, r["p999_ms"], r["max_ms"],
            fmt_cols(r["server"], SERVER_COLS), fmt_cols(r["client"], CLIENT_COLS)))
    return "\n".join(lines)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--client", required=True)
    ap.add_argument("--server", required=True)
    ap.add_argument("--impl")
    ap.add_argument("--conns", type=int)
    ap.add_argument("--json")
    a = ap.parse_args(argv)
    rows = summarize(read_marked(a.client, "POINT"), read_marked(a.server, "NET"), a.impl, a.conns)
    if not rows:
        print("対象の窓が無い", file=sys.stderr)
        return 1
    print(render(rows))
    if a.json:
        Path(a.json).write_text(json.dumps(rows, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())

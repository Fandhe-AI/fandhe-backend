#!/usr/bin/env python3
"""M4 敵対的負荷の攻撃クライアントと結果 JSON の組み立て（イシュー #1085）。

標準ライブラリだけで動く。接続先は loopback のリテラル IP に限り、名前解決はしない。
サブコマンド:
  attack    4 パターンのいずれかを実行し、接続ごとの終了時刻を raw JSON に書く
  assemble  raw と meta.json から結果 JSON スキーマ v1 の result.json を作る
"""
import argparse
import asyncio
import hashlib
import ipaddress
import json
import os
import socket
import statistics
import sys
import time

PATTERNS = ("slowloris", "unread_pipelining", "huge_headers", "connection_hold")
EXIT_GUARD = 2
ALIVE_GAP_TOL_S = 0.5  # 接続張り直しの空きがこの秒数以下なら同一の保持区間として連結する


def assert_loopback(host):
    """loopback のリテラル IP 以外を拒否する（名前解決しない）。違反は exit 2。"""
    try:
        ip = ipaddress.ip_address(host)
        ok = getattr(ip, "ipv4_mapped", None) is None and ip.is_loopback
    except ValueError:
        ok = False
    if not ok:
        print(f"エラー: {host!r} は loopback のリテラル IP ではありません", file=sys.stderr)
        sys.exit(EXIT_GUARD)


def _peer_is_loopback(sock):
    peer = sock.getpeername()[0]
    ip = ipaddress.ip_address(peer.split("%")[0])
    return getattr(ip, "ipv4_mapped", None) is None and ip.is_loopback


async def _connect(loop, host, port, rcvbuf=None):
    family = socket.AF_INET6 if ":" in host else socket.AF_INET
    sock = socket.socket(family, socket.SOCK_STREAM)
    sock.setblocking(False)
    if rcvbuf:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, rcvbuf)
    try:
        await loop.sock_connect(sock, (host, port))
        if not _peer_is_loopback(sock):
            raise RuntimeError("接続先が loopback ではありません。中断します")
    except BaseException:
        sock.close()
        raise
    return sock


class Stats:
    def __init__(self):
        self.close_ms = []
        self.not_closed = 0
        self.connect_errors = 0
        self.established = 0
        self.first_status = {}
        self.total = 0
        self.aborted = False
        self.ready_epoch = None
        self.finished_epoch = None
        self.alive = 0  # 現在開いている攻撃接続の数
        self.alive_intervals = []  # 接続が 1 本以上開いていた区間 [開始, 終了]（epoch 秒）
        self.settled = 0
        self.all_settled = asyncio.Event()

    def settle(self, ok):
        """各タスクの最初の接続試行の成否を 1 回だけ記録する。全タスク確定で Event を立てる。"""
        self.settled += 1
        if ok:
            self.established += 1
        if self.settled >= self.total:
            self.all_settled.set()

    def conn_open(self):
        """攻撃接続の確立。0 -> 1 で区間を開始する（短い空きは同一区間として連結する）。"""
        now = time.time()
        if self.alive == 0:
            iv = self.alive_intervals
            if iv and now - iv[-1][1] <= ALIVE_GAP_TOL_S:
                iv[-1][1] = None  # 直前区間を再開
            else:
                iv.append([now, None])
        self.alive += 1

    def conn_close(self):
        """攻撃接続の切断（close・EOF/RST 検出後）。1 -> 0 で区間の終端時刻を記録する。"""
        self.alive = max(0, self.alive - 1)
        if self.alive == 0 and self.alive_intervals and self.alive_intervals[-1][1] is None:
            self.alive_intervals[-1][1] = time.time()

    def last_alive_epoch(self):
        iv = self.alive_intervals
        if not iv:
            return None
        return iv[-1][1] if iv[-1][1] is not None else time.time()

    def note_status(self, data):
        # 先頭の応答行だけを数える（ステータスコードのみ保存）
        parts = data[:32].split(b" ", 2)
        key = parts[1].decode("ascii", "replace") if len(parts) > 1 else "other"
        self.first_status[key] = self.first_status.get(key, 0) + 1


async def _wait_close(loop, sock, t0, deadline, stats, on_idle=None, idle=None):
    """EOF・RST を観測するまで読み続ける。deadline 超過は not_closed に数える。"""
    first = True
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            stats.not_closed += 1
            return
        timeout = remaining if idle is None else min(idle, remaining)
        try:
            data = await asyncio.wait_for(loop.sock_recv(sock, 4096), timeout)
        except asyncio.TimeoutError:
            if on_idle is not None and time.monotonic() < deadline:
                try:
                    await on_idle()
                except asyncio.TimeoutError:
                    # 送信が詰まっただけで EOF・RST は観測していない
                    stats.not_closed += 1
                    return
                except OSError:
                    stats.close_ms.append((time.monotonic() - t0) * 1000)
                    return
            continue
        except OSError:
            stats.close_ms.append((time.monotonic() - t0) * 1000)
            return
        if not data:
            stats.close_ms.append((time.monotonic() - t0) * 1000)
            return
        if first:
            stats.note_status(data)
            first = False


async def _slowloris(loop, args, stats):
    try:
        sock = await _connect(loop, args.host, args.port)
    except OSError:
        stats.connect_errors += 1
        stats.settle(False)
        return
    stats.settle(True)
    stats.conn_open()
    t0 = time.monotonic()
    deadline = t0 + args.close_wait_max  # 接続ごとの観測期限（確立遅延の影響を受けない）
    try:
        await loop.sock_sendall(sock, b"GET /health HTTP/1.1\r\nHost: x\r\nX-Slow: a")

        async def drip():
            await asyncio.wait_for(loop.sock_sendall(sock, b"a"), 5)

        await _wait_close(loop, sock, t0, deadline, stats, drip, args.slow_interval)
    except OSError:
        stats.close_ms.append((time.monotonic() - t0) * 1000)
    finally:
        stats.conn_close()
        sock.close()


async def _hold(loop, args, stats):
    try:
        sock = await _connect(loop, args.host, args.port)
    except OSError:
        stats.connect_errors += 1
        stats.settle(False)
        return
    stats.settle(True)
    stats.conn_open()
    t0 = time.monotonic()
    deadline = t0 + args.close_wait_max
    try:
        await _wait_close(loop, sock, t0, deadline, stats)
    finally:
        stats.conn_close()
        sock.close()


async def _huge(loop, args, stats, attack_end):
    req = (b"GET /health HTTP/1.1\r\nHost: x\r\nX-Big: " + b"a" * args.huge_header_bytes
           + b"\r\n\r\n")
    first = True
    while first or time.monotonic() < attack_end:
        try:
            sock = await _connect(loop, args.host, args.port)
        except OSError:
            stats.connect_errors += 1
            if first:
                stats.settle(False)
                first = False
            await asyncio.sleep(0.05)
            continue
        if first:
            stats.settle(True)
            first = False
        stats.conn_open()
        t0 = time.monotonic()
        # 張り直した接続ごとに観測期限を持つ（攻撃全体の期限は使わない）
        conn_deadline = t0 + args.close_wait_max
        try:
            await asyncio.wait_for(loop.sock_sendall(sock, req), args.close_wait_max)
            await _wait_close(loop, sock, t0, conn_deadline, stats)
        except asyncio.TimeoutError:
            # 送信が詰まっただけで EOF・RST は観測していない
            stats.not_closed += 1
        except OSError:
            stats.close_ms.append((time.monotonic() - t0) * 1000)
        finally:
            stats.conn_close()
            sock.close()


async def _unread(loop, args, stats):
    try:
        sock = await _connect(loop, args.host, args.port, rcvbuf=4096)
    except OSError:
        stats.connect_errors += 1
        stats.settle(False)
        return
    stats.settle(True)
    stats.conn_open()
    t0 = time.monotonic()
    deadline = t0 + args.close_wait_max
    batch = b"GET /hello/x HTTP/1.1\r\nHost: x\r\n\r\n" * args.pipeline_batch
    try:
        # 応答は読まない。書き込みが詰まったら待ち、サーバが閉じて RST になれば検知する
        # 送信を取り消さず完了まで待つ（部分送信後の再送でリクエストが壊れるのを防ぐ）
        while time.monotonic() < deadline:
            send = asyncio.ensure_future(loop.sock_sendall(sock, batch))
            while not send.done():
                if time.monotonic() >= deadline:
                    send.cancel()
                    break
                await asyncio.wait({send}, timeout=1.0)
            if not send.done() or send.cancelled():
                break
            send.result()
            await asyncio.sleep(0.001)
        stats.not_closed += 1
    except OSError:
        stats.close_ms.append((time.monotonic() - t0) * 1000)
    finally:
        stats.conn_close()
        sock.close()


async def _run_attack(args):
    loop = asyncio.get_running_loop()
    stats = Stats()
    start = time.monotonic()
    attack_end = start + args.attack_duration

    stats.total = args.connections
    if stats.total <= 0:
        stats.all_settled.set()
    tasks = []
    for _ in range(args.connections):
        if args.pattern == "slowloris":
            coro = _slowloris(loop, args, stats)
        elif args.pattern == "connection_hold":
            coro = _hold(loop, args, stats)
        elif args.pattern == "huge_headers":
            coro = _huge(loop, args, stats, attack_end)
        else:
            coro = _unread(loop, args, stats)
        tasks.append(asyncio.ensure_future(coro))
    # 接続の確立を待ってから READY を出す（被害者負荷の開始合図）
    try:
        await asyncio.wait_for(stats.all_settled.wait(), 30)
    except asyncio.TimeoutError:
        pass
    if stats.established < stats.total:
        # 攻撃接続が揃わないまま被害者負荷を測らない。READY を出さず中止する
        stats.aborted = True
        for t in tasks:
            t.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        return stats, time.monotonic() - start
    stats.ready_epoch = time.time()
    if args.ready_file:
        with open(args.ready_file, "w", encoding="utf-8") as f:
            f.write("READY\n")
    await asyncio.gather(*tasks, return_exceptions=False)
    stats.finished_epoch = time.time()
    return stats, time.monotonic() - start


def cmd_attack(args):
    assert_loopback(args.host)
    if args.connections < 1:
        print("エラー: --connections は 1 以上", file=sys.stderr)
        sys.exit(EXIT_GUARD)
    stats, elapsed = asyncio.run(_run_attack(args))
    closed = len(stats.close_ms)
    out = {
        "pattern": args.pattern,
        "connections": args.connections,
        "pipeline_depth": args.pipeline_batch if args.pattern == "unread_pipelining" else 1,
        "closed": closed,
        "not_closed": stats.not_closed,
        "connect_errors": stats.connect_errors,
        "established": stats.established,
        "aborted": stats.aborted,
        "ready_epoch": stats.ready_epoch,
        "finished_epoch": stats.finished_epoch,
        # 攻撃接続が 1 本以上開いていた区間（finished_epoch は全タスク完了時刻で保持を保証しない）
        "last_alive_epoch": stats.last_alive_epoch(),
        "alive_intervals": [[round(a, 3), round(b, 3)] for a, b in stats.alive_intervals],
        "close_wait_max_s": args.close_wait_max,
        "elapsed_s": round(elapsed, 3),
        "close_ms_max": round(max(stats.close_ms), 3) if stats.close_ms else None,
        "close_ms_p50": round(statistics.median(stats.close_ms), 3) if stats.close_ms else None,
        "first_response_status": stats.first_status,
    }
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
        f.write("\n")
    print(f"{args.pattern}: closed={closed} not_closed={stats.not_closed} "
          f"connect_errors={stats.connect_errors} max_close_ms={out['close_ms_max']}")


# ---- assemble ----------------------------------------------------------------

def _unav(reason):
    return {"unavailable": {"reason": reason}}


def _load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def _file_ref(run_dir, rel):
    with open(os.path.join(run_dir, rel), "rb") as f:
        data = f.read()
    return {"path": rel, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}


def _trial_ttc(a):
    if a.get("aborted"):
        return None, (f"攻撃接続の確立が揃わず中止（{a['established']}/{a['connections']} 本確立）")
    if a["not_closed"] > 0 or a["close_ms_max"] is None:
        n = a["closed"] + a["not_closed"]
        return None, (f"CLOSE_WAIT_MAX_S={a['close_wait_max_s']} 秒以内に閉じられなかった"
                      f"接続 {a['not_closed']}/{n} 本")
    return a["close_ms_max"], None


def _victim(v):
    p = v.get("latencyPercentiles") or {}
    dist = v.get("statusCodeDistribution") or {}
    ok = sum(c for code, c in dist.items() if str(code).startswith("2"))
    if "error" in v or p.get("p99") is None or ok == 0:
        return None
    s = v.get("summary") or {}
    return {
        "p50_us": p["p50"] * 1e6, "p90_us": p["p90"] * 1e6, "p99_us": p["p99"] * 1e6,
        "p999_us": (p.get("p99.9") or p["p99"]) * 1e6, "p999_fallback": not p.get("p99.9"),
        "max_us": (s.get("slowest") or p["p99"]) * 1e6, "count": sum(dist.values()),
    }


def _window_covered(attack, window_path):
    """被害者計測の全窓が攻撃接続の保持区間 1 つに収まるときだけ True。値の欠落・不正は False。"""
    try:
        w = _load(window_path)
        start, end = float(w["start_epoch"]), float(w["end_epoch"])
        last = attack["last_alive_epoch"]
        ivs = attack["alive_intervals"]
        if isinstance(last, bool) or not isinstance(last, (int, float)) or not isinstance(ivs, list):
            return False
        for iv in ivs:
            if (not isinstance(iv, list) or len(iv) != 2
                    or any(isinstance(x, bool) or not isinstance(x, (int, float)) for x in iv)):
                return False
        return any(a <= start and end <= b for a, b in ivs)
    except (OSError, ValueError, KeyError, TypeError):
        return False


def assemble_case(run_dir, meta, pattern, trials):
    cid = f"m4-{meta['target_name']}-{pattern.replace('_', '-')}"
    rdir = f"raw/{cid}"
    attacks = [_load(os.path.join(run_dir, rdir, f"attack-{n}.json")) for n in trials]
    rss = [_load(os.path.join(run_dir, rdir, f"rss-{n}.json")) for n in trials]
    victims = []
    for n in trials:
        p = os.path.join(run_dir, rdir, f"victim-{n}.json")
        victims.append(_victim(_load(p)) if os.path.exists(p) else None)

    # 被害者計測の全期間で攻撃接続が残っていた試行だけ採用する（established は過去の成功数にすぎない）
    overlap_bad = 0
    for i, n in enumerate(trials):
        w = os.path.join(run_dir, rdir, f"victim-{n}.window.json")
        if victims[i] is None:
            continue
        if not _window_covered(attacks[i], w):
            overlap_bad += 1
            victims[i] = None
    ttcs = [_trial_ttc(a) for a in attacks]
    if any(a.get("aborted") for a in attacks):
        for i, n in enumerate(trials):  # 中止試行の被害者負荷は攻撃下の値ではないため採用しない
            if attacks[i].get("aborted"):
                victims[i] = None
    bad = [r for v, r in ttcs if v is None]
    ttc = _unav("; ".join(sorted(set(bad)))) if bad else statistics.median(v for v, _ in ttcs)

    good = [v for v in victims if v]
    if len(good) != len(victims):
        victim_p99 = _unav(f"被害者負荷の成功応答が取れない、または攻撃接続が被害者計測の終了前に尽きた試行あり"
                           f"（{len(victims) - len(good)}/{len(victims)}、うち攻撃と重ならない {overlap_bad}）")
    else:
        victim_p99 = statistics.median(v["p99_us"] for v in good)
    latency = _unav("被害者負荷が攻撃下の有効な計測として揃わない")
    if len(good) == len(victims) and good:
        med = lambda k: statistics.median(v[k] for v in good)  # noqa: E731
        latency = {
            "summary": {"p50_us": med("p50_us"), "p90_us": med("p90_us"), "p99_us": med("p99_us"),
                        "p999_us": med("p999_us"), "max_us": med("max_us"),
                        "count": int(med("count"))},
            "corrected_for_coordinated_omission": False,
            "hdr": _unav("oha の要約のみ保存" + ("; p999 は欠損のため p99 で代替した試行あり"
                                              if any(v["p999_fallback"] for v in good) else "")),
        }

    worst = meta.get("documented_worst_case", {}).get(pattern)
    if worst is None:
        worst = _unav("最悪総量の doc 記載なし（L2・AC10 は保留、決定 1）")

    raw = []
    for name in sorted(os.listdir(os.path.join(run_dir, rdir))):
        if name.endswith(".json") or name.endswith(".log") or name.endswith(".tsv"):
            raw.append(_file_ref(run_dir, f"{rdir}/{name}"))

    if any(r.get("max_kib") is None for r in rss):
        dead = sum(1 for r in rss if r.get("server_alive") is False)
        rss_max = _unav(f"RSS を取得できない試行あり（サーバ終了 {dead}/{len(rss)}）")
    else:
        rss_max = statistics.median(r["max_kib"] for r in rss)

    a0 = attacks[0]
    cond = lambda op, th, **kw: {"value": None, "threshold": th, "op": op, "met": False,  # noqa: E731
                                 "unavailable_reason": "M4 は飽和を判定しない", **kw}
    return {
        "id": cid, "target": meta["target_name"], "metric": "M4",
        "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
        "load": {"model": "closed", "connections": max(1, a0["connections"]),
                 "pipeline_depth": a0["pipeline_depth"], "duration_s": meta["victim_duration_s"],
                 "warmup_s": 0, "runs": len(trials)},
        "saturation": {"status": "not_applicable", "conditions": {
            "server_cpu": cond("ge", 85), "rps_growth": cond("lt", 5, compared_with_connections=2),
            "loadgen_cpu": cond("lt", 80), "errors": cond("eq", 0, non_2xx=0, conn_errors=0)}},
        "sweep": [], "latency": latency, "perf_stat": _unav("M4 は perf stat を取らない"),
        "result": {"pattern": pattern, "rss_max_kib": rss_max,
                   "time_to_close_ms": ttc, "victim_p99_us": victim_p99,
                   "documented_worst_case_bytes": worst},
        "raw": raw,
    }


def cmd_assemble(args):
    run_dir = args.run_dir
    meta = _load(os.path.join(run_dir, "meta.json"))
    cases = [assemble_case(run_dir, meta, p["pattern"], p["trials"]) for p in meta["patterns"]]
    doc = {k: meta[k] for k in ("schema", "schema_version", "run", "harness", "environment", "targets")}
    doc["cases"] = cases
    with open(os.path.join(run_dir, "result.json"), "w", encoding="utf-8") as f:
        json.dump(doc, f, indent=2, ensure_ascii=False)
        f.write("\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("attack")
    a.add_argument("--pattern", required=True, choices=PATTERNS)
    a.add_argument("--host", required=True)
    a.add_argument("--port", required=True, type=int)
    a.add_argument("--connections", required=True, type=int)
    a.add_argument("--close-wait-max", type=float, default=360.0)
    a.add_argument("--attack-duration", type=float, default=20.0)
    a.add_argument("--slow-interval", type=float, default=10.0)
    a.add_argument("--huge-header-bytes", type=int, default=65536)
    a.add_argument("--pipeline-batch", type=int, default=16)
    a.add_argument("--ready-file")
    a.add_argument("--out", required=True)
    a.set_defaults(fn=cmd_attack)
    s = sub.add_parser("assemble")
    s.add_argument("--run-dir", required=True)
    s.set_defaults(fn=cmd_assemble)
    args = ap.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()

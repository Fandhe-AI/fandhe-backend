#!/usr/bin/env python3
"""2 台構成のベースライン計測（イシュー #1091）。入口は benches/baseline-2host.sh。

- serve:    サーバ VM。比較実装を CPU 固定で同時に起動し、`BL-CPU`（/proc/stat）・`BL-PROC`（pid の CPU）を 1 秒間隔で出す。
            制御ポートで perf（cpu-clock サンプリング）の採取を受ける
- drive:    負荷生成 VM。実装 x 軸ごとに接続数掃引（M1）と開ループ（M1'）を oha で実行し、`BL-POINT` を出す
- assemble: 手元で run ディレクトリから結果 JSON（スキーマ v1）を作る
- render:   結果 JSON から Markdown を stdout へ出す（数値は JSON から生成し手で写さない）
- 標準ライブラリのみ。bind・接続先はプライベート IPv4（試験用に 127.0.0.1）に限る。IP は出力に残さない
- 終了コード: 0 成功 / 1 失敗（不整合・実行失敗） / 2 使い方・前提の誤り
"""

import argparse
import base64
import hashlib
import ipaddress
import json
import os
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import loadgen_ceiling as lgc  # noqa: E402
import session_profile as sp  # noqa: E402

Fail = lgc.Fail
MARK = re.compile(r"^BL-([A-Z]+) (.*)$")
# tokio / arm-a / arm-b は S1（イシュー #1100）の `benches/spikes/per-core`（--arm baseline / a / b）。
IMPLS = ("fandhe", "axum", "hyper", "actix", "tokio", "arm-a", "arm-b")
# イシュー #1139: fandhe のビルド変種（A/A 用の同一バイナリ・PGO・BOLT・PGO+BOLT）。末尾に足すだけで既存のポート割り当ては変えない。
VARIANTS = ("fandhe-aa", "fandhe-pgo", "fandhe-bolt", "fandhe-pgobolt")
IMPLS = IMPLS + VARIANTS
# 環境変数 BL_IMPLS（カンマ区切り）で腕の名前を丸ごと差し替えられる（アロケータ比較 #1140 用。ポートは並び順で割り当てる）。
if os.environ.get("BL_IMPLS"):
    IMPLS = tuple(os.environ["BL_IMPLS"].split(","))
    if not all(re.fullmatch(r"[a-z][a-z0-9-]{2,13}", n) for n in IMPLS) or len(set(IMPLS)) != len(IMPLS):
        raise SystemExit("BL_IMPLS の名前は [a-z][a-z0-9-]{2,13} で重複なし")
S1_IMPLS = ("tokio", "arm-a", "arm-b")
SIZES = {"small": ("plaintext_small", "/health"), "large": ("json_headers_kb", "/bench/large"),
         # AC13 用（S1 のスパイクの --ac13 だけが持つ）: 25 ms の非同期待ち、128 KiB を gzip（spawn_blocking 圧縮）
         "slow": ("slow_async_25ms", "/slow"), "compress": ("gzip_128k_spawn_blocking", "/compress"),
         # ハンドラ内の tokio::spawn（イシュー #1238、`--ac13` のスパイクだけが持つ）: 1 本を await / 4 本を join
         "spawn": ("handler_spawn_1", "/spawn"), "spawn4": ("handler_spawn_4", "/spawn4")}
# スキーマ v1 の response_size は 2 値の列挙のため、AC13 用のセルは近い区分に寄せる（実際の負荷はケース id の size で区別する）。
# slow: 本文 2 バイト（plaintext_small）、compress: 本文 128 KiB（json_headers_kb の側）。
SCHEMA_SIZE = {"slow": "plaintext_small", "compress": "json_headers_kb", "spawn": "plaintext_small", "spawn4": "plaintext_small"}
LIFES = {"ka": "keep_alive", "rc": "reconnect_each"}
THR = {"server_cpu": 95.0, "rps_growth": 3.0, "loadgen_cpu": 70.0}
FRACTIONS = (0.5, 0.7, 0.9)
# drive の META args に既定以外のときだけ載る、診断用の計測の印（assemble と adr1_judge が判定に使わない）
DIAG_ARGS = ("restart", "profile")
CLK = os.sysconf("SC_CLK_TCK") if hasattr(os, "sysconf") and "SC_CLK_TCK" in os.sysconf_names else 100
PROC = os.environ.get("FANDHE_BACKEND_BL_PROC_ROOT", "/proc")
LEAK = lgc.LEAK
DEADLINE_ERR = "aborted due to deadline"
NET_OK = tuple(ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))


def allowed_ip(s):
    try:
        ip = ipaddress.ip_address(s)
    except ValueError:
        return False
    return str(ip) == "127.0.0.1" or any(ip in n for n in NET_OK)


def uints(s, lo, hi, what):
    out = []
    for v in str(s).split():
        if not re.fullmatch(r"[0-9]{1,9}", v) or not lo <= int(v) <= hi:
            raise Fail("%s の値は %d..%d の整数: %r" % (what, lo, hi, v))
        out.append(int(v))
    if not out:
        raise Fail("%s が空" % what)
    return out


def parse_cpus(s):
    if not re.fullmatch(r"[0-9]+([-,][0-9]+)*", s or ""):
        raise Fail("CPU リストの形式が不正: %r" % s)
    out = []
    for part in s.split(","):
        if "-" in part:
            a, b = part.split("-")
            if int(a) > int(b):
                raise Fail("CPU リストが逆順: %r" % s)
            out += list(range(int(a), int(b) + 1))
        else:
            out.append(int(part))
    return sorted(set(out))


def now_ms():
    return int(time.time() * 1000)


def now_utc():
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def emit(kind, obj):
    print("BL-%s %s" % (kind, obj if isinstance(obj, str) else json.dumps(obj, separators=(",", ":"), ensure_ascii=False)), flush=True)


def machine_type():
    try:
        import urllib.request
        req = urllib.request.Request("http://metadata.google.internal/computeMetadata/v1/instance/machine-type",
                                     headers={"Metadata-Flavor": "Google"})
        t = urllib.request.urlopen(req, timeout=2).read().decode().rsplit("/", 1)[-1]
        return t if re.fullmatch(r"[a-z0-9-]{1,40}", t) else None
    except Exception:
        return None


def vm_identity():
    """GCE の instance id の sha256 先頭 16 桁。VM を作り直したかの照合に使う（生の ID はログに残さない）。取得できなければ None。"""
    try:
        import hashlib
        import urllib.request
        req = urllib.request.Request("http://metadata.google.internal/computeMetadata/v1/instance/id", headers={"Metadata-Flavor": "Google"})
        t = urllib.request.urlopen(req, timeout=2).read().decode().strip()
        return hashlib.sha256(t.encode()).hexdigest()[:16] if re.fullmatch(r"[0-9]{1,30}", t) else None
    except Exception:
        return None


def clock_offset():
    if not shutil.which("chronyc"):
        return None
    try:
        out = subprocess.run(["chronyc", "tracking"], capture_output=True, text=True, timeout=5).stdout
    except Exception:
        return None
    m = re.search(r"^System time\s*:\s*([0-9.]+) seconds (fast|slow)", out, re.M)
    if not m:
        return None
    v = float(m.group(1))
    return -v if m.group(2) == "slow" else v


def read_stat():
    """{'cpu': (8 値), 'cpu3': (8 値), ...}（user nice system idle iowait irq softirq steal）。"""
    out = {}
    with open(os.path.join(PROC, "stat")) as f:
        for line in f:
            if line.startswith("cpu"):
                p = line.split()
                out[p[0]] = tuple(int(x) for x in p[1:9])
    return out


# イシュー #1260: 接続エラーの切り分け用に、窓の前後・1 秒ごとに採る kernel のカウンタ。累積値で、差分は読み手が取る。
# TcpExt 側（/proc/net/netstat）と Tcp 側（/proc/net/snmp）。無いカウンタは欠測として黙って省く（kernel 差）。
NET_TCPEXT = ("ListenOverflows", "ListenDrops", "TCPReqQFullDrop", "TCPReqQFullDoCookies", "TCPSynRetrans", "TCPTimeouts",
              "TW", "TWKilled", "TWRecycled", "TCPTimeWaitOverflow", "PAWSActive", "PAWSEstab", "TCPAbortOnData", "TCPAbortOnClose",
              "TCPBacklogDrop", "TCPMinTTLDrop", "TCPOFODrop", "TCPRcvQDrop")
NET_TCP = ("ActiveOpens", "PassiveOpens", "AttemptFails", "EstabResets", "CurrEstab", "RetransSegs", "OutRsts", "InErrs")


def _net_table(path, wanted):
    """/proc/net/netstat・snmp は「名前行 + 値行」の組。`wanted` の列だけを {名前: 整数} で返す。"""
    out = {}
    try:
        with open(path) as f:
            lines = f.read().splitlines()
    except OSError:
        return out
    for head, vals in zip(lines[0::2], lines[1::2]):
        names, nums = head.split()[1:], vals.split()[1:]
        for k, v in zip(names, nums):
            if k in wanted:
                try:
                    out[k] = int(v)
                except ValueError:
                    pass
    return out


def read_net():
    """kernel の TCP カウンタ {名前: 累積値}（上の NET_TCPEXT・NET_TCP）。読めなければ空。"""
    out = _net_table(os.path.join(PROC, "net", "netstat"), NET_TCPEXT)
    out.update(_net_table(os.path.join(PROC, "net", "snmp"), NET_TCP))
    return out


def read_sockstat():
    """/proc/net/sockstat の TCP 行（inuse・orphan・tw・alloc）と、nf_conntrack の件数（無ければ省く）。"""
    out = {}
    try:
        with open(os.path.join(PROC, "net", "sockstat")) as f:
            for line in f:
                if line.startswith("TCP:"):
                    p = line.split()[1:]
                    out.update({p[i]: int(p[i + 1]) for i in range(0, len(p) - 1, 2)})
    except (OSError, ValueError):
        pass
    try:
        with open(os.path.join(PROC, "sys", "net", "netfilter", "nf_conntrack_count")) as f:
            out["conntrack"] = int(f.read().strip())
    except (OSError, ValueError):
        pass
    return out


def parse_listen_queues(ss_text):
    """`ss -ltnH` の出力から {ポート: Send-Q}（LISTEN ソケットの実効 backlog）を返す。アドレスは残さない。"""
    out = {}
    for line in ss_text.splitlines():
        p = line.split()
        # 列: State Recv-Q Send-Q Local:Port Peer:Port
        if len(p) >= 5 and p[0] == "LISTEN" and p[2].isdigit():
            port = p[3].rsplit(":", 1)[-1]
            if port.isdigit():
                out[int(port)] = int(p[2])
    return out


def listen_queues():
    """サーバの LISTEN ソケットの実効 backlog（`ss` が無ければ None）。backlog が net.core.somaxconn で頭打ちになった結果が見える。"""
    try:
        r = subprocess.run(["ss", "-ltnH"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return parse_listen_queues(r.stdout) if r.returncode == 0 else None


def net_delta(n0, n1):
    """read_net の 2 点の差分（両方にあるカウンタだけ）。0 の項目は省く。"""
    return {k: n1[k] - n0[k] for k in n0 if k in n1 and n1[k] != n0[k]}


def proc_cpu(pid):
    try:
        with open(os.path.join(PROC, str(pid), "stat")) as f:
            s = f.read()
        p = s[s.rindex(")") + 2:].split()
        ut, st = int(p[11]), int(p[12])
        rss = 0
        with open(os.path.join(PROC, str(pid), "status")) as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    rss = int(line.split()[1])
        return ut, st, rss
    except (OSError, ValueError, IndexError):
        return None


# --- serve ----------------------------------------------------------------------------------


def http_probe(ip, port, raw, timeout=3):
    """生のリクエストを送って応答を返す（status, ヘッダ辞書(小文字), 本文）。"""
    s = socket.create_connection((ip, port), timeout=timeout)
    try:
        s.sendall(raw)
        buf = b""
        while True:
            try:
                d = s.recv(65536)
            except socket.timeout:
                break
            if not d:
                break
            buf += d
    finally:
        s.close()
    head, _, body = buf.partition(b"\r\n\r\n")
    lines = head.decode("latin-1").split("\r\n")
    m = re.match(r"HTTP/1\.[01] (\d{3})", lines[0]) if lines and lines[0] else None
    if not m:
        return None
    hdr = {}
    for ln in lines[1:]:
        if ":" in ln:
            k, v = ln.split(":", 1)
            hdr.setdefault(k.strip().lower(), v.strip())
    return int(m.group(1)), hdr, body


def probe_impl(ip, port):
    def get(path):
        r = http_probe(ip, port, ("GET %s HTTP/1.1\r\nHost: bench\r\nConnection: close\r\n\r\n" % path).encode())
        if r is None:
            return None
        st, h, b = r
        return {"status": st, "headers": sorted(k for k in h if k != "date"), "header_values": {k: h[k] for k in sorted(h) if k != "date"},
                "has_date": "date" in h,
                "content_type": h.get("content-type", "(none)"), "content_length": h.get("content-length"),
                "body_sha256": hashlib.sha256(b).hexdigest(), "body_bytes": len(b)}
    bad = http_probe(ip, port, b"GET /health HTTP/1.1\r\nHost: bench\r\nNoColonHeader\r\nConnection: close\r\n\r\n")
    nf = http_probe(ip, port, b"GET /not-found HTTP/1.1\r\nHost: bench\r\nConnection: close\r\n\r\n")
    return {"small": get("/health"), "large": get("/bench/large"),
            "not_found_status": nf[0] if nf else None, "malformed_status": bad[0] if bad else None}


def check_parity(parity):
    """実装間の応答の同等性を検査し、不一致なら Fail（先頭の実装を基準にする）。

    - `/bench/large`: status・Content-Type・Content-Length・本文（sha256・バイト数）・追加ヘッダの名前と値（記録があるとき）の全てが一致すること
    - `/health`: status・Content-Length・本文のみ。Content-Type とヘッダ集合は #1080 の比較条件で各実装の既定のままなので比べない
    - 404・不正リクエストのステータスも一致すること
    """
    if not parity:
        raise Fail("応答の同等性を検査する実装が無い")
    for n, p in parity.items():
        if not p or not p.get("small") or not p.get("large"):
            raise Fail("%s の応答を取得できない（/health・/bench/large）" % n)
        lg = p["large"]
        if lg.get("content_length") != str(lg.get("body_bytes")):
            raise Fail("%s の /bench/large の Content-Length（%s）が本文のバイト数（%s）と違う" % (n, lg.get("content_length"), lg.get("body_bytes")))
    names = list(parity)
    ref_n = names[0]
    ref = parity[ref_n]
    checks = (("small", ("status", "content_length", "body_sha256", "body_bytes")),
              ("large", ("status", "content_type", "content_length", "body_sha256", "body_bytes", "headers", "header_values")))
    for n in names[1:]:
        cur = parity[n]
        diffs = []
        for size, keys in checks:
            for k in keys:
                if ref[size].get(k) != cur[size].get(k):
                    diffs.append("%s.%s" % (size, k))
        for k in ("not_found_status", "malformed_status"):
            if ref.get(k) != cur.get(k):
                diffs.append(k)
        if diffs:
            raise Fail("%s の応答が %s と一致しない: %s" % (n, ref_n, ", ".join(diffs)))


def stale_serve_pid(text, proc_root=None):
    """pidfile の内容から、前回の serve を止めてよい PID を返す。安全に特定できなければ None。

    1 以下（0 は自分のプロセスグループ、負数は別のグループ）・自分自身・cmdline が serve でないものは対象にしない。
    """
    root = PROC if proc_root is None else proc_root
    if not re.fullmatch(r"[0-9]{1,9}", text.strip()):
        return None
    pid = int(text.strip())
    if pid <= 1 or pid == os.getpid():
        return None
    try:
        argv = Path(root, str(pid), "cmdline").read_bytes().split(b"\0")
    except OSError:
        return None
    if not any(a.endswith(b"baseline_2host.py") for a in argv) or b"serve" not in argv:
        return None
    return pid


is_kernel_dso = sp.is_kernel_dso
USER_BRACKETED = sp.USER_BRACKETED


def reclassify_perf(p):
    """dso の一覧から kernel / user の割合を、カーネルモジュールも kernel に含めて求め直す（記録済みのサンプルにも使う）。"""
    if not isinstance(p, dict) or not p.get("dso"):
        return p
    kern = sum(x["pct"] for x in p["dso"] if is_kernel_dso(x["dso"]))
    return dict(p, kernel_pct=round(kern, 2), user_pct=round(100.0 - kern, 2))


def lock_version(lock_path, name, via=None):
    """Cargo.lock から name の版を返す。複数版があるときは via（依存元パッケージ）の dependencies に書かれた版を使う。"""
    try:
        t = Path(lock_path).read_text(encoding="utf-8")
    except OSError:
        return None
    vers = re.findall(r'\[\[package\]\]\nname = "%s"\nversion = "([^"]+)"' % re.escape(name), t)
    if len(vers) <= 1 or not via:
        return vers[0] if vers else None
    m = re.search(r'\[\[package\]\]\nname = "%s"\n.*?\n\n' % re.escape(via), t, re.S)
    if m:
        d = re.search(r'^ "%s ([^"]+)",$' % re.escape(name), m.group(0), re.M)
        if d:
            return d.group(1)
    return None


def perf_run(pid, secs, tag):
    if not shutil.which("perf"):
        return {"tag": tag, "unavailable": "perf が無い"}
    d = tempfile.mkdtemp(prefix="bl-perf-")
    data = os.path.join(d, "perf.data")
    try:
        r = subprocess.run(["perf", "record", "-q", "-e", "cpu-clock", "-F", "999", "-p", str(pid), "-o", data, "--", "sleep", str(secs)],
                           capture_output=True, text=True, timeout=secs + 60)
        if r.returncode != 0 or not os.path.exists(data):
            return {"tag": tag, "unavailable": "perf record が失敗: " + (r.stderr.strip().splitlines() or ["不明"])[-1][:160]}

        def report(sort, extra):
            return subprocess.run(["perf", "report", "-i", data, "--stdio", "--no-children", "-n", "--sort", sort] + extra,
                                  capture_output=True, text=True, timeout=120).stdout
        dso, tot = [], 0
        for ln in report("dso", []).splitlines():
            m = re.match(r"^\s*([0-9.]+)%\s+(\d+)\s+(.+?)\s*$", ln)
            if m:
                dso.append({"dso": m.group(3), "pct": float(m.group(1)), "samples": int(m.group(2))})
                tot += int(m.group(2))
        top = []
        for ln in report("dso,sym", ["--percent-limit", "1.5"]).splitlines():
            m = re.match(r"^\s*([0-9.]+)%\s+(\d+)\s+(\S+)\s+\[[.kH]\]\s+(.+?)\s*$", ln)
            if m:
                top.append({"pct": float(m.group(1)), "dso": m.group(3), "sym": m.group(4)})
        kern = sum(x["pct"] for x in dso if is_kernel_dso(x["dso"]))
        return {"tag": tag, "samples": tot, "kernel_pct": round(kern, 2), "user_pct": round(100.0 - kern, 2) if dso else None,
                "dso": dso[:12], "top": top[:20]}
    except subprocess.TimeoutExpired:
        return {"tag": tag, "unavailable": "perf がタイムアウトした"}
    finally:
        shutil.rmtree(d, ignore_errors=True)


def child_env(bind_addr, environ):
    """サーバの子プロセスへ渡す環境。環境変数は限定して渡し、S1 の `S1_COUNT`（リクエスト計数の on/off）だけは検証して明示的に渡す。"""
    env = {"BIND_ADDR": bind_addr, "PATH": environ.get("PATH", "/usr/bin:/bin"), "HOME": environ.get("HOME", "/"), "RUST_BACKTRACE": "0"}
    count = environ.get("S1_COUNT")
    if count is not None:
        if count not in ("on", "off"):
            raise Fail("S1_COUNT は on か off: %r" % count)
        env["S1_COUNT"] = count
    # イシュー #1260: fandhe の listen backlog（core-bench の example が読む。既定 1024、128 でエラーを再現する）。
    backlog = environ.get("BENCH_LISTEN_BACKLOG")
    if backlog is not None:
        if not re.fullmatch(r"[0-9]{1,5}", backlog) or not 1 <= int(backlog) <= 65535:
            raise Fail("BENCH_LISTEN_BACKLOG は 1〜65535 の整数: %r" % backlog)
        env["BENCH_LISTEN_BACKLOG"] = backlog
    # イシュー #1320: glibc malloc のアリーナ数（遅い回のロック待ちの切り分け用。未設定なら渡さず glibc の既定のまま）。
    # 計測に要るのは 1・2。上限 64 は glibc 64bit の既定上限（8 x コア数）を計測サーバ c3-standard-8 に当てた値。
    # 先頭の 0 は拒む（glibc の tunables は先頭 0 を 8 進として読みうるため、検証した値と実効値の食い違いを避ける）。
    arenas = environ.get("MALLOC_ARENA_MAX")
    if arenas is not None:
        if not re.fullmatch(r"[1-9][0-9]?", arenas) or int(arenas) > 64:
            raise Fail("MALLOC_ARENA_MAX は 1〜64 の整数（先頭 0 なし）: %r" % arenas)
        env["MALLOC_ARENA_MAX"] = arenas
    return env


def serve_child_environ(environ, arena_arg):
    """serve が子（サーバ）へ渡す元の環境。`--malloc-arena-max` は子の環境にだけ足し、serve 自身と perf には効かせない。
    - 戻り値: (`child_env` へ渡す environ, 子へ実際に渡す MALLOC_ARENA_MAX か None)
    - エラー: 値が不正、または環境変数の MALLOC_ARENA_MAX と引数が食い違うと Fail"""
    if arena_arg is not None:
        if environ.get("MALLOC_ARENA_MAX") not in (None, arena_arg):
            raise Fail("--malloc-arena-max と環境変数 MALLOC_ARENA_MAX が食い違う")
        environ = dict(environ, MALLOC_ARENA_MAX=arena_arg)
    return environ, child_env("127.0.0.1:1", environ).get("MALLOC_ARENA_MAX")


def close_ctl_conn(f, c):
    """制御接続を閉じる。`makefile` のファイルオブジェクトがソケットを保持するため、両方を閉じないと対向に EOF が届かない。"""
    for o in (f, c):
        try:
            o.close()
        except OSError:
            pass


def cmd_serve(a):
    if not allowed_ip(a.bind):
        raise Fail("bind はプライベート IPv4（試験用に 127.0.0.1）のみ")
    if not os.path.isdir(PROC):
        raise Fail("serve は Linux（/proc）が必要")
    cpus = parse_cpus(a.cpus)
    nproc = os.cpu_count() or 1
    if max(cpus) >= nproc:
        raise Fail("--cpus が範囲外（nproc=%d）" % nproc)
    child_environ, arenas = serve_child_environ(os.environ, a.malloc_arena_max)
    bins = {}
    for kv in a.bins.split(","):
        k, _, v = kv.partition("=")
        if k not in IMPLS or not os.path.isabs(v) or ".." in v or not os.access(v, os.X_OK) or os.path.islink(v):
            raise Fail("--bins の指定が不正: %s" % k)
        bins[k] = v
    if not bins:
        raise Fail("--bins が空")
    pidfile = Path(a.pidfile)
    if pidfile.exists():
        try:
            old = stale_serve_pid(pidfile.read_text())
            # serve は setpgrp() で自分がグループの先頭になる。先頭でなければ別のグループなので送らない
            if old is not None and os.getpgid(old) == old:
                os.killpg(old, signal.SIGTERM)
                time.sleep(2)
        except (ValueError, ProcessLookupError, PermissionError, OSError):
            pass
    profiler = None
    if a.profile:
        try:
            pdir = sp.profile_dir_ok(a.profile_dir or os.environ.get("BENCH_PROFILE_DIR") or os.path.expanduser("~/bench-profile"))
            profiler = sp.SessionProfiler(pdir, time.strftime("%Y%m%dT%H%M%SZ", time.gmtime()), a.cpus, a.profile_freq, a.profile_callgraph,
                                          proc_root=PROC, clk=CLK, ncpu=nproc, emit=emit)
        except (sp.ProfileError, OSError) as e:
            raise Fail("プロファイルの設定が不正: %s" % sp.anon_text(e, 120))
    os.setpgrp()
    pidfile.write_text(str(os.getpid()))
    procs, ports = {}, {}
    stop = threading.Event()

    def cleanup(*_):
        stop.set()

    signal.signal(signal.SIGTERM, cleanup)
    signal.signal(signal.SIGINT, cleanup)
    names = [n for n in IMPLS if n in bins]
    # RESTART（イシュー #1237、毎回サーバを再起動する独立セッション）と監視ループの競合を避けるロック
    proc_lock = threading.Lock()

    def launch(n):
        env = child_env("%s:%d" % (a.bind, ports[n]), child_environ)
        return subprocess.Popen(["taskset", "-c", a.cpus, bins[n]], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def wait_ready(n):
        """ポートへ接続できるまで待つ。起動直後に終了したら Fail、待ち切れなければ False。"""
        for _ in range(300):
            if procs[n].poll() is not None:
                raise Fail("%s が起動直後に終了した" % n)
            try:
                socket.create_connection((a.bind, ports[n]), timeout=1).close()
                return True
            except OSError:
                time.sleep(0.1)
        return False

    def restart(n):
        """実装 n を止めて同じ CPU 固定で起こし直し、ポートへ接続できてから返す。"""
        with proc_lock:
            p = procs[n]
            p.terminate()
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
            procs[n] = launch(n)
            return wait_ready(n)

    try:
        for n in names:
            ports[n] = a.port_base + IMPLS.index(n)
            procs[n] = launch(n)
        for n in names:
            if not wait_ready(n):
                raise Fail("%s が起動しない" % n)
        parity = {n: probe_impl(a.bind, ports[n]) for n in names}
        check_parity(parity)
        meta = {"kind": "server", "nproc": nproc, "machine_type": machine_type(), "vm_id": vm_identity(), "cpus": a.cpus, "impls": names, "port_base": a.port_base,
                "parity": parity, "clock_offset_s": clock_offset(), "started_at": now_utc(),
                "lscpu_topology": a.topology or None,
                "listen_send_q": {n: (listen_queues() or {}).get(ports[n]) for n in names}}
        if profiler is not None:
            meta["profile"] = {"freq": a.profile_freq, "callgraph": a.profile_callgraph}
        if arenas is not None:
            meta["malloc_arena_max"] = arenas  # 診断用（#1320）。assemble・adr1_judge が判定に使わない印にもなる
        backlog = child_env("127.0.0.1:1", child_environ).get("BENCH_LISTEN_BACKLOG")
        if backlog is not None:
            meta["bench_listen_backlog"] = backlog  # assemble が golden と照合する（検証済みの値のみ）
        emit("META", meta)
        emit("READY", "1")
        pinned = ["cpu%d" % c for c in cpus]

        def sampler():
            while not stop.is_set():
                try:
                    st = read_stat()
                    ts = now_ms()
                    for k in ["cpu"] + pinned:
                        if k in st:
                            emit("CPU", "%d %s %s" % (ts, k, " ".join(str(x) for x in st[k])))
                    for n in names:
                        pc = proc_cpu(procs[n].pid)
                        if pc:
                            emit("PROC", "%d %s %d %d %d" % (ts, n, pc[0], pc[1], pc[2]))
                    # イシュー #1260: kernel の TCP カウンタ（累積）。窓ごとの差分は net_diag_summary.py が取る。
                    # parse_log は NET を読まない（既存の集計に影響しない）
                    emit("NET", {"ts": ts, "net": read_net(), "sock": read_sockstat()})
                except OSError:
                    pass
                stop.wait(1.0)

        threading.Thread(target=sampler, daemon=True).start()

        def pid_of(impl):
            with proc_lock:
                return procs[impl].pid if impl in procs else None

        def ctl():
            ls = socket.socket()
            ls.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            ls.bind((a.bind, a.ctl_port))
            ls.listen(2)
            ls.settimeout(1.0)
            while not stop.is_set():
                try:
                    c, peer = ls.accept()
                except socket.timeout:
                    continue
                if not allowed_ip(peer[0]):
                    c.close()
                    continue
                c.settimeout(600)
                f = c.makefile("rw", encoding="utf-8", newline="\n")
                try:
                    for line in f:
                        line = line.strip()
                        m = re.fullmatch(r"PERF ([a-z][a-z0-9-]{2,13}) ([0-9]{1,2}) ([a-z0-9-]{1,40})", line)
                        mr = re.fullmatch(r"RESTART ([a-z][a-z0-9-]{2,13})", line)
                        prof_reply = sp.ctl_reply(profiler, line, pid_of)
                        if prof_reply is not None:
                            f.write(prof_reply + "\n")
                        elif line == "STATUS":
                            f.write("OK\n")
                        elif line == "BYE":
                            f.write("BYE\n")
                            f.flush()
                            stop.set()
                            break
                        elif mr and mr.group(1) in procs:
                            try:
                                ok = restart(mr.group(1))
                            except Fail:
                                ok = False
                            f.write("OK\n" if ok else "ERR\n")
                        elif m and m.group(1) in procs and 3 <= int(m.group(2)) <= 60:
                            r = perf_run(procs[m.group(1)].pid, int(m.group(2)), m.group(3))
                            r["impl"] = m.group(1)
                            emit("PERF", r)
                            f.write(json.dumps(r, separators=(",", ":")) + "\n")
                        else:
                            f.write("ERR\n")
                        f.flush()
                except (OSError, ValueError):
                    pass
                finally:
                    close_ctl_conn(f, c)

        threading.Thread(target=ctl, daemon=True).start()
        end = time.time() + a.max_seconds
        while not stop.is_set() and time.time() < end:
            with proc_lock:
                for n in names:
                    if procs[n].poll() is not None:
                        raise Fail("%s が計測中に終了した（rc=%s）" % (n, procs[n].returncode))
            stop.wait(1.0)
    finally:
        if profiler is not None:
            profiler.abort_all()
        for p in procs.values():
            try:
                p.terminate()
            except OSError:
                pass
        for p in procs.values():
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
        try:
            pidfile.unlink()
        except OSError:
            pass
    return 0


# --- drive ----------------------------------------------------------------------------------


def snap_cpu():
    return read_stat()


def cpu_diff(s0, s1):
    """(全コア平均 busy%, 最大コア busy%)。"""
    avg, mx = None, 0.0
    for k, b in s0.items():
        a = s1.get(k)
        if not a:
            continue
        bb = b[0] + b[1] + b[2] + b[5] + b[6]
        ab = a[0] + a[1] + a[2] + a[5] + a[6]
        dt = sum(a) - sum(b)
        if dt <= 0:
            continue
        p = 100.0 * (ab - bb) / dt
        if k == "cpu":
            avg = p
        else:
            mx = max(mx, p)
    return avg, mx


def run_oha(oha, url, secs, conns, rate, keepalive, headers=()):
    cmd = [oha, "-z", "%ds" % secs, "-c", str(conns), "--no-tui", "--output-format", "json"]
    for h in headers:
        cmd += ["-H", h]
    if rate:
        cmd += ["-q", str(int(rate)), "--latency-correction"]
    if not keepalive:
        cmd += ["--disable-keepalive"]
    cmd += [url]
    return cmd


def parse_oha(text):
    j = json.loads(text)
    sc = j.get("statusCodeDistribution") or {}
    ok = sum(v for k, v in sc.items() if str(k).startswith("2"))
    bad = sum(v for k, v in sc.items() if not str(k).startswith("2"))
    ce = sum(v for k, v in (j.get("errorDistribution") or {}).items() if k != DEADLINE_ERR)
    lp = j.get("latencyPercentiles") or {}
    total = max((j.get("summary") or {}).get("total") or 0, 1e-9)

    def us(x):
        return (x or 0) * 1e6
    # イシュー #1260: 接続エラーの種別（refused・reset・timeout 等の oha の文言）と件数。期限切れは数えない
    kinds = {k: v for k, v in (j.get("errorDistribution") or {}).items() if k != DEADLINE_ERR}
    return {"rps": ok / total, "non_2xx": bad, "conn_errors": ce, "err_kinds": kinds, "ok": ok,
            "lat": {"p50_us": us(lp.get("p50")), "p90_us": us(lp.get("p90")), "p99_us": us(lp.get("p99")),
                    "p999_us": us(lp.get("p99.9")), "max_us": us((j.get("summary") or {}).get("slowest")), "count": ok + bad}}


class WsHolder:
    """長時間の WebSocket 接続を n 本張って保持し、interval 秒ごとに Ping を送る（AC13 の長時間 WebSocket 条件）。"""

    def __init__(self, ip, port, n, interval=5.0):
        self.socks, self.alive, self.fail, self.dead = [], True, 0, set()
        key = base64.b64encode(os.urandom(16)).decode()
        req = ("GET /ws HTTP/1.1\r\nHost: bench\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
               "Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % key).encode()
        for _ in range(n):
            try:
                s = socket.create_connection((ip, port), timeout=10)
                s.sendall(req)
                buf = b""
                while b"\r\n\r\n" not in buf:
                    d = s.recv(4096)
                    if not d:
                        break
                    buf += d
                if not buf.startswith(b"HTTP/1.1 101"):
                    s.close()
                    self.fail += 1
                    continue
                s.setblocking(False)
                self.socks.append(s)
            except OSError:
                self.fail += 1
        self.interval = interval
        self.th = threading.Thread(target=self._loop, daemon=True)
        self.th.start()

    def _loop(self):
        ping = bytes([0x89, 0x80]) + os.urandom(4)  # マスク付きの空 Ping
        while self.alive:
            for s in self.socks:
                try:
                    s.send(ping)
                except (OSError, BlockingIOError):
                    pass
                try:
                    if s.recv(65536) == b"":
                        self.dead.add(id(s))
                except BlockingIOError:
                    pass
                except OSError:
                    self.dead.add(id(s))
            time.sleep(self.interval)

    def close(self):
        self.alive = False
        for s in self.socks:
            try:
                s.close()
            except OSError:
                pass


class Ctl:
    """サーバの制御ポートへの接続。サーバは無通信 600 秒で接続を閉じる（perf を使わない・PERF の間隔が長い等）ため、
    切れていたら 1 回だけ張り直して要求を再送する。"""

    def __init__(self, ip, port):
        self.ip, self.port = ip, port
        self._open()

    def _open(self):
        self.s = socket.create_connection((self.ip, self.port), timeout=10)
        self.s.settimeout(600)
        self.f = self.s.makefile("rw", encoding="utf-8", newline="\n")

    def close(self):
        for o in (self.f, self.s):
            try:
                o.close()
            except OSError:
                pass

    def _once(self, line):
        self.f.write(line + "\n")
        self.f.flush()
        return self.f.readline().strip()

    def ask(self, line):
        try:
            r = self._once(line)
        except OSError:
            r = ""
        if r:
            return r
        self.close()
        self._open()
        return self._once(line)


def wait_ctl(connect, wait_s, clock=time.monotonic, sleep=time.sleep):
    """制御ポートが STATUS に OK を返すまで、最大 wait_s 秒、5 秒おきに接続を試す。
    - 戻り値: 使える接続。待ち切れなければ None
    - wait_s が 0 なら 1 回だけ試して待たない"""
    end = clock() + wait_s
    while True:
        ctl = None
        try:
            ctl = connect()
            if ctl.ask("STATUS") == "OK":
                return ctl
        except OSError:
            pass
        if ctl is not None:
            ctl.close()
        left = end - clock()
        if left <= 0:
            return None
        sleep(min(5, left))


def round_order(impls, rnd):
    """ラウンドごとに実装の測定順を回し（回転）、後半は逆順にして、順序・ドリフトの影響を位置で均す（イシュー #1139）。"""
    n = len(impls)
    k = rnd % n
    order = impls[k:] + impls[:k]
    return list(reversed(order)) if (rnd // n) % 2 == 1 else order


def profile_call(ctl, line, impl, rnd):
    """PROFSTART / PROFSTOP を送る。失敗しても計測は止めず、META に理由を残して None を返す。成功なら応答の辞書。"""
    try:
        r = json.loads(ctl.ask(line))
        if r.get("ok"):
            if line.startswith("PROFSTART") and r.get("perf") != "recording":
                # perf だけが採れない。VM 指標と PROFSTOP は続けるので応答は返し、理由は META に残す
                emit("META", {"kind": "profile_unavailable", "round": rnd, "impl": impl, "reason": sp.anon_text(str(r.get("reason", "perf 未取得")), 80)})
            return r
        why = str(r.get("reason", "不明"))
    except (OSError, ValueError, AttributeError) as e:
        why = "%s" % type(e).__name__
    emit("META", {"kind": "profile_unavailable", "round": rnd, "impl": impl, "reason": sp.anon_text(why, 80)})
    return None


def session_rounds(a, ctl, impls, cells, c, point, cur_round):
    """セッションモードの本体。セルごとに a.sessions 回、各回で impls の順序を回転・反転させて RESTART → 警告 → 1 窓。
    RESTART が失敗したら止める（古いプロセスの数値を新しいセッションとして記録しない、フェイルクローズ）。
    a.profile が on / ab のときだけ、窓の直前に PROFSTART、直後に PROFSTOP を送る（ab は系統ごとの k 番目が偶数のセッションだけ）。"""
    mode = getattr(a, "profile", "off") or "off"
    for size, lf in cells:
        for rnd in range(a.round_start, a.round_start + a.sessions):
            cur_round[0] = rnd
            for impl in round_order(impls, rnd):
                print("[session %d %s %s-%s]" % (rnd, impl, size, lf), file=sys.stderr, flush=True)
                if ctl.ask("RESTART %s" % impl) != "OK":
                    raise Fail("%s の再起動に失敗した（セッション %d）" % (impl, rnd))
                if a.warmup > 0:
                    point(impl, size, lf, "closed", c, None, a.warmup, emit_it=False)
                if mode == "off":
                    point(impl, size, lf, "closed", c, None, a.duration)
                    continue
                tag = "s%04d-%s-%s" % (rnd, size, lf)
                want = mode == "on" or (rnd - a.round_start) % 2 == 0
                started = want and profile_call(ctl, "PROFSTART %s %s" % (impl, tag), impl, rnd)
                try:
                    point(impl, size, lf, "closed", c, None, a.duration,
                          fields={"profiled": bool(started) and started.get("perf") == "recording"})
                finally:
                    if started:
                        profile_call(ctl, "PROFSTOP %s %s" % (impl, tag), impl, rnd)


def sweep_rounds(a, ctl, impls, cells, conns, point, cur_round):
    """通常モード（スイープ）の本体。ラウンド x 実装 x セル x 接続数で warmup → a.runs 窓を測り、REF・perf・開ループを続ける。
    - a.restart == "cell": 実装・セルごとに先に RESTART を送る。失敗は Fail（古いプロセスの数値を混ぜない）
    - a.profile == "on": 集計する閉ループの窓だけ PROFSTART / PROFSTOP で挟む（warmup・perf・開ループは採らない）
    - 既定（どちらも off）では制御語・出力とも追加しない"""
    restart = getattr(a, "restart", "off") or "off"
    prof = (getattr(a, "profile", "off") or "off") == "on"
    seq = [getattr(a, "profile_tag_base", 0) or 0]

    def measured(impl, size, lf, c):
        if not prof:
            return point(impl, size, lf, "closed", c, None, a.duration)
        # タグは窓ごとに一意（採取側が同名の保存先を拒否する）。番号は profile-compare のセッション番号、末尾はセル名
        tag = "s%04d-%s-%s" % (seq[0], size, lf)
        seq[0] += 1
        started = profile_call(ctl, "PROFSTART %s %s" % (impl, tag), impl, cur_round[0])
        try:
            return point(impl, size, lf, "closed", c, None, a.duration,
                         fields={"profiled": bool(started) and started.get("perf") == "recording", "profile_tag": tag})
        finally:
            if started:
                profile_call(ctl, "PROFSTOP %s %s" % (impl, tag), impl, cur_round[0])

    for rnd in range(a.round_start, a.round_start + a.rounds):
        cur_round[0] = rnd
        # 制御接続を無通信にしない（perf を取らない設定では通信が最初の STATUS だけで、サーバ側の 600 秒の無通信切断に当たる）。
        if ctl.ask("STATUS") != "OK":
            raise Fail("サーバの制御接続が応答しない")
        for impl in round_order(impls, rnd):
            holder = None
            if a.ws_hold > 0:
                holder = WsHolder(a.server_ip, a.port_base + IMPLS.index(impl), a.ws_hold)
                emit("META", {"kind": "ws_hold", "impl": impl, "held": len(holder.socks), "failed": holder.fail})
            for size, lf in cells:
                print("[r%d %s %s-%s]" % (rnd, impl, size, lf), file=sys.stderr, flush=True)
                if restart == "cell":
                    if ctl.ask("RESTART %s" % impl) != "OK":
                        raise Fail("%s の再起動に失敗した（スイープ r%d %s-%s）" % (impl, rnd, size, lf))
                    emit("META", {"kind": "sweep_restart", "round": rnd, "impl": impl, "size": size, "life": lf})
                by = {}
                for c in conns:
                    if a.warmup > 0:
                        point(impl, size, lf, "closed", c, None, a.warmup, emit_it=False)
                    for _ in range(a.runs):
                        r = measured(impl, size, lf, c)
                        by.setdefault(c, []).append(r["rps"])
                pts = [{"rps": statistics.median(by[c]), "connections": c} for c in conns]
                i, _g = lgc.pick_eval_point(pts, THR["rps_growth"])
                ref = pts[i]
                emit("REF", {"impl": impl, "size": size, "life": lf, "conns": ref["connections"], "rps": ref["rps"]})
                if a.perf_secs > 0:
                    tag = "%s-%s-%s" % (impl, size, lf)

                    def trigger(tag=tag, impl=impl):
                        time.sleep(2.0)
                        emit("PERF", ctl.ask("PERF %s %d %s" % (impl, a.perf_secs, tag)))

                    th = threading.Thread(target=trigger)
                    th.start()
                    point(impl, size, lf, "closed", ref["connections"], None, a.perf_secs + 6, emit_it=False)
                    th.join()
                for frac in FRACTIONS:
                    rate = max(1, int(ref["rps"] * frac))
                    for _ in range(a.open_runs):
                        if a.warmup > 0:
                            point(impl, size, lf, "open", a.open_conns, rate, a.warmup, emit_it=False)
                        point(impl, size, lf, "open", a.open_conns, rate, a.duration)
            if holder is not None:
                alive = sum(1 for s in holder.socks if id(s) not in holder.dead)
                holder.close()
                emit("META", {"kind": "ws_hold_done", "impl": impl, "sockets_at_end": alive})


def check_mode_options(a, explicit_profile):
    """スイープ・セッションで使える --restart・--profile の組み合わせを検査し、不正なら Fail。
    スイープの採取は引数の --profile on を明示したときだけ（環境変数 BENCH_SESSION_PROFILE はセッション専用のまま）。"""
    a.restart = getattr(a, "restart", "off") or "off"
    base = getattr(a, "profile_tag_base", 0) or 0
    if base and (a.sessions > 0 or a.profile != "on"):
        raise Fail("--profile-tag-base はスイープの --profile on 専用")
    if not 0 <= base <= 900000:
        raise Fail("--profile-tag-base は 0〜900000")
    if a.sessions > 0:
        if a.restart != "off":
            raise Fail("--restart はスイープ専用（--sessions は毎回再起動する）")
        return
    if a.profile != "off":
        if explicit_profile is None:
            raise Fail("BENCH_SESSION_PROFILE は --sessions（セッションモード）専用。スイープで採るときは --profile on を明示する")
        if a.profile != "on":
            raise Fail("スイープの --profile は on だけ（ab は --sessions 専用）")
        if a.perf_secs > 0:
            raise Fail("スイープの --profile は --perf-secs 0 と併用する（perf を二重に起動しない）")
    if a.restart != "off" and a.ws_hold > 0:
        raise Fail("--restart は --ws-hold と併用できない（再起動で保持中の接続が切れる）")


def cmd_drive(a):
    if not allowed_ip(a.server_ip):
        raise Fail("--server-ip がプライベート IPv4（試験用に 127.0.0.1）でない")
    explicit = getattr(a, "profile", None)
    try:
        a.profile = sp.resolve_mode(explicit, os.environ)
    except sp.ProfileError as e:
        raise Fail(str(e))
    check_mode_options(a, explicit)
    if not os.path.isdir(PROC):
        raise Fail("drive は Linux（/proc）が必要")
    impls = a.impls.split()
    for n in impls:
        if n not in IMPLS:
            raise Fail("未知の実装: %s" % n)
    conns = uints(a.conns, 1, 30000, "--conns")
    cells = []
    for c in a.cells.split():
        s, _, lf = c.partition("-")
        if s not in SIZES or lf not in LIFES:
            raise Fail("未知のセル: %s（例 small-ka）" % c)
        cells.append((s, lf))
    oha = a.oha
    if not (os.path.isabs(oha) and os.access(oha, os.X_OK)):
        found = shutil.which(oha)
        if not found:
            raise Fail("oha が見つからない")
        oha = found
    ver = subprocess.run([oha, "--version"], capture_output=True, text=True).stdout.strip()
    max_c = max(conns + [a.open_conns])
    need = max_c * 2 + a.ws_hold + 256
    try:
        import resource
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        if soft < need:
            resource.setrlimit(resource.RLIMIT_NOFILE, (min(need, hard), hard))
        if resource.getrlimit(resource.RLIMIT_NOFILE)[0] < need:
            raise Fail("ulimit -n を %d 以上にできない" % need)
    except ImportError:
        pass
    try:
        lo, hi = (int(x) for x in Path("/proc/sys/net/ipv4/ip_local_port_range").read_text().split())
    except (OSError, ValueError):
        lo, hi = 0, 0
    if hi - lo < max_c:
        raise Fail("ip_local_port_range が最大接続数に足りない")

    ctl = wait_ctl(lambda: Ctl(a.server_ip, a.ctl_port), a.wait_server)
    if ctl is None:
        raise Fail("サーバの制御ポートに接続できない（待機上限）")
    commit = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    dirty = bool(subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], capture_output=True, text=True).stdout.strip())
    emit("META", {"kind": "client", "nproc": os.cpu_count(), "machine_type": machine_type(), "vm_id": vm_identity(), "oha_version": ver, "commit": commit, "dirty": dirty,
                  "started_at": now_utc(), "clock_offset_s": clock_offset(),
                  "args": {"impls": " ".join(impls), "cells": a.cells, "conns": a.conns, "duration_s": a.duration, "warmup_s": a.warmup,
                           "runs": a.runs, "open_connections": a.open_conns, "open_runs": a.open_runs, "perf_secs": a.perf_secs, "ws_hold": a.ws_hold, "sessions": a.sessions,
                           **({"profile": a.profile} if a.profile != "off" else {}),
                           **({"restart": a.restart} if a.restart != "off" else {}),
                           **({"profile_tag_base": a.profile_tag_base} if getattr(a, "profile_tag_base", 0) else {})}})

    cur_round = [0]

    def point(impl, size, lf, model, c, rate, secs, emit_it=True, extra=None, fields=None):
        url = "http://%s:%d%s" % (a.server_ip, a.port_base + IMPLS.index(impl), SIZES[size][1])
        cmd = run_oha(oha, url, secs, c, rate, lf == "ka", headers=("Accept-Encoding: gzip",) if size == "compress" else ())
        s0 = snap_cpu()
        n0 = read_net()
        t0 = now_ms()
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        if extra:
            extra()
        try:
            out, _ = p.communicate(timeout=secs + 90)
        except subprocess.TimeoutExpired:
            p.kill()
            raise Fail("oha がタイムアウトした")
        t1 = now_ms()
        s1 = snap_cpu()
        n1 = read_net()
        if p.returncode != 0:
            raise Fail("oha が失敗した（exit %d）" % p.returncode)
        r = parse_oha(out)
        r["lg_net"] = net_delta(n0, n1)
        avg, mx = cpu_diff(s0, s1)
        r.update({"impl": impl, "size": size, "life": lf, "model": model, "conns": c, "rate": rate, "t0_ms": t0, "t1_ms": t1,
                  "lg_cpu_pct": avg, "lg_max_core_pct": mx, "round": cur_round[0]})
        if fields:
            r.update(fields)
        if emit_it:
            emit("POINT", {k: v for k, v in r.items() if k != "ok"})
        return r

    if a.sessions > 0:
        # 判定用のセッションモード（イシュー #1237、ADR-1 の 8.1 節手順 2）。接続数は 1 点（c=256）だけを測り、
        # 実装ごとに毎回サーバを再起動して「ウォームアップ → 1 窓」を独立セッションとして交互に回す。
        if len(conns) != 1:
            raise Fail("--sessions は --conns を 1 点だけ指定する（c=256 固定の判定用）")
        session_rounds(a, ctl, impls, cells, conns[0], point, cur_round)
        emit("META", {"kind": "client_done", "finished_at": now_utc()})
        try:
            ctl.ask("BYE")
        except OSError:
            pass
        return 0

    sweep_rounds(a, ctl, impls, cells, conns, point, cur_round)
    try:
        ctl.ask("BYE")
    except OSError:
        # 制御接続が長い無通信（サーバ側の 600 秒の無通信切断）で閉じていた場合は張り直して止める。
        try:
            Ctl(a.server_ip, a.ctl_port).ask("BYE")
        except OSError:
            print("警告: サーバへ BYE を送れなかった（max-seconds か外部の停止に任せる）", file=sys.stderr, flush=True)
    emit("META", {"kind": "client_done", "finished_at": now_utc()})
    return 0


# --- build-info -----------------------------------------------------------------------------


SPIKE_ARM = {"tokio": "baseline", "arm-a": "a", "arm-b": "b"}
# Server の上限系 setter（golden に項目が無い木でも検出するための固定集合）と、将来の追加を拾う包括パターン。
KNOWN_LIMIT_SETTERS = frozenset((
    "listen_backlog", "linger_timeout", "linger_max_bytes", "read_timeout", "read_timeout_resets_at_first_byte", "write_timeout",
    "streaming_write_resets_on_progress", "streaming_channel_capacity", "rebind_backlog_drain_limit", "max_chunk_count",
    "max_connections", "max_connection_lifetime", "max_requests_per_connection", "max_body_bytes", "keep_alive", "shutdown_grace_period"))
LIMIT_SETTER_PATTERN = re.compile(r"max_(?!by(?:_key)?$)[a-z_]+|limits?|connection_lifetime|streaming_[a-z_]+|rebind_[a-z_]+|linger_[a-z_]+|listen_[a-z_]+|read_timeout[a-z_]*|write_timeout[a-z_]*")
METHOD_CALL_RE = re.compile(r"\.\s*([a-z_][a-z0-9_]*)\s*\(")


def parse_golden(text):
    out = {}
    for ln in text.splitlines():
        m = re.fullmatch(r"([a-z_]+) = (.+)", ln.strip())
        if m:
            v = m.group(2)
            out[m.group(1)] = True if v == "true" else False if v == "false" else int(v) if re.fullmatch(r"-?[0-9]+", v) else v
    return out


def parse_spike_dump(text):
    """per-core-spike の `--print-config`（`key = value  # source: ...`）から、スパイク固有でない項目を取る。"""
    out = {}
    for ln in text.splitlines():
        m = re.fullmatch(r"([a-z_]+) = (\S+)(?:\s+#.*)?", ln.strip())
        if m:
            v = m.group(2)
            out[m.group(1)] = True if v == "true" else False if v == "false" else int(v) if re.fullmatch(r"-?[0-9]+", v) else v
    return out


def golden_setter_names(golden):
    """golden の項目名から setter 名を作る（末尾の `_ms` を除く）。"""
    return {k[:-3] if k.endswith("_ms") else k for k in golden}


def _balanced_arg(src, pos):
    """`src[pos]` の直前が `(` のとき、対応する `)` までの引数文字列を返す。閉じなければ None。"""
    depth = 1
    for i in range(pos, len(src)):
        depth += {"(": 1, ")": -1}.get(src[i], 0)
        if depth == 0:
            return src[pos:i].strip()
    return None


# `let x[: T] = std::env::var("BENCH_LISTEN_BACKLOG").ok().and_then(|v| v.parse::<T>().ok()).unwrap_or(N)`。環境変数名は serve が META へ記録して照合するものに限る。
ENV_DEFAULT_INIT_RE = re.compile(
    r"(?:\s*:\s*[A-Za-z0-9_]+)?\s*=\s*(?:std::env::)?var\(\s*\"BENCH_LISTEN_BACKLOG\"\s*\)\s*\.ok\(\)\s*"
    r"\.and_then\(\s*\|\s*(\w+)\s*\|\s*\1\s*\.parse::<[A-Za-z0-9_]+>\(\)\s*\.ok\(\)\s*\)\s*"
    r"\.unwrap_or\(\s*([0-9][0-9_]*)\s*\)")


def _resolve_arg(arg, src):
    """setter の引数を値へ解く。整数・bool・Duration::from_millis/from_secs・`let x = ...unwrap_or(N);` の識別子だけを解く（`let` が 1 回だけ・`let mut` でない・再代入が無いときに限る）。解けなければ None。"""
    if arg is None:
        return None
    if arg in ("true", "false"):
        return arg == "true"
    m = re.fullmatch(r"([0-9][0-9_]*)(?:u[0-9]+|usize)?", arg)
    if m:
        return int(m.group(1).replace("_", ""))
    m = re.fullmatch(r"(?:std::time::)?Duration::from_(millis|secs)\(\s*([0-9][0-9_]*)\s*\)", arg)
    if m:
        n = int(m.group(2).replace("_", ""))
        return n if m.group(1) == "millis" else n * 1000
    if re.fullmatch(r"[a-z_][a-z0-9_]*", arg):
        # 束縛がちょうど 1 回の `let`（`let mut` でない）で、後から代入し直されていないときだけ解く。それ以外は解けない＝不一致（安全側）。
        n = re.escape(arg)
        if len(re.findall(r"\blet\s+(?:mut\s+)?%s\b" % n, src)) != 1:
            return None
        # `let` を使わない束縛（クロージャ引数・`if let`/`match`/`for` のパターン・関数引数）による隠蔽を見分けるため、行コメントを除いた本文で識別子が語境界でちょうど 2 回（宣言と setter の引数）のときだけ解く。
        if len(re.findall(r"\b%s\b" % n, re.sub(r"(?m)(?:^|\s)//[^\n]*", " ", src))) != 2:
            return None
        d = re.search(r"\blet\s+%s\b([^;]*);" % n, src)
        if d and re.search(r"(?<![.\w])%s\s*(?:<<|>>|[-+*/%%&|^])?=(?!=)" % n, src[:d.start()] + src[d.end():]):
            return None
        # 初期化式全体が「META で照合される環境変数の読み取り + 既定値」の形のときだけ既定値を採る。Some(128).unwrap_or(1024) や未監視の環境変数は解けない＝不一致。
        u = d and ENV_DEFAULT_INIT_RE.fullmatch(d.group(1).strip())
        return int(u.group(2).replace("_", "")) if u else None
    return None


_TEST_MOD_RE = re.compile(r"#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+\w+\s*\{")


def non_test_body(src):
    """`#[cfg(test)] mod xxx { ... }` のブロックだけを取り除く。
    - それ以外の `#[cfg(test)]`（use・fn など）の後ろは残す。後ろの本番コードの setter を見逃さないため（fail-open を避ける）
    - 括弧が閉じない mod は末尾まで除く（文字列・コメント内の波括弧は数えない近似。実ファイルは末尾の mod tests だけ）"""
    out, pos = [], 0
    while True:
        m = _TEST_MOD_RE.search(src, pos)
        if not m:
            out.append(src[pos:])
            return "".join(out)
        out.append(src[pos:m.start()])
        depth, i = 1, m.end()
        while i < len(src) and depth:
            depth += {"{": 1, "}": -1}.get(src[i], 0)
            i += 1
        pos = i


def limit_setter_calls(src, golden):
    """非テスト部の上限系 setter 呼び出しを全件返す。各件は {method, arg, value, golden_key, golden, ok}。
    - 検出対象は golden 由来・固定集合・包括パターンの和。コメント内の一致も拾う（不一致側＝安全側）。
    - ok は引数を解けて、golden の対応項目（`<name>` か `<name>_ms`）と型まで等しいときだけ True"""
    body = non_test_body(src)
    names = KNOWN_LIMIT_SETTERS | golden_setter_names(golden)
    out = []
    for m in METHOD_CALL_RE.finditer(body):
        name = m.group(1)
        if name not in names and not LIMIT_SETTER_PATTERN.fullmatch(name):
            continue
        arg = _balanced_arg(body, m.end())
        value = _resolve_arg(arg, body)
        key = next((k for k in (name, name + "_ms") if k in golden), None)
        ok = key is not None and value is not None and type(value) is type(golden[key]) and value == golden[key]
        out.append({"method": name, "arg": arg, "value": value, "golden_key": key, "golden": golden.get(key) if key else None, "ok": bool(ok)})
    return out


def core_bench_limits_status(src, golden, golden_test):
    """core-bench の limits_golden 判定 (status, reason, calls)。
    - matched は、golden テストが pass・`Server::new().handler(BenchHandler)` で始まる Server が 1 個・全ての上限 setter が golden と同じ値のときだけ"""
    body = non_test_body(src)
    calls = limit_setter_calls(src, golden)
    why = []
    if golden_test != "pass":
        why.append("limits_golden テスト=%s" % golden_test)
    if len(re.findall(r"Server::new\(\)", body)) != 1 or not re.search(r"Server::new\(\)\s*\.handler\(\s*BenchHandler\s*\)", body):
        why.append("Server の構築が `Server::new().handler(BenchHandler)` で始まる 1 個ではない")
    for c in calls:
        if not c["ok"]:
            if c["golden_key"] is None:
                why.append("%s: golden に対応項目が無い" % c["method"])
            elif c["value"] is None:
                why.append("%s: 引数 %r を値に解けない" % (c["method"], c["arg"]))
            else:
                why.append("%s: 既定 %r ≠ golden %r" % (c["method"], c["value"], c["golden"]))
    return ("mismatched", "; ".join(why), calls) if why else ("matched", None, calls)


def cmd_setter_check(a):
    """setter-check: 指定の .rs（ディレクトリは配下を再帰、symlink は辿らない）に golden と違う上限 setter があれば 1、検査できない異常は 2。build-arms.sh が使う。"""
    golden = parse_golden(Path(a.golden).read_text(encoding="utf-8"))
    files = []
    for p in map(Path, a.paths):
        if p.is_symlink():
            raise Fail("symlink は読まない: %s" % p)
        if p.is_dir():
            for root_, dirs, names in os.walk(p):
                dirs[:] = [d for d in dirs if not (Path(root_) / d).is_symlink()]
                files += [Path(root_) / n for n in sorted(names) if n.endswith(".rs") and not (Path(root_) / n).is_symlink()]
        elif p.is_file():
            files.append(p)
        else:
            raise Fail("対象が無い: %s" % p)
    bad = 0
    for f in files:
        for c in limit_setter_calls(f.read_text(encoding="utf-8"), golden):
            print("%s: .%s(%s) 値=%r golden=%r %s" % (f, c["method"], c["arg"], c["value"], c["golden"], "ok" if c["ok"] else "不一致"), file=sys.stderr)
            bad += not c["ok"]
    return 1 if bad else 0


def build_server_setter_free(handler_src):
    """スパイクの `build_server` が上限・タイムアウト系の設定メソッドを呼ばず、既定値のままか。"""
    m = re.search(r"pub fn build_server\b.*?\n\}\n", handler_src, re.S)
    return bool(m) and "Server::new()" in m.group(0) and not limit_setter_calls(m.group(0), {})


def spike_limits_status(golden, dump, setter_free, golden_test):
    """S1 のスパイクの limits_golden 判定。スパイク自身の設定ダンプで golden の項目を照合し、検証できなければ matched にしない。"""
    if dump is None:
        return "mismatched", "スパイクの設定ダンプ（--print-config）を取得できず、上限を検証できない"
    diffs = ["%s: golden=%s ダンプ=%s" % (k, golden[k], dump[k]) for k in sorted(golden) if k in dump and golden[k] != dump[k]]
    if golden_test != "pass":
        return "mismatched", "limits_golden テスト=%s" % golden_test
    if not setter_free:
        return "mismatched", "スパイクの build_server が上限系の設定メソッドを呼んでいる、または Server::new() を確認できない"
    if diffs:
        return "mismatched", "ダンプが golden と違う: " + "; ".join(diffs[:5])
    if not set(golden) & set(dump):
        return "mismatched", "ダンプと golden に共通の項目が無い"
    return "matched", None


def apply_spike_limits(entry, golden, dump, setter_free, golden_test, features):
    """S1 の 1 実装の build.json 項目（limits・limits_golden・features）をスパイクの設定ダンプから埋める。"""
    status, reason = spike_limits_status(golden, dump, setter_free, golden_test)
    entry["limits"] = {k: dump[k] for k in sorted(golden) if dump and k in dump}
    entry["limits_golden"] = {"status": status, **({"reason": reason} if reason else {})}
    entry["features"] = list(features)


def s1_limits_note(golden_sha16, uncovered, features):
    return ("S1 の 3 腕の上限は、スパイク自身の設定ダンプ（`per-core-spike --print-config`）で golden（sha256 %s）の項目を照合し、"
            "あわせて golden テストの通過とスパイクの `build_server` が上限系の設定メソッドを呼ばないことを確かめた。ダンプに無い golden の項目（%s）は照合していない。"
            "有効な feature（%s）はビルド時の指定で、既定の構成（plain）では WebSocket・圧縮を登録しない。" % (golden_sha16, ", ".join(uncovered) or "なし", ", ".join(features) or "なし"))


def spike_dump(a, impl):
    """スパイクの `--print-config` の出力（項目 → 値）。実行できなければ None。"""
    spike_bin = getattr(a, "spike_bin", "") or ""
    if not spike_bin or impl not in SPIKE_ARM:
        return None
    try:
        r = subprocess.run([spike_bin, "--arm", SPIKE_ARM[impl], "--workers", str(getattr(a, "workers", 2)), "--print-config"], capture_output=True, text=True, timeout=20,
                           env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "BIND_ADDR": "127.0.0.1:0"})
    except (OSError, subprocess.TimeoutExpired):
        return None
    return parse_spike_dump(r.stdout) if r.returncode == 0 else None


def cmd_build_info(a):
    import tomllib
    root = Path(a.repo)
    with open(root / "Cargo.toml", "rb") as f:
        cargo = tomllib.load(f)
    s1 = bool(getattr(a, "s1", False))
    if s1:
        # S1 のスパイクは standalone で、自前の [profile.release] でビルドする（bench-compare ではない）。
        with open(root / "benches/spikes/per-core/Cargo.toml", "rb") as f:
            prof = tomllib.load(f).get("profile") or {}
        merged = dict(prof.get("release") or {})
    else:
        prof = (cargo.get("profile") or {})
        rel, bc = prof.get("release") or {}, prof.get("bench-compare") or {}
        merged = dict(rel)
        merged.update({k: v for k, v in bc.items() if k != "inherits"})
    lto = merged.get("lto", False)
    profile = {"name": "release" if s1 else "bench-compare", "lto": "fat" if lto is True or lto == "fat" else str(lto), "codegen_units": merged.get("codegen-units", 16),
               "opt_level": str(merged.get("opt-level", 3)), "panic": str(merged.get("panic", "unwind"))}
    ws_ver = cargo["workspace"]["package"]["version"]
    sha12 = a.commit[:12]
    triple = ""
    try:
        triple = next(ln.split()[1] for ln in subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout.splitlines() if ln.startswith("host:"))
    except (StopIteration, OSError):
        triple = "unknown"
    golden = root / "crates/core/tests/golden/limits.golden"
    limits = parse_golden(golden.read_text(encoding="utf-8"))
    src = (root / "crates/core/examples/core-bench.rs").read_text(encoding="utf-8")
    lim_status, lim_reason, setter_calls = core_bench_limits_status(src, limits, a.golden_test)
    golden_ok = lim_status == "matched"
    setters_match = all(c["ok"] for c in setter_calls)
    info = {"fandhe": ("crates/core/examples/core-bench.rs（本リポジトリ）", "Cargo.lock", "%s+%s" % (ws_ver, sha12)),
            "axum": ("crates/axum-ref（本リポジトリ）", "Cargo.lock", "axum %s" % lock_version(root / "Cargo.lock", "axum", "axum-ref")),
            "hyper": ("benches/refs/hyper-ref（本リポジトリ）", "benches/refs/Cargo.lock", "hyper %s" % lock_version(root / "benches/refs/Cargo.lock", "hyper", "hyper-ref")),
            "actix": ("benches/refs/actix-ref（本リポジトリ）", "benches/refs/Cargo.lock", "actix-web %s" % lock_version(root / "benches/refs/Cargo.lock", "actix-web", "actix-ref"))}
    spike_setter_free, spike_features = False, []
    if s1:
        spike_setter_free = build_server_setter_free((root / "benches/spikes/per-core/src/handler.rs").read_text(encoding="utf-8"))
        with open(root / "benches/spikes/per-core/Cargo.toml", "rb") as f:
            dep = (tomllib.load(f).get("dependencies") or {}).get("fandhe-backend-core") or {}
        spike_features = sorted(dep.get("features", [])) if isinstance(dep, dict) else []
    spike = ("benches/spikes/per-core（本リポジトリ、S1 のスパイク）", "benches/spikes/per-core/Cargo.lock", "per-core-spike+%s" % sha12)
    for n in S1_IMPLS:
        info[n] = spike
    impls = {}
    for kv in a.bins.split(","):
        n, _, path = kv.partition("=")
        src_s, lock, ver = info[n]
        e = {"version": ver, "source": src_s, "lock_path": lock, "lock_sha256": lgc.sha256_of(root / lock), "bin_sha256": lgc.sha256_of(path),
             "limits": {}, "limits_golden": {"status": "not_applicable", "reason": "参照実装は上流の既定設定のまま（#1080 の比較条件）。fandhe の golden は fandhe のみが対象"}}
        if n == "fandhe":
            e["limits"] = limits
            e["limits_golden"] = {"status": "matched" if golden_ok else "mismatched",
                                  **({} if golden_ok else {"reason": lim_reason})}
        elif n in S1_IMPLS:
            apply_spike_limits(e, limits, spike_dump(a, n), spike_setter_free, a.golden_test, spike_features)
        impls[n] = e
    doc = {"profile": profile, "rustflags": os.environ.get("RUSTFLAGS", ""), "target_triple": triple, "impls": impls,
           "golden_sha256": lgc.sha256_of(golden), "golden_test": a.golden_test, "core_bench_setters_match": setters_match, "core_bench_setter_calls": setter_calls,
           "limits_note": s1_limits_note(lgc.sha256_of(golden)[:16], sorted(set(limits) - set(spike_dump(a, "arm-a") or {})), spike_features) if s1 else
                          ("fandhe の既定の上限は crates/core/tests/golden/limits.golden（sha256 %s）。限界: 上限の実効値の直接ダンプ（--print-limits 相当）は core-bench に無いため、"
                           "golden テストの通過（既定値の固定）と、core-bench の Server 構築が handler 以外の上限 setter を呼ばない（呼ぶ場合は引数が golden と同じ既定値、例: listen_backlog の既定 1024）ことの 2 点で matched とした。"
                           "serve 時の BENCH_LISTEN_BACKLOG による上書きは assemble が server META と照合する。" % lgc.sha256_of(golden)[:16]),
           "dump": json.loads(Path(a.profile_dump).read_text(encoding="utf-8")) if a.profile_dump and Path(a.profile_dump).is_file() else None}
    Path(a.out).write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    return 0


# --- assemble -------------------------------------------------------------------------------


def parse_log(path):
    out = {"META": [], "POINT": [], "CPU": [], "PROC": [], "PERF": [], "REF": []}
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = MARK.match(line.rstrip())
        if not m or m.group(1) not in out:
            continue
        kind, body = m.groups()
        try:
            if kind == "CPU":
                p = body.split()
                if len(p) != 10 or not re.fullmatch(r"cpu[0-9]*", p[1]):
                    raise ValueError("列が 10 でない、または CPU 名が不正: %r" % body[:60])
                vals = tuple(int(x) for x in p[2:10])
                if min(vals) < 0:
                    raise ValueError("負の値がある: %r" % body[:60])
                out[kind].append((int(p[0]), p[1]) + vals)
            elif kind == "PROC":
                p = body.split()
                if len(p) != 5:
                    raise ValueError("列が 5 でない: %r" % body[:60])
                vals = (int(p[2]), int(p[3]), int(p[4]))
                if min(vals) < 0:
                    raise ValueError("負の値がある: %r" % body[:60])
                out[kind].append((int(p[0]), p[1]) + vals)
            elif kind == "PERF" and body.strip() == "ERR":
                # サーバが PERF 要求を受け付けなかった（実装名が不正等）。欠測として残す。
                out[kind].append({"unavailable": "サーバが PERF 要求を拒否した"})
            else:
                out[kind].append(lgc.loads(body))
        except (ValueError, IndexError) as e:
            raise Fail("BL-%s 行が不正: %s" % (kind, e))
    return out


def window_stats(cpu_rows, proc_rows, impl, t0, t1, pinned):
    """窓の両端 1 秒を削る。pinned は固定 CPU 名（cpuN）の一覧。"""
    lo, hi = t0 + 1000, t1 - 1000
    rows = [r for r in cpu_rows if lo <= r[0] <= hi]
    byk = {}
    for r in rows:
        byk.setdefault(r[1], []).append(r)
    if "cpu" not in byk or len(byk["cpu"]) < 2:
        return None
    first, last = {k: v[0] for k, v in byk.items()}, {k: v[-1] for k, v in byk.items()}
    dt_s = (last["cpu"][0] - first["cpu"][0]) / 1000.0
    if dt_s <= 0:
        return None

    def diff(k):
        return [last[k][2 + i] - first[k][2 + i] for i in range(8)]
    allv = diff("cpu")
    busy_all = allv[0] + allv[1] + allv[2] + allv[5] + allv[6]
    cores = []
    agg = [0] * 8
    for k in pinned:
        if k not in byk or len(byk[k]) < 2:
            return None
        d = diff(k)
        tot = sum(d)
        if tot <= 0:
            return None
        cores.append(100.0 * (d[0] + d[1] + d[2] + d[5] + d[6]) / tot)
        agg = [x + y for x, y in zip(agg, d)]
    tot = sum(agg)
    pr = [r for r in proc_rows if r[1] == impl and lo <= r[0] <= hi]
    proc = None
    if len(pr) >= 2:
        proc = {"user_jiffies": pr[-1][2] - pr[0][2], "sys_jiffies": pr[-1][3] - pr[0][3], "rss_kb_max": max(r[4] for r in pr)}
    return {"dt_s": dt_s, "busy_all_jiffies": busy_all, "min_core_pct": min(cores), "pinned_busy_jiffies": agg[0] + agg[1] + agg[2] + agg[5] + agg[6],
            "breakdown_pct": {"user": 100.0 * (agg[0] + agg[1]) / tot, "sys": 100.0 * agg[2] / tot, "softirq": 100.0 * agg[6] / tot,
                              "irq": 100.0 * agg[5] / tot, "steal": 100.0 * agg[7] / tot, "idle": 100.0 * (agg[3] + agg[4]) / tot},
            "proc": proc}


def clean(p):
    for k in ("impl", "size", "life", "model", "conns", "rps", "non_2xx", "conn_errors", "t0_ms", "t1_ms", "lat"):
        if k not in p:
            raise Fail("BL-POINT に %s が無い" % k)
    return p


def med(vals):
    return None if any(v is None for v in vals) or not vals else statistics.median(vals)


def aggregate(runs, cpu_rows, proc_rows, pinned, impl):
    ws = [window_stats(cpu_rows, proc_rows, impl, r["t0_ms"], r["t1_ms"], pinned) for r in runs]
    cpu_us = [None if w is None or r["rps"] <= 0 else w["busy_all_jiffies"] / CLK * 1e6 / (r["rps"] * w["dt_s"]) for r, w in zip(runs, ws)]
    pin_us = [None if w is None or r["rps"] <= 0 else w["pinned_busy_jiffies"] / CLK * 1e6 / (r["rps"] * w["dt_s"]) for r, w in zip(runs, ws)]
    order = sorted(runs, key=lambda r: r["rps"])
    rep = order[(len(order) - 1) // 2]
    return {"connections": runs[0]["conns"], "rps": statistics.median([r["rps"] for r in runs]),
            "server_cpu": med([None if w is None else w["min_core_pct"] for w in ws]),
            "loadgen_cpu": med([r.get("lg_cpu_pct") for r in runs]),
            "non_2xx": sum(r["non_2xx"] for r in runs), "conn_errors": sum(r["conn_errors"] for r in runs),
            "lat": rep["lat"], "cpu_us": med(cpu_us), "pinned_cpu_us": med(pin_us),
            "breakdown": None if any(w is None for w in ws) else {k: statistics.median([w["breakdown_pct"][k] for w in ws]) for k in ws[0]["breakdown_pct"]},
            "proc_split": _proc_split(runs, ws), "rss_kb": max([w["proc"]["rss_kb_max"] for w in ws if w and w["proc"]] or [0]) or None}


def _proc_split(runs, ws):
    u, s = [], []
    for r, w in zip(runs, ws):
        if w is None or w["proc"] is None or r["rps"] <= 0:
            return None
        n = r["rps"] * w["dt_s"]
        u.append(w["proc"]["user_jiffies"] / CLK * 1e6 / n)
        s.append(w["proc"]["sys_jiffies"] / CLK * 1e6 / n)
    return {"user_us_per_req": statistics.median(u), "sys_us_per_req": statistics.median(s)}


def r2(v):
    return lgc.r2(v)


def case_id(prefix, impl, size, lf, tail=""):
    return "%s-%s-%s-%s%s" % (prefix, impl, size, lf, tail)


def impl_targets(smeta, bmeta):
    out = []
    for n in smeta["impls"]:
        b = (bmeta.get("impls") or {}).get(n)
        if not b:
            raise Fail("build.json に %s が無い" % n)
        lock = b["lock_sha256"]
        limits, lg = b.get("limits") or {}, b["limits_golden"]
        ov = smeta.get("bench_listen_backlog") if n == "fandhe" else None
        if ov is not None and int(ov) != limits.get("listen_backlog"):
            limits = dict(limits, listen_backlog=int(ov))
            why = "serve 時に BENCH_LISTEN_BACKLOG=%s で上書き（golden の listen_backlog=%r）" % (ov, (b.get("limits") or {}).get("listen_backlog"))
            prev = lg.get("reason") if lg.get("status") == "mismatched" else None
            lg = {"status": "mismatched", "reason": "%s; %s" % (why, prev) if prev else why}
        out.append({"name": n, "kind": "fandhe" if (n == "fandhe" or n in S1_IMPLS) else "reference", "version": str(b["version"]),
                    "source": b["source"], "lockfile": {"path": b["lock_path"], "sha256": lock},
                    "build": {"profile": str(bmeta["profile"].get("name", "bench-compare")), "lto": str(bmeta["profile"]["lto"]), "codegen_units": int(bmeta["profile"]["codegen_units"]),
                              "opt_level": str(bmeta["profile"]["opt_level"]), "panic": str(bmeta["profile"]["panic"]),
                              "rustflags": str(bmeta.get("rustflags", "")), "target_triple": str(bmeta.get("target_triple", "unknown"))},
                    "features": list(b.get("features") or []), "limits": limits,
                    "limits_golden": lg,
                    "response_headers": {"date": bool(((smeta["parity"].get(n) or {}).get("small") or {}).get("has_date")),
                                         "content_type": str(((smeta["parity"].get(n) or {}).get("small") or {}).get("content_type", "(none)"))}})
    return out


REJECT_TARGET = "fandhe-reject-server"


def m5_targets(run_dir):
    """専用 reject-server の target 定義。M5 の result.json 自身の targets 先頭を、結果 JSON 内で一意な名前に付け替える。"""
    rp = Path(run_dir) / "m5" / REJECT_TARGET / "result.json"
    if not rp.is_file():
        return []
    doc = lgc.loads(rp.read_text(encoding="utf-8"))
    if not doc.get("targets"):
        raise Fail("%s の result.json に targets が無い" % REJECT_TARGET)
    t = json.loads(json.dumps(doc["targets"][0]))
    t["name"] = REJECT_TARGET
    return [t]


def m5_cases(run_dir, impls):
    cases, rows = [], []
    for n in list(impls) + [REJECT_TARGET]:
        d = Path(run_dir) / "m5" / n
        rp = d / "result.json"
        if not rp.is_file():
            continue
        doc = lgc.loads(rp.read_text(encoding="utf-8"))
        summ = lgc.loads((d / "summary.json").read_text(encoding="utf-8")) if (d / "summary.json").is_file() else {}
        for c in doc["cases"]:
            c = json.loads(json.dumps(c))
            src_id = c["id"]
            c["id"] = ("%s-%s" % (n, src_id.replace("reject-bench-", "")))[:64]
            c["id"] = re.sub(r"[^a-z0-9._-]", "-", c["id"].lower())
            c["target"] = n
            for rr in c.get("raw", []):
                rr["path"] = "m5/%s/%s" % (n, rr["path"])
            cases.append(c)
        for p in summ.get("paths", []):
            rows.append(dict(p, impl=n))
    return cases, rows


def ws_hold_summary(metas):
    """WebSocket 保持の条件と結果（実装ごとの指定本数・保持できた本数・失敗・終了時の生存数）。保持しない計測では空。"""
    done = {m.get("impl"): m for m in metas if m.get("kind") == "ws_hold_done"}
    out = []
    for m in metas:
        if m.get("kind") != "ws_hold":
            continue
        n = m["impl"]
        out.append({"impl": n, "requested": int(m["held"]) + int(m["failed"]), "held": int(m["held"]), "failed": int(m["failed"]),
                    "sockets_at_end": (done.get(n) or {}).get("sockets_at_end")})
    return out


def build_refs(ref_list):
    """開ループの基準（セルごとの M1 の RPS）。同じセルの基準が複数あれば、後のもので前を黙って上書きせず拒否する。"""
    refs = {}
    for r in ref_list:
        key = (r["impl"], r["size"], r["life"])
        if key in refs:
            raise Fail("同じセル %s の開ループ基準（REF）が複数ある（スライスをまたぐ重複計測か）" % "/".join(str(x) for x in key))
        refs[key] = r
    return refs


def check_slices(cmetas, smetas):
    """全スライスの共通条件（コミット・マシン・固定 CPU・計測時間・反復数など）を照合し、違えば Fail。スライスごとに違ってよいのは実装の組だけ。"""
    if len(cmetas) != len(smetas):
        raise Fail("client META（%d）と server META（%d）の数が合わない" % (len(cmetas), len(smetas)))

    def same(items, getter, what):
        vals = [json.dumps(getter(m), sort_keys=True) for m in items]
        if len(set(vals)) > 1:
            raise Fail("スライス間で %s が違う: %s" % (what, " / ".join(vals)))
    for key in ("commit", "dirty", "nproc", "machine_type", "oha_version"):
        same(cmetas, lambda m, k=key: m.get(k), "client の %s" % key)
    same(cmetas, lambda m: {k: v for k, v in (m.get("args") or {}).items() if k != "impls"}, "client の計測条件（args）")
    for key in ("nproc", "machine_type", "cpus", "port_base", "impls", "lscpu_topology", "bench_listen_backlog"):
        same(smetas, lambda m, k=key: m.get(k), "server の %s" % key)
    seen = {}
    for i, m in enumerate(cmetas):
        for n in str((m.get("args") or {}).get("impls", "")).split():
            if n in seen:
                raise Fail("実装 %s が複数のスライス（%s と %d）で計測されている" % (n, seen[n], i))
            seen[n] = i
            if n not in (smetas[0].get("impls") or []):
                raise Fail("実装 %s が server の起動した実装に無い" % n)


def slice_server_raw(runs, srv_raw_of):
    """評価点の計測が走ったスライスのサーバログの raw 参照を返す（別スライスのログを根拠にしない）。"""
    slices = {r.get("_slice") for r in runs}
    if len(slices) != 1 or next(iter(slices)) not in srv_raw_of:
        raise Fail("評価点の計測が単一のスライスに対応しない（スライス: %s）" % sorted(str(s) for s in slices))
    return dict(srv_raw_of[next(iter(slices))])


def write_atomic(path, text):
    """親ディレクトリを作り、同じディレクトリ内の一時ファイル経由で置き換える（別ファイルシステムでも rename が失敗しない）。"""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=str(path.parent), prefix=".bl-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def assemble(run_dir, out, ext_out, thr):
    d = Path(run_dir)
    slices = sorted(d.glob("client-*.out"))
    if not slices:
        raise Fail("client-<n>.out が無い")
    cm = {"META": [], "POINT": [], "PERF": [], "REF": []}
    sm = {"META": [], "CPU": [], "PROC": [], "PERF": []}
    raw = []
    srv_raw_of = {}
    for cp in slices:
        k = cp.stem.split("-", 1)[1]
        sp = d / ("server-%s.log" % k)
        if not sp.is_file():
            raise Fail("server-%s.log が無い" % k)
        c, s = parse_log(cp), parse_log(sp)
        for pt in c["POINT"]:
            if isinstance(pt, dict):
                pt["_slice"] = k
        for key in cm:
            cm[key] += c[key]
        for key in sm:
            sm[key] += s[key]
        for f in (cp, sp):
            raw.append({"path": f.name, "sha256": lgc.sha256_of(f), "bytes": f.stat().st_size})
        srv_raw_of[k] = raw[-1]
    cmetas = [m for m in cm["META"] if m.get("kind") == "client"]
    done = [m for m in cm["META"] if m.get("kind") == "client_done"]
    smetas = [m for m in sm["META"] if m.get("kind") == "server"]
    if not cmetas or len(done) != len(cmetas):
        raise Fail("client META と client_done の数が合わない（未完了のスライスがある）")
    if not smetas:
        raise Fail("server META が無い（server-<n>.log に BL-META の server 行が無い）")
    # 再起動・採取ありの計測は診断用。結果 JSON にすると adr1_judge.preflight（--sweep）が通常のスイープと区別できない
    diag = sorted({k for m in cmetas for k in DIAG_ARGS if k in (m.get("args") or {})})
    if diag:
        raise Fail("診断用の計測（%s あり）は結果 JSON にしない" % "・".join(diag))
    if any("malloc_arena_max" in m for m in smetas):
        raise Fail("診断用の計測（MALLOC_ARENA_MAX あり）は結果 JSON にしない")
    cmeta, smeta = cmetas[0], smetas[0]
    # 実装間の応答の一致を、全スライス通して検査する（スライスが違っても同じ実装は同じ応答でなければならない）
    check_parity({"%s@%d" % (n, i): p for i, m in enumerate(smetas) for n, p in m["parity"].items()})
    check_slices(cmetas, smetas)
    pinned = ["cpu%d" % c for c in parse_cpus(smeta["cpus"])]
    nproc = int(smeta["nproc"])
    points = [clean(p) for p in cm["POINT"]]
    if not points:
        raise Fail("BL-POINT が 1 件も無い")
    bmeta = lgc.loads((d / "build.json").read_text(encoding="utf-8"))
    for name in ("build.json", "env-manifest-server.json", "env-manifest-client.json", "infra-config.json"):
        if (d / name).is_file():
            raw.append({"path": name, "sha256": lgc.sha256_of(d / name), "bytes": (d / name).stat().st_size})
    # M5 のファイルは各 M5 ケース自身の raw 参照にだけ載せる（全ケースへ 200 件超を載せると結果 JSON が上限を超える）。
    commit = cmeta["commit"]
    if not re.fullmatch(r"[0-9a-f]{40}", str(commit)):
        raise Fail("commit が 40 桁の SHA でない")
    env = lgc.build_env(lgc.read_json_file(d / "env-manifest-server.json"), lgc.read_json_file(d / "env-manifest-client.json"), smeta, cmeta)
    args = cmeta["args"]
    duration, warmup, runs = args["duration_s"], args["warmup_s"], int(args["runs"])
    sm["PERF"] = [reclassify_perf(p) for p in sm["PERF"]]
    perf_by = {p.get("tag"): p for p in sm["PERF"] if isinstance(p, dict)}
    ws_hold = ws_hold_summary(cm["META"])
    reasons = {"server": "計測窓内のサーバ CPU サンプルが 2 点未満、または固定 CPU の値を欠く", "loadgen": "負荷生成機の CPU を採取できない"}
    cases = []
    by = {}
    for p in points:
        by.setdefault((p["impl"], p["size"], p["life"], p["model"]), []).append(p)
    ref_ids = {}
    for impl in smeta["impls"]:
        for size in SIZES:
            for lf in LIFES:
                key = (impl, size, lf, "closed")
                if key not in by:
                    continue
                grp = {}
                for p in by[key]:
                    grp.setdefault(p["conns"], []).append(p)
                pts = [aggregate(grp[c], sm["CPU"], sm["PROC"], pinned, impl) for c in sorted(grp)]
                i, g = lgc.pick_eval_point(pts, thr["rps_growth"])
                P = pts[i]
                nxt = pts[i + 1] if i + 1 < len(pts) else None
                conds = lgc.conditions(P, g, nxt["connections"] if nxt else P["connections"], thr, reasons, "接続数の比較点がない", nxt)
                sat = lgc.saturation_of(conds)
                result = None
                if sat["status"] == "saturated":
                    result = {"rps": r2(P["rps"]), "cpu_per_request_us": r2(P["cpu_us"])}
                tag = "%s-%s-%s" % (impl, size, lf)
                pf = perf_by.get(tag)
                srv_raw = slice_server_raw(grp[P["connections"]], srv_raw_of)
                if P["breakdown"]:
                    pstat = {"counters": {}, "cpu_breakdown_pct": {k: r2(v) for k, v in P["breakdown"].items()}, "raw": dict(srv_raw)}
                else:
                    pstat = {"unavailable": {"reason": "固定 CPU の /proc/stat サンプルを取得できない"}}
                cid = case_id("m1", impl, size, lf)
                ref_ids[(impl, size, lf)] = cid
                cases.append({
                    "id": cid, "target": impl, "metric": "M1",
                    "axes": {"response_size": SCHEMA_SIZE.get(size, SIZES[size][0]), "connection_lifetime": LIFES[lf]},
                    "load": {"model": "closed", "connections": P["connections"], "pipeline_depth": 1, "duration_s": duration, "warmup_s": warmup, "runs": runs},
                    "saturation": sat, "sweep": [lgc.sweep_pt(x) for x in pts],
                    "latency": lgc.latency_of(P["lat"], False), "perf_stat": pstat, "result": result, "raw": raw,
                    "_ext": {"cpu_pinned_us_per_req": r2(P["pinned_cpu_us"]), "cpu_machine_us_per_req_reference": r2(P["cpu_us"]),
                             "proc_split": P["proc_split"], "rss_kb_max": P["rss_kb"], "perf": pf, "sweep_cpu_us": [r2(x["cpu_us"]) for x in pts]}})
    refs = build_refs(cm["REF"])
    unsat_open = []
    for impl in smeta["impls"]:
        for size in SIZES:
            for lf in LIFES:
                ref = refs.get((impl, size, lf))
                for frac in FRACTIONS:
                    key = (impl, size, lf, "open")
                    runs_f = [p for p in by.get(key, []) if ref and abs(p["rate"] - max(1, int(ref["rps"] * frac))) < 1]
                    if not runs_f:
                        continue
                    P = aggregate(runs_f, sm["CPU"], sm["PROC"], pinned, impl)
                    conds = lgc.conditions(P, None, P["connections"], thr, reasons, "開ループの段は接続数を変えないため RPS の伸びを測らない")
                    rate = runs_f[0]["rate"]
                    rid = ref_ids.get((impl, size, lf))
                    ref_sat = any(c["id"] == rid and c["saturation"]["status"] == "saturated" for c in cases)
                    row = {"impl": impl, "size": size, "life": lf, "load_fraction": frac, "target_rate_rps": rate, "achieved_rate_rps": r2(P["rps"]),
                           "p50_us": r2(P["lat"]["p50_us"]), "p99_us": r2(P["lat"]["p99_us"]), "reference_rps": r2(ref["rps"]), "reference_case": rid,
                           "reference_saturated": ref_sat, "non_2xx": P["non_2xx"], "conn_errors": P["conn_errors"]}
                    if not ref_sat:
                        # スキーマは M1p の基準 M1 が飽和していることを要求する。未飽和の基準に対する測定は拡張側にだけ残す。
                        unsat_open.append(row)
                        continue
                    cases.append({
                        "id": case_id("m1p", impl, size, lf, "-f%d" % round(frac * 100)), "target": impl, "metric": "M1p",
                        "axes": {"response_size": SCHEMA_SIZE.get(size, SIZES[size][0]), "connection_lifetime": LIFES[lf]},
                        "load": {"model": "open", "connections": P["connections"], "rate_rps": rate, "pipeline_depth": 1,
                                 "duration_s": duration, "warmup_s": warmup, "runs": len(runs_f)},
                        "saturation": {"status": "not_applicable", "conditions": conds},
                        "sweep": [lgc.sweep_pt(P)], "latency": lgc.latency_of(P["lat"], True),
                        "perf_stat": {"unavailable": {"reason": "M1' は遅延が対象で、perf は M1 の点で採取する"}},
                        "result": {"reference_case": rid, "load_fraction": frac, "target_rate_rps": rate,
                                   "achieved_rate_rps": r2(P["rps"]), "p50_us": r2(P["lat"]["p50_us"]), "p99_us": r2(P["lat"]["p99_us"])},
                        "raw": raw, "_ext": {"reference_rps": r2(ref["rps"]), "reference_saturated": True}})
    m5c, m5rows = m5_cases(d, smeta["impls"])
    cases += m5c
    started = min(m["started_at"] for m in cmetas)
    finished = max(m["finished_at"] for m in done)
    ext = {c["id"]: c.pop("_ext") for c in cases if "_ext" in c}
    doc = {
        "schema": "fandhe-bench-result", "schema_version": "1.0",
        "run": {"id": "%s-%s-baseline-1091" % (re.sub(r"[-:]", "", started), commit[:12]), "started_at": started, "finished_at": finished,
                "commit_sha": commit, "dirty": any(bool(m.get("dirty")) for m in cmetas)},
        "harness": {"script": "benches/baseline-2host.sh", "load_tool": {"name": "oha", "version": str(cmeta.get("oha_version", "")).replace("oha ", "")},
                    "args": {"impls": " ".join(n for n in IMPLS if n in {x for m in cmetas for x in str(m["args"]["impls"]).split()}), "cells": args["cells"], "conns": args["conns"], "duration_s": duration, "warmup_s": warmup,
                             "runs": runs, "open_connections": args["open_connections"], "open_runs": args["open_runs"], "topology": "two_host",
                             "server_cpus": smeta["cpus"], "thr_server_cpu_pct": thr["server_cpu"], "thr_rps_growth_pct": thr["rps_growth"],
                             "thr_loadgen_cpu_pct": thr["loadgen_cpu"], "ws_hold": max([w["requested"] for w in ws_hold] or [0])}},
        "environment": env, "targets": impl_targets(smeta, bmeta) + m5_targets(d), "cases": cases,
    }
    if (d / "raw_archive.json").is_file():
        doc["run"]["raw_archive"] = lgc.loads((d / "raw_archive.json").read_text(encoding="utf-8"))
    side = {"ws_hold": ws_hold, "m1p_unsaturated_reference": unsat_open, "parity": smeta["parity"], "ext": ext, "m5_rows": m5rows, "perf": [p for p in sm["PERF"] if isinstance(p, dict)],
            "build_profile": {k: v for k, v in (bmeta.get("dump") or {}).items() if k != "schema"} or None, "limits_note": bmeta.get("limits_note"), "server_topology": smeta.get("lscpu_topology")}
    text = json.dumps(dict(doc, extensions=side), ensure_ascii=False, indent=1) + "\n"
    for pat in LEAK:
        if pat.search(text):
            raise Fail("出力に機密らしい文字列が混入している（%s）。出力しない" % pat.pattern[:30])
    write_atomic(out, json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
    write_atomic(ext_out, json.dumps(side, ensure_ascii=False, indent=1) + "\n")


# --- render ---------------------------------------------------------------------------------


def fmt(v, nd=0):
    return "-" if v is None else ("%.*f" % (nd, v))


def render(doc, side):
    md = lgc.md
    L = ["# 全比較実装のベースライン（M1・M1'・M5、%s）" % md(doc["run"]["id"]), "",
         "> 数値は結果 JSON（`.json` が正本、補助は `.ext.json`）から `baseline-2host.sh render` で生成した。同日・同 VM 組の相対比較としてだけ読む。", ""]
    cases = {c["id"]: c for c in doc["cases"]}
    m1 = [c for c in doc["cases"] if c["metric"] == "M1" and c["id"].startswith("m1-")]
    impls = [t["name"] for t in doc["targets"] if t["name"] in side["parity"]]
    L += ["## M1 飽和時の処理能力", "",
          "飽和 4 条件（サーバ固定 CPU の最小コア busy >= %s%%、RPS の伸び < %s%%、生成機 CPU < %s%%、エラー 0）を満たした点だけ数値を載せる。未飽和は理由を示す。" % (
              fmt(doc["harness"]["args"]["thr_server_cpu_pct"]), fmt(doc["harness"]["args"]["thr_rps_growth_pct"]), fmt(doc["harness"]["args"]["thr_loadgen_cpu_pct"])), "",
          "| 実装 | 応答 | 接続寿命 | 判定 | RPS | CPU/req（µs、マシン全体） | 固定 CPU のみ（µs） | サーバ CPU（最小コア%） | 生成機 CPU% | 未達の条件 |", "|---|---|---|---|---|---|---|---|---|---|"]
    for c in m1:
        s = c["saturation"]
        cd = s["conditions"]
        e = side["ext"].get(c["id"], {})
        r = c["result"]
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            md(c["target"]), c["axes"]["response_size"], c["axes"]["connection_lifetime"], "飽和" if s["status"] == "saturated" else "未飽和",
            fmt(r["rps"]) if r else "-", fmt(r["cpu_per_request_us"], 2) if r else "-", fmt(e.get("cpu_pinned_us_per_req"), 2) if r else "-",
            fmt(cd["server_cpu"]["value"], 1), fmt(cd["loadgen_cpu"]["value"], 1), ", ".join(s.get("unsaturated_reasons", [])) or "-"))
    L += ["", "未飽和の点の RPS と CPU/req は主張に使わない。参考の値は下の曲線に残す。", "", "### 接続数の曲線（RPS / CPU/req µs）", "",
          "| 実装 | 応答 | 接続寿命 | " + " | ".join("c=%s" % x["connections"] for x in (m1[0]["sweep"] if m1 else [])) + " |",
          "|---|---|---|" + "---|" * (len(m1[0]["sweep"]) if m1 else 0)]
    for c in m1:
        e = side["ext"].get(c["id"], {})
        cu = e.get("sweep_cpu_us") or [None] * len(c["sweep"])
        L.append("| %s | %s | %s | %s |" % (md(c["target"]), c["axes"]["response_size"], c["axes"]["connection_lifetime"],
                                          " | ".join("%s / %s" % (fmt(p["rps"]), fmt(u, 1)) for p, u in zip(c["sweep"], cu))))
    L += ["", "## M1' 開ループ（M1 の 50% / 70% / 90% の到着率）", "",
          "基準の M1 は同じセルの評価点の RPS（飽和していなければ「基準未飽和」と付ける）。p50 / p99 は CO 補正あり。", "",
          "| 実装 | 応答 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） | 基準 |", "|---|---|---|---|---|---|---|---|---|"]
    for c in doc["cases"]:
        if c["metric"] != "M1p":
            continue
        r, e = c["result"], side["ext"].get(c["id"], {})
        L.append("| %s | %s | %s | %d%% | %s | %s | %s | %s | %s |" % (
            md(c["target"]), c["axes"]["response_size"], c["axes"]["connection_lifetime"], round(r["load_fraction"] * 100), fmt(r["target_rate_rps"]),
            fmt(r["achieved_rate_rps"]), fmt(r["p50_us"]), fmt(r["p99_us"]), "飽和" if e.get("reference_saturated") else "基準未飽和"))
    unsat = side.get("m1p_unsaturated_reference") or []
    if unsat:
        L += ["", "### 基準 M1 が未飽和のセルの開ループ（参考。スキーマ上は M1p にできない）", "",
              "| 実装 | 応答 | 接続寿命 | 負荷率 | 到着率 | 達成 | p50（µs） | p99（µs） | 基準 RPS（未飽和の最大点） |", "|---|---|---|---|---|---|---|---|---|"]
        for r in unsat:
            L.append("| %s | %s | %s | %d%% | %s | %s | %s | %s | %s |" % (md(r["impl"]), SIZES[r["size"]][0], LIFES[r["life"]], round(r["load_fraction"] * 100),
                                                                         fmt(r["target_rate_rps"]), fmt(r["achieved_rate_rps"]), fmt(r["p50_us"]), fmt(r["p99_us"]), fmt(r["reference_rps"])))
    L += ["", "## perf の内訳（user / kernel）", "",
          "c3 は PMU が使えないため HW カウンタは取らない。(1) 固定 CPU の /proc/stat の内訳（M1 の評価点、%）と、(2) `perf record -e cpu-clock` のサンプルの kernel 割合（サーバプロセスのみ。softirq の一部は含まない）を示す。", "",
          "| 実装 | 応答 | 接続寿命 | user% | sys% | softirq% | irq% | steal% | idle% | perf kernel% | perf user% | 主な user 側シンボル（上位 3） |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for c in m1:
        ps = c["perf_stat"]
        e = side["ext"].get(c["id"], {})
        pf = e.get("perf") or {}
        if "cpu_breakdown_pct" not in ps:
            continue
        b = ps["cpu_breakdown_pct"]
        tops = [t for t in (pf.get("top") or []) if not is_kernel_dso(t["dso"])][:3]
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            md(c["target"]), c["axes"]["response_size"], c["axes"]["connection_lifetime"], fmt(b["user"], 1), fmt(b["sys"], 1), fmt(b["softirq"], 1),
            fmt(b["irq"], 1), fmt(b["steal"], 1), fmt(b["idle"], 1), fmt(pf.get("kernel_pct"), 1), fmt(pf.get("user_pct"), 1),
            md("; ".join("%s %.1f%%" % (t["sym"][:40], t["pct"]) for t in tops)) or "-"))
    L += ["", "プロセス単位の user / sys（µs/req、`/proc/<pid>/stat` の増分）:", "", "| 実装 | 応答 | 接続寿命 | user | sys |", "|---|---|---|---|---|"]
    for c in m1:
        e = side["ext"].get(c["id"], {})
        ps = e.get("proc_split")
        if ps:
            L.append("| %s | %s | %s | %s | %s |" % (md(c["target"]), c["axes"]["response_size"], c["axes"]["connection_lifetime"], fmt(ps["user_us_per_req"], 2), fmt(ps["sys_us_per_req"], 2)))
    L += ["", "## M5 拒否経路（サーバ VM 内 loopback、固定 CPU とコア分割）", "",
          "| 実装 | 経路 | 接続寿命 | 接続数 | RPS | CPU/req（µs） | 正常比（RPS） | 飽和 | 分母飽和 |", "|---|---|---|---|---|---|---|---|---|"]
    for r in [x for x in side["m5_rows"] if x.get("metric") == "M5"]:
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            md(r["impl"]), md(r["path"]), md(r["lifetime"]), r["connections"], fmt(r["rps"]), fmt(r.get("cpu_per_request_us"), 2), fmt(r.get("ratio_vs_healthy_rps"), 3),
            "はい" if r["saturated"] else "いいえ", "-" if r.get("denominator_saturated") is None else ("はい" if r["denominator_saturated"] else "いいえ")))
    L += ["", "「飽和」が「いいえ」の行は参考値で、主張に使わない。", "", "## 応答の同等性（実装間）", "",
          "| 実装 | /health（status / 本文 / Content-Type） | /bench/large（status / 本文 sha256 先頭 12 / ヘッダ数） | Date | 404 | 不正 400 |", "|---|---|---|---|---|---|"]
    for n in impls:
        p = side["parity"].get(n) or {}
        sm, lg = p.get("small") or {}, p.get("large") or {}
        L.append("| %s | %s / %s B / %s | %s / %s / %s | %s | %s | %s |" % (md(n), sm.get("status"), sm.get("body_bytes"), md(sm.get("content_type")), lg.get("status"),
                                                                       (lg.get("body_sha256") or "")[:12], len(lg.get("headers") or []),
                                                                       "あり" if sm.get("has_date") else "なし", p.get("not_found_status"), p.get("malformed_status")))
    L += ["", "## 設定ダンプ（AC8）", ""]
    for t in doc["targets"]:
        L.append("- %s: limits_golden=%s%s、build=%s lto=%s cgu=%s、version=%s" % (
            md(t["name"]), t["limits_golden"]["status"], "（%s）" % md(t["limits_golden"].get("reason", "")) if t["limits_golden"].get("reason") else "",
            t["build"]["profile"], t["build"]["lto"], t["build"]["codegen_units"], md(t["version"])))
    if side.get("limits_note"):
        L += ["", md(side["limits_note"])]
    env = doc["environment"]
    L += ["", "## 環境", "", "- マシン種別: server=%s / client=%s、nproc: %s / %s" % (
        md(env["machine_types"]["server"]) if isinstance(env["machine_types"]["server"], str) else "取得不可",
        md(env["machine_types"]["client"]) if isinstance(env["machine_types"]["client"], str) else "取得不可", env.get("server_nproc"), env.get("client_nproc")),
        "- サーバ固定 CPU: %s、負荷: oha %s、接続数 %s、窓 %s s（warmup %s s）x %s 回" % (doc["harness"]["args"]["server_cpus"], md(doc["harness"]["load_tool"]["version"]),
                                                                      doc["harness"]["args"]["conns"], doc["harness"]["args"]["duration_s"], doc["harness"]["args"]["warmup_s"], doc["harness"]["args"]["runs"])]
    unav = sorted(k for k, v in env.items() if isinstance(v, dict) and "unavailable" in v)
    L.append("- 取得不可の項目: %s" % (", ".join(md(x) for x in unav) if unav else "なし"))
    for w in side.get("ws_hold") or []:
        L.append("- WebSocket 保持（%s）: 指定 %s 本、保持 %s 本、失敗 %s 本、計測終了時の生存 %s 本" % (md(w["impl"]), w["requested"], w["held"], w["failed"],
                                                                               "-" if w.get("sockets_at_end") is None else w["sockets_at_end"]))
    return "\n".join(L) + "\n"


# --- main -----------------------------------------------------------------------------------


def main(argv):
    ap = argparse.ArgumentParser(prog="baseline_2host.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("serve")
    s.add_argument("--bind", required=True)
    s.add_argument("--cpus", required=True)
    s.add_argument("--bins", required=True)
    s.add_argument("--port-base", type=int, default=3200)
    s.add_argument("--ctl-port", type=int, default=3299)
    s.add_argument("--max-seconds", type=int, default=14400)
    s.add_argument("--pidfile", default=os.path.expanduser("~/baseline-serve.pid"))
    s.add_argument("--topology", default="")
    s.add_argument("--profile", action="store_true", help="制御語 PROFSTART / PROFSTOP を受けて窓ごとに perf と VM の指標を採る（イシュー #1311）")
    s.add_argument("--profile-dir", default="", help="raw の保存先（既定 $BENCH_PROFILE_DIR か ~/bench-profile。リポジトリの外の絶対パス）")
    s.add_argument("--profile-freq", type=int, default=sp.FREQ_DEFAULT)
    s.add_argument("--profile-callgraph", default="fp", choices=sp.CALLGRAPHS)
    s.add_argument("--malloc-arena-max", default=None, help="サーバの子プロセスにだけ渡す MALLOC_ARENA_MAX（1〜64、診断用。イシュー #1320）")
    d = sub.add_parser("drive")
    d.add_argument("--server-ip", required=True)
    d.add_argument("--port-base", type=int, default=3200)
    d.add_argument("--ctl-port", type=int, default=3299)
    d.add_argument("--impls", default="fandhe axum hyper actix")
    d.add_argument("--cells", default="small-ka large-ka small-rc large-rc")
    d.add_argument("--conns", default="64 128 256 512")
    d.add_argument("--duration", type=int, default=10)
    d.add_argument("--warmup", type=int, default=2)
    d.add_argument("--runs", type=int, default=3)
    d.add_argument("--open-conns", type=int, default=256)
    d.add_argument("--open-runs", type=int, default=2)
    d.add_argument("--ws-hold", type=int, default=0, help="各実装の計測中に保持する長時間 WebSocket 接続数（AC13、S1 の --ac13 サーバのみ）")
    d.add_argument("--perf-secs", type=int, default=8)
    d.add_argument("--sessions", type=int, default=0, help="判定用セッションモード（イシュー #1237）。0 で無効。実装ごとに毎回再起動して c 1 点を測るセッション数")
    d.add_argument("--profile", default=None, choices=sp.MODES,
                   help="窓ごとのプロファイル採取（既定 $BENCH_SESSION_PROFILE か off。スイープは --profile on の明示だけ。採取ありは判定に使わない）")
    d.add_argument("--restart", default="off", choices=("off", "cell"), help="スイープで実装・セルごとにサーバを再起動する（cell。既定 off は使い回し）")
    d.add_argument("--profile-tag-base", type=int, default=0, help="スイープの採取タグの通し番号の始まり（複数のスイープを 1 回の profile-compare で比べるとき重ならないようにする）")
    d.add_argument("--rounds", type=int, default=1)
    d.add_argument("--round-start", type=int, default=0)
    d.add_argument("--wait-server", type=int, default=900)
    d.add_argument("--oha", default="oha")
    b = sub.add_parser("build-info")
    b.add_argument("--repo", required=True)
    b.add_argument("--bins", required=True)
    b.add_argument("--commit", required=True)
    b.add_argument("--golden-test", choices=("pass", "fail", "skipped"), required=True)
    b.add_argument("--profile-dump", default="")
    b.add_argument("--s1", action="store_true")
    b.add_argument("--spike-bin", default="")
    b.add_argument("--workers", type=int, default=2)
    b.add_argument("--out", required=True)
    sc = sub.add_parser("setter-check")
    sc.add_argument("--golden", required=True)
    sc.add_argument("paths", nargs="+")
    a = sub.add_parser("assemble")
    a.add_argument("--run-dir", required=True)
    a.add_argument("--out", required=True)
    a.add_argument("--ext-out", required=True)
    r = sub.add_parser("render")
    r.add_argument("--input", required=True)
    ns = ap.parse_args(argv)
    try:
        if ns.cmd == "serve":
            return cmd_serve(ns)
        if ns.cmd == "drive":
            return cmd_drive(ns)
        if ns.cmd == "build-info":
            return cmd_build_info(ns)
        if ns.cmd == "setter-check":
            return cmd_setter_check(ns)
        if ns.cmd == "assemble":
            assemble(ns.run_dir, ns.out, ns.ext_out, THR)
        else:
            p = Path(ns.input)
            doc = lgc.loads(p.read_text(encoding="utf-8"))
            ext = p.with_name(p.stem + ".ext.json")
            side = lgc.loads(ext.read_text(encoding="utf-8")) if ext.is_file() else {"ext": {}, "m5_rows": [], "parity": {}}
            sys.stdout.write(render(doc, side))
    except (Fail, KeyError, ValueError, OSError) as e:
        print("エラー: %s" % (e if isinstance(e, Fail) else "%s: %s" % (type(e).__name__, e)), file=sys.stderr)
        return 2 if ns.cmd == "setter-check" else 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

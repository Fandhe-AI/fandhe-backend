#!/usr/bin/env python3
"""2 台構成 A/A の制御プロトコル（serve=サーバ VM / drive=生成機 / assemble=手元）。標準ライブラリのみ。

- 制御は固定語彙の 1 行（全体一致のみ受理、シェルへ渡さない）。bind・接続先はプライベート IPv4 と 127.0.0.1 に限る
- serve は同じ seed・arms から自分でも予定表を作り、START の idx と arm が食い違えば拒否する（取り違え検知）
- 終了コード: 0 成功 / 1 失敗（不整合・実行失敗） / 2 BLOCKED・前提エラー・使い方の誤り
- テスト用: FANDHE_BACKEND_AA_PROC_ROOT（/proc の差し替え）、AA_OHA / AA_WRK（負荷ツール）
"""

import hashlib
import hmac
import ipaddress
import json
import os
import re
import signal
import socket
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import aa_mde as base  # noqa: E402

PROC = os.environ.get("FANDHE_BACKEND_AA_PROC_ROOT", "/proc")
MAX_LINE = 256
MAX_CLIENT_OUT = 16 * 1024 * 1024
MAX_CLIENT_LINE = 64 * 1024
MAX_DURATION_S = 300  # 負荷窓の上限（serve の制御接続の無通信タイムアウト CTL_TIMEOUT_S に収める）
MAX_WARMUP_S = 60
CTL_TIMEOUT_S = 600
MAX_LONG_S = 7 * 24 * 3600  # 待機・期限系の引数の上限（1 週間）
NONCE = re.compile(r"^[0-9a-f]{8,64}$")
DATA_PORT_SPAN = 1000
VOCAB = re.compile(r"^(HELLO [0-9a-f]{8,64}|STATUS|START (\d{1,4}) ([A-Z][A-Z0-9]?) (\d{1,3}) (\d{1,5})|BEGIN (\d{1,4})|END (\d{1,4})|STOP (\d{1,4})|BYE)$")
CLK = os.sysconf("SC_CLK_TCK") if hasattr(os, "sysconf") and "SC_CLK_TCK" in os.sysconf_names else 100


class Fail(Exception):
    def __init__(self, msg, code=1):
        super().__init__(msg)
        self.code = code


ALLOWED_NETS = tuple(ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))




def allowed_ip(s):
    """許可は 127.0.0.1 と RFC1918 のホストアドレスの明示リストのみ。
    0.0.0.0・ブロードキャスト・マルチキャスト・予約・公開 IP と、各ネットワークのネットワーク/ブロードキャストアドレスは拒否する。"""
    try:
        ip = ipaddress.IPv4Address(s)
    except ValueError:
        return False
    if str(ip) != s:  # 先頭ゼロ等の非正規表記は拒否
        return False
    if ip.is_unspecified or ip.is_multicast or ip.is_reserved:
        return False
    if ip == ipaddress.IPv4Address("127.0.0.1"):
        return True
    return any(ip in n and ip not in (n.network_address, n.broadcast_address) for n in ALLOWED_NETS)


def need_ip(s, what):
    if not allowed_ip(s):
        raise Fail("%s はプライベート IPv4 か 127.0.0.1 に限る" % what, 2)


def read_text(path):
    with open(path, "r", encoding="ascii", errors="replace") as f:
        return f.read()


def proc_stat_cpu():
    f = read_text(PROC + "/stat").splitlines()[0].split()[1:9]
    return [int(x) for x in f]


def proc_stat_percpu(cpus):
    """指定 CPU の /proc/stat 行（cpuN）を {N: [8 個の jiffies]} で返す。行が無い CPU は含めない。"""
    want = {"cpu%d" % c: c for c in cpus}
    out = {}
    for line in read_text(PROC + "/stat").splitlines():
        f = line.split()
        if f and f[0] in want and len(f) >= 9:
            out[want[f[0]]] = [int(x) for x in f[1:9]]
    return out


def server_cpus(pid):
    """サーバ子プロセスが動ける CPU の一覧（taskset 固定ならその集合）。取れなければ None（記録を省く）。"""
    try:
        return sorted(os.sched_getaffinity(pid))
    except (AttributeError, OSError):
        return None


def topn_min(pct, workers):
    """busy の高い上位 N（N=ワーカ数。コア数を超えたらコア数）の最小値。ワーカ数がコア数より少ない固定でも飽和を読める。"""
    return min(sorted(pct, reverse=True)[:max(1, min(workers, len(pct)))])


def pinned_busy(a, b, workers, cpus):
    """前後の cpuN 行からコア別 busy（%）と、busy の高い上位 N（N=ワーカ数）の最小値を返す。
    busy は baseline_2host.py の window_stats と同じ定義（user・nice・system・irq・softirq の合計 / steal・iowait を含む総時間）。
    固定 CPU の行が前後のどちらかで 1 つでも欠けた、または経過が 0 なら None（残りのコアだけで飽和を判定せず、記録しない）。"""
    cores = sorted(cpus)
    if not cores or set(a) != set(cores) or set(b) != set(cores):
        return None
    pct = []
    for c in cores:
        d = [y - x for x, y in zip(a[c], b[c])]
        tot = sum(d)
        if tot <= 0:
            return None
        pct.append(100.0 * (d[0] + d[1] + d[2] + d[5] + d[6]) / tot)
    return {"pinned_busy_pct": pct, "pinned_topn_min_busy_pct": topn_min(pct, workers)}


def proc_pid_jiffies(pid):
    try:
        f = read_text("%s/%d/stat" % (PROC, pid))
    except OSError:
        if PROC == "/proc":
            raise
        f = read_text(PROC + "/0/stat")  # テスト用: 差し替え時は pid 0 の固定ファイルへ退避
    f = f.rsplit(")", 1)[1].split()
    return int(f[11]) + int(f[12])


def loadavg1():
    return float(read_text(PROC + "/loadavg").split()[0])


def boot_id_hash():
    try:
        return hashlib.sha256(read_text(PROC + "/sys/kernel/random/boot_id").strip().encode()).hexdigest()
    except OSError:
        return "unknown"


def sha_file(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for ch in iter(lambda: f.read(1 << 20), b""):
            h.update(ch)
    return h.hexdigest()


def cpu_delta(a, b):
    d = [y - x for x, y in zip(a, b)]
    tot = sum(d) or 1
    return {"busy_pct": 100.0 * (tot - d[3] - d[4]) / tot, "softirq_pct": 100.0 * (d[5] + d[6]) / tot,
            "steal_pct": 100.0 * d[7] / tot, "busy_jiffies": tot - d[3] - d[4], "total_jiffies": tot}


def check_arm_hashes(shas):
    """A/A の前提: A2 は A と同一バイナリ、B（あれば）は A と別バイナリ。満たさなければ開始しない。"""
    if "A" not in shas or "A2" not in shas:
        raise Fail("系統 A と A2 が必要（同一バイナリの A/A）", 2)
    if shas["A"] != shas["A2"]:
        raise Fail("A と A2 のバイナリのハッシュが一致しない", 2)
    if "B" in shas and shas["B"] == shas["A"]:
        raise Fail("A と B のバイナリのハッシュが一致する（別ビルドでない）", 2)


def schedule_for(seed, arms, pairs):
    doc = base.make_schedule(seed, pairs, arms)
    base.validate_schedule(doc)
    return {e["index"]: e["arm"] for e in doc["order"]}


def wait_port(ip, port, timeout=10.0):
    end = time.time() + timeout
    while time.time() < end:
        try:
            socket.create_connection((ip, port), 0.3).close()
            return True
        except OSError:
            time.sleep(0.05)
    return False


# --- serve ------------------------------------------------------------------------------------

def opts(args, spec):
    out = dict(spec)
    i = 0
    while i < len(args):
        k = args[i]
        if k not in spec or i + 1 >= len(args):
            raise Fail("不明な引数または値なし: %s" % k, 2)
        out[k] = args[i + 1]
        i += 2
    return out


def check_plan(o, ints):
    """serve・drive 共通の起動時検査（不正は終了コード 2）。
    総数は予定表の上限 base.MAX_SCHEDULE（validate_schedule と共有）以下に限る。"""
    for k in ints:
        if not (o[k].isascii() and o[k].isdigit()) or len(o[k]) > 9:
            raise Fail("%s は整数" % k, 2)
    if not 1 <= int(o["--port"]) <= 65535:
        raise Fail("--port は 1〜65535", 2)
    if not o["--seed"] or len(o["--seed"]) > 128:
        raise Fail("--seed は 1〜128 文字が必須", 2)
    arms = o["--arms"].split(",")
    if len(set(arms)) != len(arms) or not all(re.match(r"^[A-Z][A-Z0-9]?$", a) for a in arms):
        raise Fail("--arms は重複なしの系統名（大文字 1〜2 字）", 2)
    if not 1 <= int(o["--pairs"]) or int(o["--pairs"]) * len(arms) > base.MAX_SCHEDULE:
        raise Fail("--pairs × 系統数 は 1 以上 %d 以下（予定表の上限）" % base.MAX_SCHEDULE, 2)
    return arms


def serve(args):
    o = opts(args, {"--bind": "", "--port": "", "--data-port-base": "18080", "--bin-dir": "", "--seed": "",
                    "--arms": "A,A2,B", "--pairs": "", "--max-seconds": "14400", "--nonce": ""})
    need_ip(o["--bind"], "--bind")
    if not NONCE.match(o["--nonce"]):
        raise Fail("--nonce は 8〜64 桁の小文字 16 進が必須", 2)
    arms = check_plan(o, ("--port", "--data-port-base", "--pairs", "--max-seconds"))
    if not 1 <= int(o["--data-port-base"]) <= 65535 - DATA_PORT_SPAN or not 1 <= int(o["--max-seconds"]) <= MAX_LONG_S:
        raise Fail("--data-port-base または --max-seconds が範囲外", 2)
    sched = schedule_for(o["--seed"], arms, int(o["--pairs"]))
    shas = {}
    for a in arms:
        p = os.path.join(o["--bin-dir"], "arm-" + a)
        if not os.path.isfile(p) or os.path.islink(p) or not os.access(p, os.X_OK):
            raise Fail("bin/arm-%s が無い" % a, 2)
        shas[a] = sha_file(p)
    check_arm_hashes(shas)
    child = {"p": None}

    def stop_child():
        p = child["p"]
        if p is not None and p.poll() is None:
            p.terminate()
            try:
                p.wait(3)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
        child["p"] = None

    for sg in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sg, lambda *_: (stop_child(), sys.exit(130)))
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((o["--bind"], int(o["--port"])))
    srv.listen(1)
    srv.settimeout(1.0)
    deadline = time.time() + int(o["--max-seconds"])
    print("AAR-LISTEN ready", flush=True)
    begin = {}
    seen_points = set()  # (idx, workers, conns)。同一計測点の再 START（重複記録）を拒否する
    try:
        conn = None
        while conn is None:
            if time.time() > deadline:
                raise Fail("待ち受けが期限切れ")
            try:
                conn, _ = srv.accept()
            except socket.timeout:
                continue
        srv.close()  # 同時接続は 1 本だけ
        conn.settimeout(CTL_TIMEOUT_S)
        f = conn.makefile("rwb", buffering=0)
        hello = False
        bye = False
        while time.time() < deadline:
            line = f.readline(MAX_LINE + 1)
            if not line:
                break
            if len(line) > MAX_LINE or not line.endswith(b"\n"):
                raise Fail("制御行が長すぎる")
            text = line.decode("ascii", "replace").rstrip("\r\n")
            m = VOCAB.match(text)
            if not m:
                f.write(b"ERR vocab\n")
                raise Fail("語彙外の制御行")
            cmd = text.split(" ")[0]
            if not hello:
                # 最初の行は nonce 一致の HELLO のみ。不一致なら先着の別ホストでも制御を握れない
                if cmd != "HELLO" or not hmac.compare_digest(text[6:].encode(), o["--nonce"].encode()):
                    f.write(b"ERR auth\n")
                    raise Fail("HELLO の nonce が一致しない（認証失敗）")
                hello = True
                f.write(b"OK\n")
                continue
            if cmd == "HELLO":
                f.write(b"ERR order\n")
                raise Fail("HELLO の重複")
            elif cmd == "STATUS":
                f.write(("OK %.2f\n" % loadavg1()).encode())
            elif cmd == "START":
                idx, arm, workers, conns = int(m.group(2)), m.group(3), int(m.group(4)), int(m.group(5))
                if sched.get(idx) != arm or workers < 1 or not 1 <= conns <= 65535 or (idx, workers, conns) in seen_points:
                    f.write(b"ERR desync\n")
                    raise Fail("予定表と食い違う START（idx=%d arm=%s）" % (idx, arm))
                seen_points.add((idx, workers, conns))
                stop_child()
                exe = os.path.join(o["--bin-dir"], "arm-" + arm)
                if os.path.islink(exe) or sha_file(exe) != shas[arm]:
                    f.write(b"ERR binary\n")
                    raise Fail("系統 %s のバイナリが起動時から変わった（または symlink）" % arm, 2)
                port = int(o["--data-port-base"]) + idx % DATA_PORT_SPAN
                env = dict(os.environ, BIND_ADDR="%s:%d" % (o["--bind"], port),
                           TOKIO_WORKER_THREADS=str(workers), PROBE_WORKERS=str(workers))
                child["p"] = subprocess.Popen([exe], env=env,
                                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                if not wait_port(o["--bind"], port):
                    f.write(b"ERR start\n")
                    raise Fail("サーバが起動しない")
                begin[idx] = {"arm": arm, "workers": workers, "conns": conns, "sha": shas[arm], "port": port}
                f.write(("READY %d %d %s\n" % (idx, port, shas[arm])).encode())
            elif cmd == "BEGIN":
                idx = int(m.group(6))
                if idx not in begin or child["p"] is None:
                    f.write(b"ERR order\n")
                    raise Fail("START なしの BEGIN")
                cpus = server_cpus(child["p"].pid)
                begin[idx].update(j0=proc_pid_jiffies(child["p"].pid), c0=proc_stat_cpu(), t0=time.time(),
                                  cpus=cpus, pc0=proc_stat_percpu(cpus) if cpus else None)
                f.write(b"OK\n")
            elif cmd == "END":
                idx = int(m.group(7))
                b = begin.get(idx)
                if not b or "j0" not in b or child["p"] is None:
                    f.write(b"ERR order\n")
                    raise Fail("BEGIN なしの END")
                wall = time.time() - b["t0"]
                jj = proc_pid_jiffies(child["p"].pid) - b["j0"]
                d = cpu_delta(b["c0"], proc_stat_cpu())
                rec = {"idx": idx, "arm": b["arm"], "sha256": b["sha"], "workers": b["workers"], "conns": b["conns"],
                       "server_jiffies": jj, "wall_s": wall, "busy_pct": d["busy_pct"],
                       "busy_jiffies": d["busy_jiffies"], "softirq_pct": d["softirq_pct"], "steal_pct": d["steal_pct"],
                       "worker_util": (jj / CLK / wall) / b["workers"] if wall > 0 else 0.0}
                if b.get("pc0"):
                    pb = pinned_busy(b["pc0"], proc_stat_percpu(b["cpus"]), b["workers"], b["cpus"])
                    if pb:
                        rec.update(pb)
                print("AAR-SESSION " + json.dumps(rec, sort_keys=True), flush=True)
                f.write(("OK " + json.dumps(rec, sort_keys=True) + "\n").encode())
            elif cmd == "STOP":
                stop_child()
                f.write(b"OK\n")
            elif cmd == "BYE":
                f.write(b"OK\n")
                bye = True
                break
        if not bye:
            raise Fail("BYE を受けずに終了した（期限切れまたは切断）")
    finally:
        stop_child()
    return 0


# --- drive ------------------------------------------------------------------------------------

class Ctl:
    def __init__(self, ip, port):
        self.s = socket.create_connection((ip, port), 10)
        self.s.settimeout(120)
        self.f = self.s.makefile("rwb", buffering=0)

    def ask(self, line):
        self.f.write((line + "\n").encode())
        r = self.f.readline(MAX_CLIENT_LINE).decode("ascii", "replace").strip()
        if r.startswith("ERR"):
            raise Fail("サーバが拒否: %s（%s）" % (r, line.split(" ")[0]))
        if not r:
            raise Fail("サーバが切断した")
        return r


def quiesce(ctl, load_max, wait_s):
    end = time.time() + wait_s
    while True:
        st = ctl.ask("STATUS").split()
        if loadavg1() <= load_max and float(st[1]) <= load_max:
            return True
        if time.time() > end:
            return False
        time.sleep(1)


def run_tool(tool, ip, port, conns, dur, warm, rate, depth, stage="measure"):
    """stage=warm はウォームアップのみ、measure は本計測のみ（BEGIN/END の窓に warm を入れない）。"""
    url = "http://%s:%d/health" % (ip, port)
    oha, wrk = os.environ.get("AA_OHA", "oha"), os.environ.get("AA_WRK", "wrk")
    out = {}

    def sh(cmd, extra=None, tmo=None):
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=tmo or dur + warm + 60,
                           env=dict(os.environ, **(extra or {})))
        if r.returncode != 0:
            raise Fail("負荷ツールが失敗: %s" % os.path.basename(cmd[0]))
        return r.stdout

    if tool in ("closed", "open"):
        if stage == "warm":
            if warm:
                sh([oha, "-z", "%ds" % warm, "-c", str(conns), "--no-tui", "--output-format", "json", url])
            return {}
        cmd = [oha, "-z", "%ds" % dur, "-c", str(conns), "--no-tui", "--output-format", "json"]
        if tool == "open":
            cmd += ["-q", str(rate), "--latency-correction"]
        j = json.loads(sh(cmd + [url]))
        sc = j.get("statusCodeDistribution") or {}
        reqs = sum(sc.values())
        bad = sum(v for k, v in sc.items() if not k.startswith("2")) + sum(
            v for k, v in (j.get("errorDistribution") or {}).items() if "deadline" not in k)
        p99 = (j.get("latencyPercentiles") or {}).get("p99")
        out = {"requests": reqs, "bad": bad, "rps": j["summary"]["requestsPerSec"],
               "p99_ms": None if p99 is None else p99 * 1000}
        if tool == "open":
            out["rate_ratio"] = out["rps"] / rate
    else:
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pipeline.lua")
        if stage == "warm":
            if warm:
                sh([wrk, "-t1", "-c", str(conns), "-d", "%ds" % warm, "-s", script, url], {"PIPELINE_DEPTH": str(depth)})
            return {}
        txt = sh([wrk, "-t2", "-c", str(conns), "-d", "%ds" % dur, "-s", script, url], {"PIPELINE_DEPTH": str(depth)})
        mr = re.search(r"Requests/sec:\s+([0-9.]+)", txt)
        mt = re.search(r"(\d+) requests in", txt)
        if not mr or not mt:
            raise Fail("wrk の出力を解釈できない")
        bad = sum(int(x) for x in re.findall(r"Non-2xx or 3xx responses:\s+(\d+)", txt))
        for se in re.findall(r"Socket errors:(.*)", txt):
            bad += sum(int(x) for x in re.findall(r"\w+\s+(\d+)", se))
        out = {"requests": int(mt.group(1)), "bad": bad, "rps": float(mr.group(1)), "p99_ms": None}
    return out


def drive(args):
    o = opts(args, {"--server": "", "--port": "", "--seed": "", "--arms": "A,A2,B",
                    "--pairs": "", "--points": "1x256", "--tool": "closed", "--duration": "10", "--warmup": "2",
                    "--open-rate": "", "--deadline-s": "12000", "--load1-max": "1.0",
                    "--quiesce-wait": "120", "--max-sessions": "100000", "--nonce": "", "--pipeline-depth": "16"})
    need_ip(o["--server"], "--server")
    if not NONCE.match(o["--nonce"]):
        raise Fail("--nonce は 8〜64 桁の小文字 16 進が必須", 2)
    arms = check_plan(o, ("--port", "--pairs", "--duration", "--warmup", "--pipeline-depth", "--deadline-s",
                          "--quiesce-wait", "--max-sessions"))
    try:
        if not 0 < float(o["--load1-max"]) < 1e6:
            raise ValueError
    except ValueError:
        raise Fail("--load1-max は正の数", 2)
    if not 1 <= int(o["--deadline-s"]) <= MAX_LONG_S or int(o["--quiesce-wait"]) > MAX_LONG_S:
        raise Fail("--deadline-s は 1〜%d、--quiesce-wait は 0〜%d" % (MAX_LONG_S, MAX_LONG_S), 2)
    if not 1 <= int(o["--duration"]) <= MAX_DURATION_S or int(o["--warmup"]) > MAX_WARMUP_S:
        raise Fail("--duration は 1〜%d 秒、--warmup は 0〜%d 秒" % (MAX_DURATION_S, MAX_WARMUP_S), 2)
    if not 1 <= int(o["--pipeline-depth"]) <= 1024:
        raise Fail("--pipeline-depth は 1〜1024", 2)
    if o["--tool"] not in ("closed", "open", "pipeline"):
        raise Fail("--tool は closed|open|pipeline", 2)
    if o["--tool"] == "open" and not (o["--open-rate"].isascii() and o["--open-rate"].isdigit() and 1 <= int(o["--open-rate"]) <= 10**7):
        raise Fail("開ループは --open-rate（1〜10000000 の整数）が必須", 2)
    pts = []
    for tok in o["--points"].split():
        m = re.match(r"^(\d{1,2})x(\d{1,5})$", tok)
        if not m:
            raise Fail("--points は <workers>x<conns> の空白区切り", 2)
        if not (1 <= int(m.group(1)) <= 64 and 1 <= int(m.group(2)) <= 65535):
            raise Fail("--points の workers は 1〜64、conns は 1〜65535", 2)
        pts.append((int(m.group(1)), int(m.group(2))))
    if not pts:
        raise Fail("--points が空", 2)
    sched = schedule_for(o["--seed"], arms, int(o["--pairs"]))
    t_start = time.time()
    deadline = t_start + int(o["--deadline-s"])
    ctl = Ctl(o["--server"], int(o["--port"]))
    ctl.ask("HELLO " + o["--nonce"])
    meta = {"topology": "two-host", "tool": o["--tool"], "client_boot_id_sha256": boot_id_hash(),
            "points": ["%dx%d" % p for p in pts], "duration_s": int(o["--duration"]), "warmup_s": int(o["--warmup"]),
            "seed": o["--seed"], "arms": arms, "sessions_per_arm": int(o["--pairs"]),
            "quiesce_load1_max": float(o["--load1-max"])}
    if o["--tool"] == "open":
        meta["open_rate"] = int(o["--open-rate"])
    if o["--tool"] == "pipeline":
        meta["pipeline_depth"] = int(o["--pipeline-depth"])
    print("AAR-META " + json.dumps(meta, sort_keys=True), flush=True)
    per = int(o["--duration"]) + int(o["--warmup"]) + 8
    done = 0
    try:
        for idx in sorted(sched):
            if done >= int(o["--max-sessions"]):
                break
            if time.time() + per * len(pts) + 600 > deadline:
                print("AAR-STOP deadline %d" % idx, flush=True)
                break
            arm = sched[idx]
            points = []
            for (w, c) in pts:
                if not quiesce(ctl, float(o["--load1-max"]), int(o["--quiesce-wait"])):
                    print("AAR-STOP blocked %d" % idx, flush=True)
                    raise Fail("静穏を確認できない（BLOCKED）", 2)
                ready = ctl.ask("START %d %s %d %d" % (idx, arm, w, c)).split()
                if ready[0] != "READY" or int(ready[1]) != idx:
                    raise Fail("READY が不正")
                run_tool(o["--tool"], o["--server"], int(ready[2]), c, int(o["--duration"]), int(o["--warmup"]),
                         int(o["--open-rate"] or 0), int(o["--pipeline-depth"]), "warm")
                c0 = proc_stat_cpu()
                ctl.ask("BEGIN %d" % idx)
                res = run_tool(o["--tool"], o["--server"], int(ready[2]), c, int(o["--duration"]), int(o["--warmup"]),
                               int(o["--open-rate"] or 0), int(o["--pipeline-depth"]))
                srv = json.loads(ctl.ask("END %d" % idx)[3:])
                lg = cpu_delta(c0, proc_stat_cpu())
                ctl.ask("STOP %d" % idx)
                reqs = res["requests"]
                valid = reqs > 0 and res["bad"] == 0
                pt = {"workers": w, "conns": c, "tool": o["--tool"], "valid": valid,
                      "worker_util": srv["worker_util"], "rps": res["rps"],
                      "loadgen_busy_pct": lg["busy_pct"],
                      "machine": {"busy_pct": srv["busy_pct"], "softirq_pct": srv["softirq_pct"], "steal_pct": srv["steal_pct"]}}
                for k in ("pinned_busy_pct", "pinned_topn_min_busy_pct"):
                    if k in srv:
                        pt[k] = srv[k]
                if not valid:
                    pt["invalid_reason"] = "要求 0 件または非 2xx あり"
                if reqs > 0:
                    pt["server_cpu_us_per_req"] = srv["server_jiffies"] * 1e6 / CLK / reqs
                    pt["machine_cpu_us_per_req"] = srv["busy_jiffies"] * 1e6 / CLK / reqs
                if res.get("p99_ms") is not None:
                    pt["p99_ms"] = res["p99_ms"]
                if "rate_ratio" in res:
                    pt["rate_ratio"] = res["rate_ratio"]
                if srv["idx"] != idx or srv["arm"] != arm or srv["workers"] != w or srv["conns"] != c:
                    raise Fail("END の応答が計測点（idx=%d workers=%d conns=%d）と食い違う" % (idx, w, c))
                points.append({"__srv": {"sha256": srv["sha256"], "arm": srv["arm"], "idx": srv["idx"],
                                         "workers": srv["workers"], "conns": srv["conns"]}, **pt})
            print("AAR-SESSION " + json.dumps({"session": idx, "arm": arm, "order_index": idx, "points": points},
                                              sort_keys=True), flush=True)
            done += 1
    finally:
        try:
            ctl.ask("BYE")
        except (Fail, OSError):
            pass
    return 0


# --- assemble ---------------------------------------------------------------------------------

def parse_aar(path, what):
    if os.path.getsize(path) > MAX_CLIENT_OUT:
        raise Fail("%s が 16 MiB を超える" % what)
    metas, sess, stops = [], [], []
    with open(path, "r", encoding="utf-8", errors="replace") as f:
        for line in f:
            if len(line) > MAX_CLIENT_LINE:
                raise Fail("%s に長すぎる行" % what)
            if line.startswith("AAR-META "):
                metas.append(base.parse_json(line[9:]))
            elif line.startswith("AAR-SESSION "):
                sess.append(base.parse_json(line[12:]))
            elif line.startswith("AAR-STOP"):
                m = STOP_LINE.match(line.rstrip("\n"))
                if not m:
                    raise Fail("%s に不正な AAR-STOP 行" % what)
                stops.append((m.group(1), int(m.group(2))))
    return metas, sess, stops


STOP_LINE = re.compile(r"^AAR-STOP (blocked|deadline) (\d{1,4})$")
IP_LIKE = re.compile(r"\b\d{1,3}(\.\d{1,3}){3}\b")


def check_meta(meta):
    """AAR-META は外部入力。make_schedule へ渡す前に型・上限・系統名を検査する。"""
    if not isinstance(meta, dict):
        raise Fail("AAR-META が object でない")
    spa, arms = meta.get("sessions_per_arm"), meta.get("arms")
    if not base.is_int(spa) or not 1 <= spa <= base.MAX_SCHEDULE:
        raise Fail("AAR-META の sessions_per_arm が不正")
    if not isinstance(arms, list) or not 1 <= len(arms) <= 8 or len(set(arms)) != len(arms) \
            or not all(isinstance(a, str) and base.ARM_RE.match(a) for a in arms):
        raise Fail("AAR-META の arms が不正")
    if spa * len(arms) > base.MAX_SCHEDULE:
        raise Fail("AAR-META の予定表が上限を超える")
    if not isinstance(meta.get("seed"), str) or not 1 <= len(meta["seed"]) <= 128:
        raise Fail("AAR-META の seed が不正")
    for k in ("tool", "client_boot_id_sha256"):
        if not isinstance(meta.get(k), str):
            raise Fail("AAR-META の %s が不正" % k)
    for k in ("duration_s", "warmup_s", "open_rate", "pipeline_depth"):
        if k in meta and (not base.is_int(meta[k]) or meta[k] < 0):
            raise Fail("AAR-META の %s が不正" % k)
    if not isinstance(meta.get("points"), list) or not all(isinstance(x, str) for x in meta["points"]):
        raise Fail("AAR-META の points が不正")
    q = meta.get("quiesce_load1_max")
    if isinstance(q, bool) or not isinstance(q, (int, float)) or not 0 < q < 1e6:
        raise Fail("AAR-META の quiesce_load1_max が不正")


def assemble(args):
    o = opts(args, {"--client-out": "", "--server-log": "", "--run-dir": "", "--server-boot-id": "unknown"})
    for k in ("--client-out", "--server-log"):
        if not os.path.isfile(o[k]):
            raise Fail("%s が無い" % k, 2)
    if not re.match(r"^[0-9a-f]{64}$|^unknown$", o["--server-boot-id"]):
        raise Fail("--server-boot-id は 64 桁の小文字 16 進または unknown", 2)
    rd = o["--run-dir"]
    if not rd or ".." in rd or os.path.islink(rd):
        raise Fail("--run-dir が不正（空・.. を含む・symlink）", 2)
    # run は新規ディレクトリのみ（既存の成果物を黙って上書きしない）
    if os.path.lexists(rd) and (not os.path.isdir(rd) or os.listdir(rd)):
        raise Fail("--run-dir は存在しないか空のディレクトリに限る", 2)
    metas, csess, stops = parse_aar(o["--client-out"], "client.out")
    _, ssess, sstops = parse_aar(o["--server-log"], "server.log")
    if sstops:
        raise Fail("server.log に AAR-STOP 行がある")
    if len(stops) > 1:
        raise Fail("client.out に AAR-STOP 行が複数ある")
    if len(metas) != 1:
        raise Fail("AAR-META がちょうど 1 件必要")
    meta = metas[0]
    check_meta(meta)
    # 計測点（idx, workers, conns）単位で client とサーバ記録を一対一で消費する。欠落・重複・不一致は拒否
    srv = {}
    for r in ssess:
        if not all(base.is_int(r.get(k)) for k in ("idx", "workers", "conns")) or not isinstance(r.get("arm"), str) \
                or not isinstance(r.get("sha256"), str):
            raise Fail("server.log の記録に idx/workers/conns/arm/sha256 が揃っていない")
        key = (r["idx"], r["workers"], r["conns"])
        if key in srv:
            raise Fail("server.log に同一計測点の記録が重複（idx=%d workers=%d conns=%d）" % key)
        srv[key] = r
    out_sessions = []
    for s in csess:
        pts = []
        for p in s["points"]:
            tag = p.pop("__srv")
            if not base.is_int(p.get("workers")) or not base.is_int(p.get("conns")):
                raise Fail("セッション %d: 計測点に workers/conns が無い" % s["session"])
            key = (s["session"], p["workers"], p["conns"])
            r = srv.pop(key, None)
            if r is None:
                raise Fail("セッション %d: workers=%d conns=%d の server.log 記録が無い（欠落または重複）" % key)
            if (tag.get("idx"), tag.get("arm"), tag.get("workers"), tag.get("conns")) != (key[0], s["arm"], key[1], key[2]) \
                    or r["arm"] != s["arm"] or r["sha256"] != tag.get("sha256"):
                raise Fail("セッション %d: workers=%d conns=%d の idx/arm/sha256 が突き合わない" % key)
            pts.append(p)
        out_sessions.append({**s, "points": pts})
    # 停止（BLOCKED・期限）の記録。停止時に進行中だったセッションの途中計測点のサーバ記録だけは余りとして許す
    full = base.make_schedule(meta["seed"], meta["sessions_per_arm"], meta["arms"])
    base.validate_schedule(full)
    sched = {e["index"]: e["arm"] for e in full["order"]}
    seen_sessions = set()
    for s in out_sessions:
        if not base.is_int(s.get("session")) or sched.get(s["session"]) != s.get("arm") or s["session"] in seen_sessions:
            raise Fail("client のセッション %s が予定表（seed・arms・件数）と食い違う、または重複" % s.get("session"))
        seen_sessions.add(s["session"])
    stop = None
    if stops:
        stop = {"reason": stops[0][0], "session": stops[0][1]}
        if stop["session"] not in sched or any(s["session"] == stop["session"] for s in out_sessions):
            raise Fail("AAR-STOP のセッション番号が不正（予定表の外、または記録済み）")
        srv = {k: v for k, v in srv.items() if k[0] != stop["session"]}
    if srv:
        k = sorted(srv)[0]
        raise Fail("server.log に client 側に対応のない記録が残る（idx=%d workers=%d conns=%d ほか %d 件）" % (k + (len(srv),)))
    shas = {}
    for r in ssess:
        if shas.setdefault(r["arm"], r["sha256"]) != r["sha256"]:
            raise Fail("系統 %s の sha256 が途中で変わった" % r["arm"])
    try:
        check_arm_hashes(shas)
    except Fail as e:
        raise Fail("server.log: %s" % e)
    text = json.dumps(out_sessions)
    if IP_LIKE.search(text) or IP_LIKE.search(json.dumps(meta)):
        raise Fail("出力に IP アドレスが混入している（fail-closed）")
    os.makedirs(os.path.join(rd, "bin"), exist_ok=True)
    with open(os.path.join(rd, "sessions.jsonl"), "w") as f:
        for s in sorted(out_sessions, key=lambda x: x["session"]):
            f.write(json.dumps(s, sort_keys=True) + "\n")
    with open(os.path.join(rd, "schedule.json"), "w") as f:
        f.write(base.dump(full))
    meta_doc = {"harness": {"topology": "two-host", "tool": meta["tool"], "seed": meta["seed"], "arms": meta["arms"],
                            "sessions_per_arm": meta["sessions_per_arm"], "points": meta["points"],
                            "client_boot_id_sha256": meta["client_boot_id_sha256"],
                            "server_boot_id_sha256": o["--server-boot-id"], "duration_s": meta["duration_s"],
                            "warmup_s": meta["warmup_s"],
                            **({"stop_reason": stop["reason"], "stop_session": stop["session"]} if stop else {}),
                            **{k: meta[k] for k in ("open_rate", "pipeline_depth") if k in meta}},
                "environment": {"binary_sha256_by_arm": shas, "quiesce_load1_max": meta["quiesce_load1_max"]},
                "schedule": {"file": "schedule.json"}}
    base.check_strings(meta_doc)
    # BLOCKED の件数と理由は blocked.jsonl へ残す（analyze が件数を blocked_sessions へ反映する）
    if stop and stop["reason"] == "blocked":
        with open(os.path.join(rd, "blocked.jsonl"), "w") as f:
            f.write(json.dumps({"session": stop["session"], "arm": sched[stop["session"]], "blocked": True,
                                "reason": "quiesce", "points": []}, sort_keys=True) + "\n")
    with open(os.path.join(rd, "meta.json"), "w") as f:
        f.write(base.dump(meta_doc))
    print("assemble: %d セッション" % len(out_sessions), file=sys.stderr)
    return 0


def main(argv):
    try:
        if len(argv) < 2 or argv[1] not in ("serve", "drive", "assemble"):
            sys.stderr.write("使い方: aa_remote.py serve|drive|assemble ...\n")
            return 2
        return {"serve": serve, "drive": drive, "assemble": assemble}[argv[1]](argv[2:])
    except Fail as e:
        sys.stderr.write("エラー: %s\n" % e)
        return e.code
    except (base.InputError, OSError, ValueError, KeyError, subprocess.TimeoutExpired) as e:
        sys.stderr.write("エラー: %s\n" % e)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))

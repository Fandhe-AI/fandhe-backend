#!/usr/bin/env python3
"""セッション別プロファイル（イシュー #1311）。計測窓の間だけ perf と VM の指標を採り、オフラインで畳んで集計する。標準ライブラリのみ。

- 採取（serve 内）: `SessionProfiler`。制御語 `PROFSTART`/`PROFSTOP` で窓の前後に呼ぶ。失敗しても計測は止めず「未取得」と記録する
- 畳み込み（計測の外）: `fold`。`perf script` の出力をスタックの畳み込みと集計 JSON にする
- 集計（手元）: `summary`。匿名化した JSON / Markdown を出す
- raw（perf.data・pid・perf の argv）はサーバ VM のリポジトリ外にだけ置く。回収・集計の対象は匿名化したものだけ
- 入口は benches/baseline-2host.sh の profile-fold / profile-pack / profile-summary
"""

import argparse
import gzip
import hashlib
import io
import json
import os
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tarfile
import threading
import time
from pathlib import Path

SCHEMA = "session-profile/v1"
IMPL_RE = re.compile(r"[a-z][a-z0-9-]{2,13}")
TAG_RE = re.compile(r"[a-z0-9-]{1,40}")
CTL_RE = re.compile(r"PROF(START|STOP) ([a-z][a-z0-9-]{2,13}) ([a-z0-9-]{1,40})")
FREQ_MIN, FREQ_MAX, FREQ_DEFAULT = 1, 4999, 499
CALLGRAPHS = ("fp", "dwarf")
MODES = ("off", "on", "ab")
MAX_WINDOW_S = 120
MIN_FREE_BYTES = 2 << 30
STOP_WAIT_S = 10
FOLD_TIMEOUT_S = 120
FOLD_MAX_LINES = 5_000_000
TOP_SELF = 60
SOFTIRQS = ("NET_RX", "NET_TX", "TIMER", "SCHED", "RCU")
NIC_RE = re.compile(r"virtio|gve|eth|ens|mlx|ena", re.I)
KTHREAD_PREFIX = ("ksoftirqd/", "kworker/", "rcu_", "migration/")
USER_BRACKETED = ("[vdso]", "[vsyscall]", "[heap]", "[stack]", "[anon]", "[uprobes]")
MIN_AB = 5


class ProfileError(Exception):
    pass


def is_kernel_dso(name):
    """perf の dso 名がカーネル側か。カーネル本体（`[kernel.kallsyms]`）に加え、モジュール（`[gve]` や `*.ko`）も含める。"""
    n = str(name)
    if n.startswith("[kernel") or n.endswith(".ko") or ".ko." in n:
        return True
    return n.startswith("[") and n.endswith("]") and n not in USER_BRACKETED


# --- 検証 ----------------------------------------------------------------------------------


def resolve_mode(arg, environ):
    """drive の `--profile`。未指定なら環境変数 BENCH_SESSION_PROFILE、無ければ off。不正値は ProfileError。"""
    v = arg if arg is not None else environ.get("BENCH_SESSION_PROFILE", "off")
    if v not in MODES:
        raise ProfileError("--profile / BENCH_SESSION_PROFILE は off・on・ab のいずれか")
    return v


def check_freq(v):
    if not isinstance(v, int) or isinstance(v, bool) or not FREQ_MIN <= v <= FREQ_MAX:
        raise ProfileError("--profile-freq は %d〜%d" % (FREQ_MIN, FREQ_MAX))
    return v


def check_callgraph(v):
    if v not in CALLGRAPHS:
        raise ProfileError("--profile-callgraph は fp か dwarf")
    return v


def profile_dir_ok(path, repo_root=None):
    """保存先の検査。絶対パス・`..` なし・symlink 不可・リポジトリ配下は拒否。通れば正規化した文字列を返す。"""
    p = str(path)
    if not os.path.isabs(p) or ".." in Path(p).parts:
        raise ProfileError("--profile-dir は `..` を含まない絶対パス")
    cur = Path("/")
    for part in Path(p).parts[1:]:
        cur = cur / part
        if cur.is_symlink():
            raise ProfileError("--profile-dir に symlink は使えない")
    root = Path(repo_root) if repo_root else Path(__file__).resolve().parents[2]
    try:
        Path(p).resolve().relative_to(root.resolve())
        raise ProfileError("--profile-dir はリポジトリの外にする")
    except ValueError:
        pass
    return p


# --- 匿名化 --------------------------------------------------------------------------------

# 英字・アンダースコアに隣接する IPv4 も拾うため、境界は数字だけで切る
IP_PATTERN = r"(?<![0-9])\d{1,3}(?:\.\d{1,3}){3}(?![0-9])"
_IP = re.compile(IP_PATTERN)
_PATH = re.compile(r"(?:/[A-Za-z0-9_.@+~-]+){2,}/?")


def clean_irq_name(s):
    s = str(s).split("@pci:")[0].strip()
    return re.sub(r"[^A-Za-z0-9_.:-]", "?", s)[:60]


def anon_text(s, limit=160):
    """出力に入れる文字列から IPv4 とパスを除く（パスはベース名へ）。"""
    t = _IP.sub("<ip>", str(s))
    t = _PATH.sub(lambda m: m.group(0).rstrip("/").rsplit("/", 1)[-1], t)
    return t[:limit]


def anon_walk(o):
    if isinstance(o, str):
        return anon_text(o, 400)
    if isinstance(o, list):
        return [anon_walk(x) for x in o]
    if isinstance(o, dict):
        return {anon_text(k, 80): anon_walk(v) for k, v in o.items()}
    return o


# --- /proc のスナップショットと差分 ----------------------------------------------------------


def parse_stat_ext(text):
    """{'cpu': {名前: (user nice system idle iowait irq softirq steal)}, 'ctxt': int}。"""
    cpu, ctxt = {}, None
    for line in text.splitlines():
        p = line.split()
        if not p:
            continue
        if re.fullmatch(r"cpu[0-9]*", p[0]) and len(p) >= 9:
            cpu[p[0]] = tuple(int(x) for x in p[1:9])
        elif p[0] == "ctxt":
            ctxt = int(p[1])
    if "cpu" not in cpu or ctxt is None:
        raise ValueError("cpu / ctxt 行が無い")
    return {"cpu": cpu, "ctxt": ctxt}


def parse_softirqs(text):
    """{種別: [CPU ごとの回数]}（SOFTIRQS の種別だけ）。"""
    lines = text.splitlines()
    if not lines or not lines[0].split():
        raise ValueError("ヘッダが無い")
    n = len(lines[0].split())
    out = {}
    for line in lines[1:]:
        p = line.split()
        if p and p[0].rstrip(":") in SOFTIRQS and len(p) >= n + 1:
            out[p[0].rstrip(":")] = [int(x) for x in p[1:n + 1]]
    if not out:
        raise ValueError("対象の softirq が無い")
    return out


def parse_interrupts(text):
    """NIC らしい IRQ の {匿名化した名前: [CPU ごとの回数]}。"""
    lines = text.splitlines()
    if not lines:
        raise ValueError("空")
    n = len(lines[0].split())
    out = {}
    for line in lines[1:]:
        p = line.split()
        if len(p) <= n + 1 or not p[0].endswith(":"):
            continue
        try:
            counts = [int(x) for x in p[1:n + 1]]
        except ValueError:
            continue
        desc = " ".join(p[n + 1:])
        if NIC_RE.search(desc):
            name = clean_irq_name(p[-1])
            cur = out.get(name)
            out[name] = counts if cur is None else [a + b for a, b in zip(cur, counts)]
    return out


def task_ctxt_switches(root, pid):
    """/proc/<pid>/task/*/status の voluntary / nonvoluntary ctxt の合計。"""
    v = nv = 0
    seen = 0
    for st in Path(root, str(pid), "task").glob("*/status"):
        try:
            text = st.read_text()
        except OSError:
            continue
        for line in text.splitlines():
            if line.startswith("voluntary_ctxt_switches:"):
                v += int(line.split()[1])
                seen += 1
            elif line.startswith("nonvoluntary_ctxt_switches:"):
                nv += int(line.split()[1])
    if not seen:
        raise ValueError("task の status が読めない")
    return {"voluntary": v, "nonvoluntary": nv}


def _item(fn):
    try:
        return fn()
    except (OSError, ValueError, IndexError) as e:
        return {"unavailable": anon_text("%s: %s" % (type(e).__name__, e), 80)}


def snapshot(root, pid, clock=time.time):
    """項目単位で読む。読めない項目は {'unavailable': 理由} にして他は続ける。"""
    def rd(name):
        return Path(root, name).read_text()
    return {"t_ms": int(clock() * 1000),
            "stat": _item(lambda: parse_stat_ext(rd("stat"))),
            "softirqs": _item(lambda: parse_softirqs(rd("softirqs"))),
            "interrupts": _item(lambda: parse_interrupts(rd("interrupts"))),
            "task_ctxt": _item(lambda: task_ctxt_switches(root, pid))}


def _bad(*xs):
    return any(isinstance(x, dict) and "unavailable" in x for x in xs)


def diff(s0, s1, pinned, clk):
    """2 点の差分。pinned は固定コアの番号リスト、clk は USER_HZ。"""
    dt = max((s1["t_ms"] - s0["t_ms"]) / 1000.0, 1e-9)
    out = {"window_s": round(dt, 3), "pinned_cores": len(pinned)}
    a, b = s0["stat"], s1["stat"]
    if _bad(a, b):
        out["cpu"] = out["ctxt_per_s"] = {"unavailable": "stat"}
    else:
        names = ("user", "nice", "system", "idle", "iowait", "irq", "softirq", "steal")

        def d(key):
            return [(y - x) / clk for x, y in zip(a["cpu"][key], b["cpu"][key])]
        cpu = {}
        pk = ["cpu%d" % c for c in pinned if "cpu%d" % c in a["cpu"] and "cpu%d" % c in b["cpu"]]
        for label, vecs in (("all", [d("cpu")]), ("pinned", [d(k) for k in pk])):
            if not vecs:
                cpu[label] = {"unavailable": "固定コアの行が無い"}
                continue
            tot = [sum(v[i] for v in vecs) for i in range(8)]
            cpu[label] = {n: round(tot[i], 3) for i, n in enumerate(names)}
        out["cpu"] = cpu
        out["ctxt_per_s"] = round((b["ctxt"] - a["ctxt"]) / dt, 1)
    sa, sb = s0["softirqs"], s1["softirqs"]
    if _bad(sa, sb):
        out["softirq"] = {"unavailable": "softirqs"}
    else:
        out["softirq"] = {}
        for k in SOFTIRQS:
            if k in sa and k in sb:
                dv = [y - x for x, y in zip(sa[k], sb[k])]
                out["softirq"][k] = {"pinned": sum(dv[c] for c in pinned if c < len(dv)), "other": sum(v for i, v in enumerate(dv) if i not in pinned)}
    ia, ib = s0["interrupts"], s1["interrupts"]
    if _bad(ia, ib):
        out["nic_irq"] = {"unavailable": "interrupts"}
    else:
        pin = oth = 0
        for k in ib:
            if k in ia:
                dv = [y - x for x, y in zip(ia[k], ib[k])]
                pin += sum(dv[c] for c in pinned if c < len(dv))
                oth += sum(v for i, v in enumerate(dv) if i not in pinned)
        tot = pin + oth
        out["nic_irq"] = {"pinned": pin, "other": oth, "pinned_frac": round(pin / tot, 4) if tot else None}
    ta, tb = s0["task_ctxt"], s1["task_ctxt"]
    out["task_ctxt"] = {"unavailable": "task"} if _bad(ta, tb) else {k: tb[k] - ta[k] for k in ("voluntary", "nonvoluntary")}
    return out


# --- perf の採取 ---------------------------------------------------------------------------


def _write_private(path, text):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)


def _tail(path, n=160):
    try:
        return anon_text(Path(path).read_text(errors="replace").strip().splitlines()[-1], n)
    except (OSError, IndexError):
        return "不明"


class SessionProfiler:
    """窓ごとに 1 セッションだけ採取する。依存（which・popen・disk_usage・時計・sleep）は注入できる。"""

    def __init__(self, base_dir, run_tag, cpus, freq=FREQ_DEFAULT, callgraph="fp", proc_root="/proc", clk=100, ncpu=None, emit=None,
                 which=shutil.which, popen=subprocess.Popen, disk_usage=shutil.disk_usage, clock=time.time, sleep=time.sleep,
                 max_window_s=MAX_WINDOW_S, stop_wait_s=STOP_WAIT_S):
        self.base, self.run_tag, self.cpus = base_dir, run_tag, cpus
        self.pinned = cpus_list(cpus)
        self.freq, self.callgraph = check_freq(freq), check_callgraph(callgraph)
        self.proc_root, self.clk = proc_root, clk
        self.ncpu = ncpu or os.cpu_count() or 1
        self.emit = emit or (lambda kind, obj: None)
        self.which, self.popen, self.disk_usage, self.clock, self.sleep = which, popen, disk_usage, clock, sleep
        self.max_window_s, self.stop_wait_s = max_window_s, stop_wait_s
        self.active = None
        self.timed_out = None
        self.lock = threading.Lock()
        os.makedirs(os.path.join(base_dir, run_tag), mode=0o700, exist_ok=True)

    def argv(self, data_path):
        cmd = ["perf", "record", "-q", "-a", "-C", self.cpus, "-e", "cpu-clock", "-F", str(self.freq)]
        cmd += ["-g"] if self.callgraph == "fp" else ["--call-graph", "dwarf"]
        return cmd + ["-o", data_path]

    def _off_cpus(self):
        rest = [c for c in range(self.ncpu) if c not in self.pinned]
        return ",".join(str(c) for c in rest)

    def start(self, impl, tag, pid):
        if not IMPL_RE.fullmatch(str(impl)) or not TAG_RE.fullmatch(str(tag)):
            return {"ok": False, "reason": "不正な名前"}
        with self.lock:
            self.timed_out = None
            if self.active is not None:
                self._finish(aborted=True)
            d = os.path.join(self.base, self.run_tag, tag, impl)
            try:
                os.makedirs(os.path.dirname(d), mode=0o700, exist_ok=True)
                os.mkdir(d, 0o700)
            except OSError:
                return {"ok": False, "reason": "保存先を作れない（既存の可能性）"}
            act = {"impl": impl, "tag": tag, "pid": pid, "dir": d, "proc": None, "timeout": False, "aborted": False, "pinned_off": False,
                   "perf": {"status": "unavailable", "reason": "未開始"}, "argv": None, "timer": None, "s0": snapshot(self.proc_root, pid, self.clock),
                   "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
            self.active = act
            self._launch(act)
            # perf の取得可否に関わらず期限を張る（VM 指標の確定を PROFSTOP 不達でも保証する）
            t = threading.Timer(self.max_window_s, self._on_timeout, args=(act,))
            t.daemon = True
            act["timer"] = t
            t.start()
            if act["proc"]:
                return {"ok": True, "perf": "recording"}
            return {"ok": True, "perf": "unavailable", "reason": act["perf"].get("reason", "不明")}

    def _launch(self, act):
        if not self.which("perf"):
            act["perf"] = {"status": "unavailable", "reason": "perf が無い"}
            return
        try:
            if self.disk_usage(self.base).free < MIN_FREE_BYTES:
                act["perf"] = {"status": "unavailable", "reason": "ディスク残量が 2 GiB 未満"}
                return
        except OSError:
            act["perf"] = {"status": "unavailable", "reason": "ディスク残量を取得できない"}
            return
        data = os.path.join(act["dir"], "perf.data")
        cmd = self.argv(data)
        off = self._off_cpus()
        if off and self.which("taskset"):
            cmd = ["taskset", "-c", off] + cmd
            act["pinned_off"] = True
        act["argv"] = cmd
        errp = os.path.join(act["dir"], "perf.err")
        try:
            with open(errp, "wb") as ef:
                proc = self.popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=ef)
        except OSError as e:
            act["perf"] = {"status": "unavailable", "reason": anon_text("perf を起動できない: %s" % e.strerror, 160)}
            return
        self.sleep(0.3)
        if proc.poll() is not None:
            act["perf"] = {"status": "unavailable", "reason": anon_text("perf が即終了: " + _tail(errp), 160)}
            return
        act["proc"] = proc
        act["perf"] = {"status": "recording"}

    def _on_timeout(self, act):
        """期限到達。排他制御下で通常の停止処理（SIGINT・猶予後の kill・VM 指標の確定・未取得理由の記録）まで済ませる。"""
        with self.lock:
            if self.active is not act:
                return
            act["timeout"] = True
            pub = self._finish()
            self.timed_out = (act["impl"], act["tag"], pub)

    def _finish(self, aborted=False):
        act, self.active = self.active, None
        if act["timer"]:
            act["timer"].cancel()
        s1 = snapshot(self.proc_root, act["pid"], self.clock)
        proc = act["proc"]
        killed = False
        if proc is not None:
            if proc.poll() is None:
                try:
                    proc.send_signal(signal.SIGINT)
                except OSError:
                    pass
            try:
                proc.wait(self.stop_wait_s)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                killed = True
            data = os.path.join(act["dir"], "perf.data")
            if killed:
                act["perf"] = {"status": "unavailable", "reason": "perf が停止せず kill した"}
            elif not os.path.exists(data) or os.path.getsize(data) == 0:
                act["perf"] = {"status": "unavailable", "reason": anon_text("perf.data が無い: " + _tail(os.path.join(act["dir"], "perf.err")), 160)}
            else:
                act["perf"] = {"status": "recorded"}
                os.chmod(data, 0o600)
        act["aborted"] = aborted
        vm = diff(act["s0"], s1, self.pinned, self.clk)
        meta = {"schema": SCHEMA, "impl": act["impl"], "tag": act["tag"], "server_pid": act["pid"], "perf_argv": act["argv"], "freq": self.freq,
                "callgraph": self.callgraph, "window_s": vm["window_s"], "perf": act["perf"], "perf_pinned_off": act["pinned_off"],
                "window_timeout": act["timeout"], "aborted": aborted, "started_at": act["started"]}
        try:
            _write_private(os.path.join(act["dir"], "meta.json"), json.dumps(meta, indent=1))
            _write_private(os.path.join(act["dir"], "vm.json"), json.dumps({"schema": SCHEMA, "snap0": act["s0"], "snap1": s1, "diff": vm}, indent=1))
        except OSError:
            pass
        pub = {"impl": act["impl"], "tag": act["tag"], "perf": act["perf"], "freq": self.freq, "callgraph": self.callgraph,
               "window_s": vm["window_s"], "vm": vm}
        if act["timeout"]:
            pub["window_timeout"] = True
        if aborted:
            pub["aborted"] = True
        self.emit("PROF", pub)
        return pub

    def stop(self, impl, tag):
        with self.lock:
            a = self.active
            t = self.timed_out
            if a is None and t is not None and t[:2] == (impl, tag):
                self.timed_out = None
                return {"ok": True, "perf": t[2]["perf"]["status"]}
            if a is None or a["impl"] != impl or a["tag"] != tag:
                return {"ok": False, "reason": "対応する採取が無い"}
            pub = self._finish()
            return {"ok": True, "perf": pub["perf"]["status"]}

    def abort_all(self):
        with self.lock:
            if self.active is not None:
                self._finish(aborted=True)


def cpus_list(s):
    out = []
    for part in str(s).split(","):
        if "-" in part:
            a, b = part.split("-")
            out += list(range(int(a), int(b) + 1))
        else:
            out.append(int(part))
    return sorted(set(out))


def ctl_reply(profiler, line, get_pid):
    """制御語 PROFSTART / PROFSTOP の応答（JSON 文字列）。該当しない行は None（呼び出し側が既存の処理へ回す）。
    - 前提: get_pid(impl) は起動中の実装の pid か None
    - 無効（profiler が None）なら何もせず ok:false"""
    m = CTL_RE.fullmatch(line)
    if not m:
        return None
    if profiler is None:
        r = {"ok": False, "reason": "プロファイルは無効（serve に --profile が無い）"}
    elif m.group(1) == "START":
        pid = get_pid(m.group(2))
        r = {"ok": False, "reason": "未知の実装"} if pid is None else profiler.start(m.group(2), m.group(3), pid)
    else:
        r = profiler.stop(m.group(2), m.group(3))
    return json.dumps(r, separators=(",", ":"), ensure_ascii=False)


# --- 畳み込み（計測の外） ---------------------------------------------------------------------

_HEAD = re.compile(r"^\s*(\S.*?)\s+(\d+)\s*$")
_FRAME = re.compile(r"^\s+[0-9a-fA-F]+\s+(.*?)(?:\s+\((.*)\))?\s*$")


def frame_name(rest):
    sym = re.sub(r"\+0x[0-9a-fA-F]+$", "", rest.strip()) or "[unknown]"
    return re.sub(r"[;\s]", "_", sym)


def classify(comm, pid, server_pid):
    if server_pid is not None and pid == server_pid:
        return "server"
    if comm.startswith("swapper"):
        return "idle"
    if comm.startswith(KTHREAD_PREFIX):
        return "kthread"
    return "other"


def fold_lines(lines, server_pid, max_lines=FOLD_MAX_LINES):
    """`perf script -F comm,pid,ip,sym,dso` の出力を畳む。戻り値は (畳み込み辞書, 集計)。"""
    folded, leaf, classes = {}, {}, {}
    skipped = n = 0
    truncated = False
    cur = None  # (comm, pid, frames)

    def flush():
        if cur is None or not cur[2]:
            return
        comm, pid, frames = cur
        cls = classify(comm, pid, server_pid)
        key = ";".join([cls, re.sub(r"[;\s]", "_", comm)] + [f[0] for f in reversed(frames)])
        folded[key] = folded.get(key, 0) + 1
        classes[cls] = classes.get(cls, 0) + 1
        lk = (frames[0][0], frames[0][1], cls)
        leaf[lk] = leaf.get(lk, 0) + 1
    for line in lines:
        n += 1
        if n > max_lines:
            truncated = True
            break
        line = line.rstrip("\n")
        if not line.strip():
            flush()
            cur = None
            continue
        if line[0] != "\t":
            # タブ始まりだけがフレーム行。それ以外（comm を桁揃えした先頭空白付きヘッダを含む）はヘッダとして解釈する
            flush()
            m = _HEAD.match(line)
            cur = (m.group(1), int(m.group(2)), []) if m else None
            if not m:
                skipped += 1
            continue
        m = _FRAME.match(line)
        if cur is None or not m:
            skipped += 1
            continue
        dso = (m.group(2) or "[unknown]").rsplit("/", 1)[-1]
        cur[2].append((frame_name(m.group(1)), dso))
    flush()
    total = sum(classes.values())
    pct = {k: round(100.0 * v / total, 2) for k, v in sorted(classes.items())} if total else {}
    srv = [(k, v) for k, v in leaf.items() if k[2] == "server"]
    st = sum(v for _, v in srv)
    kern = sum(v for k, v in srv if is_kernel_dso(k[1]))
    top = sorted(leaf.items(), key=lambda kv: -kv[1])[:TOP_SELF]
    return folded, {"samples": total, "class_pct": pct,
                    "server": {"samples": st, "kernel_pct": round(100.0 * kern / st, 2) if st else None,
                               "user_pct": round(100.0 * (st - kern) / st, 2) if st else None},
                    "top_self": [{"sym": k[0], "dso": k[1], "class": k[2], "kind": "kernel" if is_kernel_dso(k[1]) else "user",
                                  "pct": round(100.0 * v / total, 2)} for k, v in top],
                    "parse_skipped": skipped, "truncated": truncated}


def fold_session(d):
    """1 セッションのディレクトリを畳み、profile.json と stacks.folded.gz を書く。失敗は fold.status=unavailable。"""
    d = Path(d)
    meta = json.loads((d / "meta.json").read_text())
    vm = json.loads((d / "vm.json").read_text()) if (d / "vm.json").is_file() else {}
    prof = {"schema": SCHEMA, "impl": meta.get("impl"), "tag": meta.get("tag"), "perf": meta.get("perf"), "freq": meta.get("freq"),
            "callgraph": meta.get("callgraph"), "window_s": meta.get("window_s"), "window_timeout": meta.get("window_timeout", False),
            "aborted": meta.get("aborted", False), "perf_pinned_off": meta.get("perf_pinned_off"), "vm": vm.get("diff")}
    data = d / "perf.data"
    if (meta.get("perf") or {}).get("status") != "recorded" or not data.is_file():
        prof["fold"] = {"status": "unavailable", "reason": "perf.data が無い（未取得）"}
    elif not shutil.which("perf"):
        prof["fold"] = {"status": "unavailable", "reason": "perf が無い"}
    else:
        try:
            p = subprocess.Popen(["perf", "script", "-i", str(data), "-F", "comm,pid,ip,sym,dso"], stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL, text=True, errors="replace")
            killed = []
            timer = threading.Timer(FOLD_TIMEOUT_S, lambda: (killed.append(1), p.kill()))
            timer.start()
            try:
                folded, agg = fold_lines(p.stdout, meta.get("server_pid"))
            finally:
                timer.cancel()
                p.stdout.close()
                rc = p.wait()
            if rc not in (0, None) and not agg["samples"]:
                raise OSError("perf script が失敗（rc=%s）" % rc)
            if not agg["samples"]:
                raise OSError("解析できたサンプルが 0 件")
            prof.update({k: agg[k] for k in ("samples", "class_pct", "server", "top_self", "parse_skipped", "truncated")})
            if killed or rc not in (0, None) or agg["truncated"]:
                # 途中で切れた・上限で打ち切った結果を完全なプロファイルとして扱わない（partial と truncated で明示）
                prof["truncated"] = True
                if killed:
                    why = "perf script が時間切れで kill された"
                elif rc not in (0, None):
                    why = "perf script が異常終了（rc=%s）" % rc
                else:
                    why = "行数上限（%d 行）で打ち切った" % FOLD_MAX_LINES
                prof["fold"] = {"status": "partial", "reason": why}
            else:
                prof["fold"] = {"status": "ok"}
            buf = io.BytesIO()
            with gzip.GzipFile(fileobj=buf, mode="wb", mtime=0) as g:
                g.write("".join("%s %d\n" % kv for kv in sorted(folded.items())).encode())
            (d / "stacks.folded.gz").write_bytes(buf.getvalue())
            os.chmod(d / "stacks.folded.gz", 0o600)
        except (OSError, ValueError) as e:
            prof["fold"] = {"status": "unavailable", "reason": anon_text("%s" % e, 160)}
    out = d / "profile.json"
    out.write_text(json.dumps(anon_walk(prof), indent=1))
    os.chmod(out, 0o600)
    return prof["fold"]["status"]


def session_dirs(run_dir):
    return sorted(p.parent for p in Path(run_dir).glob("*/*/meta.json"))


def latest_run(base):
    runs = sorted(p for p in Path(base).iterdir() if p.is_dir()) if Path(base).is_dir() else []
    if not runs:
        raise ProfileError("プロファイルの保存先に run が無い")
    return runs[-1]


def pack(run_dir, out, with_perf_data=False):
    """tar.gz に固める。既定は匿名化済みの profile.json・stacks.folded.gz・vm.json だけ（perf.data と meta.json は除く）。"""
    names = ["profile.json", "stacks.folded.gz", "vm.json"] + (["perf.data", "meta.json"] if with_perf_data else [])
    n = 0
    with tarfile.open(out, "w:gz") as tf:
        for d in session_dirs(run_dir):
            for nm in names:
                f = d / nm
                if f.is_file() and not f.is_symlink():
                    arc = "%s/%s/%s" % (d.parent.name, d.name, nm)
                    ti = tf.gettarinfo(str(f), arcname=arc)
                    ti.uid = ti.gid = 0
                    ti.uname = ti.gname = ""
                    with open(f, "rb") as fh:
                        tf.addfile(ti, fh)
                    n += 1
    return n


# --- 集計（手元） -----------------------------------------------------------------------------


def _log_lines(path, kind):
    pat = re.compile(r"^BL-%s (.*)$" % kind)
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        m = pat.match(line.rstrip())
        if m:
            try:
                yield json.loads(m.group(1))
            except ValueError:
                continue


def _med(v):
    v = [x for x in v if x is not None]
    return round(statistics.median(v), 4) if v else None


def _vm_metrics(p):
    """BL-PROF 1 件から窓あたりの指標を取り出す（読めない項目は None）。"""
    vm = p.get("vm") or {}
    w = vm.get("window_s") or p.get("window_s") or 0
    cpu = vm.get("cpu")
    pin = cpu.get("pinned") if isinstance(cpu, dict) else None
    ok = isinstance(pin, dict) and "unavailable" not in pin and w
    cores = vm.get("pinned_cores") or 1
    rate = (lambda k: round(pin[k] / (w * cores), 5)) if ok else (lambda k: None)
    nic = vm.get("nic_irq") if isinstance(vm.get("nic_irq"), dict) else {}
    si = vm.get("softirq") if isinstance(vm.get("softirq"), dict) else {}
    rx = si.get("NET_RX") if isinstance(si.get("NET_RX"), dict) else None
    ctxt = vm.get("ctxt_per_s")
    return {"steal_rate": rate("steal"), "softirq_rate": rate("softirq"), "irq_rate": rate("irq"),
            "ctxt_per_s": ctxt if isinstance(ctxt, (int, float)) else None,
            "nic_irq_pinned_frac": nic.get("pinned_frac"),
            "net_rx_pinned_per_s": round(rx["pinned"] / w, 1) if rx and w else None}


def boot_ratio(on, off, reps=2000, seed=1311):
    """中央値比 median(on)/median(off) と 90% ブートストラップ区間。どちらかが MIN_AB 未満なら insufficient。"""
    if len(on) < MIN_AB or len(off) < MIN_AB:
        return {"status": "insufficient", "n_on": len(on), "n_off": len(off)}
    rng = random.Random(seed)
    rs = []
    for _ in range(reps):
        a = statistics.median(rng.choices(on, k=len(on)))
        b = statistics.median(rng.choices(off, k=len(off)))
        if b > 0:
            rs.append(a / b)
    rs.sort()
    return {"status": "ok", "n_on": len(on), "n_off": len(off), "ratio": round(statistics.median(on) / statistics.median(off), 4),
            "lo90": round(rs[int(0.05 * len(rs))], 4), "hi90": round(rs[int(0.95 * len(rs)) - 1], 4)}


def summarize(server_logs, client_outs, profile_dir=None):
    cells = {}

    def cell(impl, c):
        return cells.setdefault((impl, c), {"recorded": 0, "unavailable": {}, "vm": {}, "rps_on": [], "rps_off": []})
    for lp in server_logs:
        for p in _log_lines(lp, "PROF"):
            tag = str(p.get("tag", ""))
            c = tag.split("-", 1)[1] if "-" in tag else tag
            e = cell(str(p.get("impl")), c)
            st = (p.get("perf") or {}).get("status")
            if st == "recorded":
                e["recorded"] += 1
            else:
                why = anon_text((p.get("perf") or {}).get("reason", "不明"), 80)
                e["unavailable"][why] = e["unavailable"].get(why, 0) + 1
            for k, v in _vm_metrics(p).items():
                e["vm"].setdefault(k, []).append(v)
    for cp in client_outs:
        for pt in _log_lines(cp, "POINT"):
            if "profiled" in pt:
                cell(str(pt.get("impl")), "%s-%s" % (pt.get("size"), pt.get("life")))["rps_on" if pt["profiled"] else "rps_off"].append(pt.get("rps"))
    out = {"schema": SCHEMA, "cells": []}
    for (impl, c), e in sorted(cells.items()):
        out["cells"].append({"impl": impl, "cell": c, "recorded": e["recorded"], "unavailable": e["unavailable"],
                             "vm_median": {k: _med(v) for k, v in sorted(e["vm"].items())},
                             "rps_ratio_on_off": boot_ratio([x for x in e["rps_on"] if x], [x for x in e["rps_off"] if x])})
    tops = []
    if profile_dir:
        for pj in sorted(Path(profile_dir).glob("**/profile.json")):
            try:
                pr = json.loads(pj.read_text())
            except ValueError:
                continue
            if (pr.get("fold") or {}).get("status") == "ok":
                tops.append({"impl": pr.get("impl"), "tag": pr.get("tag"), "class_pct": pr.get("class_pct"), "server": pr.get("server"),
                             "top_self": (pr.get("top_self") or [])[:5]})
    out["folded"] = tops
    return anon_walk(out)


def render_md(doc):
    L = ["# セッション別プロファイルの集計", "", "| 系統 | セル | 取得 | 未取得 | steal/コア | softirq/コア | irq/コア | ctxt/s | NIC irq 固定コア割合 | RPS 比（採取あり/なし） |",
         "|---|---|---|---|---|---|---|---|---|---|"]
    for c in doc["cells"]:
        v, r = c["vm_median"], c["rps_ratio_on_off"]
        rr = "insufficient（%d/%d）" % (r["n_on"], r["n_off"]) if r["status"] != "ok" else "%.3f [%.3f, %.3f]" % (r["ratio"], r["lo90"], r["hi90"])
        un = ", ".join("%s=%d" % kv for kv in sorted(c["unavailable"].items())) or "なし"
        L.append("| %s | %s | %d | %s | %s | %s | %s | %s | %s | %s |" % (c["impl"], c["cell"], c["recorded"], un, v.get("steal_rate"), v.get("softirq_rate"),
                                                                    v.get("irq_rate"), v.get("ctxt_per_s"), v.get("nic_irq_pinned_frac"), rr))
    return "\n".join(L) + "\n"


# --- CLI -----------------------------------------------------------------------------------


def main(argv):
    ap = argparse.ArgumentParser(prog="session_profile.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("fold", "pack"):
        s = sub.add_parser(name)
        s.add_argument("--dir", default=os.environ.get("BENCH_PROFILE_DIR") or os.path.expanduser("~/bench-profile"))
        s.add_argument("--run", default="", help="run-tag。省略すると最新")
        if name == "pack":
            s.add_argument("--out", required=True)
            s.add_argument("--with-perf-data", action="store_true")
    s = sub.add_parser("summary")
    s.add_argument("--server-log", action="append", default=[])
    s.add_argument("--client-out", action="append", default=[])
    s.add_argument("--profile-dir", default="")
    s.add_argument("--out", default="")
    s.add_argument("--md", action="store_true")
    ns = ap.parse_args(argv)
    try:
        if ns.cmd in ("fold", "pack"):
            profile_dir_ok(ns.dir)
            if ns.run and not re.fullmatch(r"[0-9TZ]{16}", ns.run):
                raise ProfileError("--run の形式が不正")
            run = Path(ns.dir, ns.run) if ns.run else latest_run(ns.dir)
            if ns.cmd == "fold":
                res = [fold_session(d) for d in session_dirs(run)]
                print("folded=%d ok=%d" % (len(res), res.count("ok")))
            else:
                out = ns.out
                if not os.path.isabs(out) or ".." in Path(out).parts or os.path.lexists(out):
                    raise ProfileError("--out は絶対パス・`..` なし・既存でないこと")
                n = pack(run, out, ns.with_perf_data)
                h = hashlib.sha256(Path(out).read_bytes()).hexdigest()
                print("files=%d sha256=%s" % (n, h))
        else:
            doc = summarize(ns.server_log, ns.client_out, ns.profile_dir or None)
            if ns.out:
                Path(ns.out).write_text(json.dumps(doc, indent=1, ensure_ascii=False))
            sys.stdout.write(render_md(doc) if ns.md else json.dumps(doc, indent=1, ensure_ascii=False) + "\n")
    except (ProfileError, OSError, ValueError, KeyError) as e:
        print("エラー: %s" % anon_text(e, 200), file=sys.stderr)
        return 1
    return 0


# profile_compare.py が使う公開名（挙動は上の関数と同一）
vm_metrics = _vm_metrics
log_lines = _log_lines


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

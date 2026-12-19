"""benches/lib/session_profile.py と baseline_2host.py のセッション別プロファイル配線のオフライン検査（イシュー #1311）。
perf は PATH 上の偽スクリプトで代替し、/proc は一時ディレクトリで代替する。実機・gcloud・oha は使わない。"""
import io
import json
import os
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import baseline_2host as b  # noqa: E402
import session_profile as sp  # noqa: E402

# 背景実行（`&`）では SIGINT の無視が子へ引き継がれ、偽の perf の sh が trap を設定できない
signal.signal(signal.SIGINT, signal.default_int_handler)

FAKE = {
    "ok": 'for a; do [ "$p" = -o ] && OUT=$a; p=$a; done\ntrap \'echo data >"$OUT"; exit 0\' INT\n: >"$0.ready"\nwhile :; do sleep 0.05; done\n',
    "die": 'echo "perf_event_open: Permission denied /home/u/x 10.1.2.3" >&2\nexit 1\n',
    "ignore": "trap '' INT\n: >\"$0.ready\"\nwhile :; do sleep 0.05; done\n",
}


def write_proc(root, k, pid=4242):
    """カウンタが k 倍に増える偽の /proc（4 CPU、固定コアは 1・2）。"""
    root = Path(root)
    row = lambda n: "cpu%d %d 0 %d %d 0 %d %d %d 0 0 0\n" % (n, 100 * k, 50 * k, 1000 * k, 10 * k, 20 * k, 5 * k)  # noqa: E731
    (root / "stat").write_text("cpu  %d 0 %d %d 0 %d %d %d\n" % (400 * k, 200 * k, 4000 * k, 40 * k, 80 * k, 20 * k)
                               + "".join(row(n) for n in range(4)) + "ctxt %d\n" % (1000 * k))
    (root / "softirqs").write_text("                CPU0       CPU1       CPU2       CPU3\n"
                                   "      HI:          0          0          0          0\n"
                                   "  NET_RX: %9d %9d %9d %9d\n   TIMER: %9d %9d %9d %9d\n" % ((10 * k,) * 4 + (5 * k,) * 4))
    (root / "interrupts").write_text("           CPU0       CPU1       CPU2       CPU3\n"
                                     "  24: %8d %8d %8d %8d  PCI-MSI 1048576-edge  virtio0-input.0@pci:0000:00:04.0\n"
                                     "  25: %8d %8d %8d %8d  IO-APIC  4-edge  serial\n" % ((10 * k, 20 * k, 30 * k, 40 * k) + (1,) * 4))
    t = root / str(pid) / "task" / "1"
    t.mkdir(parents=True, exist_ok=True)
    (t / "status").write_text("voluntary_ctxt_switches:\t%d\nnonvoluntary_ctxt_switches:\t%d\n" % (7 * k, 3 * k))


class Env:
    """偽の /proc・偽 perf・時計をそろえた SessionProfiler の試験環境。"""

    def __init__(self, mode="ok", perf=True, **kw):
        self.td = tempfile.TemporaryDirectory()
        t = Path(self.td.name)
        self.proc, self.base, self.bin = t / "proc", t / "prof", t / "bin"
        for d in (self.proc, self.base, self.bin):
            d.mkdir()
        os.chmod(self.base, 0o700)
        self.fake = self.bin / "perf"
        self.fake.write_text("#!/bin/sh\n" + FAKE[mode])
        self.fake.chmod(0o755)
        write_proc(self.proc, 1)
        self.cmds, self.ticks, self.emitted = [], [0.0], []

        def popen(cmd, **kwargs):
            self.cmds.append(list(cmd))
            real = cmd[cmd.index("perf") + 1:] if "perf" in cmd else cmd
            ready = Path(str(self.fake) + ".ready")
            ready.unlink(missing_ok=True)
            p = subprocess.Popen(["/bin/sh", str(self.fake)] + real, **kwargs)
            # 起動が遅くても結果が変わらないよう、trap の設定（die は終了）まで待つ。先に SIGINT が届くとデータを書かずに終わる
            wait_until(lambda: p.poll() is not None if mode == "die" else ready.exists())
            return p

        def clock():
            self.ticks[0] += 10.0
            return self.ticks[0]
        which = (lambda n: "/x/" + n) if perf else (lambda n: None if n == "perf" else "/x/" + n)
        args = dict(proc_root=str(self.proc), clk=100, ncpu=4, which=which, popen=popen, clock=clock, sleep=lambda s: time_sleep(0.15),
                    disk_usage=lambda p: SimpleNamespace(free=10 << 30), emit=lambda k, o: self.emitted.append((k, o)), max_window_s=60, stop_wait_s=10)
        args.update(kw)
        self.p = sp.SessionProfiler(str(self.base), "20260101T000000Z", "1,2", 499, "fp", **args)

    def close(self):
        self.p.abort_all()
        self.td.cleanup()


def time_sleep(s):
    time.sleep(s)


def wait_until(cond, limit_s=30):
    """cond が真になるまで待つ（上限つき。上限に達したら戻り、後の検査で失敗させる）。"""
    end = time.monotonic() + limit_s
    while not cond() and time.monotonic() < end:
        time.sleep(0.01)


class Parsers(unittest.TestCase):
    def test_snapshot_and_diff(self):
        with tempfile.TemporaryDirectory() as d:
            write_proc(d, 1)
            s0 = sp.snapshot(d, 4242, lambda: 100.0)
            write_proc(d, 3)
            s1 = sp.snapshot(d, 4242, lambda: 110.0)
            df = sp.diff(s0, s1, [1, 2], 100)
        self.assertEqual(df["window_s"], 10.0)
        # 固定コア 2 本の steal: 各コア (5*3-5*1)/100 秒 → 合計 0.2
        self.assertAlmostEqual(df["cpu"]["pinned"]["steal"], 0.2, places=3)
        self.assertAlmostEqual(df["cpu"]["pinned"]["system"], 2 * (50 * 2) / 100, places=3)
        self.assertEqual(df["ctxt_per_s"], 200.0)
        self.assertEqual(df["softirq"]["NET_RX"], {"pinned": 40, "other": 40})
        self.assertEqual(df["nic_irq"]["pinned"], 100)  # CPU1・CPU2 の増分（20x2 + 30x2）
        self.assertAlmostEqual(df["nic_irq"]["pinned_frac"], 100 / 200, places=3)
        self.assertEqual(df["task_ctxt"], {"voluntary": 14, "nonvoluntary": 6})

    def test_irq_name_drops_pci(self):
        with tempfile.TemporaryDirectory() as d:
            write_proc(d, 1)
            s = sp.snapshot(d, 4242)
        self.assertEqual(list(s["interrupts"]), ["virtio0-input.0"])
        self.assertEqual(sp.clean_irq_name("eth0@pci:0000:00:04.0"), "eth0")
        self.assertEqual(sp.clean_irq_name("a/b c"), "a?b?c")

    def test_unavailable_per_item(self):
        with tempfile.TemporaryDirectory() as d:
            write_proc(d, 1)
            os.remove(os.path.join(d, "softirqs"))
            s0 = sp.snapshot(d, 4242, lambda: 1.0)
            s1 = sp.snapshot(d, 4242, lambda: 2.0)
        self.assertIn("unavailable", s0["softirqs"])
        df = sp.diff(s0, s1, [1, 2], 100)
        self.assertIn("unavailable", df["softirq"])
        self.assertNotIn("unavailable", df["cpu"]["pinned"])


class Validation(unittest.TestCase):
    def test_modes_and_env(self):
        self.assertEqual(sp.resolve_mode(None, {}), "off")
        self.assertEqual(sp.resolve_mode(None, {"BENCH_SESSION_PROFILE": "ab"}), "ab")
        self.assertEqual(sp.resolve_mode("on", {"BENCH_SESSION_PROFILE": "ab"}), "on")
        for bad in ("", "yes", "ON"):
            with self.assertRaises(sp.ProfileError):
                sp.resolve_mode(None, {"BENCH_SESSION_PROFILE": bad})

    def test_freq_callgraph(self):
        for ok in (1, 499, 4999):
            self.assertEqual(sp.check_freq(ok), ok)
        for bad in (0, 5000, -1, "499", True):
            with self.assertRaises(sp.ProfileError):
                sp.check_freq(bad)
        with self.assertRaises(sp.ProfileError):
            sp.check_callgraph("lbr")

    def test_profile_dir(self):
        with tempfile.TemporaryDirectory() as d:
            real = os.path.realpath(d)
            self.assertEqual(sp.profile_dir_ok(real + "/p"), real + "/p")
            os.symlink(real, real + "/ln")
            for bad in ("rel/p", real + "/../x", real + "/ln/p", str(ROOT / "benches" / "out")):
                with self.assertRaises(sp.ProfileError, msg=bad):
                    sp.profile_dir_ok(bad)

    def test_ctl_names(self):
        calls = []

        class P:
            def start(self, i, t, pid):
                calls.append((i, t, pid))
                return {"ok": True}

            def stop(self, i, t):
                return {"ok": True}
        for line in ("PROFSTART fandhe ../x", "PROFSTART fandhe S1", "PROFSTART Fandhe s1", "PROFSTART fandhe " + "a" * 41, "PROFSTART fandhe s1 x"):
            self.assertIsNone(sp.ctl_reply(P(), line, lambda i: 1), line)
        self.assertEqual(calls, [])
        self.assertEqual(json.loads(sp.ctl_reply(P(), "PROFSTART fandhe s0001-large-rc", lambda i: 9)), {"ok": True})
        self.assertEqual(calls, [("fandhe", "s0001-large-rc", 9)])
        self.assertFalse(json.loads(sp.ctl_reply(P(), "PROFSTART nosuch s1", lambda i: None))["ok"])

    def test_ctl_disabled_and_existing_words(self):
        r = json.loads(sp.ctl_reply(None, "PROFSTART fandhe s1", lambda i: 1))
        self.assertFalse(r["ok"])
        for line in ("STATUS", "BYE", "RESTART fandhe", "PERF fandhe 10 t"):
            self.assertIsNone(sp.ctl_reply(None, line, lambda i: 1))


class Capture(unittest.TestCase):
    def run_cycle(self, env, tag="s0001-large-rc"):
        r1 = env.p.start("fandhe", tag, 4242)
        write_proc(env.proc, 2)
        return r1, env.p.stop("fandhe", tag)

    def test_ok_argv_and_files(self):
        e = Env("ok")
        try:
            r1, r2 = self.run_cycle(e)
            self.assertEqual((r1["ok"], r1["perf"], r2["ok"], r2["perf"]), (True, "recording", True, "recorded"))
            cmd = e.cmds[0]
            self.assertEqual(cmd[:3], ["taskset", "-c", "0,3"])
            i = cmd.index("perf")
            self.assertEqual(cmd[i + 1:i + 6], ["record", "-q", "-a", "-C", "1,2"])
            self.assertIn("-g", cmd)
            self.assertEqual(cmd[cmd.index("-F") + 1], "499")
            self.assertNotIn("-p", cmd)
            d = e.base / "20260101T000000Z" / "s0001-large-rc" / "fandhe"
            self.assertEqual(stat.S_IMODE(os.stat(d).st_mode), 0o700)
            for n in ("meta.json", "vm.json", "perf.data"):
                self.assertEqual(stat.S_IMODE(os.stat(d / n).st_mode), 0o600, n)
            pub = [o for k, o in e.emitted if k == "PROF"][0]
            self.assertEqual(pub["perf"], {"status": "recorded"})
            self.assertNotIn("4242", json.dumps(pub))
            self.assertIn("4242", (d / "meta.json").read_text())
        finally:
            e.close()

    def test_dwarf_and_no_complement(self):
        e = Env("ok", ncpu=3)
        e.p.callgraph = "dwarf"
        e.p.pinned = [0, 1, 2]
        try:
            e.p.start("fandhe", "s1", 4242)
            cmd = e.cmds[0]
            self.assertEqual(cmd[0], "perf")
            self.assertIn("--call-graph", cmd)
            self.assertNotIn("-g", cmd)
        finally:
            e.close()

    def test_perf_missing(self):
        e = Env("ok", perf=False)
        try:
            r1, r2 = self.run_cycle(e)
            self.assertTrue(r1["ok"] and r2["ok"])
            self.assertEqual(r2["perf"], "unavailable")
            pub = [o for k, o in e.emitted if k == "PROF"][0]
            self.assertEqual(pub["perf"]["reason"], "perf が無い")
            self.assertNotIn("unavailable", pub["vm"]["cpu"]["pinned"])
        finally:
            e.close()

    def test_perf_dies_immediately_is_anonymized(self):
        e = Env("die")
        try:
            r1, r2 = self.run_cycle(e)
            self.assertEqual((r1["perf"], r2["perf"]), ("unavailable", "unavailable"))
            pub = [o for k, o in e.emitted if k == "PROF"][0]
            txt = json.dumps(pub, ensure_ascii=False)
            self.assertIn("即終了", txt)
            self.assertNotIn("/home/u", txt)
            self.assertNotIn("10.1.2.3", txt)
        finally:
            e.close()

    def test_sigint_ignored_is_killed(self):
        e = Env("ignore", stop_wait_s=0.4)
        try:
            _, r2 = self.run_cycle(e)
            self.assertTrue(r2["ok"])
            self.assertEqual(r2["perf"], "unavailable")
            pub = [o for k, o in e.emitted if k == "PROF"][0]
            self.assertIn("kill", pub["perf"]["reason"])
        finally:
            e.close()

    def test_window_timeout_finishes_under_lock(self):
        e = Env("ignore", max_window_s=0.3, stop_wait_s=0.4)
        try:
            e.p.start("fandhe", "s1", 4242)
            wait_until(lambda: any(k == "PROF" for k, _ in e.emitted))
            pubs = [o for k, o in e.emitted if k == "PROF"]
            self.assertEqual(len(pubs), 1)
            self.assertTrue(pubs[0]["window_timeout"])
            self.assertEqual(pubs[0]["perf"]["status"], "unavailable")
            self.assertIn("kill", pubs[0]["perf"]["reason"])
            self.assertEqual(e.p.stop("fandhe", "s1")["perf"], "unavailable")
        finally:
            e.close()

    def test_window_timeout_without_perf(self):
        e = Env("ok", perf=False, max_window_s=0.3, stop_wait_s=0.4)
        try:
            e.p.start("fandhe", "s1", 4242)
            wait_until(lambda: any(k == "PROF" for k, _ in e.emitted))
            pubs = [o for k, o in e.emitted if k == "PROF"]
            self.assertEqual(len(pubs), 1)
            self.assertTrue(pubs[0]["window_timeout"])
            self.assertEqual(e.p.stop("fandhe", "s1")["perf"], "unavailable")
        finally:
            e.close()

    def test_disk_low(self):
        e = Env("ok", disk_usage=lambda p: SimpleNamespace(free=1 << 30))
        try:
            r1, r2 = self.run_cycle(e)
            self.assertEqual(r2["perf"], "unavailable")
            self.assertEqual(e.cmds, [])
        finally:
            e.close()

    def test_existing_dir_refused_and_abort_on_restart(self):
        e = Env("ok")
        try:
            self.assertTrue(e.p.start("fandhe", "s1", 4242)["ok"])
            self.assertTrue(e.p.start("fandhe", "s2", 4242)["ok"])  # 前を abort
            aborted = [o for k, o in e.emitted if k == "PROF" and o.get("aborted")]
            self.assertEqual([o["tag"] for o in aborted], ["s1"])
            e.p.stop("fandhe", "s2")
            self.assertFalse(e.p.start("fandhe", "s2", 4242)["ok"])  # 既存は上書きしない
            self.assertFalse(e.p.stop("fandhe", "zz")["ok"])
        finally:
            e.close()


PERF_SCRIPT = """\
core-bench  4242
\tffffffff81000001 tcp_sendmsg+0x1f ([kernel.kallsyms])
\tffffffff81000002 __sys_sendto+0x10 ([kernel.kallsyms])
\t7f0000001000 handle+0x20 (/home/x/.cache/core-bench)
\t7f0000002000 [unknown] ([unknown])

ksoftirqd/1    17
\tffffffff81000003 net_rx_action+0x5 ([kernel.kallsyms])

swapper     0
\tffffffff81000004 default_idle+0x1 ([kernel.kallsyms])

core-bench  4242
\tffffffff81000001 tcp_sendmsg ([kernel.kallsyms])

other-proc  999
\t7f0000003000 foo+0x3 (/usr/lib/libc.so.6)
garbage line
"""


class Fold(unittest.TestCase):
    def test_fold_lines(self):
        folded, agg = sp.fold_lines(PERF_SCRIPT.splitlines(True), 4242)
        self.assertEqual(agg["samples"], 5)
        self.assertEqual(agg["class_pct"], {"idle": 20.0, "kthread": 20.0, "other": 20.0, "server": 40.0})
        self.assertEqual(folded["server;core-bench;[unknown];handle;__sys_sendto;tcp_sendmsg"], 1)
        self.assertEqual(folded["server;core-bench;tcp_sendmsg"], 1)
        self.assertEqual(agg["server"], {"samples": 2, "kernel_pct": 100.0, "user_pct": 0.0})
        self.assertEqual(agg["parse_skipped"], 1)
        top = {(t["sym"], t["dso"], t["class"]): t for t in agg["top_self"]}
        self.assertEqual(top[("tcp_sendmsg", "[kernel.kallsyms]", "server")]["pct"], 40.0)
        self.assertTrue(all("/" not in t["dso"] for t in agg["top_self"]))

    def test_padded_header_is_not_a_frame(self):
        text = "      core-bench  4242\n\tffffffff81000001 tcp_sendmsg ([kernel.kallsyms])\n\n   swapper     0\n\tffffffff81000004 default_idle ([kernel.kallsyms])\n"
        folded, agg = sp.fold_lines(text.splitlines(True), 4242)
        self.assertEqual(agg["samples"], 2)
        self.assertEqual(agg["parse_skipped"], 0)
        self.assertEqual(folded["server;core-bench;tcp_sendmsg"], 1)

    def test_zero_samples_is_not_ok(self):
        st, prof = self._fold_with_script("echo garbage\n")
        self.assertEqual(st, "unavailable")
        self.assertNotEqual(prof["fold"]["status"], "ok")

    def test_pack_refuses_broken_symlink(self):
        e = Env("ok")
        try:
            e.p.start("fandhe", "s1", 4242)
            e.p.stop("fandhe", "s1")
            link = Path(e.td.name) / "o.tar.gz"
            link.symlink_to(Path(e.td.name) / "nowhere")
            err = io.StringIO()
            with redirect_stderr(err), redirect_stdout(io.StringIO()):
                rc = sp.main(["pack", "--dir", os.path.realpath(e.base), "--out", str(link)])
            self.assertNotEqual(rc, 0)
            self.assertIn("既存でない", err.getvalue())
        finally:
            e.close()

    def test_truncated(self):
        _, agg = sp.fold_lines(PERF_SCRIPT.splitlines(True), 4242, max_lines=3)
        self.assertTrue(agg["truncated"])

    def test_fold_session_without_perf_data(self):
        e = Env("die")
        try:
            e.p.start("fandhe", "s1", 4242)
            e.p.stop("fandhe", "s1")
            d = e.base / "20260101T000000Z" / "s1" / "fandhe"
            self.assertEqual(sp.fold_session(d), "unavailable")
            prof = json.loads((d / "profile.json").read_text())
            self.assertEqual(prof["fold"]["status"], "unavailable")
            self.assertIn("cpu", prof["vm"])
            self.assertNotIn("server_pid", prof)
            # pack は perf.data・meta.json を既定で含めない
            out = str(Path(e.td.name) / "o.tar.gz")
            n = sp.pack(e.base / "20260101T000000Z", out)
            self.assertEqual(n, 2)
            names = tarfile.open(out).getnames()
            self.assertTrue(all(not x.endswith(("perf.data", "meta.json")) for x in names), names)
        finally:
            e.close()

    def test_fold_session_with_fake_perf_script(self):
        e = Env("ok")
        try:
            e.p.start("fandhe", "s1", 4242)
            e.p.stop("fandhe", "s1")
            d = e.base / "20260101T000000Z" / "s1" / "fandhe"
            script = e.bin / "perf"
            script.write_text("#!/bin/sh\ncat <<'EOT'\n" + PERF_SCRIPT + "EOT\n")
            old = os.environ["PATH"]
            os.environ["PATH"] = str(e.bin) + os.pathsep + old
            try:
                self.assertEqual(sp.fold_session(d), "ok")
            finally:
                os.environ["PATH"] = old
            prof = json.loads((d / "profile.json").read_text())
            self.assertEqual(prof["class_pct"]["server"], 40.0)
            self.assertTrue((d / "stacks.folded.gz").is_file())
            txt = json.dumps(prof) + (d / "profile.json").read_text()
            self.assertNotIn("/home/", txt)
            out = str(Path(e.td.name) / "o2.tar.gz")
            self.assertEqual(sp.pack(e.base / "20260101T000000Z", out), 3)
            self.assertEqual(sp.pack(e.base / "20260101T000000Z", str(Path(e.td.name) / "o3.tar.gz"), True), 5)
        finally:
            e.close()


    def _fold_with_script(self, body):
        e = Env("ok")
        try:
            e.p.start("fandhe", "s1", 4242)
            e.p.stop("fandhe", "s1")
            d = e.base / "20260101T000000Z" / "s1" / "fandhe"
            (e.bin / "perf").write_text("#!/bin/sh\n" + body)
            old = os.environ["PATH"]
            os.environ["PATH"] = str(e.bin) + os.pathsep + old
            try:
                st = sp.fold_session(d)
            finally:
                os.environ["PATH"] = old
            return st, json.loads((d / "profile.json").read_text())
        finally:
            e.close()

    def test_fold_nonzero_exit_with_samples_is_partial(self):
        st, prof = self._fold_with_script("cat <<'EOT'\n" + PERF_SCRIPT + "EOT\nexit 3\n")
        self.assertEqual(st, "partial")
        self.assertTrue(prof["truncated"])
        self.assertIn("rc=3", prof["fold"]["reason"])

    def test_fold_timeout_kill_is_partial(self):
        old = sp.FOLD_TIMEOUT_S
        sp.FOLD_TIMEOUT_S = 2
        try:
            st, prof = self._fold_with_script("cat <<'EOT'\n" + PERF_SCRIPT + "EOT\nexec sleep 30\n")
        finally:
            sp.FOLD_TIMEOUT_S = old
        self.assertEqual(st, "partial")
        self.assertTrue(prof["truncated"])
        self.assertIn("時間切れ", prof["fold"]["reason"])

    def test_fold_line_limit_truncated_is_partial(self):
        orig = sp.fold_lines
        sp.fold_lines = lambda lines, pid: orig(lines, pid, max_lines=3)
        try:
            st, prof = self._fold_with_script("cat <<'EOT'\n" + PERF_SCRIPT + "EOT\n")
        finally:
            sp.fold_lines = orig
        self.assertEqual(st, "partial")
        self.assertTrue(prof["truncated"])
        self.assertIn("行数上限", prof["fold"]["reason"])


def point_log(rows):
    return "".join("BL-POINT " + json.dumps(r) + "\n" for r in rows)


class RoundsAndSummary(unittest.TestCase):
    class FakeCtl:
        def __init__(self, fail=False, perf="recording"):
            self.lines, self.fail, self.perf = [], fail, perf

        def ask(self, line):
            self.lines.append(line)
            if line.startswith("PROF") and self.fail:
                raise OSError("boom")
            if line.startswith("PROFSTART"):
                return json.dumps({"ok": True, "perf": self.perf})
            return "OK" if line.startswith("RESTART") else json.dumps({"ok": True, "perf": "recorded"})

    def run_rounds(self, mode, ctl, sessions=4):
        a = SimpleNamespace(sessions=sessions, round_start=0, warmup=0, duration=1)
        if mode is not None:
            a.profile = mode
        pts = []

        def point(impl, size, lf, model, c, rate, secs, emit_it=True, extra=None, fields=None):
            pts.append((impl, dict(fields or {})))
        buf = io.StringIO()
        with redirect_stdout(buf), redirect_stderr(io.StringIO()):
            b.session_rounds(a, ctl, ["fandhe", "actix"], [("large", "rc")], 256, point, [0])
        return pts, buf.getvalue()

    def test_off_sends_nothing(self):
        for mode in (None, "off"):
            ctl = self.FakeCtl()
            pts, out = self.run_rounds(mode, ctl)
            self.assertFalse(any(x.startswith("PROF") for x in ctl.lines))
            self.assertTrue(all(f == {} for _, f in pts))
            self.assertNotIn("profile", out)

    def test_on_and_ab_assignment(self):
        ctl = self.FakeCtl()
        pts, _ = self.run_rounds("on", ctl)
        self.assertTrue(all(f == {"profiled": True} for _, f in pts))
        self.assertEqual(sum(x.startswith("PROFSTART") for x in ctl.lines), 8)
        self.assertEqual(sum(x.startswith("PROFSTOP") for x in ctl.lines), 8)
        ctl = self.FakeCtl()
        self.run_rounds("ab", ctl)
        starts = [x for x in ctl.lines if x.startswith("PROFSTART")]
        self.assertEqual(sorted(x.split()[2] for x in starts if x.split()[1] == "fandhe"), ["s0000-large-rc", "s0002-large-rc"])
        self.assertEqual(len(starts), 4)

    def test_failure_is_ignored_and_recorded(self):
        ctl = self.FakeCtl(fail=True)
        pts, out = self.run_rounds("on", ctl, sessions=2)
        self.assertEqual(len(pts), 4)
        self.assertTrue(all(f == {"profiled": False} for _, f in pts))
        self.assertEqual(out.count('"kind":"profile_unavailable"'), 4)
        ctl = self.FakeCtl(perf="unavailable")
        pts, out = self.run_rounds("on", ctl, sessions=1)
        self.assertTrue(all(f == {"profiled": False} for _, f in pts))
        self.assertEqual(out.count('"kind":"profile_unavailable"'), 2)
        self.assertEqual(sum(x.startswith("PROFSTOP") for x in ctl.lines), 2)

    def test_summary_ratio_and_anonymized(self):
        with tempfile.TemporaryDirectory() as d:
            prof = []
            for i in range(10):
                prof.append({"impl": "fandhe", "tag": "s%04d-large-rc" % i, "perf": {"status": "recorded"} if i % 2 == 0 else
                             {"status": "unavailable", "reason": "perf が即終了: denied /home/u/x 10.0.0.5"},
                             "freq": 499, "window_s": 10.0,
                             "vm": {"window_s": 10.0, "pinned_cores": 2, "ctxt_per_s": 100.0 + i,
                                    "cpu": {"pinned": {"steal": 0.2, "softirq": 1.0, "irq": 0.4}},
                                    "softirq": {"NET_RX": {"pinned": 100, "other": 1}}, "nic_irq": {"pinned_frac": 0.9}}})
            Path(d, "s.log").write_text("".join("BL-PROF " + json.dumps(p) + "\n" for p in prof))
            rows = [{"impl": "fandhe", "size": "large", "life": "rc", "rps": 1000.0 * (0.9 if i % 2 == 0 else 1.0) + i, "profiled": i % 2 == 0} for i in range(20)]
            Path(d, "c.out").write_text(point_log(rows))
            doc = sp.summarize([str(Path(d, "s.log"))], [str(Path(d, "c.out"))])
            c = doc["cells"][0]
            self.assertEqual(c["recorded"], 5)
            self.assertEqual(c["vm_median"]["steal_rate"], 0.01)
            r = c["rps_ratio_on_off"]
            self.assertEqual(r["status"], "ok")
            self.assertTrue(r["lo90"] <= 0.9 <= r["hi90"] + 0.01, r)
            text = json.dumps(doc, ensure_ascii=False) + sp.render_md(doc)
            for bad in ("/home/", "10.0.0.5", "@pci", "/Users/"):
                self.assertNotIn(bad, text)
            self.assertEqual(sp.boot_ratio([1.0] * 4, [1.0] * 9)["status"], "insufficient")
            self.assertEqual(sp.boot_ratio([1, 2, 3, 4, 5], [1, 2, 3, 4, 5]), sp.boot_ratio([1, 2, 3, 4, 5], [1, 2, 3, 4, 5]))

    def test_anon(self):
        self.assertEqual(sp.anon_text("x 192.168.1.2 /home/u/a/b.so /Users/n/q"), "x <ip> b.so q")
        self.assertEqual(sp.anon_walk({"k": ["10.0.0.1 /a/b/c"]}), {"k": ["<ip> c"]})


class Wiring(unittest.TestCase):
    def drive(self, *args, env=None):
        """drive を起動する。Linux で oha があると引数検査の先のサーバ待ちへ進むので、待機は 0 秒にする（接続の試行は 1 回だけ）。"""
        e = {k: v for k, v in os.environ.items() if k != "BENCH_SESSION_PROFILE"}
        e.update(env or {})
        return subprocess.run([sys.executable, "-I", str(ROOT / "benches/lib/baseline_2host.py"), "drive", "--server-ip", "127.0.0.1",
                               "--wait-server", "0", *args], capture_output=True, text=True, env=e, timeout=60)

    def test_profile_requires_sessions_and_valid_value(self):
        # スイープの採取は --profile on の明示と --perf-secs 0 のときだけ（#1322）。ab と環境変数だけの指定はセッション専用
        r = self.drive("--profile", "on")
        self.assertEqual(r.returncode, 1)
        self.assertIn("--perf-secs 0", r.stderr)
        r = self.drive("--profile", "ab", "--perf-secs", "0")
        self.assertEqual(r.returncode, 1)
        self.assertIn("ab は --sessions 専用", r.stderr)
        r = self.drive("--profile", "on", "--perf-secs", "0")
        self.assertEqual(r.returncode, 1)  # 引数の形式の誤り（2）ではなく、採取の検査より後で止まる
        self.assertNotIn("--profile", r.stderr)
        r = self.drive(env={"BENCH_SESSION_PROFILE": "ab"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("--sessions", r.stderr)
        r = self.drive(env={"BENCH_SESSION_PROFILE": "bogus"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("off・on・ab", r.stderr)
        self.assertEqual(self.drive("--profile", "zzz").returncode, 2)

    def test_off_default_does_not_reach_profile_check(self):
        r = self.drive("--sessions", "0")
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("--profile", r.stderr)

    def test_serve_rejects_bad_profile_settings(self):
        base = [sys.executable, "-I", str(ROOT / "benches/lib/baseline_2host.py"), "serve", "--bind", "127.0.0.1", "--cpus", "0", "--bins", "fandhe=/nonexistent"]
        r = subprocess.run(base + ["--profile", "--profile-freq", "9999"], capture_output=True, text=True, timeout=60)
        self.assertNotEqual(r.returncode, 0)

    def test_kernel_dso_shared(self):
        self.assertIs(b.is_kernel_dso, sp.is_kernel_dso)


if __name__ == "__main__":
    unittest.main()

"""benches/lib/profile_compare.py のオフライン検査（イシュー #1312）。偽のプロファイルを一時ディレクトリへ作る。"""
import gzip
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import profile_compare as pc  # noqa: E402

PC = str(ROOT / "benches" / "lib" / "profile_compare.py")
SH = str(ROOT / "benches" / "baseline-2host.sh")
IMPLS = ("fandhe", "fandhe-aa", "actix")
CELL = "large-rc"


def folded(send_n, total=1000):
    """tcp_sendmsg が send_n、残りが idle の folded.gz。"""
    lines = "server;srv;main;tcp_sendmsg %d\nserver;srv;main;handler 100\nidle;swapper;cpu_idle %d\n" % (send_n, total - send_n - 100)
    return gzip.compress(lines.encode())


def profile_json(impl, tag, steal, fold="ok", perf="recorded"):
    return json.dumps({
        "schema": "session-profile/v1", "impl": impl, "tag": tag, "perf": {"status": perf, "reason": "perf /home/alice/x 10.128.0.5 bench-vm-01"},
        "host": "bench-vm-01", "project_id": "my-proj-123456", "server": {"kernel_pct": 50.0, "instance": "bench-vm-01"}, "fold": {"status": fold},
        "top_self": [{"sym": "tcp_sendmsg", "class": "server", "kind": "kernel"}, {"sym": "handler", "class": "server", "kind": "user"}],
        "vm": {"hostname": "bench-vm-01", "project": "my-proj-123456", "window_s": 10, "pinned_cores": 1, "cpu": {"pinned": {"steal": steal, "softirq": 1.0, "irq": 0.5}}, "ctxt_per_s": 1000,
               "nic_irq": {"pinned_frac": 0.5}, "softirq": {"NET_RX": {"pinned": 100, "other": 0}}, "task_ctxt": {"nonvoluntary": 50}}}).encode()


def build(slow=(7, 8, 9), n=10, folds=None, sym=None):
    """(rps, members) を返す。members は {相対パス: bytes}。遅い回だけ tcp_sendmsg と steal が増える。"""
    rps, mem = [], {}
    for impl in IMPLS:
        for s in range(n):
            tag = "s%04d-%s" % (s, CELL)
            is_slow = s in slow
            rps.append({"impl": impl, "cell": CELL, "session": s, "rps": 90000.0 if is_slow else 100000.0})
            mem["%s/%s/profile.json" % (tag, impl)] = profile_json(impl, tag, 2.0 if is_slow else 1.0)
            mem["%s/%s/stacks.folded.gz" % (tag, impl)] = folded(300 if is_slow else 100)
    return rps, mem


def write_tar(path, mem, extra=()):
    with tarfile.open(path, "w:gz") as tf:
        for k, v in mem.items():
            ti = tarfile.TarInfo(k)
            ti.size = len(v)
            tf.addfile(ti, io.BytesIO(v))
        for ti in extra:
            tf.addfile(ti)


def run_cli(*args):
    return subprocess.run([sys.executable, "-I", PC, "compare", *args], capture_output=True, text=True, timeout=60)


class T(unittest.TestCase):
    def setUp(self):
        self.td = tempfile.TemporaryDirectory()
        self.d = Path(self.td.name)

    def tearDown(self):
        self.td.cleanup()

    def files(self, slow=(7, 8, 9), mem_edit=None, rps_edit=None):
        rps, mem = build(slow)
        if mem_edit:
            mem_edit(mem)
        if rps_edit:
            rps_edit(rps)
        tar, js = self.d / "p.tar.gz", self.d / "j.json"
        write_tar(tar, mem)
        js.write_text(json.dumps({"schema": "adr1-judge/v1", "sessions": rps, "environment": {"server_vm": "bench-vm-01", "ip": "10.128.0.5", "project_id": "my-proj-123456"}}))
        return str(tar), str(js)

    def doc(self, *extra, slow=(7, 8, 9), **kw):
        tar, js = self.files(slow, **kw)
        r = run_cli("--profile-tar", tar, "--judge-json", js, *extra)
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)

    def impl(self, doc, name="fandhe"):
        return next(i for i in doc["cells"][0]["impls"] if i["impl"] == name)

    def test_slow_rule_and_boundary(self):
        d = self.doc()
        i = self.impl(d)
        self.assertEqual(i["slow_sessions"], [7, 8, 9])
        self.assertEqual(i["threshold_rps"], round(100000.0 * 0.975, 2))
        d2 = self.doc("--slow-factor", "0.9")
        self.assertEqual(self.impl(d2)["slow_sessions"], [])
        self.assertEqual(self.impl(d2)["status"], "insufficient")

    def test_threshold_equal_is_fast(self):
        rps = {("fandhe", CELL, s): 100.0 for s in range(3)}
        rps[("fandhe", CELL, 3)] = 97.5
        prof = {("fandhe", CELL, s): {"state": "ok", "vm": {}, "leaf": {("server", "a"): 1}, "total": 1, "kinds": {}, "kernel_pct": None} for s in range(4)}
        out = pc.compare(rps, prof, 0.975, 15, 0.05)
        # 中央値 100、閾値 97.5。97.5 は閾値ちょうどなので速い回
        self.assertEqual(out["cells"][0]["impls"][0]["slow_sessions"], [])

    def test_rows_and_delta(self):
        i = self.impl(self.doc())
        rows = {(r["kind"], r["name"]): r for r in i["rows"]}
        r = rows[("function", "server:tcp_sendmsg")]
        self.assertEqual((r["fast"], r["slow"], r["delta"], r["sym_kind"]), (10.0, 30.0, 20.0, "kernel"))
        self.assertEqual(rows[("class", "server")]["delta"], 20.0)
        self.assertEqual(rows[("class", "server-kernel")]["slow"], 0.5 * 40.0)
        st = rows[("vm", "steal")]
        self.assertEqual((st["fast"], st["slow"], st["delta"]), (10.0, 20.0, 10.0))
        self.assertNotIn(("function", "idle:cpu_idle"), rows)
        self.assertEqual((i["n_prof_fast"], i["n_prof_slow"], i["n_vm_slow"]), (7, 3, 3))
        self.assertFalse(i["low_n"])

    def test_markdown_table(self):
        tar, js = self.files()
        r = run_cli("--profile-tar", tar, "--judge-json", js, "--md")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("| function | server:tcp_sendmsg (kernel)", r.stdout)
        self.assertIn("| class | server ", r.stdout)
        self.assertIn("| vm | steal ", r.stdout)
        self.assertIn("全系統が遅いセッション: [7, 8, 9]", r.stdout)

    def test_low_n_and_insufficient(self):
        self.assertTrue(self.impl(self.doc(slow=(9, 8)))["low_n"])
        i = self.impl(self.doc(slow=()))
        self.assertEqual((i["status"], i["rows"]), ("insufficient", []))

    def test_unavailable_vocabulary(self):
        def edit(mem):
            mem["s0007-%s/fandhe/profile.json" % CELL] = profile_json("fandhe", "t", 2.0, perf="failed")
            mem["s0008-%s/fandhe/profile.json" % CELL] = profile_json("fandhe", "t", 2.0, fold="partial")
            mem["s0001-%s/fandhe/profile.json" % CELL] = profile_json("fandhe", "t", 1.0, fold="unavailable")
            del mem["s0002-%s/fandhe/profile.json" % CELL]
        i = self.impl(self.doc(mem_edit=edit))
        u = i["unavailable"]
        self.assertEqual((u["perf_unavailable"], u["fold_partial"], u["fold_unavailable"], u["no_profile"]), (1, 1, 1, 1))
        self.assertEqual((i["n_prof_slow"], i["n_vm_slow"]), (1, 3))  # VM 指標は perf 失敗でも使う
        self.assertEqual(i["n_vm_fast"], 6)

    def test_co_slow_needs_all_impls(self):
        def edit(rps):
            for r in rps:
                if r["impl"] == "actix" and r["session"] == 9:
                    r["rps"] = 100000.0
        d = self.doc(rps_edit=edit)
        self.assertEqual(d["cells"][0]["co_slow_sessions"], [7, 8])

    def test_anonymization(self):
        def edit(mem):
            # 遅い回 3 件中 2 件に入れ、群中央値が 0 にならず min_share で除外されないようにする
            for s in (7, 8):
                mem["s%04d-%s/fandhe/stacks.folded.gz" % (s, CELL)] = gzip.compress(b"server;srv;f;/home/alice/lib/foo_10.128.0.5_x 5000\nidle;swapper;x 100\n")
        tar, js = self.files(mem_edit=edit)
        out = self.d / "o.json"
        omd = self.d / "o.md"
        r = run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", str(out), "--out-md", str(omd))
        self.assertEqual(r.returncode, 0, r.stderr)
        text = r.stdout + out.read_text() + omd.read_text()
        self.assertIn("tcp_sendmsg", text)
        self.assertIn("foo_<ip>_x", text)  # folded 由来のシンボルが匿名化されて出る
        for bad in ("bench-vm-01", "10.128.0.5", "/home/alice", "my-proj-123456"):
            self.assertNotIn(bad, text)
        with self.assertRaises(pc.CompareError):
            pc.leak_check("x 10.128.0.5 y")
        with self.assertRaises(pc.CompareError):
            pc.leak_check("/Users/bob/x")
        for adj in ("host_10.0.0.1_x", "a10.0.0.1b"):
            with self.assertRaises(pc.CompareError):
                pc.leak_check(adj)
            self.assertNotIn("10.0.0.1", pc.sp.anon_text(adj))

    def test_min_share_rejects_nonfinite(self):
        tar, js = self.files()
        for v in ("nan", "inf", "-1"):
            r = run_cli("--profile-tar", tar, "--judge-json", js, "--min-share", v)
            self.assertEqual(r.returncode, 2, v)

    def test_profiled_only_for_valid_records(self):
        prof = set()
        pc.load_rps([], [], prof)
        self.assertEqual(prof, set())
        js = self.d / "j.json"
        js.write_text(json.dumps({"schema": "adr1-judge/v1", "sessions": [
            {"impl": "BAD impl", "cell": CELL, "session": 0, "rps": 1.0, "profiled": True},
            {"impl": "fandhe", "cell": CELL, "session": 1, "rps": 1.0, "profiled": True}]}))
        rps = pc.load_rps([str(js)], [], prof)
        self.assertEqual(prof, {("fandhe", CELL, 1)})
        self.assertEqual(len(rps), 1)

    def test_load_tar_rejects_symlink(self):
        tar, _ = self.files()
        link = self.d / "link.tar.gz"
        os.symlink(tar, link)
        with self.assertRaises(pc.CompareError):
            pc.load_tar(str(link), pc.Raw())

    def test_raw_total_cap(self):
        old = pc.MAX_RAW_TOTAL
        pc.MAX_RAW_TOTAL = 10
        try:
            with self.assertRaises(pc.CompareError):
                pc._add(pc.Raw(), "s0000-x", "fandhe", "profile.json", b"x" * 11)
        finally:
            pc.MAX_RAW_TOTAL = old

    def test_low_n_uses_usable_samples(self):
        def edit(mem):
            for s in (8, 9):
                mem["s%04d-%s/fandhe/profile.json" % (s, CELL)] = profile_json("fandhe", "t", 2.0, perf="failed")
        i = self.impl(self.doc(mem_edit=edit))
        self.assertEqual(i["n_prof_slow"], 1)
        self.assertTrue(i["low_n"])

    def test_one_group_all_failed_is_insufficient(self):
        def edit(mem):
            for s in (7, 8, 9):
                mem["s%04d-%s/fandhe/profile.json" % (s, CELL)] = profile_json("fandhe", "t", 2.0, perf="failed")
        d = self.doc(mem_edit=edit)
        i = self.impl(d)
        self.assertEqual((i["status"], i["cpu_insufficient"], i["n_prof_slow"]), ("insufficient", True, 0))
        self.assertFalse([r for r in i["rows"] if r["kind"] != "vm"])
        tar, js = self.files(mem_edit=edit)
        r = run_cli("--profile-tar", tar, "--judge-json", js, "--md")
        self.assertIn("不足（insufficient）", r.stdout)

    def test_low_n_vm_per_item(self):
        def rec(steal):
            vm = {"softirq_rate": 0.01}
            if steal is not None:
                vm["steal_rate"] = steal
            return {"state": "ok", "vm": vm, "leaf": {("server", "a"): 1}, "total": 1, "kinds": {}, "kernel_pct": None}
        rps = {("fandhe", CELL, s): (100.0 if s < 7 else 90.0) for s in range(10)}
        prof = {("fandhe", CELL, s): rec(0.01 if s in (0, 9) else None) for s in range(10)}
        i = pc.compare(rps, prof, 0.975, 15, 0.05)["cells"][0]["impls"][0]
        self.assertIn("steal", i["low_n_vm"])
        self.assertNotIn("softirq", i["low_n_vm"])

    def test_tar_expanded_total_limit(self):
        old = pc.MAX_TAR_EXPANDED
        try:
            pc.MAX_TAR_EXPANDED = 10
            t = self.d / "big.tar.gz"
            write_tar(t, {"other/file.txt": b"x" * 11})
            with self.assertRaises(pc.CompareError):
                pc.load_tar(t, pc.Raw())
        finally:
            pc.MAX_TAR_EXPANDED = old

    def test_broken_vm_is_skipped(self):
        def edit(mem):
            k = "s0000-%s/fandhe/profile.json" % CELL
            p = json.loads(mem[k])
            p["vm"] = ["x"]
            mem[k] = json.dumps(p).encode()
            k = "s0001-%s/fandhe/profile.json" % CELL
            p = json.loads(mem[k])
            p["vm"]["cpu"]["pinned"]["steal"] = "x"
            mem[k] = json.dumps(p).encode()
        d = self.doc(mem_edit=edit)
        self.assertEqual(self.impl(d)["unavailable"]["no_profile"], 2)

    def test_output_checked_before_write(self):
        tar, js = self.files()
        omd = self.d / "o.md"
        omd.write_text("x")
        oj = self.d / "o.json"
        r = run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", str(oj), "--out-md", str(omd))
        self.assertEqual(r.returncode, 1)
        self.assertFalse(oj.exists())

    def test_same_out_path_rejected(self):
        tar, js = self.files()
        o = self.d / "same.out"
        r = run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", str(o), "--out-md", str(o))
        self.assertEqual(r.returncode, 1)
        self.assertFalse(o.exists())

    def test_profiled_mixed_uses_profiled_only(self):
        def edit(rps):
            for r in rps:
                if r["session"] % 2 == 0:
                    r["profiled"] = True
                    r["rps"] = 80000.0  # 採取ありは系統的に遅い
        d = self.doc(rps_edit=edit)
        i = self.impl(d)
        self.assertTrue(i["profiled_only"])
        self.assertEqual(i["sessions"], 5)
        self.assertEqual(i["median_rps"], 80000.0)
        r = run_cli("--profile-tar", self.files()[0], "--judge-json", self.files()[1], "--md")
        self.assertNotIn("警告", r.stdout)
        self.assertFalse(self.impl(self.doc())["profiled_only"])

    def test_dir_symlink_rejected(self):
        _, mem = build()
        root = self.d / "prof"
        for k, v in mem.items():
            f = root / k
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(v)
        real = self.d / "real"
        (root / ("s0000-%s" % CELL)).rename(real)
        (root / ("s0000-%s" % CELL)).symlink_to(real)
        with self.assertRaises(pc.CompareError):
            pc.load_dir(root, pc.Raw())

    def test_tar_safety(self):
        _, mem = build()
        for name in ("../s0001-large-rc/fandhe/profile.json", "/s0001-large-rc/fandhe/profile.json"):
            t = self.d / "x.tar.gz"
            write_tar(t, {}, [])
            ti = tarfile.TarInfo(name)
            ti.size = 2
            with tarfile.open(t, "w:gz") as tf:
                tf.addfile(ti, io.BytesIO(b"{}"))
            with self.assertRaises(pc.CompareError):
                pc.load_tar(t, pc.Raw())
        t = self.d / "sym.tar.gz"
        ti = tarfile.TarInfo("s0001-large-rc/fandhe/profile.json")
        ti.type = tarfile.SYMTYPE
        ti.linkname = "/etc/passwd"
        write_tar(t, {}, [ti])
        with self.assertRaises(pc.CompareError):
            pc.load_tar(t, pc.Raw())
        t = self.d / "odd.tar.gz"
        write_tar(t, {"other/file.txt": b"x", "s0001-large-rc/fandhe/meta.json": b"{}"})
        raw = {}
        pc.load_tar(t, raw)
        self.assertEqual(raw, {})

    def test_fold_limits_and_collision(self):
        pc_lines, pc_raw = pc.MAX_FOLD_LINES, pc.MAX_FOLD_RAW
        try:
            pc.MAX_FOLD_LINES = 2
            self.assertIsNone(pc.read_folded(folded(10)))
            pc.MAX_FOLD_LINES = pc_lines
            pc.MAX_FOLD_RAW = 10
            self.assertIsNone(pc.read_folded(folded(10)))
        finally:
            pc.MAX_FOLD_LINES, pc.MAX_FOLD_RAW = pc_lines, pc_raw
        self.assertIsNone(pc.read_folded(b"not gzip"))
        full = gzip.compress(("server;srv;f %d\n" % 1 * 1).encode() * 50000)
        self.assertIsNone(pc.read_folded(full[: len(full) // 2]))
        self.assertIsNone(pc.read_folded(folded(10) + b"x"))
        self.assertIsNotNone(pc.read_folded(folded(10)))
        ent = {"profile.json": profile_json("fandhe", "t", 1.0), "stacks.folded.gz": pc.OVERSIZE}
        self.assertEqual(pc.parse_session(ent)["state"], "fold_truncated")
        tar, js = self.files()
        r = run_cli("--profile-tar", tar, "--profile-tar", tar, "--judge-json", js)
        self.assertEqual(r.returncode, 1)

    def test_profile_dir_and_symlink(self):
        _, mem = build()
        pd = self.d / "pd"
        for k, v in mem.items():
            f = pd / k
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(v)
        _, js = self.files()
        r = run_cli("--profile-dir", str(pd), "--judge-json", js)
        self.assertEqual(r.returncode, 0, r.stderr)
        victim = pd / "s0000-large-rc/fandhe/profile.json"
        victim.unlink()
        os.symlink(str(self.d / "j.json"), str(victim))
        self.assertEqual(run_cli("--profile-dir", str(pd), "--judge-json", js).returncode, 1)

    def test_client_out_source(self):
        rps, mem = build()
        co = self.d / "client.out"
        co.write_text("".join("BL-POINT %s\n" % json.dumps({"impl": r["impl"], "size": "large", "life": "rc", "round": r["session"], "rps": r["rps"], "model": "closed"})
                              for r in rps))
        tar = self.d / "p.tar.gz"
        write_tar(tar, mem)
        r = run_cli("--profile-tar", str(tar), "--client-out", str(co))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.impl(json.loads(r.stdout))["slow_sessions"], [7, 8, 9])
        # judge と同じ記録の重複はエラー
        _, js = self.files()
        self.assertEqual(run_cli("--profile-tar", str(tar), "--client-out", str(co), "--judge-json", js).returncode, 1)

    def test_sweep_client_out_uses_profile_tag_index(self):
        # スイープの POINT は round が共通（#1322）。profile_tag の通し番号でプロファイルと結ぶ
        rps, mem = build()
        co = self.d / "sweep.out"
        rows = [{"impl": r["impl"], "size": "large", "life": "rc", "round": 0, "rps": r["rps"], "model": "closed", "profiled": True,
                 "profile_tag": "s%04d-large-rc" % r["session"]} for r in rps]
        co.write_text("".join("BL-POINT %s\n" % json.dumps(x) for x in rows))
        tar = self.d / "p.tar.gz"
        write_tar(tar, mem)
        r = run_cli("--profile-tar", str(tar), "--client-out", str(co))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.impl(json.loads(r.stdout))["slow_sessions"], [7, 8, 9])
        rows[0]["profile_tag"] = "s0000-small-ka"  # セルと合わないタグは拒否する
        co.write_text("".join("BL-POINT %s\n" % json.dumps(x) for x in rows))
        self.assertEqual(run_cli("--profile-tar", str(tar), "--client-out", str(co)).returncode, 1)

    def test_output_file_rules(self):
        tar, js = self.files()
        existing = self.d / "e.json"
        existing.write_text("x")
        self.assertEqual(run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", str(existing)).returncode, 1)
        self.assertEqual(existing.read_text(), "x")
        self.assertEqual(run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", str(self.d) + "/../x.json").returncode, 1)
        self.assertEqual(run_cli("--profile-tar", tar, "--judge-json", js, "--out-json", "rel.json").returncode, 1)

    def test_cli_exit_codes(self):
        tar, js = self.files()
        self.assertEqual(run_cli("--profile-tar", tar).returncode, 2)
        self.assertEqual(run_cli("--profile-tar", tar, "--judge-json", js, "--slow-factor", "2").returncode, 2)
        # 対応するプロファイルが 1 件も無い
        _, mem = build()
        other = {k.replace(CELL, "small-rc"): v for k, v in mem.items()}
        t2 = self.d / "o.tar.gz"
        write_tar(t2, other)
        self.assertEqual(run_cli("--profile-tar", str(t2), "--judge-json", js).returncode, 1)

    def test_shell_entry(self):
        tar, js = self.files()
        r = subprocess.run(["bash", SH, "profile-compare", "--profile-tar", tar, "--judge-json", js, "--md"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("server:tcp_sendmsg", r.stdout)


if __name__ == "__main__":
    unittest.main()

"""benches/lib/alloc_compare.py のオフライン検査（標準ライブラリのみ。計測・gcloud・oha は使わない、イシュー #1140）。"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import alloc_compare as ac  # noqa: E402


def point(arm, t0, rps):
    lat = {"p50_us": 100, "p90_us": 200, "p99_us": 1000 + (50 if arm == "mimalloc" else 0), "p999_us": 1, "max_us": 1, "count": 1}
    return {"impl": arm, "size": "small", "life": "ka", "model": "closed", "conns": 256, "rate": None, "t0_ms": t0, "t1_ms": t0 + 12000,
            "rps": rps, "non_2xx": 0, "conn_errors": 0, "lat": lat, "lg_cpu_pct": 20.0, "lg_max_core_pct": 30.0}


def write_round(d, n, busy_by_arm):
    """腕ごとに 12 秒の窓を 1 つ。busy は 1 秒あたりの全コア busy jiffies（RPS が同じなら CPU/req は busy に比例）。"""
    arms = list(busy_by_arm)
    cl = [json.dumps({"kind": "client", "args": {"duration_s": 10, "warmup_s": 2, "runs": 1}, "machine_type": "x", "oha_version": "o", "commit": "0" * 40})]
    srv = ['BL-META ' + json.dumps({"kind": "server", "nproc": 8, "cpus": "1,2", "impls": arms, "machine_type": "x"})]
    cl = ["BL-META " + cl[0]]
    cpu = {k: [0] * 8 for k in ("cpu", "cpu1", "cpu2")}
    ts = 1_000_000
    for i, arm in enumerate(arms):
        t0 = ts + i * 20000
        cl.append("BL-POINT " + json.dumps(point(arm, t0, 1000.0)))
        busy = busy_by_arm[arm]
        for s in range(13):
            for k in ("cpu1", "cpu2"):
                cpu[k][0] += busy // 2
                cpu[k][3] += 100 - busy // 2
            cpu["cpu"][0] += busy
            cpu["cpu"][3] += 800 - busy
            for k in ("cpu", "cpu1", "cpu2"):
                srv.append("BL-CPU %d %s %s" % (t0 + s * 1000, k, " ".join(str(x) for x in cpu[k])))
            srv.append("BL-PROC %d %s 1 1 %d" % (t0 + s * 1000, arm, 10000 + 100 * i))
    cl.append('BL-META {"kind":"client_done"}')
    (Path(d) / ("client-%d.out" % n)).write_text("\n".join(cl) + "\n")
    (Path(d) / ("server-%d.log" % n)).write_text("\n".join(srv) + "\n")


class Summarize(unittest.TestCase):
    def test_relative_difference_and_verdict(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            mi = res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]
            self.assertAlmostEqual(mi["median_pct"], -5.0, places=3)
            self.assertEqual((mi["same_sign"], mi["n"]), (3, 3))
            self.assertAlmostEqual(res["glibcaa|small|ka|256"]["vs_control"]["cpu_us"]["median_pct"], 0.0, places=6)
            self.assertEqual(res["mimalloc|small|ka|256"]["rss_kb_max"], 10200)
            text = ac.render(rounds, res, meta, 256)
            self.assertIn("mimalloc: 参考: 改善（有効 3 ラウンドとも同符号） / jemalloc: 参考: 差を検出できない", text)

    def test_unsaturated_point_is_excluded_from_verdict(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2):
                # busy 120 は 2 コア分（各 60%）で飽和条件（最小コア 95% 以上）を満たさない
                write_round(d, n, {"glibc": 120, "glibcaa": 120, "mimalloc": 100, "jemalloc": 120})
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            self.assertIn("サーバ未飽和", ac.invalid_reason(res["glibc|small|ka|256"]))
            text = ac.render(rounds, res, meta, 256)
            self.assertIn("参考のみ（A/A の有効ラウンドが 0/2", text)
            self.assertNotIn("改善", text)

    def test_invalid_round_pair_is_excluded_from_ratios(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3, 4):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
            # ラウンド 4 だけ未飽和にして置き換える（全腕 busy 100 = 各コア 50%）
            for f in Path(d).glob("*-4.*"):
                f.unlink()
            write_round(d, 4, {"glibc": 100, "glibcaa": 100, "mimalloc": 90, "jemalloc": 100})
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            mi = res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]
            self.assertEqual((mi["n"], mi["rounds_total"]), (3, 4))
            self.assertIn("ラウンド4: 全反復が無効", mi["excluded"][0])
            self.assertIn("除外 1: ラウンド4", ac.render(rounds, res, meta, 256))
            # 有効が 2 ラウンドしかなければ判定しない
            for f in Path(d).glob("*-3.*"):
                f.unlink()
            write_round(d, 3, {"glibc": 100, "glibcaa": 100, "mimalloc": 90, "jemalloc": 100})
            rounds, cells, meta = ac.collect(d)
            text = ac.render(rounds, ac.summarize(cells), meta, 256)
            self.assertIn("参考のみ（A/A の有効ラウンドが 2/4", text)

    def test_invalid_run_is_dropped_before_aggregation(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
            # ラウンド 1 の mimalloc の唯一の反復を生成機 CPU 過多にすると、そのラウンドは全反復無効になりペアから外れる
            p = Path(d) / "client-1.out"
            lines = []
            for ln in p.read_text().splitlines():
                if ln.startswith("BL-POINT ") and '"impl": "mimalloc"' in ln.replace('"impl":"mimalloc"', '"impl": "mimalloc"'):
                    o = json.loads(ln[len("BL-POINT "):])
                    o["lg_cpu_pct"] = 90.0
                    ln = "BL-POINT " + json.dumps(o)
                lines.append(ln)
            p.write_text("\n".join(lines) + "\n")
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            mi = res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]
            self.assertEqual((mi["n"], mi["rounds_total"]), (2, 3))
            self.assertIn("全反復が無効", mi["excluded"][0])
            self.assertIn("反復除外 1/3", ac.render(rounds, res, meta, 256))

    def test_p99_is_median_of_run_p99(self):
        with tempfile.TemporaryDirectory() as d:
            write_round(d, 1, {"glibc": 200, "glibcaa": 200, "mimalloc": 200, "jemalloc": 200})
            p = Path(d) / "client-1.out"
            out = []
            for ln in p.read_text().splitlines():
                if ln.startswith("BL-POINT ") and '"impl": "glibc"' in ln.replace('"impl":"glibc"', '"impl": "glibc"'):
                    o = json.loads(ln[len("BL-POINT "):])
                    # 同じ窓に反復を 3 つ足す。RPS 順の中央の反復の p99 は 500 だが、p99 の中央値は 700
                    for rps, p99 in ((900.0, 700), (1100.0, 900), (1000.0, 500)):
                        q = dict(o, rps=rps, lat=dict(o["lat"], p99_us=p99))
                        out.append("BL-POINT " + json.dumps(q))
                    continue
                out.append(ln)
            p.write_text("\n".join(out) + "\n")
            rounds, cells, meta = ac.collect(d)
            self.assertEqual(cells[("glibc", "small", "ka", 256)][1]["p99_us"], 700)

    def _add_conns512(self, d, n, rps):
        p = Path(d) / ("client-%d.out" % n)
        out = []
        for ln in p.read_text().splitlines():
            out.append(ln)
            if ln.startswith("BL-POINT "):
                o = json.loads(ln[len("BL-POINT "):])
                out.append("BL-POINT " + json.dumps(dict(o, conns=512, rps=rps)))
        p.write_text("\n".join(out) + "\n")

    def test_rps_growth_gate(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
                self._add_conns512(d, n, 1010.0)  # 256 -> 512 で +1%（飽和）
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            self.assertEqual(res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]["n"], 3)
            self.assertFalse(res["mimalloc|small|ka|256"]["growth_unverified"])
            # 512 側は次の接続数が無いので未検証
            self.assertTrue(res["mimalloc|small|ka|512"]["growth_unverified"])
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
                self._add_conns512(d, n, 1100.0)  # +10% は未飽和
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            mi = res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]
            self.assertEqual(mi["n"], 0)
            self.assertIn("RPS 伸び", mi["excluded"][0])

    def test_invalid_next_point_keeps_growth_unverified(self):
        with tempfile.TemporaryDirectory() as d:
            for n in (1, 2, 3):
                write_round(d, n, {"glibc": 200, "glibcaa": 200, "mimalloc": 190, "jemalloc": 200})
                self._add_conns512(d, n, 1000.0)
                # 512 側の mimalloc を生成機 CPU 過多（全反復無効）にし、RPS も低下させる
                p = Path(d) / ("client-%d.out" % n)
                out = []
                for ln in p.read_text().splitlines():
                    if ln.startswith("BL-POINT "):
                        o = json.loads(ln[len("BL-POINT "):])
                        if o["impl"] == "mimalloc" and o["conns"] == 512:
                            o.update(lg_cpu_pct=95.0, rps=500.0)
                            ln = "BL-POINT " + json.dumps(o)
                    out.append(ln)
                p.write_text("\n".join(out) + "\n")
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(cells)
            self.assertTrue(res["mimalloc|small|ka|256"]["growth_unverified"])
            self.assertFalse(res["glibc|small|ka|256"]["growth_unverified"])

    def test_validity_label_always_shown(self):
        row = {"all_invalid": False, "server_cpu_min_core": 99.0, "loadgen_cpu": 20.0, "errors": 0, "runs_excluded": 0, "runs_total": 3,
               "growth_unverified": True}
        self.assertEqual(ac.validity_label(row, "（RPS 伸び未検証）"), "有効（RPS 伸び未検証）")
        row.update(growth_unverified=False, runs_excluded=1)
        self.assertEqual(ac.validity_label(row, "（RPS 伸び未検証）"), "有効（反復除外 1/3）")

    def test_incomplete_round_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            write_round(d, 1, {"glibc": 200, "glibcaa": 200, "mimalloc": 200, "jemalloc": 200})
            p = Path(d) / "client-1.out"
            p.write_text(p.read_text().replace('BL-META {"kind":"client_done"}\n', ""))
            with self.assertRaises(ac.b.Fail):
                ac.collect(d)



class Sessions(unittest.TestCase):
    """セッション方式（#1321、alloc-compare.sh drive-sessions）の前提を、共有エンジン側で確かめる。"""
    ARMS = ["glibc", "glibcaa", "mimalloc", "jemalloc"]

    def run_rounds(self, sessions, mode="on"):
        import io
        from contextlib import redirect_stderr, redirect_stdout
        from types import SimpleNamespace
        log, pts = [], []

        class Ctl:
            def ask(self, line):
                log.append(line)
                if line.startswith("PROFSTART"):
                    return json.dumps({"ok": True, "perf": "recording"})
                return "OK" if line.startswith("RESTART") else json.dumps({"ok": True, "perf": "recorded"})

        def pt(impl, size, lf, model, c, rate, secs, emit_it=True, extra=None, fields=None):
            log.append("POINT %s %s-%s c=%d emit=%s" % (impl, size, lf, c, emit_it))
            pts.append((impl, dict(fields or {})))
        a = SimpleNamespace(sessions=sessions, round_start=0, warmup=2, duration=10, profile=mode)
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            ac.b.session_rounds(a, Ctl(), self.ARMS, [("large", "rc")], 256, pt, [0])
        return log, pts

    def test_every_window_follows_restart_and_positions_balance(self):
        log, pts = self.run_rounds(8)
        self.assertEqual(len(pts), 8 * 4 * 2)  # 暖機 + 窓
        windows = [i for i, x in enumerate(log) if x.startswith("POINT") and x.endswith("emit=True")]
        self.assertEqual(len(windows), 32)
        for i in windows:
            impl = log[i].split()[1]
            # 窓の直前は PROFSTART、その前が暖機、さらに前が同じ腕の RESTART（古いプロセスで測らない）
            self.assertTrue(log[i - 1].startswith("PROFSTART %s " % impl))
            self.assertEqual(log[i - 2], "POINT %s large-rc c=256 emit=False" % impl)
            self.assertEqual(log[i - 3], "RESTART %s" % impl)
            self.assertTrue(log[i + 1].startswith("PROFSTOP %s " % impl))
        order = [log[i].split()[1] for i in windows]
        for k in range(4):
            pos = [order[s * 4 + k] for s in range(8)]
            self.assertEqual(sorted(pos), sorted(self.ARMS * 2), "位置 %d に各腕が 2 回ずつ来る" % k)
        self.assertTrue(all(f == {"profiled": True} for _, f in pts if f))

    def test_alloc_arm_names_are_accepted(self):
        import os
        import subprocess
        env = dict(os.environ, BL_IMPLS=",".join(self.ARMS))
        r = subprocess.run([sys.executable, "-I", "-c", "import sys; sys.path.insert(0, sys.argv[1]); import baseline_2host as b; print(','.join(b.IMPLS))",
                            str(ROOT / "benches" / "lib")], env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), ",".join(self.ARMS))

    def test_serve_and_perf_probe_use_the_same_cpus(self):
        import os
        import subprocess
        # python3 は exec で起動されるため PATH の偽物、それ以外は関数で差し替える
        code = """set -euo pipefail
source "$1"
uname() { echo Linux; }; hostname() { echo server-addr; }; lscpu() { echo 0,0,0; }
perf_setup() { :; }; perf_probe() { echo "probe $1"; }
echo x >"${BUILD_DIR}/bins"
cmd_perf_setup
cmd_serve"""
        for cpus in (None, "3,4"):
            with self.subTest(cpus=cpus), tempfile.TemporaryDirectory() as d:
                (Path(d) / "alloc-build").mkdir()
                fake = Path(d) / "python3"
                fake.write_text('#!/bin/sh\necho "serve $*"\n')
                fake.chmod(0o755)
                env = {k: v for k, v in os.environ.items() if k != "BASELINE_SERVER_CPUS"}
                env.update(HOME=d, PATH=d + os.pathsep + env["PATH"], **({"BASELINE_SERVER_CPUS": cpus} if cpus else {}))
                r = subprocess.run(["bash", "-c", code, "_", str(ROOT / "benches" / "alloc-compare.sh")], env=env, capture_output=True, text=True, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr)
                probe, serve = r.stdout.splitlines()
                self.assertEqual(probe, "probe " + (cpus or "1,2"))
                self.assertIn(" --cpus %s " % (cpus or "1,2"), serve)

    def test_profile_compare_splits_slow_sessions_per_arm(self):
        import profile_compare as pc
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / "client-1.out"
            rows = []
            for s in range(8):
                for arm in self.ARMS:
                    rps = 50000.0 if (arm == "glibc" and s == 3) else 54000.0 + s
                    rows.append("BL-POINT " + json.dumps({"impl": arm, "size": "large", "life": "rc", "model": "closed", "round": s, "rps": rps, "profiled": True}))
            f.write_text("\n".join(rows) + "\n")
            profiled = set()
            rps = pc.load_rps([], [str(f)], profiled)
            self.assertEqual(len(rps), 32)
            self.assertEqual(len(profiled), 32)
            prof = {k: {"state": "ok", "vm": {}, "leaf": {("server", "a"): 1}, "total": 1, "kinds": {}, "kernel_pct": None} for k in rps}
            out = pc.compare(rps, prof, 0.975, 15, 0.05, profiled)
            by = {i["impl"]: i for i in out["cells"][0]["impls"]}
            self.assertEqual(sorted(by), sorted(self.ARMS))
            self.assertEqual(by["glibc"]["slow_sessions"], [3])
            self.assertEqual([by[a]["n_slow"] for a in ("glibcaa", "mimalloc", "jemalloc")], [0, 0, 0])


if __name__ == "__main__":
    unittest.main()

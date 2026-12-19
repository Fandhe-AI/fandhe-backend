"""benches/lib/pgo_bolt.py と baseline_2host.py の --rounds（ラウンド順）のオフライン検査（標準ライブラリのみ、イシュー #1139）。"""
import json
import os
import shutil
import random
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import baseline_2host as bl  # noqa: E402
import pgo_bolt as pb  # noqa: E402


class RoundOrder(unittest.TestCase):
    def test_each_impl_visits_every_position_over_a_full_cycle(self):
        impls = ["a", "b", "c", "d", "e"]
        pos = {i: set() for i in impls}
        for r in range(10):
            order = bl.round_order(impls, r)
            self.assertEqual(sorted(order), sorted(impls))
            for p, i in enumerate(order):
                pos[i].add(p)
        for i in impls:
            self.assertEqual(pos[i], set(range(5)))

    def test_first_round_keeps_given_order(self):
        self.assertEqual(bl.round_order(["a", "b", "c"], 0), ["a", "b", "c"])

    def test_variants_get_stable_distinct_ports(self):
        self.assertEqual(len(set(bl.IMPLS)), len(bl.IMPLS))
        self.assertEqual(bl.IMPLS[:4], ("fandhe", "axum", "hyper", "actix"))


def write_session(d, factors, rounds, seed=1):
    """合成セッション。サーバ CPU は常に 98%/98%。1 点の窓は 12 秒で、RPS を factor の逆数にして CPU/req を factor 倍にする。"""
    rng = random.Random(seed)
    os.makedirs(d)
    impls = list(factors)
    t = 1_000_000
    points, windows = [], []
    for r in range(rounds):
        for impl in bl.round_order(impls, r):
            for _ in range(3):
                noise = 1 + rng.uniform(-0.004, 0.004)
                rps = 100000.0 / (factors[impl] * noise)
                points.append({"impl": impl, "size": "small", "life": "ka", "model": "closed", "conns": 128, "rps": rps, "non_2xx": 0, "conn_errors": 0,
                               "t0_ms": t, "t1_ms": t + 12000, "lat": {"p50_us": 1, "p90_us": 1, "p99_us": 1, "p999_us": 1, "max_us": 1, "count": 1},
                               "lg_cpu_pct": 20.0, "lg_max_core_pct": 30.0, "round": r})
                windows.append((impl, t))
                t += 13000
    with open(os.path.join(d, "client.out"), "w") as f:
        for p in points:
            f.write("BL-POINT %s\n" % json.dumps(p))
    c = {"cpu": [0] * 8, "cpu1": [0] * 8, "cpu2": [0] * 8}
    proc = {i: [0, 0] for i in impls}
    cur = None
    with open(os.path.join(d, "server.log"), "w") as f:
        f.write("BL-META %s\n" % json.dumps({"kind": "server", "cpus": "1,2", "parity": {i: {"small": {"status": 200}} for i in impls}}))
        for ts in range(1_000_000, t + 1000, 1000):
            for k in ("cpu1", "cpu2"):
                c[k][0] += 98
                c[k][3] += 2
            c["cpu"][0] += 196
            c["cpu"][3] += 604
            for k in ("cpu", "cpu1", "cpu2"):
                f.write("BL-CPU %d %s %s\n" % (ts, k, " ".join(str(x) for x in c[k])))
            for impl, t0 in windows:
                if t0 <= ts < t0 + 13000:
                    cur = impl
            for i in impls:
                if i == cur:
                    proc[i][0] += 60
                    proc[i][1] += 30
                f.write("BL-PROC %d %s %d %d 20000\n" % (ts, i, proc[i][0], proc[i][1]))


class Analyze(unittest.TestCase):
    def run_analyze(self, factors, rounds=10):
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, True)
        s = os.path.join(tmp, "s1")
        write_session(s, factors, rounds)
        out = os.path.join(tmp, "o.json")
        a = type("A", (), {"session": [s], "server_cpus": "1,2", "t_ref": 2.5, "build_json": "", "out": out})()
        self.assertEqual(pb.cmd_analyze(a), 0)
        return json.loads(Path(out).read_text()), tmp

    def test_clear_improvement_is_confirmed_and_aa_is_not_flagged(self):
        d, tmp = self.run_analyze({"fandhe": 1.0, "fandhe-aa": 1.0, "fandhe-pgo": 0.90})
        c = d["cells"][0]
        self.assertAlmostEqual(c["variants"]["fandhe-pgo"]["cpu_us"]["median"], 0.90, places=2)
        self.assertEqual(c["variants"]["fandhe-pgo"]["verdict_cpu_per_req"], "改善（確定）")
        self.assertLess(abs(c["aa"]["cpu_us"]["median"] - 1), 0.01)
        self.assertGreaterEqual(c["aa"]["t_eff_pct"], 2.5)
        # RPS は比が逆向き（1/0.9）でも改善と判定する。
        self.assertEqual(c["variants"]["fandhe-pgo"]["verdict_rps"], "改善（確定）")
        pb.cmd_render(type("R", (), {"input": os.path.join(tmp, "o.json")})())

    def test_effect_below_noise_is_not_confirmed(self):
        d, _ = self.run_analyze({"fandhe": 1.0, "fandhe-aa": 1.0, "fandhe-pgo": 0.999})
        v = d["cells"][0]["variants"]["fandhe-pgo"]
        self.assertNotEqual(v["verdict_cpu_per_req"], "改善（確定）")

    def test_unsaturated_or_erroring_points_are_flagged(self):
        good = {"server_cpu": 99.0, "loadgen_cpu": 20.0, "non_2xx": 0, "conn_errors": 0, "cpu_us": 8.0, "proc_split": {"user_us_per_req": 1, "sys_us_per_req": 1}}
        self.assertEqual(pb.valid_point(good), [])
        self.assertIn("server_cpu", pb.valid_point(dict(good, server_cpu=90.0)))
        self.assertIn("loadgen_cpu", pb.valid_point(dict(good, loadgen_cpu=75.0)))
        self.assertIn("errors", pb.valid_point(dict(good, non_2xx=1)))
        self.assertIn("cpu_unavailable", pb.valid_point(dict(good, cpu_us=None)))

    def test_aa_with_too_few_rounds_blocks_confirmed_verdict(self):
        # 変種側は 10 ラウンドあっても、A/A が 4 ラウンドしかなければ確定判定しない。
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, True)
        s = os.path.join(tmp, "s1")
        write_session(s, {"fandhe": 1.0, "fandhe-aa": 1.0, "fandhe-pgo": 0.90}, 10)
        pts = [l for l in Path(s, "client.out").read_text().splitlines()]
        keep = [l for l in pts if not (l.startswith("BL-POINT") and '"impl": "fandhe-aa"' in l and int(json.loads(l[len("BL-POINT "):])["round"]) >= 4)]
        Path(s, "client.out").write_text("\n".join(keep) + "\n")
        out = os.path.join(tmp, "o.json")
        a = type("A", (), {"session": [s], "server_cpus": "1,2", "t_ref": 2.5, "build_json": "", "out": out})()
        self.assertEqual(pb.cmd_analyze(a), 0)
        c = json.loads(Path(out).read_text())["cells"][0]
        self.assertFalse(c["aa"]["calibrated"])
        self.assertTrue(c["variants"]["fandhe-pgo"]["verdict_cpu_per_req"].startswith("判定不能"))

    def test_mixed_connection_counts_are_rejected(self):
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, True)
        s = os.path.join(tmp, "s1")
        write_session(s, {"fandhe": 1.0, "fandhe-aa": 1.0}, 2)
        lines = Path(s, "client.out").read_text().splitlines()
        first = json.loads(lines[0][len("BL-POINT "):])
        first["conns"] = 64
        lines[0] = "BL-POINT " + json.dumps(first)
        Path(s, "client.out").write_text("\n".join(lines) + "\n")
        with self.assertRaises(pb.Fail):
            pb.collect([s], "1,2")

    def test_ceil_half(self):
        self.assertEqual(pb.ceil_half(2.5), 2.5)
        self.assertEqual(pb.ceil_half(2.51), 3.0)

    def test_verdict_levels(self):
        t = 2.5
        self.assertEqual(pb.verdict({"median": 0.9, "ci90": [0.88, 0.92]}, t), "改善（確定）")
        self.assertTrue(pb.verdict({"median": 0.99, "ci90": [0.98, 0.995]}, t).startswith("改善の傾向"))
        self.assertTrue(pb.verdict({"median": 1.0, "ci90": [0.97, 1.03]}, t).startswith("判定不能"))
        self.assertEqual(pb.verdict({"median": 1.1, "ci90": [1.08, 1.12]}, t), "悪化（確定）")


if __name__ == "__main__":
    unittest.main()

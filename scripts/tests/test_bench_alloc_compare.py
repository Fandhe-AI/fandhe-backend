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
                write_round(d, n, {"glibc": 190, "glibcaa": 190, "mimalloc": 170, "jemalloc": 190})
            rounds, cells, meta = ac.collect(d)
            res = ac.summarize(rounds, cells)
            mi = res["mimalloc|small|ka|256"]["vs_control"]["cpu_us"]
            self.assertAlmostEqual(mi["median_pct"], -100.0 * 20 / 190, places=3)
            self.assertEqual((mi["same_sign"], mi["n"]), (3, 3))
            self.assertAlmostEqual(res["glibcaa|small|ka|256"]["vs_control"]["cpu_us"]["median_pct"], 0.0, places=6)
            self.assertEqual(res["mimalloc|small|ka|256"]["rss_kb_max"], 10200)
            text = ac.render(rounds, res, meta, 256)
            self.assertIn("mimalloc: 改善（全ラウンド同符号） / jemalloc: 差を検出できない", text)

    def test_incomplete_round_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            write_round(d, 1, {"glibc": 190, "glibcaa": 190, "mimalloc": 190, "jemalloc": 190})
            p = Path(d) / "client-1.out"
            p.write_text(p.read_text().replace('BL-META {"kind":"client_done"}\n', ""))
            with self.assertRaises(ac.b.Fail):
                ac.collect(d)


if __name__ == "__main__":
    unittest.main()

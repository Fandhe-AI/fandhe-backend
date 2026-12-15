"""benches/lib/baseline_2host.py のオフライン検査（標準ライブラリのみ。計測・gcloud・oha は使わない）。"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import baseline_2host as b  # noqa: E402
import s1_summary  # noqa: E402,F401


def cpu_rows(t0, busy_core1, busy_core2, secs=12):
    """1 秒ごとの BL-CPU 行。busy_* は 1 秒あたりの busy jiffies（100 = 1 コア全部）。"""
    rows = []
    c = {"cpu": [0] * 8, "cpu1": [0] * 8, "cpu2": [0] * 8}
    for s in range(secs + 1):
        ts = t0 + s * 1000
        for k, busy in (("cpu1", busy_core1), ("cpu2", busy_core2)):
            c[k][0] += busy  # user
            c[k][3] += 100 - busy  # idle
        c["cpu"][0] += busy_core1 + busy_core2
        c["cpu"][3] += 800 - busy_core1 - busy_core2
        for k in ("cpu", "cpu1", "cpu2"):
            rows.append((ts, k) + tuple(c[k]))
    return rows


class WindowStats(unittest.TestCase):
    def test_min_core_and_cpu_per_request(self):
        rows = cpu_rows(1_000_000, 98, 96)
        w = b.window_stats(rows, [], "fandhe", 1_000_000, 1_012_000, ["cpu1", "cpu2"])
        self.assertAlmostEqual(w["min_core_pct"], 96.0, places=3)
        self.assertAlmostEqual(w["dt_s"], 10.0, places=3)
        self.assertEqual(w["busy_all_jiffies"], (98 + 96) * 10)
        run = {"rps": 1000.0, "t0_ms": 1_000_000, "t1_ms": 1_012_000, "conns": 64, "non_2xx": 0, "conn_errors": 0, "lg_cpu_pct": 10.0,
               "lat": {"p50_us": 1, "p90_us": 1, "p99_us": 1, "p999_us": 1, "max_us": 1, "count": 1}}
        agg = b.aggregate([run], rows, [], ["cpu1", "cpu2"], "fandhe")
        # 1940 jiffies / 100 Hz = 19.4 s の CPU を 10 s x 1000 rps = 10000 件で割る = 1940 µs
        self.assertAlmostEqual(agg["cpu_us"], 1940.0, places=1)
        self.assertAlmostEqual(agg["pinned_cpu_us"], 1940.0, places=1)

    def test_too_few_samples_is_unavailable(self):
        rows = cpu_rows(1_000_000, 50, 50, secs=2)
        self.assertIsNone(b.window_stats(rows, [], "fandhe", 1_000_000, 1_002_000, ["cpu1", "cpu2"]))

    def test_missing_pinned_core_is_unavailable(self):
        rows = [r for r in cpu_rows(1_000_000, 50, 50) if r[1] != "cpu2"]
        self.assertIsNone(b.window_stats(rows, [], "fandhe", 1_000_000, 1_012_000, ["cpu1", "cpu2"]))


class Parsers(unittest.TestCase):
    def test_parse_cpus(self):
        self.assertEqual(b.parse_cpus("1,2"), [1, 2])
        self.assertEqual(b.parse_cpus("0-2,5"), [0, 1, 2, 5])
        for bad in ("", "2-1", "a", "1,,2", "1 2"):
            with self.assertRaises(b.Fail):
                b.parse_cpus(bad)

    def test_allowed_ip(self):
        self.assertTrue(b.allowed_ip("10.1.2.3"))
        self.assertTrue(b.allowed_ip("127.0.0.1"))
        self.assertFalse(b.allowed_ip("8.8.8.8"))
        self.assertFalse(b.allowed_ip("0.0.0.0"))

    def test_parse_oha_excludes_deadline_abort_from_errors(self):
        j = {"summary": {"total": 10.0, "slowest": 0.5}, "statusCodeDistribution": {"200": 900, "404": 3},
             "errorDistribution": {"aborted due to deadline": 7, "connection reset": 2},
             "latencyPercentiles": {"p50": 0.001, "p90": 0.002, "p99": 0.003, "p99.9": 0.004}}
        r = b.parse_oha(json.dumps(j), 10)
        self.assertEqual((r["non_2xx"], r["conn_errors"]), (3, 2))
        self.assertAlmostEqual(r["rps"], 90.0)
        self.assertAlmostEqual(r["lat"]["p99_us"], 3000.0)

    def test_lock_version_uses_dependent_package(self):
        lock = ('[[package]]\nname = "hyper"\nversion = "0.14.32"\n\n[[package]]\nname = "hyper"\nversion = "1.13.1"\n\n'
                '[[package]]\nname = "hyper-ref"\nversion = "0.0.0"\ndependencies = [\n "hyper 1.13.1",\n "tokio",\n]\n\n')
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "Cargo.lock")
            Path(p).write_text(lock)
            self.assertEqual(b.lock_version(p, "hyper", "hyper-ref"), "1.13.1")
            self.assertIsNone(b.lock_version(p, "hyper", "missing-pkg"))
            self.assertEqual(b.lock_version(p, "tokio"), None)


class Markers(unittest.TestCase):
    def test_parse_log_rejects_garbage_and_ignores_other_lines(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "x.out"
            p.write_text('noise\nBL-POINT {"a":1}\nBL-CPU 1 cpu 1 2 3 4 5 6 7 8\n')
            r = b.parse_log(p)
            self.assertEqual(r["POINT"], [{"a": 1}])
            self.assertEqual(r["CPU"], [(1, "cpu", 1, 2, 3, 4, 5, 6, 7, 8)])
            p.write_text("BL-CPU x cpu 1\n")
            with self.assertRaises(b.Fail):
                b.parse_log(p)
            p.write_text('BL-POINT {"a":1,"a":2}\n')
            with self.assertRaises(b.Fail):
                b.parse_log(p)


class S1Summary(unittest.TestCase):
    def test_stats_skew_reads_only_stats_lines_per_impl(self):
        import s1_summary
        txt = ("== /x/s1-stats-arm-a.json\n"
               '{"kind":"stats","per_worker":[{"accepted":10,"peak_active":3},{"accepted":30,"peak_active":4}],"skew":{"accepted_max_over_mean":1.5}}\n'
               '{"kind":"acceptor","accepted":40}\n'
               "== /x/s1-stats-tokio.json\n"
               '{"kind":"stats","per_worker":[{"accepted":null,"peak_active":null}],"skew":{"accepted_max_over_mean":null}}\n')
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "stats.txt"
            p.write_text(txt)
            r = s1_summary.stats_skew(str(p))
        self.assertEqual(r["arm-a"]["accepted"], [10, 30])
        self.assertEqual(r["arm-a"]["skew"], 1.5)
        self.assertIsNone(r["tokio"]["skew"])
        self.assertEqual(s1_summary.stats_skew(""), {})

    def test_s1_impls_and_cells_are_registered(self):
        for n in ("tokio", "arm-a", "arm-b"):
            self.assertIn(n, b.IMPLS)
        for s in ("slow", "compress"):
            self.assertIn(s, b.SIZES)
            self.assertIn(b.SCHEMA_SIZE[s], ("plaintext_small", "json_headers_kb"))


if __name__ == "__main__":
    unittest.main()

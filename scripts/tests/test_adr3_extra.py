"""benches/lib/adr3_summary.py と benches/adr3-extra.sh のオフライン検査（標準ライブラリのみ。gcloud・oha・実サーバは使わない、イシュー #1238）。"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import adr3_summary as s  # noqa: E402


def point(impl, rps, p99, rnd=0, model="closed", rate=None):
    return {"impl": impl, "size": "small", "life": "ka", "model": model, "conns": 128, "rps": rps, "rate": rate, "round": rnd, "non_2xx": 0,
            "conn_errors": 0, "lg_cpu_pct": 40.0, "lg_max_core_pct": 60.0, "lat": {"p50_us": 100.0, "p99_us": p99, "p999_us": p99 * 2}}


class SummaryTest(unittest.TestCase):
    def write_client(self, d):
        lines = ["SLICE-BEGIN aa 1000"]
        for rnd, (a, b) in enumerate([(100000, 101000), (100500, 99500)]):
            lines.append("BL-POINT " + json.dumps(point("tokio", a, 1000.0, rnd)))
            lines.append("BL-POINT " + json.dumps(point("tokio-aa", b, 1010.0, rnd)))
        lines += ["BAFF arm-a ignored-line-outside", "SLICE-END aa 2000", "noise", "SLICE-BEGIN skew 3000"]
        lines.append('SK-RESULT {"impl":"arm-a","rep":1,"label":"sat-skew","t0_ms":10000,"t1_ms":20000,"result":{"rps":50000.0,"p99_us":900,"p50_us":80,"p999_us":2000,"max_us":9000,"errors":0,"conns_used":8,"conns_opened":20,"reconnects":3,"placement":{"per-core-a-w0":8,"per-core-a-w1":12}}}')
        lines.append("BAFF arm-a thread 1,2")
        lines.append("SLICE-END skew 4000")
        p = Path(d) / "client.out"
        p.write_text("\n".join(lines) + "\n")
        return p

    def test_closed_and_aa(self):
        with tempfile.TemporaryDirectory() as d:
            doc = s.parse_client(self.write_client(d))
            self.assertEqual(sorted(doc), ["aa", "skew"])
            rows = s.closed_table(doc["aa"]["points"])
            self.assertEqual([r["impl"] for r in rows], ["tokio", "tokio-aa"])
            self.assertEqual(rows[0]["rps"], 100250.0)
            aa = s.aa_stats(rows)
            self.assertEqual(len(aa), 1)
            self.assertEqual(aa[0]["pair"], "tokio-aa/tokio")
            self.assertEqual([x["round"] for x in aa[0]["per_round"]], ["0", "1"])
            self.assertAlmostEqual(aa[0]["per_round"][0]["rps_pct"], 1.0, places=1)
            self.assertAlmostEqual(aa[0]["per_round"][1]["rps_pct"], -1.0, places=1)

    def test_skew_core_busy_and_baff(self):
        with tempfile.TemporaryDirectory() as d:
            doc = s.parse_client(self.write_client(d))
            self.assertEqual(doc["skew"]["baff"], [{"impl": "arm-a", "reply": "thread 1,2"}])
            rows = []
            for sec in range(0, 31):
                ts = 5000 + sec * 1000
                # cpu1 は常に 100% busy、cpu2 は idle
                rows.append((ts, "cpu1", sec * 100, 0, 0, 0, 0, 0, 0, 0))
                rows.append((ts, "cpu2", 0, 0, 0, sec * 100, 0, 0, 0, 0))
            busy = s.core_busy(rows, 10000, 20000)
            self.assertEqual(busy, {"cpu1": 100.0, "cpu2": 0.0})
            t = s.sk_table(doc["skew"]["sk"], rows)
            self.assertEqual(t[0]["reps"][0]["core_busy_pct"]["cpu1"], 100.0)
            self.assertEqual(t[0]["reps"][0]["reconnects"], 3)

    def test_cgstat_and_open_aa(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "server.log"
            log.write_text("BL-CPU x\nCGSTAT thr tokio-w3 quota_pct=200 nr_periods=100 nr_throttled=42 throttled_usec=3800029\nCGSTAT thr arm-a-w2 unavailable\n")
            cg = s.parse_cgstat(log)
            self.assertEqual(cg["thr"]["tokio-w3"]["nr_throttled"], 42)
            self.assertEqual(cg["thr"]["arm-a-w2"], {"unavailable": True})
            rows = [{"impl": "tokio-w3", "cell": "small-ka", "fraction": 0.5, "rate": 1000.0, "p99_us": 1000.0, "p99_by_run": [1000.0]},
                    {"impl": "tokio-w3-aa", "cell": "small-ka", "fraction": 0.5, "rate": 990.0, "p99_us": 1100.0, "p99_by_run": [1100.0]}]
            o = s.open_aa_stats(rows)
            self.assertEqual(len(o), 1)
            self.assertEqual(o[0]["pair"], "tokio-w3-aa/tokio-w3")
            self.assertAlmostEqual(o[0]["p99_pct"], 10.0, places=1)
            self.assertAlmostEqual(o[0]["rate_pct"], -1.0, places=1)

    def test_redact(self):
        r = s.redact({"hostname": "x", "net": {"ip": "192.0.2.3 and /home/alice/x"}, "vm": "fandhe-bench-abc-server", "kernel": "6.8"})
        self.assertEqual(r["hostname"], "<redacted>")
        self.assertEqual(r["net"]["ip"], "<ip> and /<home>/x")
        self.assertEqual(r["vm"], "<vm>")
        self.assertEqual(r["kernel"], "6.8")


class ScriptTest(unittest.TestCase):
    def run_sh(self, snippet):
        return subprocess.run(["bash", "-c", 'source "%s/benches/adr3-extra.sh"; %s' % (ROOT, snippet)], capture_output=True, text=True, timeout=60)

    def test_slices_and_ports(self):
        r = subprocess.run(["bash", str(ROOT / "benches/adr3-extra.sh"), "slices"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("skew: tokio arm-a arm-b", r.stdout)
        self.assertEqual(self.run_sh("slice_cpus aa; slice_cpus scale3; slice_cpus scale1").stdout.split(), ["1,2", "1,2,3", "1"])
        out = self.run_sh("slice_port_base aa; slice_port_base skew; slice_ctl_port aa; slice_ctl_port skew").stdout.split()
        self.assertEqual(out, ["3200", "3380", "3500", "3509"])

    def test_names_are_valid_bl_impls(self):
        import re
        r = self.run_sh('for s in $ALL_SLICES; do slice_names "$s"; done')
        names = r.stdout.split()
        self.assertTrue(names)
        for n in names:
            self.assertRegex(n, r"^[a-z][a-z0-9-]{2,13}$")

    def test_wrapper_flags(self):
        with tempfile.TemporaryDirectory() as d:
            w = Path(d) / "w"
            r = self.run_sh('SPIKE_BIN="/opt/sp ace/spike"; write_wrapper "%s" a-bt2 a-bt2:a:2:1:2:-:- blk' % w)
            self.assertEqual(r.returncode, 0, r.stderr)
            t = w.read_text()
            self.assertIn("--arm a --workers 2 --ac13 --pin --blocking-threads 2", t)
            self.assertIn("adr3-stats-blk-a-bt2.json", t)
            self.assertNotIn("cgroup", t)
            self.assertIn("exec /opt/sp\\ ace/spike", t)
            r = self.run_sh('write_wrapper "%s" tokio-w3 tokio-w3:baseline:3:0:-:40000:200 thr' % w)
            self.assertEqual(r.returncode, 0, r.stderr)
            t = w.read_text()
            self.assertIn("--max-connections 40000", t)
            self.assertIn('echo "200000 100000"', t)
            self.assertNotIn("--pin", t)

    def test_wrapper_rejects_bad_values(self):
        with tempfile.TemporaryDirectory() as d:
            w = Path(d) / "w"
            for spec in ("x:evil:2:1:-:-:-", "x:a:0:1:-:-:-", "x:a:2:1:abc:-:-", "x:a:2:1:-:1;rm:-", "x:a:2:1:-:-:5x"):
                r = self.run_sh('write_wrapper "%s" nm-xyz "%s" aa' % (w, spec))
                self.assertEqual(r.returncode, 2, spec)

    def test_skew_partial_failure_keeps_result_and_fails(self):
        with tempfile.TemporaryDirectory() as d:
            fake = Path(d) / "sk"
            fake.write_text("#!/usr/bin/env bash\necho '{\"errors\":3,\"rps\":1.0}'\necho 'completed with 3 errors' >&2\nexit 1\n")
            fake.chmod(0o755)
            r = self.run_sh('SKEW_BIN="%s" ADR3_FAST=1; skew_run 192.0.2.1 3200 "arm-a"' % fake)
            self.assertEqual(r.returncode, 1)
            self.assertIn('"result":{"errors":3,"rps":1.0}', r.stdout)

    def test_sk_table_keeps_done_rps(self):
        sk = [{"impl": "arm-a", "rep": i, "label": "r80-skew", "t0_ms": 0, "t1_ms": 1,
               "result": {"rps": 80000.0, "done_rps": d, "p99_us": 1, "p50_us": 1, "p999_us": 1, "max_us": 1, "errors": 0}} for i, d in ((1, 79000.0), (2, 78000.0))]
        out = s.sk_table(sk, [])
        self.assertEqual(out[0]["done_rps"], 78500.0)
        sk[0]["result"].pop("done_rps"); sk[1]["result"].pop("done_rps")
        self.assertIsNone(s.sk_table(sk, [])[0]["done_rps"])

    def test_wrapper_rejects_bad_slice_name(self):
        with tempfile.TemporaryDirectory() as d:
            w = Path(d) / "w"
            for sl in ('a";rm', "A", "x y", "1aa"):
                r = self.run_sh('write_wrapper "%s" nm-xyz nm-xyz:a:2:1:-:-:- "%s"' % (w, sl))
                self.assertEqual(r.returncode, 2, sl)

    def test_drive_args_become_array_without_eval(self):
        # 値内の空白（`\ `）が 1 要素に保たれること。cmd_drive は eval を使わない
        r = self.run_sh('IFS=" " read -a a <<<"$(slice_drive_args aa)"; printf "[%s]\\n" "${a[@]}"')
        self.assertEqual(r.returncode, 0)
        self.assertIn("[small-ka small-rc spawn-ka spawn4-ka]", r.stdout)
        body = (ROOT / "benches" / "adr3-extra.sh").read_text()
        self.assertNotRegex(body, r"(?m)^\s*eval\s", "cmd_drive が eval を使っている")

    def test_skew_failure_propagates(self):
        r = self.run_sh('SKEW_BIN=false ADR3_FAST=1; skew_run 192.0.2.1 3200 "arm-a"')
        self.assertEqual(r.returncode, 1)
        self.assertIn("skew-client failed", r.stdout)

    def test_fast_args(self):
        r = subprocess.run(["bash", "-c", 'source "%s/benches/adr3-extra.sh"; ADR3_FAST=1 fast_args "--duration 8 --runs 4 --rounds 3 --ws-hold 2000"' % ROOT], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout.strip(), "--duration 2 --runs 1 --rounds 1 --ws-hold 20")
        r = subprocess.run(["bash", "-c", 'source "%s/benches/adr3-extra.sh"; ADR3_FAST=1 fast_args "--open-runs 0 --perf-secs 0"' % ROOT], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout.strip(), "--open-runs 0 --perf-secs 0")


if __name__ == "__main__":
    unittest.main()

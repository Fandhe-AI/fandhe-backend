"""benches/lib/baseline_2host.py のオフライン検査（標準ライブラリのみ。計測・gcloud・oha は使わない）。"""
import io
import json
import os
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import baseline_2host as b  # noqa: E402
import net_diag_summary as nds  # noqa: E402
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
        r = b.parse_oha(json.dumps(j))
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


def impl_parity(**over):
    """4 実装が一致している正常な parity（実測の形）。over は large に上書きする値。"""
    large = {"status": 200, "headers": ["content-length", "content-type", "x-request-id"], "header_values": {"content-length": "10", "content-type": "application/json", "x-request-id": "r"},
             "has_date": True, "content_type": "application/json", "content_length": "10", "body_sha256": "ab" * 32, "body_bytes": 10}
    large.update(over)
    small = {"status": 200, "headers": ["content-length"], "has_date": True, "content_type": "(none)", "content_length": "2", "body_sha256": "cd" * 32, "body_bytes": 2}
    return {"small": small, "large": large, "not_found_status": 404, "malformed_status": 400}


class Parity(unittest.TestCase):
    def test_matching_impls_pass_and_small_content_type_may_differ(self):
        a, b_ = impl_parity(), impl_parity()
        b_["small"] = dict(b_["small"], content_type="text/plain; charset=utf-8", headers=["content-length", "content-type"])
        b.check_parity({"fandhe": a, "axum": b_})

    def test_mismatch_aborts(self):
        base = impl_parity()
        cases = {
            "large.body_sha256": impl_parity(body_sha256="ef" * 32),
            "large.status": impl_parity(status=201),
            "large.content_type": impl_parity(content_type="text/plain"),
            "large.headers": impl_parity(headers=["content-length", "content-type"]),
            "large.header_values": impl_parity(header_values={"content-length": "10", "content-type": "application/json", "x-request-id": "other"}),
        }
        for what, other in cases.items():
            with self.assertRaises(b.Fail, msg=what) as cm:
                b.check_parity({"fandhe": base, "axum": other})
            self.assertIn(what, str(cm.exception))
        small_diff = impl_parity()
        small_diff["small"] = dict(small_diff["small"], body_sha256="00" * 32)
        with self.assertRaises(b.Fail):
            b.check_parity({"fandhe": base, "axum": small_diff})
        st = dict(impl_parity(), not_found_status=200)
        with self.assertRaises(b.Fail):
            b.check_parity({"fandhe": base, "axum": st})

    def test_content_length_must_match_body(self):
        with self.assertRaises(b.Fail):
            b.check_parity({"fandhe": impl_parity(content_length="11")})

    def test_missing_response_and_empty_are_rejected(self):
        with self.assertRaises(b.Fail):
            b.check_parity({})
        with self.assertRaises(b.Fail):
            b.check_parity({"fandhe": impl_parity(), "axum": {"small": None, "large": None}})


class StalePid(unittest.TestCase):
    def proc_with(self, d, pid, argv):
        (Path(d) / str(pid)).mkdir()
        (Path(d) / str(pid) / "cmdline").write_bytes(b"\0".join(a.encode() for a in argv) + b"\0")

    def test_rejects_unsafe_pids(self):
        with tempfile.TemporaryDirectory() as d:
            self.proc_with(d, 4242, ["python3", "-I", "/x/baseline_2host.py", "serve"])
            for bad in ("0", "1", "-1", "-4242", "", "abc", "12 34", str(os.getpid())):
                self.assertIsNone(b.stale_serve_pid(bad, d), bad)
            self.assertEqual(b.stale_serve_pid("4242\n", d), 4242)

    def test_requires_serve_cmdline(self):
        with tempfile.TemporaryDirectory() as d:
            self.proc_with(d, 5000, ["sleep", "100"])
            self.proc_with(d, 5001, ["python3", "-I", "/x/baseline_2host.py", "drive"])
            self.assertIsNone(b.stale_serve_pid("5000", d))
            self.assertIsNone(b.stale_serve_pid("5001", d))
            self.assertIsNone(b.stale_serve_pid("5002", d))


class LogValidation(unittest.TestCase):
    def test_short_or_negative_rows_are_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "x.log"
            for line in ("BL-CPU 1 cpu 1 2 3", "BL-CPU 1 cpu 1 2 3 4 5 6 7 8 9", "BL-CPU 1 cpu 1 2 3 4 5 -6 7 8", "BL-CPU 1 foo 1 2 3 4 5 6 7 8",
                         "BL-PROC 1 fandhe 1 2", "BL-PROC 1 fandhe 1 -2 3"):
                p.write_text(line + "\n")
                with self.assertRaises(b.Fail, msg=line):
                    b.parse_log(p)
            p.write_text("BL-PROC 1 fandhe 1 2 3\n")
            self.assertEqual(b.parse_log(p)["PROC"], [(1, "fandhe", 1, 2, 3)])

    def test_assemble_rejects_missing_server_meta(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "client-1.out").write_text('BL-META {"kind":"client","commit":"x"}\nBL-META {"kind":"client_done"}\n')
            (Path(d) / "server-1.log").write_text("BL-CPU 1 cpu 1 2 3 4 5 6 7 8\n")
            with self.assertRaises(b.Fail) as cm:
                b.assemble(d, str(Path(d) / "o.json"), str(Path(d) / "o.ext.json"), b.THR)
            self.assertIn("server META", str(cm.exception))


class Outputs(unittest.TestCase):
    def test_write_atomic_creates_parent_and_keeps_temp_beside_target(self):
        with tempfile.TemporaryDirectory() as d:
            target = Path(d) / "a" / "b" / "side.json"
            b.write_atomic(target, "x\n")
            self.assertEqual(target.read_text(), "x\n")
            self.assertEqual([f.name for f in target.parent.iterdir()], ["side.json"])
            b.write_atomic(target, "y\n")
            self.assertEqual(target.read_text(), "y\n")

    def test_slice_server_raw_follows_the_measuring_slice(self):
        raw = {"1": {"path": "server-1.log", "sha256": "a" * 64, "bytes": 1}, "2": {"path": "server-2.log", "sha256": "b" * 64, "bytes": 2}}
        self.assertEqual(b.slice_server_raw([{"_slice": "2"}, {"_slice": "2"}], raw)["path"], "server-2.log")
        self.assertEqual(b.slice_server_raw([{"_slice": "1"}], raw)["path"], "server-1.log")
        for bad in ([{"_slice": "1"}, {"_slice": "2"}], [{"_slice": "9"}], [{}]):
            with self.assertRaises(b.Fail):
                b.slice_server_raw(bad, raw)


class M5Reject(unittest.TestCase):
    def m5_dir(self, d, names):
        for n in names:
            (Path(d) / "m5" / n).mkdir(parents=True)
            case = {"id": "m5-reject-bench-gate-401", "target": "reject-bench", "metric": "M5", "raw": [{"path": "raw/x.json", "sha256": "0" * 64, "bytes": 1}]}
            doc = {"targets": [{"name": "reject-bench", "kind": "fandhe"}], "cases": [case]}
            (Path(d) / "m5" / n / "result.json").write_text(json.dumps(doc))
            (Path(d) / "m5" / n / "summary.json").write_text(json.dumps({"paths": [{"path": "gate_401", "metric": "M5"}]}))

    def test_reject_server_results_and_target_are_aggregated(self):
        with tempfile.TemporaryDirectory() as d:
            self.m5_dir(d, ["fandhe", "fandhe-reject-server"])
            cases, rows = b.m5_cases(d, ["fandhe", "axum"])
            self.assertEqual(sorted(c["target"] for c in cases), ["fandhe", "fandhe-reject-server"])
            self.assertEqual(len({c["id"] for c in cases}), 2)
            self.assertIn("fandhe-reject-server", {r["impl"] for r in rows})
            self.assertEqual([c["raw"][0]["path"] for c in cases if c["target"] == "fandhe-reject-server"], ["m5/fandhe-reject-server/raw/x.json"])
            ts = b.m5_targets(d)
            self.assertEqual([t["name"] for t in ts], ["fandhe-reject-server"])

    def test_no_reject_server_dir_yields_nothing(self):
        with tempfile.TemporaryDirectory() as d:
            self.m5_dir(d, ["fandhe"])
            self.assertEqual(b.m5_targets(d), [])


def slice_metas(impls=("fandhe axum", "hyper actix"), **over):
    cm = [{"kind": "client", "commit": "a" * 40, "dirty": False, "nproc": 16, "machine_type": "c4-standard-16", "oha_version": "oha 1.15.0",
           "args": {"impls": i, "cells": "small-ka", "conns": "64 128", "duration_s": 10, "warmup_s": 2, "runs": 3, "open_connections": 256, "open_runs": 2}} for i in impls]
    sm = [{"kind": "server", "nproc": 8, "machine_type": "c3-standard-8", "cpus": "1,2", "port_base": 3200, "impls": ["fandhe", "axum", "hyper", "actix"],
           "lscpu_topology": "0,0,0"} for _ in impls]
    return cm, sm


class Slices(unittest.TestCase):
    def test_consistent_slices_pass(self):
        b.check_slices(*slice_metas())

    def test_mismatched_conditions_are_rejected(self):
        for mutate, what in ((lambda c, s: c[1]["args"].update(duration_s=30), "args"), (lambda c, s: c[1]["args"].update(runs=5), "args"),
                             (lambda c, s: c[1].update(commit="b" * 40), "commit"), (lambda c, s: c[1].update(machine_type="c4-standard-8"), "machine_type"),
                             (lambda c, s: s[1].update(cpus="3,4"), "cpus"), (lambda c, s: s[1].update(nproc=4), "nproc"),
                             (lambda c, s: c[1].update(dirty=True), "dirty"), (lambda c, s: s[1].update(port_base=3300), "port_base"),
                             (lambda c, s: s[1].update(bench_listen_backlog="128"), "bench_listen_backlog")):
            c, s = slice_metas()
            mutate(c, s)
            with self.assertRaises(b.Fail, msg=what) as cm:
                b.check_slices(c, s)
            self.assertIn(what, str(cm.exception))

    def test_duplicate_impl_and_count_mismatch_are_rejected(self):
        c, s = slice_metas(impls=("fandhe axum", "axum hyper"))
        with self.assertRaises(b.Fail):
            b.check_slices(c, s)
        c, s = slice_metas()
        with self.assertRaises(b.Fail):
            b.check_slices(c, s[:1])
        c, s = slice_metas(impls=("fandhe axum", "hyper nope"))
        with self.assertRaises(b.Fail):
            b.check_slices(c, s)


class PerfKernel(unittest.TestCase):
    def test_kernel_modules_count_as_kernel(self):
        p = {"tag": "x", "dso": [{"dso": "[kernel.kallsyms]", "pct": 60.0, "samples": 6}, {"dso": "[gve]", "pct": 3.5, "samples": 1},
                                 {"dso": "[sch_fq_codel]", "pct": 0.5, "samples": 1}, {"dso": "core-bench", "pct": 30.0, "samples": 3},
                                 {"dso": "[vdso]", "pct": 6.0, "samples": 1}]}
        r = b.reclassify_perf(p)
        self.assertAlmostEqual(r["kernel_pct"], 64.0)
        self.assertAlmostEqual(r["user_pct"], 36.0)
        self.assertTrue(b.is_kernel_dso("[kernel.kallsyms]") and b.is_kernel_dso("[gve]") and b.is_kernel_dso("nf_tables.ko"))
        self.assertFalse(b.is_kernel_dso("libc.so.6") or b.is_kernel_dso("[vdso]") or b.is_kernel_dso("actix-ref"))
        self.assertEqual(b.reclassify_perf({"tag": "t", "unavailable": "perf が無い"}), {"tag": "t", "unavailable": "perf が無い"})


class SpikeLimits(unittest.TestCase):
    GOLDEN = {"max_body_bytes": 1048576, "read_timeout_ms": 30000, "keep_alive": True}
    DUMP = "read_timeout_ms = 30000  # source: server-limits\nmax_body_bytes = 1048576  # source: server-limits\nspike.arm = a  # source: spike\n"

    def test_dump_parser_keeps_plain_keys_only(self):
        d = b.parse_spike_dump(self.DUMP)
        self.assertEqual(d, {"read_timeout_ms": 30000, "max_body_bytes": 1048576})

    def test_matched_only_when_everything_is_verified(self):
        d = b.parse_spike_dump(self.DUMP)
        self.assertEqual(b.spike_limits_status(self.GOLDEN, d, True, "pass"), ("matched", None))
        for args, why in (((self.GOLDEN, None, True, "pass"), "ダンプ"), ((self.GOLDEN, d, True, "fail"), "limits_golden"), ((self.GOLDEN, d, False, "pass"), "build_server"),
                          ((self.GOLDEN, dict(d, max_body_bytes=1), True, "pass"), "max_body_bytes"), ((self.GOLDEN, {"spike_only": 1}, True, "pass"), "共通")):
            status, reason = b.spike_limits_status(*args)
            self.assertEqual(status, "mismatched", why)
            self.assertIn(why, reason)

    def test_build_server_setter_detection(self):
        ok = "pub fn build_server(a: bool) -> Server {\n    Server::new().handler(H)\n}\n"
        self.assertTrue(b.build_server_setter_free(ok))
        self.assertFalse(b.build_server_setter_free(ok.replace(".handler(H)", ".handler(H).max_body_bytes(1)")))
        self.assertFalse(b.build_server_setter_free(ok.replace(".handler(H)", ".handler(H).read_timeout(1)")))
        self.assertFalse(b.build_server_setter_free("fn other() {}\n"))
        self.assertTrue(b.build_server_setter_free((ROOT / "benches/spikes/per-core/src/handler.rs").read_text(encoding="utf-8")))


class CoreBenchLimits(unittest.TestCase):
    """#1440: 実物の core-bench.rs・limits.golden・server.rs で、上限判定が今の計測用サーバーに追随していることを確かめる。"""
    SRC = (ROOT / "crates/core/examples/core-bench.rs").read_text(encoding="utf-8")
    GOLDEN = b.parse_golden((ROOT / "crates/core/tests/golden/limits.golden").read_text(encoding="utf-8"))
    SERVER = (ROOT / "crates/core/src/server.rs").read_text(encoding="utf-8")
    NON_LIMIT = {"handler", "middleware", "gate", "async_check", "upgrade_handler", "interceptor", "diagnostics", "websocket", "graphql", "openapi", "openapi_with",
                 "cors", "compression", "static_files", "tracing", "webrtc", "webrtc_proxy", "jwt", "csrf", "hub_wiring"}

    def status(self, src=None, golden=None, gt="pass"):
        return b.core_bench_limits_status(self.SRC if src is None else src, self.GOLDEN if golden is None else golden, gt)

    def mutate(self, old, new):
        self.assertIn(old, self.SRC)
        return self.SRC.replace(old, new)

    def test_real_core_bench_matches(self):
        st, reason, calls = self.status()
        self.assertEqual((st, reason), ("matched", None))
        self.assertEqual([(c["method"], c["value"], c["ok"]) for c in calls], [("listen_backlog", 1024, True)])

    def test_unmonitored_initializer_is_unresolvable(self):
        """既定値の末尾だけ見ず、初期化式全体が BENCH_LISTEN_BACKLOG の読み取り形でなければ解けない（#1440 レビュー）。"""
        env = 'std::env::var("BENCH_LISTEN_BACKLOG")\n        .ok()\n        .and_then(|v| v.parse::<u32>().ok())\n        .unwrap_or(1024)'
        self.assertIn(env, self.SRC)
        for repl in ("Some(128u32).unwrap_or(1024)", 'std::env::var("OTHER_BACKLOG").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(1024)'):
            st, reason, calls = self.status(self.mutate(env, repl))
            self.assertEqual(st, "mismatched", repl)
            self.assertIn("値に解けない", reason)
            self.assertIsNone(calls[0]["value"])

    def test_changed_settings_mismatch(self):
        for old, new, want in ((".unwrap_or(1024)", ".unwrap_or(128)", "listen_backlog"), (".listen_backlog(backlog)", ".listen_backlog(64)", "listen_backlog"),
                               (".listen_backlog(backlog)", ".listen_backlog(backlog).max_connections(1)", "max_connections"),
                               ("let server = Server::new()", "let _x = Server::new();\n    let server = Server::new()", "Server")):
            st, reason, _ = self.status(self.mutate(old, new))
            self.assertEqual(st, "mismatched", new)
            self.assertIn(want, reason)

    def test_unresolvable_identifier_mismatch(self):
        for pre in ("let backlog = backlog / 8;\n    ", "let backlog = 1;\n    ", "let mut backlog = backlog;\n    ", "backlog = 1;\n    ", "backlog += 1;\n    "):
            st, reason, _ = self.status(self.mutate("let server = Server::new()", pre + "let server = Server::new()"))
            self.assertEqual(st, "mismatched", pre)
            self.assertIn("listen_backlog", reason)

    def test_non_limit_iterator_methods_ignored(self):
        st, reason, _ = self.status(self.mutate("let server = Server::new()", "let _m = [1].iter().max_by_key(|x| **x);\n    let _n = [1].iter().max_by(|a, b| a.cmp(b));\n    let server = Server::new()"))
        self.assertEqual((st, reason), ("matched", None))

    def test_golden_is_the_reference(self):
        self.assertEqual(self.status(golden=dict(self.GOLDEN, listen_backlog=512))[0], "mismatched")
        self.assertEqual(self.status(self.mutate(".listen_backlog(backlog)", ".listen_backlog(1024)"))[0], "matched")
        self.assertEqual(self.status(gt="fail")[0], "mismatched")

    def test_every_golden_key_is_detected(self):
        for k in self.GOLDEN:
            name = k[:-3] if k.endswith("_ms") else k
            st, reason, _ = self.status(self.mutate(".listen_backlog(backlog)", ".listen_backlog(backlog).%s(1)" % name))
            self.assertEqual(st, "mismatched", k)
            self.assertIn(name, reason)

    def test_every_server_setter_is_detected_or_allowed(self):
        names = set(re.findall(r"pub fn ([a-z_0-9]+)\(mut self", self.SERVER))
        self.assertIn("listen_backlog", names)
        for n in sorted(names - self.NON_LIMIT):
            self.assertTrue(b.limit_setter_calls("Server::new().%s(1)" % n, self.GOLDEN), n)

    def test_no_prefix_confusion(self):
        c = b.limit_setter_calls("s.read_timeout_resets_at_first_byte(false);", self.GOLDEN)
        self.assertEqual([(x["method"], x["ok"]) for x in c], [("read_timeout_resets_at_first_byte", True)])
        c = b.limit_setter_calls("s\n    .read_timeout\n    (\n 30000)", self.GOLDEN)
        self.assertEqual([(x["method"], x["ok"]) for x in c], [("read_timeout", True)])

    def test_shadowing_without_let_mismatch(self):
        for new in ("(|backlog: u32| Server::new().handler(BenchHandler).listen_backlog(backlog))(1)",):
            src = self.mutate("Server::new().handler(BenchHandler).listen_backlog(backlog)", new)
            st, reason, _ = self.status(src)
            self.assertEqual(st, "mismatched")
            self.assertIn("listen_backlog", reason)
        pre = "if let Some(backlog) = Some(1u32) { let _ = backlog; }\n    "
        st, _, _ = self.status(self.mutate("let server = Server::new()", pre + "let server = Server::new()"))
        self.assertEqual(st, "mismatched")

    def test_base_tree_without_listen_backlog_in_golden(self):
        golden = {k: v for k, v in self.GOLDEN.items() if k != "listen_backlog"}
        base = "let server = Server::new().handler(BenchHandler);\n"
        self.assertEqual(self.status(base, golden)[0], "matched")
        self.assertEqual(self.status(base.replace("BenchHandler);", "BenchHandler).listen_backlog(1024);"), golden)[0], "mismatched")

    def test_setter_check_cli(self):
        gp = str(ROOT / "crates/core/tests/golden/limits.golden")
        run = lambda *p: b.main(["setter-check", "--golden", gp, *p])  # noqa: E731
        with tempfile.TemporaryDirectory() as d:
            ok = Path(d) / "ok.rs"
            ok.write_text(self.SRC, encoding="utf-8")
            bad = Path(d) / "sub"
            bad.mkdir()
            (bad / "bad.rs").write_text(self.mutate(".unwrap_or(1024)", ".unwrap_or(1)"), encoding="utf-8")
            with mock_stderr():
                self.assertEqual(run(str(ROOT / "crates/core/examples/core-bench.rs"), str(ROOT / "benches/reject/src")), 0)
                self.assertEqual(run(str(ok)), 0)
                self.assertEqual(run(str(ok), d), 1)
                self.assertEqual(run(str(Path(d) / "none")), 2)  # 異常は 2（不一致の 1 と区別する）

    def test_cfg_test_non_mod_does_not_hide_later_setters(self):
        src = "#[cfg(test)]\nuse foo::bar;\nfn main(){ Server::new().handler(H).max_connections(1); }\n#[cfg(test)]\nmod tests { fn t(){ x.max_connections(2); } }\n"
        calls = b.limit_setter_calls(src, self.GOLDEN)
        self.assertEqual([(c["method"], c["value"]) for c in calls], [("max_connections", 1)])
        self.assertFalse(calls[0]["ok"])

    def test_setter_check_symlinks(self):
        import tempfile
        run = lambda *p: b.cmd_setter_check(type("A", (), {"golden": str(ROOT / "crates/core/tests/golden/limits.golden"), "paths": list(p)}))
        with tempfile.TemporaryDirectory() as d:
            real = Path(d) / "real.rs"
            real.write_text("fn main(){}", encoding="utf-8")
            link = Path(d) / "link.rs"
            link.symlink_to(real)
            sub = Path(d) / "dir"
            sub.mkdir()
            (Path(d) / "elsewhere.rs").write_text(self.mutate(".unwrap_or(1024)", ".unwrap_or(1)"), encoding="utf-8")
            (sub / "ok.rs").write_text("fn main(){}", encoding="utf-8")
            (sub / "bad_link.rs").symlink_to(Path(d) / "elsewhere.rs")
            with self.assertRaises(b.Fail):
                run(str(link))
            self.assertEqual(run(str(sub)), 0)  # 配下の symlink は飛ばす

    def test_listen_backlog_override_is_recorded_in_targets(self):
        def targets(ov):
            smeta = {"impls": ["fandhe"], "parity": {}, **({"bench_listen_backlog": ov} if ov else {})}
            bmeta = {"profile": {"name": "r", "lto": "fat", "codegen_units": 1, "opt_level": "3", "panic": "abort"},
                     "impls": {"fandhe": {"version": "1", "source": "s", "lock_path": "l", "lock_sha256": "x", "limits": dict(self.GOLDEN), "limits_golden": {"status": "matched"}}}}
            return b.impl_targets(smeta, bmeta)[0]
        for ov in (None, "1024"):
            self.assertEqual(targets(ov)["limits_golden"]["status"], "matched")
        t = targets("128")
        self.assertEqual((t["limits_golden"]["status"], t["limits"]["listen_backlog"]), ("mismatched", 128))
        self.assertIn("BENCH_LISTEN_BACKLOG", t["limits_golden"]["reason"])
        smeta = {"impls": ["fandhe"], "parity": {}, "bench_listen_backlog": "128"}
        bmeta = {"profile": {"name": "r", "lto": "fat", "codegen_units": 1, "opt_level": "3", "panic": "abort"},
                 "impls": {"fandhe": {"version": "1", "source": "s", "lock_path": "l", "lock_sha256": "x", "limits": dict(self.GOLDEN), "limits_golden": {"status": "mismatched", "reason": "元の理由"}}}}
        self.assertIn("元の理由", b.impl_targets(smeta, bmeta)[0]["limits_golden"]["reason"])


class mock_stderr:
    def __enter__(self):
        self.old, sys.stderr = sys.stderr, io.StringIO()

    def __exit__(self, *a):
        sys.stderr = self.old


class Refs(unittest.TestCase):
    def test_duplicate_reference_cells_are_rejected(self):
        r = {"impl": "tokio", "size": "small", "life": "ka", "rps": 1.0}
        self.assertEqual(len(b.build_refs([r, dict(r, impl="arm-a")])), 2)
        with self.assertRaises(b.Fail):
            b.build_refs([r, dict(r, rps=2.0)])


class CtlReconnect(unittest.TestCase):
    def test_ask_reconnects_when_server_closed_the_idle_connection(self):
        import socket
        import threading
        ls = socket.socket()
        ls.bind(("127.0.0.1", 0))
        ls.listen(2)
        port = ls.getsockname()[1]

        def serve():
            for reply in ("OK", "BYE"):
                c, _ = ls.accept()
                f = c.makefile("rw", encoding="utf-8", newline="\n")
                f.readline()
                f.write(reply + "\n")
                f.flush()
                f.close()
                c.close()  # サーバの無通信タイムアウトで閉じた状況
        th = threading.Thread(target=serve, daemon=True)
        th.start()
        ctl = b.Ctl("127.0.0.1", port)
        self.assertEqual(ctl.ask("STATUS"), "OK")
        self.assertEqual(ctl.ask("BYE"), "BYE")
        th.join(5)
        ls.close()


class WaitCtl(unittest.TestCase):
    """サーバ待ちが、待機の上限を超えて sleep しないこと。"""

    def wait(self, wait_s, replies):
        """replies は試行ごとの結果（None は接続失敗、それ以外は STATUS の応答）。尽きたら接続失敗。時計は sleep でだけ進む。"""
        now, slept, closed, left = [0.0], [], [], list(replies)

        class Fake:
            def __init__(self, r):
                self.r = r

            def ask(self, line):
                return self.r

            def close(self):
                closed.append(self.r)

        def connect():
            r = left.pop(0) if left else None
            if r is None:
                raise ConnectionRefusedError
            return Fake(r)

        def sleep(s):
            slept.append(s)
            now[0] += s
        return b.wait_ctl(connect, wait_s, lambda: now[0], sleep), slept, closed

    def test_zero_wait_tries_once_without_sleep(self):
        self.assertEqual(self.wait(0, []), (None, [], []))
        ctl, slept, _ = self.wait(0, ["OK"])
        self.assertEqual((ctl.r, slept), ("OK", []))

    def test_sleep_never_exceeds_the_limit(self):
        self.assertEqual(self.wait(12, [])[:2], (None, [5, 5, 2]))
        self.assertEqual(self.wait(3, [])[:2], (None, [3]))

    def test_connects_at_the_last_moment(self):
        ctl, slept, _ = self.wait(7, [None, None, "OK"])
        self.assertEqual((ctl.r, slept), ("OK", [5, 2]))

    def test_unexpected_status_is_not_used(self):
        self.assertEqual(self.wait(5, ["BUSY", "BUSY"]), (None, [5], ["BUSY", "BUSY"]))


class ChildEnv(unittest.TestCase):
    def test_s1_count_is_validated_and_passed(self):
        base = {"PATH": "/usr/bin", "HOME": "/h", "SECRET_TOKEN": "x"}
        e = b.child_env("10.0.0.1:3200", dict(base, S1_COUNT="on"))
        self.assertEqual((e["S1_COUNT"], e["BIND_ADDR"]), ("on", "10.0.0.1:3200"))
        self.assertNotIn("SECRET_TOKEN", e)
        self.assertNotIn("S1_COUNT", b.child_env("10.0.0.1:3200", base))
        for bad in ("yes", "", "on; id", "ON"):
            with self.assertRaises(b.Fail):
                b.child_env("10.0.0.1:3200", dict(base, S1_COUNT=bad))


class CtlClose(unittest.TestCase):
    def test_closing_both_file_and_socket_delivers_eof_to_the_peer(self):
        import socket
        a, peer = socket.socketpair()
        f = a.makefile("rw", encoding="utf-8", newline="\n")
        a.close()  # 修正前の挙動: makefile が保持するためソケットは閉じず、対向に EOF が届かない
        with self.assertRaises(socket.timeout):
            peer.settimeout(0.3)
            peer.recv(1)
        b.close_ctl_conn(f, a)
        peer.settimeout(5)
        self.assertEqual(peer.recv(1), b"")
        peer.close()


class WsHold(unittest.TestCase):
    def test_summary_keeps_requested_held_failed_and_alive(self):
        metas = [{"kind": "client"}, {"kind": "ws_hold", "impl": "tokio", "held": 1990, "failed": 10}, {"kind": "ws_hold_done", "impl": "tokio", "sockets_at_end": 1900},
                 {"kind": "ws_hold", "impl": "arm-a", "held": 2000, "failed": 0}]
        s = b.ws_hold_summary(metas)
        self.assertEqual(s[0], {"impl": "tokio", "requested": 2000, "held": 1990, "failed": 10, "sockets_at_end": 1900})
        self.assertEqual(s[1]["sockets_at_end"], None)
        self.assertEqual(b.ws_hold_summary([{"kind": "client"}]), [])


class S1OpenRow(unittest.TestCase):
    def test_open_row_uses_the_same_representative_run_as_the_result_json(self):
        import s1_summary

        def run(rps, p99):
            return {"rps": rps, "t0_ms": 1, "t1_ms": 2, "conns": 256, "non_2xx": 0, "conn_errors": 0,
                    "lat": {"p50_us": 1, "p90_us": 1, "p99_us": p99, "p999_us": 1, "max_us": 1, "count": 1}}
        runs = [run(100.0, 5000.0), run(300.0, 12000.0), run(200.0, 9000.0)]
        r = s1_summary.open_row(runs, {"CPU": [], "PROC": []}, ["cpu1"], "tokio")
        # RPS 順の中央（200）の試行の p99。p99 順の中央（9000 ではなく 5000/12000 のどちらか）に引きずられない
        self.assertEqual(r["lat"]["p99_us"], 9000.0)
        self.assertEqual(r["rps"], 200.0)
        runs = [run(100.0, 5000.0), run(300.0, 12000.0)]
        self.assertEqual(s1_summary.open_row(runs, {"CPU": [], "PROC": []}, ["cpu1"], "tokio")["lat"]["p99_us"], 5000.0)


class S1OpenTitle(unittest.TestCase):
    def test_open_title_shows_the_measured_connections(self):
        import s1_summary
        self.assertIn("接続 512、", s1_summary.open_title([{"conns": 512}, {"conns": 512}]))
        self.assertNotIn("256", s1_summary.open_title([{"conns": 512}]))
        self.assertIn("接続 128・256、", s1_summary.open_title([{"conns": 256}, {"conns": 128}]))


class NetDiag(unittest.TestCase):
    """イシュー #1260: 接続エラーの切り分け用の採取（kernel カウンタ・エラー種別・実効 backlog）。"""

    def test_parse_oha_keeps_error_kinds_without_deadline(self):
        j = {"summary": {"total": 10.0, "slowest": 0.5}, "statusCodeDistribution": {"200": 900},
             "errorDistribution": {"aborted due to deadline": 7, "Connection refused (os error 111)": 3},
             "latencyPercentiles": {"p50": 0.001, "p90": 0.002, "p99": 0.003, "p99.9": 0.004}}
        r = b.parse_oha(json.dumps(j))
        self.assertEqual(r["err_kinds"], {"Connection refused (os error 111)": 3})

    def test_read_net_picks_wanted_counters_from_proc_tables(self):
        with tempfile.TemporaryDirectory() as d, mock_proc(b, d):
            net = Path(d) / "net"
            net.mkdir()
            (net / "netstat").write_text("TcpExt: SyncookiesSent ListenOverflows ListenDrops TW\nTcpExt: 1 5 6 7\n"
                                         "IpExt: InNoRoutes InOctets\nIpExt: 0 99\n")
            (net / "snmp").write_text("Tcp: RtoAlgorithm ActiveOpens OutRsts\nTcp: 1 10 20\n")
            got = b.read_net()
        self.assertEqual(got, {"ListenOverflows": 5, "ListenDrops": 6, "TW": 7, "ActiveOpens": 10, "OutRsts": 20})
        self.assertEqual(b.net_delta({"a": 1, "b": 5}, {"a": 4, "b": 5, "c": 9}), {"a": 3})

    def test_read_net_is_empty_when_proc_is_missing(self):
        with tempfile.TemporaryDirectory() as d, mock_proc(b, d):
            self.assertEqual(b.read_net(), {})
            self.assertEqual(b.read_sockstat(), {})

    def test_parse_listen_queues_returns_send_q_per_port_without_addresses(self):
        text = ("LISTEN 0 128 10.0.0.1:3000 0.0.0.0:*\nLISTEN 3 1024 0.0.0.0:3002 0.0.0.0:*\n"
                "ESTAB 0 0 10.0.0.1:3000 10.0.0.2:5000\n")
        self.assertEqual(b.parse_listen_queues(text), {3000: 128, 3002: 1024})

    def test_child_env_passes_validated_listen_backlog_only(self):
        self.assertEqual(b.child_env("127.0.0.1:1", {"BENCH_LISTEN_BACKLOG": "128"})["BENCH_LISTEN_BACKLOG"], "128")
        self.assertNotIn("BENCH_LISTEN_BACKLOG", b.child_env("127.0.0.1:1", {}))
        for bad in ("0", "65536", "12a", "", "-1"):
            with self.assertRaises(b.Fail):
                b.child_env("127.0.0.1:1", {"BENCH_LISTEN_BACKLOG": bad})

    def test_child_env_passes_validated_malloc_arena_max_only(self):
        base = {"PATH": "/usr/bin", "HOME": "/h"}
        unset = b.child_env("127.0.0.1:1", base)
        self.assertEqual(set(unset), {"BIND_ADDR", "PATH", "HOME", "RUST_BACKTRACE"})
        for ok in ("1", "2", "64"):
            self.assertEqual(b.child_env("127.0.0.1:1", dict(base, MALLOC_ARENA_MAX=ok))["MALLOC_ARENA_MAX"], ok)
        self.assertNotIn("GLIBC_TUNABLES", b.child_env("127.0.0.1:1", dict(base, GLIBC_TUNABLES="glibc.malloc.arena_max=1")))
        for bad in ("0", "-1", "abc", "65", "", "01", "+1", "1.0", " 1", "1\n", "１", "100"):
            with self.assertRaises(b.Fail):
                b.child_env("127.0.0.1:1", dict(base, MALLOC_ARENA_MAX=bad))

    def test_summary_pairs_window_with_server_counter_delta(self):
        nets = [{"ts": 1000 * i, "net": {"ListenOverflows": 100 + (50 if i >= 4 else 0)}, "sock": {"tw": i}} for i in range(8)]
        point = {"impl": "fandhe", "size": "small", "life": "rc", "conns": 512, "round": 0, "rps": 6.8e4, "conn_errors": 2,
                 "err_kinds": {"timeout": 2}, "lat": {"p999_us": 1.0e6, "max_us": 3.0e6}, "t0_ms": 2500, "t1_ms": 5500,
                 "lg_net": {"TCPSynRetrans": 50}}
        rows = nds.summarize([point], nets)
        self.assertEqual(rows[0]["server"]["ListenOverflows"], 50)
        self.assertEqual(rows[0]["client"], {"TCPSynRetrans": 50})
        self.assertIn("ListenOverflows=50", nds.render(rows))
        # NET が窓をカバーしないときは欠測と出す（0 件と取り違えない）
        late = dict(point, t0_ms=20000, t1_ms=30000)
        self.assertIn("NET 欠測", nds.render(nds.summarize([late], nets)))


class SweepCtl:
    """スイープの制御語を記録する偽の制御接続。restart_ok=False なら RESTART に ERR を返す。"""

    def __init__(self, restart_ok=True, perf="recording"):
        self.lines, self.restart_ok, self.perf = [], restart_ok, perf

    def ask(self, line):
        self.lines.append(line)
        if line.startswith("RESTART"):
            return "OK" if self.restart_ok else "ERR"
        if line.startswith("PROFSTART"):
            return json.dumps({"ok": True, "perf": self.perf})
        if line.startswith("PROFSTOP"):
            return json.dumps({"ok": True, "perf": "recorded"})
        return "OK"


def run_sweep(ctl, **over):
    """sweep_rounds を偽の point で回し、(point の呼び出し列, stdout) を返す。over は a の属性（restart・profile など）。"""
    a = SimpleNamespace(round_start=0, rounds=1, ws_hold=0, warmup=1, runs=2, duration=10, perf_secs=0, open_runs=0, open_conns=256,
                        server_ip="127.0.0.1", port_base=3200, **over)
    calls, rps = [], iter(range(1000, 100000, 1000))

    def point(impl, size, lf, model, c, rate, secs, emit_it=True, extra=None, fields=None):
        calls.append((impl, size, lf, model, c, rate, secs, emit_it, fields))
        r = {"rps": float(next(rps))}
        if emit_it:
            b.emit("POINT", dict(r, impl=impl, size=size, life=lf, conns=c, **(fields or {})))
        return r
    buf = io.StringIO()
    with redirect_stdout(buf), redirect_stderr(io.StringIO()):
        b.sweep_rounds(a, ctl, ["fandhe", "actix"], [("small", "ka"), ("large", "rc")], [64, 256], point, [0])
    return calls, buf.getvalue()


# 既定（再起動なし・採取なし）のスイープの出力。sweep_rounds へ切り出す前の cmd_drive のループと同じ順序・同じ値
DEFAULT_SWEEP_OUT = "".join(
    'BL-POINT {"rps":%d.0,"impl":"%s","size":"%s","life":"%s","conns":%d}\n' % (r, i, s, lf, c) if kind == "P" else
    'BL-REF {"impl":"%s","size":"%s","life":"%s","conns":%d,"rps":%d.0}\n' % (i, s, lf, c, r)
    for kind, i, s, lf, c, r in (
        ("P", "fandhe", "small", "ka", 64, 2000), ("P", "fandhe", "small", "ka", 64, 3000),
        ("P", "fandhe", "small", "ka", 256, 5000), ("P", "fandhe", "small", "ka", 256, 6000), ("R", "fandhe", "small", "ka", 64, 2500),
        ("P", "fandhe", "large", "rc", 64, 8000), ("P", "fandhe", "large", "rc", 64, 9000),
        ("P", "fandhe", "large", "rc", 256, 11000), ("P", "fandhe", "large", "rc", 256, 12000), ("R", "fandhe", "large", "rc", 64, 8500),
        ("P", "actix", "small", "ka", 64, 14000), ("P", "actix", "small", "ka", 64, 15000),
        ("P", "actix", "small", "ka", 256, 17000), ("P", "actix", "small", "ka", 256, 18000), ("R", "actix", "small", "ka", 64, 14500),
        ("P", "actix", "large", "rc", 64, 20000), ("P", "actix", "large", "rc", 64, 21000),
        ("P", "actix", "large", "rc", 256, 23000), ("P", "actix", "large", "rc", 256, 24000), ("R", "actix", "large", "rc", 64, 20500)))


class SweepRounds(unittest.TestCase):
    """スイープの再起動（--restart cell）と採取（--profile on）。既定では制御語・出力・point の引数が変わらない（#1322）。"""

    def test_default_output_and_ctl_are_unchanged(self):
        for over in ({}, {"restart": "off", "profile": "off"}, {"restart": None, "profile": None}):
            ctl = SweepCtl()
            calls, out = run_sweep(ctl, **over)
            self.assertEqual(ctl.lines, ["STATUS"], over)
            self.assertEqual(out, DEFAULT_SWEEP_OUT, over)
            self.assertTrue(all(c[8] is None for c in calls), over)
            self.assertEqual([c[6] for c in calls if not c[7]], [1] * 8)  # warmup は各接続数の前に 1 回だけ、集計しない

    def test_restart_cell_restarts_each_impl_before_each_cell(self):
        ctl = SweepCtl()
        calls, out = run_sweep(ctl, restart="cell")
        self.assertEqual(ctl.lines, ["STATUS", "RESTART fandhe", "RESTART fandhe", "RESTART actix", "RESTART actix"])
        base_calls, base_out = run_sweep(SweepCtl())
        self.assertEqual(calls, base_calls)  # 測る窓・順序は同じ
        metas = [json.loads(x[8:]) for x in out.splitlines() if x.startswith("BL-META ")]
        self.assertEqual([(m["impl"], m["size"], m["life"]) for m in metas],
                         [("fandhe", "small", "ka"), ("fandhe", "large", "rc"), ("actix", "small", "ka"), ("actix", "large", "rc")])
        self.assertEqual([x for x in out.splitlines() if not x.startswith("BL-META ")], base_out.splitlines())

    def test_restart_failure_stops_before_measuring_the_cell(self):
        ctl = SweepCtl(restart_ok=False)
        with self.assertRaises(b.Fail) as cm:
            run_sweep(ctl, restart="cell")
        self.assertIn("再起動に失敗", str(cm.exception))
        self.assertEqual(ctl.lines, ["STATUS", "RESTART fandhe"])

    def test_profile_on_wraps_only_measured_windows_with_unique_tags(self):
        ctl = SweepCtl()
        calls, out = run_sweep(ctl, profile="on")
        starts = [x.split() for x in ctl.lines if x.startswith("PROFSTART")]
        stops = [x.split() for x in ctl.lines if x.startswith("PROFSTOP")]
        self.assertEqual(len(starts), 16)  # 2 実装 x 2 セル x 2 接続数 x 2 窓。warmup は採らない
        self.assertEqual([s[1:] for s in starts], [s[1:] for s in stops])
        tags = [s[2] for s in starts]
        self.assertEqual(len(set(tags)), 16)
        self.assertTrue(all(b.sp.TAG_RE.fullmatch(t) and t.split("-", 1)[1] in ("small-ka", "large-rc") for t in tags))
        measured = [c for c in calls if c[7]]
        self.assertTrue(all(c[8] == {"profiled": True, "profile_tag": t} for c, t in zip(measured, tags)))
        self.assertTrue(all(c[8] is None for c in calls if not c[7]))
        # 採れない窓は profiled=false で、PROFSTOP は送り、計測は続ける
        ctl = SweepCtl(perf="unavailable")
        calls, out = run_sweep(ctl, profile="on")
        self.assertTrue(all(c[8]["profiled"] is False for c in calls if c[7]))
        self.assertEqual(sum(x.startswith("PROFSTOP") for x in ctl.lines), 16)
        self.assertEqual(out.count('"kind":"profile_unavailable"'), 16)

    def test_profile_tag_base_offsets_the_window_numbers(self):
        ctl = SweepCtl()
        run_sweep(ctl, profile="on", profile_tag_base=2000)
        tags = [x.split()[2] for x in ctl.lines if x.startswith("PROFSTART")]
        self.assertEqual((tags[0], tags[-1]), ("s2000-small-ka", "s2015-large-rc"))


def mode_args(**over):
    a = dict(sessions=0, restart="off", profile="off", perf_secs=0, ws_hold=0)
    a.update(over)
    return SimpleNamespace(**a)


class ModeOptions(unittest.TestCase):
    def test_valid_combinations_pass(self):
        for over, explicit in (({}, None), ({"restart": "cell"}, None), ({"profile": "on"}, "on"), ({"restart": "cell", "profile": "on"}, "on"),
                               ({"sessions": 40, "profile": "ab", "perf_secs": 8}, "ab"), ({"sessions": 40, "profile": "on"}, None),
                               ({"perf_secs": 8}, None), ({"ws_hold": 10}, None), ({"profile": "on", "profile_tag_base": 3000}, "on")):
            b.check_mode_options(mode_args(**over), explicit)

    def test_invalid_combinations_are_refused(self):
        for over, explicit, word in (({"sessions": 40, "restart": "cell"}, None, "スイープ専用"),
                                     ({"profile": "ab"}, "ab", "on だけ"),
                                     ({"profile": "on", "perf_secs": 8}, "on", "--perf-secs 0"),
                                     ({"profile": "on"}, None, "--sessions"),  # 環境変数 BENCH_SESSION_PROFILE だけではスイープを採らない
                                     ({"restart": "cell", "ws_hold": 10}, None, "--ws-hold"),
                                     ({"profile_tag_base": 1000}, None, "--profile-tag-base"),
                                     ({"sessions": 40, "profile": "on", "profile_tag_base": 1000}, "on", "--profile-tag-base"),
                                     ({"profile": "on", "profile_tag_base": -1}, "on", "0〜900000")):
            with self.assertRaises(b.Fail, msg=over) as cm:
                b.check_mode_options(mode_args(**over), explicit)
            self.assertIn(word, str(cm.exception), over)

    def test_cli_rejects_bad_restart_value_and_refuses_before_proc(self):
        import subprocess
        base = [sys.executable, "-I", str(ROOT / "benches/lib/baseline_2host.py"), "drive", "--server-ip", "127.0.0.1"]
        self.assertEqual(subprocess.run(base + ["--restart", "always"], capture_output=True, text=True, timeout=60).returncode, 2)
        r = subprocess.run(base + ["--restart", "cell", "--sessions", "4"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 1)
        self.assertIn("スイープ専用", r.stderr)


class AssembleDiagnostic(unittest.TestCase):
    def test_restart_or_profile_sweep_is_not_assembled(self):
        for extra in ({"restart": "cell"}, {"profile": "on"}):
            with tempfile.TemporaryDirectory() as d:
                cm = {"kind": "client", "commit": "x", "args": dict({"impls": "fandhe", "sessions": 0}, **extra)}
                (Path(d) / "client-1.out").write_text("BL-META %s\nBL-META {\"kind\":\"client_done\"}\n" % json.dumps(cm))
                (Path(d) / "server-1.log").write_text('BL-META {"kind":"server","parity":{}}\n')
                with self.assertRaises(b.Fail) as e:
                    b.assemble(d, str(Path(d) / "o.json"), str(Path(d) / "o.ext.json"), b.THR)
                self.assertIn("診断用", str(e.exception))
                self.assertFalse((Path(d) / "o.json").exists())

    def test_malloc_arena_max_run_is_not_assembled(self):
        # serve --malloc-arena-max（#1320）の server META を持つ計測は、通常の結果 JSON にしない
        with tempfile.TemporaryDirectory() as d:
            cm = {"kind": "client", "commit": "x", "args": {"impls": "fandhe", "sessions": 0}}
            (Path(d) / "client-1.out").write_text("BL-META %s\nBL-META {\"kind\":\"client_done\"}\n" % json.dumps(cm))
            (Path(d) / "server-1.log").write_text('BL-META {"kind":"server","parity":{},"malloc_arena_max":"1"}\n')
            with self.assertRaises(b.Fail) as e:
                b.assemble(d, str(Path(d) / "o.json"), str(Path(d) / "o.ext.json"), b.THR)
            self.assertIn("MALLOC_ARENA_MAX", str(e.exception))
            self.assertFalse((Path(d) / "o.json").exists())


class ServeChildEnviron(unittest.TestCase):
    """serve --malloc-arena-max（#1320）: 値は子へ渡す環境にだけ足し、serve 自身の環境（os.environ）は変えない。"""

    def test_unset_keeps_environ_and_records_nothing(self):
        base = {"PATH": "/usr/bin", "HOME": "/h"}
        env, arenas = b.serve_child_environ(base, None)
        self.assertIs(env, base)
        self.assertIsNone(arenas)
        self.assertNotIn("MALLOC_ARENA_MAX", b.child_env("127.0.0.1:1", env))

    def test_argument_reaches_children_only(self):
        base = {"PATH": "/usr/bin", "HOME": "/h"}
        env, arenas = b.serve_child_environ(base, "2")
        self.assertEqual((arenas, b.child_env("127.0.0.1:1", env)["MALLOC_ARENA_MAX"]), ("2", "2"))
        self.assertNotIn("MALLOC_ARENA_MAX", base)
        # 手動の前置（環境変数）も記録される。引数と同じ値なら受け付け、食い違えば止める
        self.assertEqual(b.serve_child_environ(dict(base, MALLOC_ARENA_MAX="1"), None)[1], "1")
        self.assertEqual(b.serve_child_environ(dict(base, MALLOC_ARENA_MAX="1"), "1")[1], "1")
        with self.assertRaises(b.Fail):
            b.serve_child_environ(dict(base, MALLOC_ARENA_MAX="1"), "2")

    def test_invalid_argument_fails_before_launch(self):
        for bad in ("0", "-1", "abc", "65", "", "01"):
            with self.assertRaises(b.Fail, msg=bad):
                b.serve_child_environ({"PATH": "/usr/bin"}, bad)


class mock_proc:
    """baseline_2host の PROC（/proc の場所）を一時ディレクトリへ差し替える。"""

    def __init__(self, mod, root):
        self.mod, self.root = mod, root

    def __enter__(self):
        self.old = self.mod.PROC
        self.mod.PROC = self.root

    def __exit__(self, *exc):
        self.mod.PROC = self.old


if __name__ == "__main__":
    unittest.main()

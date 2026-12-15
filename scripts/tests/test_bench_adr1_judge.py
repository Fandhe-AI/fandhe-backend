"""benches/lib/adr1_judge.py のオフライン検査（合成ログのみ。標準ライブラリだけで動き、計測・gcloud・oha は使わない。イシュー #1237）。"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import adr1_judge as j  # noqa: E402

LAT = {"p50_us": 1, "p90_us": 1, "p99_us": 1, "p999_us": 1, "max_us": 1, "count": 1}


def write_slice(d, specs, k="1", cpus="1,2", commit="a" * 40, dirty=False, conns=256):
    """specs: [(impl, cell, session, rps, busy_pct, errors, lg_cpu)]。busy_pct は固定 CPU 2 本の busy（%）で、
    マシン全体の busy は 2 本分と同じとする（cpu_us = 2 * busy% * CLK / rps に相当）。"""
    t = 1_000_000
    pts = []
    for (impl, cell, sess, rps, busy, errs, lg) in specs:
        size, life = cell.split("-")
        pts.append({"impl": impl, "size": size, "life": life, "model": "closed", "conns": conns, "rate": None, "t0_ms": t, "t1_ms": t + 10_000,
                    "lg_cpu_pct": lg, "lg_max_core_pct": lg, "round": sess, "rps": rps, "non_2xx": errs, "conn_errors": 0, "lat": LAT, "_busy": busy})
        t += 14_000
    end = t
    rows, cnt = [], {k_: [0] * 8 for k_ in ("cpu", "cpu1", "cpu2")}
    for ts in range(1_000_000 - 3000, end + 1000, 1000):
        cur = next((p for p in pts if p["t0_ms"] <= ts <= p["t1_ms"] + 1000), None)
        busy = cur["_busy"] if cur else 0
        for key in ("cpu1", "cpu2"):
            cnt[key][0] += busy
            cnt[key][3] += 100 - busy
        cnt["cpu"][0] += 2 * busy
        cnt["cpu"][3] += 800 - 2 * busy
        for key in ("cpu", "cpu1", "cpu2"):
            rows.append("BL-CPU %d %s %s" % (ts, key, " ".join(str(x) for x in cnt[key])))
    smeta = {"kind": "server", "nproc": 8, "machine_type": "c3-standard-8", "cpus": cpus, "impls": ["fandhe", "fandhe-aa", "actix"], "port_base": 3200, "parity": {}}
    cmeta = {"kind": "client", "nproc": 16, "machine_type": "c4-standard-16", "oha_version": "oha 1.15.0", "commit": commit, "dirty": dirty,
             "args": {"impls": "fandhe fandhe-aa actix", "cells": "x", "conns": "256", "duration_s": 10, "warmup_s": 2, "runs": 3,
                      "open_connections": 256, "open_runs": 0, "perf_secs": 0, "ws_hold": 0, "sessions": 24}}
    out = ["BL-META " + json.dumps(cmeta)] + ["BL-POINT " + json.dumps({k_: v for k_, v in p.items() if k_ != "_busy"}) for p in pts]
    out.append('BL-META {"kind": "client_done", "finished_at": "2026-01-01T00:00:00Z"}')
    (Path(d) / ("client-%s.out" % k)).write_text("\n".join(out) + "\n")
    (Path(d) / ("server-%s.log" % k)).write_text("BL-META " + json.dumps(smeta) + "\n" + "\n".join(rows) + "\n")


def specs_for(cell, n=24, f=100.0, a=100.0, busy=99, wobble=0.0, extra=()):
    """fandhe=f、actix=a の RPS（千）を中心に、決定的な小さなばらつきを付けたセッション列。"""
    out = []
    for i in range(n):
        w = ((i * 7) % 5 - 2) * wobble
        out.append(("fandhe", cell, i, (f + w) * 1000, busy, 0, 20.0))
        out.append(("fandhe-aa", cell, i, (f - w) * 1000, busy, 0, 20.0))
        out.append(("actix", cell, i, (a + w) * 1000, busy, 0, 20.0))
    return out + list(extra)


def sweep_doc(unsat=(), missing=()):
    cases = []
    for impl in ("fandhe", "actix"):
        for cell in j.CELLS:
            s, lf = cell.split("-")
            if (impl, cell) in missing:
                continue
            bad = (impl, cell) in unsat
            pts = [{"connections": 256, "rps": 100000.0, "server_cpu_pct": 99.0, "loadgen_cpu_pct": 20.0, "non_2xx": 0, "conn_errors": 0},
                   {"connections": 512, "rps": 108000.0 if bad else 100500.0, "server_cpu_pct": 99.0, "loadgen_cpu_pct": 22.0, "non_2xx": 0, "conn_errors": 0}]
            cases.append({"id": "m1-%s-%s-%s" % (impl, s, lf), "target": impl, "metric": "M1",
                          "axes": {"response_size": j.SIZE_AXIS[s], "connection_lifetime": j.LIFE_AXIS[lf]}, "sweep": pts})
    # M5 の healthy 行（同じ軸・metric=M1）は無視される
    cases.append({"id": "m5-fandhe-healthy", "target": "fandhe", "metric": "M1", "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
                  "sweep": [{"connections": 64}]})
    return {"cases": cases, "run": {"commit_sha": "a" * 40}, "harness": {"args": {"server_cpus": "1,2"}}}


class Judge(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)

    def run_judge(self, specs, sweep=None, cells="small-ka", extra_args=()):
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs)
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep or sweep_doc()))
        out = self.d / "out.json"
        rc = j.main(["judge", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(out), "--cells", cells, "--boot", "400", "--fp-reps", "60", *extra_args])
        return rc, (json.loads(out.read_text()) if out.exists() else None)

    def test_pass_when_equal(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1))
        self.assertEqual(rc, 0)
        c = doc["cells"][0]
        self.assertEqual((doc["overall"]["verdict"], c["verdict"]), ("PASS", "PASS"))
        self.assertEqual(c["arms"]["fandhe"]["adopted"], 24)
        self.assertGreaterEqual(c["ratios"]["rps_fandhe_over_actix"], c["ratios"]["rps_threshold_min"])
        self.assertIsNotNone(c["t_used"])

    def test_fail_when_fandhe_slower_by_more_than_t(self):
        rc, doc = self.run_judge(specs_for("small-ka", f=90.0, a=100.0, wobble=0.1))
        self.assertEqual((rc, doc["overall"]["verdict"]), (1, "FAIL"))
        self.assertEqual(doc["cells"][0]["reason_code"], "target_missed")

    def test_blocked_when_too_few_adopted_after_exclusion(self):
        # fandhe の 5 セッションが条件 1（busy 94%）で除外され、採用が 19 になる。除外は理由と生値つきで残る
        sp = [s if not (s[0] == "fandhe" and s[2] < 5) else s[:4] + (94,) + s[5:] for s in specs_for("small-ka", n=24, wobble=0.1)]
        sp = [s for s in sp if not (s[0] == "fandhe" and s[2] < 5)] + [("fandhe", "small-ka", i, 100000.0, 94, 0, 20.0) for i in range(5)]
        rc, doc = self.run_judge(sp)
        c = doc["cells"][0]
        self.assertEqual((rc, c["verdict"], c["reason_code"]), (2, "BLOCKED", "unsaturated"))
        self.assertEqual(c["arms"]["fandhe"]["adopted"], 19)
        self.assertEqual(c["arms"]["fandhe"]["excluded_by_reason"], {"server_cpu_below_95": 5})
        self.assertAlmostEqual(c["arms"]["fandhe"]["excluded"][0]["min_core_pct"], 94.0, places=1)

    def test_errors_exclude_the_session(self):
        sp = specs_for("small-ka", n=24, wobble=0.1)
        sp = [s if not (s[0] == "actix" and s[2] == 3) else s[:5] + (7,) + s[6:] for s in sp]
        rc, doc = self.run_judge(sp)
        a = doc["cells"][0]["arms"]["actix"]
        self.assertEqual(a["excluded_by_reason"], {"errors": 1})
        self.assertEqual(a["adopted"], 23)
        self.assertEqual(rc, 0)

    def test_loadgen_limit_blocks_the_whole_run_even_if_cells_pass(self):
        sp = specs_for("small-ka", wobble=0.1)
        sp = [s if not (s[0] == "actix" and s[2] == 3) else s[:6] + (71.0,) for s in sp]
        rc, doc = self.run_judge(sp)
        self.assertEqual((rc, doc["overall"]["verdict"], doc["overall"]["reason_codes"]), (2, "BLOCKED", ["loadgen_limit"]))

    def test_unsaturated_fandhe_is_blocked_unsaturated_actix_is_out_of_scope(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1), sweep=sweep_doc(unsat={("fandhe", "small-ka")}))
        self.assertEqual((rc, doc["cells"][0]["verdict"], doc["cells"][0]["reason_code"]), (2, "BLOCKED", "unsaturated"))
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1), sweep=sweep_doc(unsat={("actix", "small-ka")}))
        # 対象のセルが 0 になるので PASS にせず BLOCKED
        self.assertEqual((rc, doc["cells"][0]["verdict"], doc["overall"]["reason_codes"]), (2, "OUT_OF_SCOPE", ["unsaturated"]))
        self.assertEqual(doc["overall"]["out_of_scope"], ["small-ka"])

    def test_missing_sweep_point_is_blocked(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1), sweep=sweep_doc(missing={("actix", "small-ka")}))
        self.assertEqual((rc, doc["cells"][0]["reason_code"]), (2, "preflight_missing"))

    def test_cell_without_sessions_is_blocked_no_data(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1), cells="small-ka large-ka")
        self.assertEqual([c["reason_code"] for c in doc["cells"]], [None, "no_data"])
        self.assertEqual((rc, doc["overall"]["verdict"]), (2, "BLOCKED"))

    def test_fail_takes_precedence_over_blocked_cell(self):
        sp = specs_for("small-ka", f=90.0, wobble=0.1) + specs_for("large-ka", n=10)
        rc, doc = self.run_judge(sp, cells="small-ka large-ka")
        self.assertEqual((rc, doc["overall"]["verdict"]), (1, "FAIL"))

    def test_undetermined_t_is_blocked_mde_stale(self):
        # 番兵が対象より常に 8% 遅い（同一バイナリではありえない）。偽陽性率が下がらず T は判定不能になる
        sp = []
        for i in range(24):
            w = ((i * 7) % 5 - 2) * 0.1
            sp += [("fandhe", "small-ka", i, (100 + w) * 1000, 99, 0, 20.0), ("fandhe-aa", "small-ka", i, (92 + w) * 1000, 99, 0, 20.0),
                   ("actix", "small-ka", i, (100 + w) * 1000, 99, 0, 20.0)]
        rc, doc = self.run_judge(sp)
        self.assertEqual((rc, doc["cells"][0]["reason_code"]), (2, "mde_stale"))

    def test_no_cpu_samples_session_is_excluded_not_silently_dropped(self):
        sp = specs_for("small-ka", n=24, wobble=0.1)
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", sp)
        # CPU 行を全部消す: 全セッションが no_cpu_samples で除外され、BLOCKED になる
        log = self.d / "run" / "server-1.log"
        log.write_text("\n".join(l for l in log.read_text().splitlines() if not l.startswith("BL-CPU")) + "\n")
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        rc = j.main(["judge", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
        doc = json.loads((self.d / "o.json").read_text())
        self.assertEqual((rc, doc["cells"][0]["arms"]["fandhe"]["excluded_by_reason"]), (2, {"no_cpu_samples": 24}))

    def judge_with(self, **kw):
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs_for("small-ka", wobble=0.1), **kw)
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        return j.main(["judge", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka",
                       "--boot", "200", "--fp-reps", "30", *kw.pop("extra", ())])

    def test_provenance_mismatches_are_refused(self):
        # 別版のスイープ、c=256 以外のセッション、固定 CPU の違い、dirty は判定せず入力不正（exit 4）にする
        self.assertEqual(self.judge_with(commit="b" * 40), 4)
        self.assertEqual(self.judge_with(conns=64), 4)
        self.assertEqual(self.judge_with(cpus="0,1"), 4)
        self.assertEqual(self.judge_with(dirty=True), 4)
        self.assertEqual(self.judge_with(), 0)

    def test_build_info_commit_must_match(self):
        bi = self.d / "build-ref.json"
        bi.write_text(json.dumps({"commit": "c" * 40, "sha256": {}}))
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs_for("small-ka", wobble=0.1))
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        args = ["judge", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"]
        self.assertEqual(j.main(args + ["--build-info", str(bi)]), 4)
        bi.write_text(json.dumps({"commit": "a" * 40, "sha256": {"fandhe": "x"}}))
        self.assertEqual(j.main(args + ["--build-info", str(bi)]), 0)

    def test_sweep_peak_ratio_is_reported(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1))
        sp = doc["cells"][0]["sweep_peak"]
        self.assertAlmostEqual(sp["ratio"], 1.0)
        self.assertIn("区間なし", sp["note"])

    def test_leak_is_refused_and_render_works(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1))
        text = j.render(doc)
        self.assertIn("PASS", text)
        with self.assertRaises(j.InputFail):
            j.dump({"x": "10.1.2.3"})

    def test_input_errors_exit_4(self):
        self.assertEqual(j.main(["judge", "--run-dir", str(self.d), "--out", str(self.d / "o.json")]), 4)
        self.assertEqual(j.main(["judge", "--sweep", str(self.d / "none"), "--run-dir", str(self.d), "--out", str(self.d / "o.json")]), 4)
        self.assertEqual(j.main(["judge", "--sweep", "a", "--run-dir", str(self.d), "--out", str(self.d / "o.json"), "--cells", "bogus"]), 4)


class SweepLogs(unittest.TestCase):
    def test_incomplete_sweep_logs_are_refused(self):
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, specs_for("small-ka", n=2))
            cl = Path(t) / "client-1.out"
            cl.write_text("\n".join(l for l in cl.read_text().splitlines() if "client_done" not in l) + "\n")
            with self.assertRaises(j.InputFail):
                j.preflight_from_logs(t)

    def test_complete_logs_without_sweep_points_are_missing_not_saturated(self):
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, specs_for("small-ka", n=2))
            pre, raws, meta = j.preflight_from_logs(t)
            self.assertEqual(pre[("fandhe", "small-ka")]["status"], "missing")
            self.assertEqual(meta["server_cpus"], ["1,2"])
            self.assertEqual(len(raws), 2)


class Preflight(unittest.TestCase):
    def test_statuses(self):
        pre = j.preflight(sweep_doc(unsat={("actix", "large-rc")}, missing={("fandhe", "small-rc")}))
        self.assertEqual(pre[("fandhe", "small-ka")]["status"], "saturated")
        self.assertEqual(pre[("actix", "large-rc")]["status"], "unsaturated")
        self.assertEqual(pre[("actix", "large-rc")]["reasons"], ["rps_growth"])
        self.assertNotIn(("fandhe", "small-rc"), pre)  # 欠落は judge 側で missing 扱い

    def test_real_baseline_matches_adr(self):
        p = ROOT / "benches" / "reports" / "issue1091-baseline.json"
        pre = j.preflight(json.loads(p.read_text()))
        self.assertTrue(all(v["status"] == "saturated" for v in pre.values()))
        self.assertEqual(len(pre), 8)


if __name__ == "__main__":
    unittest.main()

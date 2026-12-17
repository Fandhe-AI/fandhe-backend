"""benches/lib/regression_judge.py のオフライン検査（標準ライブラリのみ。計測・gcloud は使わない）。"""
import json
import os
import random
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIB = ROOT / "benches" / "lib"
sys.path.insert(0, str(LIB))
import regression_judge as rj  # noqa: E402
import changepoint as cp  # noqa: E402

SHA = {"base": "a" * 40, "cur": "b" * 40, "prev": None}
BOOT, FPR = 300, 100


def mk(arms=("A", "A2", "B"), n=24, shift_b=0.0, shift_c=0.0, util=0.95, busy=20.0, seed=1, valid=True):
    rng = random.Random(seed)
    out, i = [], 0
    for k in range(n):
        for arm in arms:
            f = {"B": 1 + shift_b, "C": 1 + shift_c}.get(arm, 1.0)
            cpu = 8.0 * f * (1 + rng.uniform(-0.005, 0.005))
            rps = 245000 / f * (1 + rng.uniform(-0.005, 0.005))
            out.append({"session": i, "arm": arm, "order_index": i, "points": [
                {"workers": 2, "conns": 256, "tool": "closed", "valid": valid, "worker_util": util,
                 "loadgen_busy_pct": busy, "server_cpu_us_per_req": cpu, "rps": rps, "p99_ms": 1.5}]})
            i += 1
    return out


def run(sessions, meta=None, **kw):
    p = {"seed": "t", "boot": BOOT, "fp_reps": FPR, "cells": None, "shas": SHA}
    p.update(kw)
    return rj.judge(sessions, meta or {"environment": {}}, p)


class Judge(unittest.TestCase):
    def test_null_is_pass(self):
        v = run(mk())
        self.assertEqual((v["verdict"], v["exit_code"]), ("PASS", 0))
        rj.validate_verdict(v)

    def test_regression_b_is_fail_even_when_large(self):
        # B を T の計算へ入れていないこと（入れると T が d の 3 倍になり FAIL できない）
        v = run(mk(shift_b=0.10))
        self.assertEqual(v["verdict"], "FAIL")
        rj.validate_verdict(v)

    def test_improvement_is_pass(self):
        self.assertEqual(run(mk(shift_b=-0.10))["verdict"], "PASS")

    def test_per_change_uses_c_and_budget_uses_a(self):
        s = mk(arms=("A", "A2", "B", "C"), shift_b=0.02, shift_c=0.02)
        v = run(s)
        self.assertEqual(v["verdict"], "PASS")
        self.assertFalse(v["budget"]["exceeded"] and v["verdict"] != "PASS")
        m = v["judged_cells"][0]["metrics"]["server_cpu_us_per_req"]
        self.assertEqual(m["ref_arm"], "C")
        self.assertGreater(m["ratio_vs_base"], 1.015)

    def test_budget_exceeded_does_not_change_verdict(self):
        v = run(mk(arms=("A", "A2", "B", "C"), shift_b=0.04, shift_c=0.04))
        self.assertTrue(v["budget"]["exceeded"])
        self.assertEqual(v["verdict"], "PASS")

    def test_too_few_sessions_blocked_unsaturated(self):
        v = run(mk(n=10))
        self.assertEqual((v["verdict"], v["reason"], v["exit_code"]), ("BLOCKED", "unsaturated", 2))
        rj.validate_verdict(v)

    def test_unsaturated_workers_blocked(self):
        self.assertEqual(run(mk(util=0.5))["reason"], "unsaturated")

    def test_loadgen_limit_blocked(self):
        self.assertEqual(run(mk(busy=75.0))["reason"], "loadgen_limit")

    def test_missing_arm_blocked_insufficient_history(self):
        self.assertEqual(run(mk(arms=("A", "A2")))["reason"], "insufficient_history")

    def test_env_drift_blocked(self):
        self.assertEqual(run(mk(), env_drift="差異")["reason"], "env_drift")

    def test_stopped_run_blocked_unavailable(self):
        v = run(mk(), meta={"harness": {"stop_reason": "blocked"}, "environment": {}})
        self.assertEqual((v["verdict"], v["reason"]), ("BLOCKED", "unavailable"))

    def test_identical_binary_inconclusive(self):
        meta = {"environment": {"binary_sha256_by_arm": {"A": "x", "A2": "x", "B": "x"}}}
        v = run(mk(), meta=meta)
        self.assertEqual((v["verdict"], v["exit_code"]), ("INCONCLUSIVE", 3))
        rj.validate_verdict(v)

    def test_fail_beats_blocked(self):
        s = mk(shift_b=0.10) + []
        for x in s:
            if x["arm"] == "B":
                x["points"].append({"workers": 1, "conns": 256, "tool": "closed", "valid": True, "worker_util": 0.5,
                                    "server_cpu_us_per_req": 9.0, "rps": 1.0})
        v = run(s)
        self.assertEqual(v["verdict"], "FAIL")

    def test_deferred_metrics_listed_not_judged(self):
        v = run(mk())
        reasons = {x["reason"] for x in v["not_judged"]}
        self.assertIn("adr1_deferred", reasons)
        self.assertIn("m4_doc_worst_total", v["not_measured"])

    def test_requested_cell_missing_is_blocked(self):
        # 指定したセルが無いとき、残りのセルだけで PASS にしない
        v = run(mk(), cells=["2:256", "4:256"])
        self.assertEqual((v["verdict"], v["reason"]), ("BLOCKED", "unsaturated"))
        self.assertIn({"cell": "closed:w4c256", "reason": "missing"}, v["not_judged"])
        rj.validate_verdict(v)

    def test_prev_without_c_is_blocked(self):
        # 直前を指定したのに C が無いとき、黙って B/A に切り替えない
        v = run(mk(), shas={"base": "a" * 40, "cur": "b" * 40, "prev": "c" * 40})
        self.assertEqual((v["verdict"], v["reason"]), ("BLOCKED", "insufficient_history"))
        self.assertEqual(run(mk(), shas={"base": "a" * 40, "cur": "b" * 40, "prev": "a" * 40})["verdict"], "PASS")


class EnvDrift(unittest.TestCase):
    def drift(self, cur, ref):
        with tempfile.TemporaryDirectory() as t:
            paths = []
            for name, doc in (("c.json", cur), ("r.json", ref)):
                paths.append(os.path.join(t, name))
                with open(paths[-1], "w") as f:
                    json.dump(doc, f)
            return rj.env_drift(*paths)

    def test_runtime_counter_is_ignored(self):
        a = {"cpu_power": {}, "sysctl": {}, "limits": {"nofile_soft": 1, "nf_conntrack_count": 5}}
        b = {"cpu_power": {}, "sysctl": {}, "limits": {"nofile_soft": 1, "nf_conntrack_count": 900}}
        self.assertIsNone(self.drift(a, b))

    def test_setting_change_is_drift(self):
        a = {"cpu_power": {}, "sysctl": {}, "limits": {"nofile_soft": 1}}
        b = {"cpu_power": {}, "sysctl": {}, "limits": {"nofile_soft": 2}}
        self.assertIn("limits", self.drift(a, b))


class Validate(unittest.TestCase):
    def good(self):
        return run(mk())

    def test_rejects_cell_without_metrics(self):
        d = self.good()
        d["judged_cells"][0]["metrics"] = {}
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_missing_cur_commit(self):
        d = self.good()
        d["commits"] = {"base": "a" * 40}
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_unknown_key(self):
        d = self.good()
        d["extra"] = 1
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_pass_with_blocked_cell(self):
        d = self.good()
        d["judged_cells"][0]["metrics"]["rps"]["status"] = "BLOCKED"
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_exit_code_mismatch(self):
        d = self.good()
        d["exit_code"] = 1
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_ip_in_text(self):
        d = self.good()
        d["detail"] = "server 10.1.2.3"
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_zero_cells_pass(self):
        d = self.good()
        d["judged_cells"] = []
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)

    def test_rejects_blocked_without_reason(self):
        d = run(mk(n=5))
        d["reason"] = "none"
        with self.assertRaises(rj.Bad):
            rj.validate_verdict(d)


class History(unittest.TestCase):
    def put(self, root, name, verdict, cur, phase=False):
        d = {"PASS": lambda: run(mk()), "FAIL": lambda: run(mk(shift_b=0.10))}.get(verdict, lambda: run(mk(n=5)))()
        self.assertEqual(d["verdict"], verdict)
        d["commits"] = {"base": "a" * 40, "cur": cur, "prev": None}
        if phase:
            d["phase_base"] = True
        os.makedirs(os.path.join(root, name))
        with open(os.path.join(root, name, "verdict.json"), "w") as f:
            json.dump(d, f)

    def test_summary_and_streak(self):
        with tempfile.TemporaryDirectory() as t:
            self.put(t, "20260101-aaa", "PASS", "c" * 40, phase=True)
            self.put(t, "20260102-bbb", "PASS", "d" * 40)
            self.put(t, "20260103-ccc", "BLOCKED", "e" * 40)
            self.put(t, "20260104-ddd", "BLOCKED", "f" * 40)
            s = rj.history_summary(t)
            self.assertEqual((s["base_sha"], s["prev_sha"], s["consecutive_blocked"]), ("c" * 40, "d" * 40, 2))

    def test_fail_commit_is_not_next_reference(self):
        # FAIL した commit は次回の直前（C）にしない。直前の PASS を使う
        with tempfile.TemporaryDirectory() as t:
            self.put(t, "20260101-000000-aaaaaaaaaaaa", "PASS", "c" * 40, phase=True)
            self.put(t, "20260102-000000-bbbbbbbbbbbb", "PASS", "d" * 40)
            self.put(t, "20260103-000000-cccccccccccc", "FAIL", "e" * 40)
            s = rj.history_summary(t)
            self.assertEqual((s["base_sha"], s["prev_sha"]), ("c" * 40, "d" * 40))

    def test_only_phase_base_then_fail_uses_phase_base(self):
        # Phase 基準の後が FAIL だけなら、直前は Phase 基準の commit（呼び出し側で C を作らず B/A になる）
        with tempfile.TemporaryDirectory() as t:
            self.put(t, "20260101-000000-aaaaaaaaaaaa", "PASS", "c" * 40, phase=True)
            self.put(t, "20260102-000000-bbbbbbbbbbbb", "FAIL", "e" * 40)
            self.put(t, "20260103-000000-cccccccccccc", "FAIL", "f" * 40)
            s = rj.history_summary(t)
            self.assertEqual((s["base_sha"], s["prev_sha"]), ("c" * 40, "c" * 40))

    def test_same_day_entries_order_by_time_not_sha(self):
        # 同じ日は名前の時刻部分で並ぶ。SHA の辞書順（ffff が 0000 より後）に引きずられない
        with tempfile.TemporaryDirectory() as t:
            self.put(t, "20260101-120000-ffffffffffff", "BLOCKED", "f" * 40)
            self.put(t, "20260101-130000-000000000000", "PASS", "0" * 40)
            s = rj.history_summary(t)
            self.assertEqual((s["prev_sha"], s["consecutive_blocked"]), ("0" * 40, 0))

    def test_empty_history_has_no_base(self):
        with tempfile.TemporaryDirectory() as t:
            s = rj.history_summary(t)
            self.assertIsNone(s["base_sha"])

    def test_corrupt_history_is_error(self):
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(os.path.join(t, "x"))
            with open(os.path.join(t, "x", "verdict.json"), "w") as f:
                f.write("{}")
            with self.assertRaises(rj.Bad):
                rj.history_summary(t)


class Cli(unittest.TestCase):
    def test_phase_base_only_on_pass(self):
        for shift, want in ((0.0, True), (0.10, False)):
            with tempfile.TemporaryDirectory() as t:
                with open(os.path.join(t, "sessions.jsonl"), "w") as f:
                    for s in mk(shift_b=shift):
                        f.write(json.dumps(s) + "\n")
                with open(os.path.join(t, "meta.json"), "w") as f:
                    json.dump({"harness": {}, "environment": {}}, f)
                out = os.path.join(t, "v.json")
                subprocess.run([sys.executable, "-I", str(LIB / "regression_judge.py"), "judge", "--run-dir", t, "--out", out,
                                "--base-sha", "a" * 40, "--cur-sha", "b" * 40, "--boot", "200", "--fp-reps", "60", "--phase-base"],
                               capture_output=True, text=True)
                with open(out) as f:
                    self.assertEqual(bool(json.load(f).get("phase_base")), want)

    def test_judge_cli_roundtrip_and_exit_codes(self):
        with tempfile.TemporaryDirectory() as t:
            with open(os.path.join(t, "sessions.jsonl"), "w") as f:
                for s in mk(shift_b=0.10):
                    f.write(json.dumps(s) + "\n")
            with open(os.path.join(t, "meta.json"), "w") as f:
                json.dump({"harness": {}, "environment": {}}, f)
            out = os.path.join(t, "v.json")
            r = subprocess.run([sys.executable, "-I", str(LIB / "regression_judge.py"), "judge", "--run-dir", t, "--out", out,
                                "--base-sha", "a" * 40, "--cur-sha", "b" * 40, "--boot", "200", "--fp-reps", "60"],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 1, r.stderr)
            with open(out) as f:
                self.assertEqual(json.load(f)["verdict"], "FAIL")
            bad = subprocess.run([sys.executable, "-I", str(LIB / "regression_judge.py"), "judge", "--run-dir", t, "--out", out,
                                  "--base-sha", "zz", "--cur-sha", "b" * 40], capture_output=True, text=True)
            self.assertEqual(bad.returncode, 2)

    def test_missing_required_option_is_exit_2(self):
        # 必須オプションが無いときもトレースバックではなく終了コード 2
        for args in (["blocked", "--reason", "unavailable", "--cur-sha", "b" * 40], ["validate-verdict"], ["history"],
                     ["eval-aa"]):
            r = subprocess.run([sys.executable, "-I", str(LIB / "regression_judge.py")] + args, capture_output=True, text=True)
            self.assertEqual(r.returncode, 2, (args, r.stderr))
            self.assertNotIn("Traceback", r.stderr)


def sha(c):
    return c * 40


def entry(i, cur, verdict="PASS", reason="none", base=None, phase=False, cpu=1.0, rps=1.0, mde=0.012,
          cell_status="PASS", points="1x256"):
    """合成した履歴エントリ（verdict.json と job-config.json の中身）。名前は i 番目の日付順。"""
    m = lambda r: {"status": cell_status, "ratio_vs_base": r, "mde": mde, "t": 0.04, "ratio_vs_ref": r}  # noqa: E731
    cells = [{"workers": 1, "conns": 256, "metrics": {"server_cpu_us_per_req": m(cpu), "rps": m(rps)}}] if verdict in ("PASS", "FAIL") else []
    v = {"schema": "fandhe-bench-verdict", "version": 1, "layer": 3, "verdict": verdict, "reason": reason,
         "exit_code": rj.EXIT[verdict], "commits": {"base": base, "cur": cur, "prev": None}, "arms": ["A", "A2", "B"],
         "judged_cells": cells, "not_judged": [], "not_measured": [], "budget": {}, "params": {}}
    if phase:
        v["phase_base"] = True
    return "2026121%d-000000-%s" % (i, cur[:12]), v, {"points": points}


def write_hist(root, entries):
    for name, v, job in entries:
        d = os.path.join(root, name)
        os.makedirs(d)
        with open(os.path.join(d, "verdict.json"), "w") as f:
            json.dump(v, f)
        if job is not None:
            with open(os.path.join(d, "job-config.json"), "w") as f:
                json.dump(job, f)


def series(levels, **kw):
    """Phase 基準（cur=a）の後ろに、cpu 比 levels の PASS を並べた履歴。RPS は悪化を鏡写しにする。"""
    es = [entry(0, sha("a"), phase=True, base=sha("0"))]
    for i, lv in enumerate(levels, 1):
        es.append(entry(i, "%x" % i * 40 if i < 10 else "f" * 40, base=sha("a"), cpu=lv, rps=1 / lv, **kw))
    return es


def detect_in(entries, allowed=None, cell="1:256"):
    with tempfile.TemporaryDirectory() as t:
        write_hist(t, entries)
        v = cp.detect(t, cell, allowed)
        cp.validate_changepoint(v)
        return v


class Changepoint(unittest.TestCase):
    NOISE = [1.001, 0.998, 1.002, 0.999, 1.001, 0.999, 1.002, 0.998]

    def test_real_history_yields_valid_verdict(self):
        # 実履歴の状態（点数）には依存させず、判定が検証を通り範囲内であることだけを確かめる
        v = cp.detect(str(ROOT / "benches" / "reports" / "data" / "regress-dedicated"), "1:256", None)
        cp.validate_changepoint(v)
        self.assertIn(v["verdict"], cp.VERDICTS)

    def test_empty_or_no_phase_is_blocked(self):
        self.assertEqual(detect_in([])["reason"], "insufficient_history")
        es = [entry(i, "%x" % i * 40, base=sha("a")) for i in range(1, 7)]
        self.assertEqual(detect_in(es)["verdict"], "BLOCKED")

    def test_latest_blocked_keeps_its_reason(self):
        es = series(self.NOISE[:6]) + [entry(8, sha("e"), verdict="BLOCKED", reason="unavailable", base=sha("a"))]
        v = detect_in(es)
        self.assertEqual((v["verdict"], v["reason"]), ("BLOCKED", "unavailable"))

    def test_too_few_points_is_blocked(self):
        self.assertEqual(detect_in(series(self.NOISE[:3]))["reason"], "insufficient_history")

    def test_aa_like_series_passes(self):
        v = detect_in(series(self.NOISE))
        self.assertEqual((v["verdict"], v["exit_code"], v["detections"]), ("PASS", 0, []))
        self.assertEqual(len(v["points"]), 8)

    def test_step_is_caught_by_rule_s(self):
        v = detect_in(series([1.0, 1.001, 0.999, 1.08, 1.08, 1.08]))
        self.assertEqual(v["verdict"], "FAIL")
        self.assertIn("S", {d["rule"] for d in v["detections"]})

    def test_slow_ramp_below_t_is_caught_by_rule_c(self):
        # 1 run あたり +0.5%。累積は 2.5% を超えない範囲（6 点で +3%）でも、各 run は T（4%）未満
        levels = [1 + 0.005 * i for i in range(1, 7)]
        v = detect_in(series(levels))
        self.assertEqual(v["verdict"], "FAIL")
        self.assertIn("C", {d["rule"] for d in v["detections"]})
        self.assertTrue(all(lv - 1 < 0.04 for lv in levels))

    def test_improvement_is_recorded_not_failed(self):
        v = detect_in(series([1.0, 1.0, 1.001, 0.92, 0.92, 0.92]))
        self.assertEqual(v["verdict"], "PASS")
        self.assertTrue(v["improvements"])

    def test_exclusions_are_recorded(self):
        es = series(self.NOISE[:5])
        es += [entry(6, sha("c"), verdict="FAIL", base=sha("a")),
               entry(7, sha("d"), base=sha("9")),
               entry(8, sha("e"), base=sha("a"), points="2x256"),
               entry(9, sha("b"), base=sha("a"), mde=None),
               entry(9, sha("c"), verdict="INCONCLUSIVE", reason="identical_binary", base=sha("a"))]
        v = detect_in(es)
        reasons = {e["reason"] for e in v["excluded"]}
        self.assertTrue({"fail", "other_base", "points_mismatch", "cell_invalid", "inconclusive"} <= reasons, reasons)
        self.assertEqual(len(v["points"]), 5)

    def test_off_main_is_excluded(self):
        es = series(self.NOISE[:5])
        allowed = {sha("a")} | {e[1]["commits"]["cur"] for e in es[1:4]}
        v = detect_in(es, allowed=allowed)
        self.assertEqual(sum(1 for e in v["excluded"] if e["reason"] == "off_main"), 2)
        self.assertEqual(v["reason"], "insufficient_history")

    def test_corrupt_history_is_not_swallowed(self):
        with tempfile.TemporaryDirectory() as t:
            write_hist(t, series(self.NOISE[:5]))
            d = os.path.join(t, "20261299-000000-" + "c" * 12)
            os.makedirs(d)
            with open(os.path.join(d, "verdict.json"), "w") as f:
                f.write("{}")
            with self.assertRaises(rj.Bad):
                cp.detect(t, "1:256", None)
            out = os.path.join(t, "o.json")
            r = subprocess.run([sys.executable, "-I", str(LIB / "changepoint.py"), "detect", "--dir", t, "--out", out],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 2)
            self.assertFalse(os.path.exists(out))

    def test_validate_rejects_bad_documents(self):
        good = detect_in(series([1.0, 1.001, 0.999, 1.08, 1.08, 1.08]))
        for mutate in (lambda d: d.update(extra=1), lambda d: d.update(exit_code=0), lambda d: d.update(verdict="PASS", exit_code=0),
                       lambda d: d["detections"][0].update(rule="X"), lambda d: d["points"][0].update(cur="zz"),
                       lambda d: d.update(base_sha="/home/x/y"), lambda d: d["excluded"].append({"entry": "x", "reason": "fail"}),
                       lambda d: d["params"].update(note="10.1.2.3"), lambda d: d.update(points=d["points"][:2]),
                       lambda d: d.update(excluded=5), lambda d: d["detections"][0].update(at_entry={}),
                       lambda d: d["detections"][0].update(metric=[]), lambda d: d.update(params=[1])):
            d = json.loads(json.dumps(good))
            mutate(d)
            with self.assertRaises(rj.Bad):
                cp.validate_changepoint(d)

    def test_pass_with_too_few_points_is_rejected(self):
        v = detect_in(series(self.NOISE))
        v["points"] = v["points"][:2]
        with self.assertRaises(rj.Bad):
            cp.validate_changepoint(v)

    def test_cli_exit_codes(self):
        with tempfile.TemporaryDirectory() as t:
            h = os.path.join(t, "h")
            os.makedirs(h)
            write_hist(h, series([1.0, 1.001, 0.999, 1.08, 1.08, 1.08]))
            out = os.path.join(t, "o.json")
            r = subprocess.run([sys.executable, "-I", str(LIB / "changepoint.py"), "detect", "--dir", h, "--out", out],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 1, r.stderr)
            ok = subprocess.run([sys.executable, "-I", str(LIB / "changepoint.py"), "validate", "--input", out], capture_output=True)
            self.assertEqual(ok.returncode, 0)
            bad = subprocess.run([sys.executable, "-I", str(LIB / "changepoint.py"), "detect", "--dir", h], capture_output=True, text=True)
            self.assertEqual(bad.returncode, 2)
            self.assertNotIn("Traceback", bad.stderr)

    def test_eval_is_deterministic_and_calibrated(self):
        src = mk(arms=("A", "A2", "B"), n=24)
        for s in src:
            for q in s["points"]:
                q["workers"] = 1
        a = cp.run_eval([src], 100, "seed")
        b = cp.run_eval([src], 100, "seed")
        self.assertEqual(a, b)
        self.assertLessEqual(a["null"]["fp_rate"], 0.05)
        self.assertGreater(a["inject"]["step_t"]["rate"], 0.9)

    def test_eval_blocks_when_aa_sessions_are_short(self):
        src = mk(arms=("A", "A2", "B"), n=rj.MIN_SESSIONS - 1)
        for s in src:
            for q in s["points"]:
                q["workers"] = 1
        with self.assertRaises(cp.Bad):
            cp.make_pool(src, random.Random(1), 5)

    def test_single_run_budget_uses_rps_drop(self):
        # RPS 比 0.9755 は下落 2.45% で予算内、0.97 は 3% で超過
        def pt(r):
            return {"server_cpu_us_per_req": (0.0, 0.01), "rps": (cp.oriented("rps", r), 0.01)}
        self.assertIsNone(cp.single_run_hit([pt(0.9755)], 0))
        self.assertEqual(cp.single_run_hit([pt(0.97)], 0), 1)

    def test_cell_values_rejects_bool_mde(self):
        def metric(mde):
            return {"status": "PASS", "ratio_vs_base": 1.0, "mde": mde}
        d = {"judged_cells": [{"workers": 1, "conns": 256, "metrics": {m: metric(0.01) for m in cp.JUDGED}}]}
        self.assertIsNotNone(cp.cell_values(d, "1:256"))
        d["judged_cells"][0]["metrics"][cp.JUDGED[0]] = metric(True)
        self.assertIsNone(cp.cell_values(d, "1:256"))


if __name__ == "__main__":
    unittest.main()

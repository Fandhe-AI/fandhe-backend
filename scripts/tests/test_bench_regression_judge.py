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
import aa_remote as ar  # noqa: E402
import aa_mde as base  # noqa: E402

SHA = {"base": "a" * 40, "cur": "b" * 40, "prev": None}
BOOT, FPR = 300, 100


def mk(arms=("A", "A2", "B"), n=24, shift_b=0.0, shift_c=0.0, util=0.95, busy=20.0, seed=1, valid=True, w=2, pinned=None):
    rng = random.Random(seed)
    out, i = [], 0
    for k in range(n):
        for arm in arms:
            f = {"B": 1 + shift_b, "C": 1 + shift_c}.get(arm, 1.0)
            cpu = 8.0 * f * (1 + rng.uniform(-0.005, 0.005))
            rps = 245000 / f * (1 + rng.uniform(-0.005, 0.005))
            out.append({"session": i, "arm": arm, "order_index": i, "points": [
                dict({"workers": w, "conns": 256, "tool": "closed", "valid": valid, "worker_util": util,
                      "loadgen_busy_pct": busy, "server_cpu_us_per_req": cpu, "rps": rps, "p99_ms": 1.5},
                     **({} if pinned is None else {"pinned_busy_pct": list(pinned),
                                                   "pinned_topn_min_busy_pct": ar.topn_min(pinned, w)}))]})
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


class PinnedSaturation(unittest.TestCase):
    """層 3 の飽和除外: 固定コアのうち busy の高い上位 N（N=ワーカ数）の最小値が 95% 以上（#1261）。"""

    def test_one_worker_two_pinned_cores_passes(self):
        # 1x256 相当。固定 2 コアのうちワーカが載る 1 コアだけ飽和すればよい（worker_util が低くても影響しない）
        v = run(mk(w=1, util=0.5, pinned=(99.0, 3.0)))
        self.assertEqual(v["verdict"], "PASS")
        self.assertNotIn("legacy_util_fallback", v["judged_cells"][0]["metrics"]["rps"]["excluded"]["A"])

    def test_two_workers_imbalanced_is_unsaturated(self):
        # 2x256 の不均衡: 上位 2 コアの最小が 94% なので、worker_util が高くても除外する
        v = run(mk(w=2, util=0.99, pinned=(99.0, 94.0)))
        self.assertEqual((v["verdict"], v["reason"]), ("BLOCKED", "unsaturated"))
        self.assertEqual(run(mk(w=2, util=0.5, pinned=(99.0, 96.0)))["verdict"], "PASS")

    def test_missing_field_falls_back_explicitly_to_worker_util(self):
        v = run(mk(w=2, util=0.95))
        self.assertEqual(v["verdict"], "PASS")
        ex = v["judged_cells"][0]["metrics"]["rps"]["excluded"]["A"]
        self.assertEqual(ex.get("legacy_util_fallback"), 24)

    def test_missing_field_is_not_silently_accepted(self):
        self.assertEqual(run(mk(w=2, util=0.5))["reason"], "unsaturated")

    def test_session_ok_uses_pinned_then_legacy(self):
        pt = {"valid": True, "worker_util": 0.5, "loadgen_busy_pct": 10.0, "pinned_topn_min_busy_pct": 96.0}
        self.assertTrue(rj.session_ok({"points": [pt]}))
        self.assertFalse(rj.session_ok({"points": [dict(pt, pinned_topn_min_busy_pct=90.0, worker_util=0.99)]}))
        del pt["pinned_topn_min_busy_pct"]
        self.assertFalse(rj.session_ok({"points": [pt]}))

    def test_other_callers_keep_worker_util(self):
        # pinned_min を渡さない呼び出し元（aa-mde・s3）は、固定コアの記録があっても worker_util で判定する
        s = mk(w=2, util=0.5, pinned=(99.0, 99.0), n=2)
        excl = {}
        self.assertEqual(base.usable(s, "A", 10, 2, 256, "rps", 0.9, excl, "closed"), [])
        self.assertEqual(excl, {"unsaturated": 2})


class PinnedBusyRecord(unittest.TestCase):
    """aa_remote の記録処理（/proc の差し替えで検査する）。"""

    @staticmethod
    def stat(rows):
        return "cpu 0 0 0 0 0 0 0 0 0 0\n" + "".join("cpu%d %s\n" % (c, " ".join(map(str, v))) for c, v in rows.items())

    def test_percpu_busy_and_topn(self):
        with tempfile.TemporaryDirectory() as d:
            old = ar.PROC
            ar.PROC = d
            try:
                Path(d, "stat").write_text(self.stat({1: [0, 0, 0, 0, 0, 0, 0, 0], 2: [0, 0, 0, 0, 0, 0, 0, 0], 3: [0] * 8}))
                a = ar.proc_stat_percpu([1, 2])
                self.assertEqual(sorted(a), [1, 2])
                # cpu1: busy 99 / idle 1。cpu2: busy 50 / idle 50
                Path(d, "stat").write_text(self.stat({1: [99, 0, 0, 1, 0, 0, 0, 0], 2: [40, 0, 0, 50, 0, 10, 0, 0], 3: [0] * 8}))
                b = ar.proc_stat_percpu([1, 2])
            finally:
                ar.PROC = old
        r1 = ar.pinned_busy(a, b, 1, [1, 2])
        self.assertEqual(r1["pinned_busy_pct"], [99.0, 50.0])
        self.assertEqual(r1["pinned_topn_min_busy_pct"], 99.0)
        self.assertEqual(ar.pinned_busy(a, b, 2, [1, 2])["pinned_topn_min_busy_pct"], 50.0)
        self.assertEqual(ar.pinned_busy(a, b, 8, [1, 2])["pinned_topn_min_busy_pct"], 50.0)

    def test_missing_or_stalled_cpu_records_nothing(self):
        self.assertIsNone(ar.pinned_busy({}, {}, 1, [1]))
        z = {1: [0] * 8}
        self.assertIsNone(ar.pinned_busy(z, z, 1, [1]))

    def test_partially_missing_cpu_records_nothing(self):
        # 固定 2 コアのうち 1 行が前後どちらかで欠けたら、残りのコアだけで算出しない
        a = {1: [0] * 8, 2: [0] * 8}
        b = {1: [99, 0, 0, 1, 0, 0, 0, 0], 2: [99, 0, 0, 1, 0, 0, 0, 0]}
        self.assertIsNotNone(ar.pinned_busy(a, b, 1, [1, 2]))
        self.assertIsNone(ar.pinned_busy({1: a[1]}, b, 1, [1, 2]))
        self.assertIsNone(ar.pinned_busy(a, {1: b[1]}, 1, [1, 2]))

    def test_steal_is_not_busy(self):
        # 実処理 90%・steal 10% のコアは 90%（steal を busy に数えない。window_stats と同じ）
        a = {1: [0] * 8}
        b = {1: [90, 0, 0, 0, 0, 0, 0, 10]}
        self.assertEqual(ar.pinned_busy(a, b, 1, [1])["pinned_topn_min_busy_pct"], 90.0)

    def test_fields_pass_session_validation(self):
        with tempfile.TemporaryDirectory() as d:
            f = Path(d, "sessions.jsonl")
            pt = {"workers": 1, "conns": 256, "valid": True, "pinned_busy_pct": [99.0, 3.0], "pinned_topn_min_busy_pct": 99.0}
            f.write_text(json.dumps({"session": 0, "arm": "A", "points": [pt]}) + "\n")
            base.load_sessions(str(f))
            pt["pinned_busy_pct"] = []
            f.write_text(json.dumps({"session": 0, "arm": "A", "points": [pt]}) + "\n")
            with self.assertRaises(base.InputError):
                base.load_sessions(str(f))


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


if __name__ == "__main__":
    unittest.main()

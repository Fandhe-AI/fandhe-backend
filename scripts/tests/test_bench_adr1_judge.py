"""benches/lib/adr1_judge.py のオフライン検査（合成ログのみ。標準ライブラリだけで動き、計測・gcloud・oha は使わない。イシュー #1237）。"""
import io
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import adr1_judge as j  # noqa: E402

LAT = {"p50_us": 1, "p90_us": 1, "p99_us": 1, "p999_us": 1, "max_us": 1, "count": 1}


def write_slice(d, specs, k="1", cpus="1,2", commit="a" * 40, dirty=False, conns=256, vm=("sv0000000000000a", "cl0000000000000a"), profiled=False, args_extra=None, smeta_extra=None):
    """specs: [(impl, cell, session, rps, busy_pct, errors, lg_cpu[, conns])]（conns を省くと引数の conns）。busy_pct は固定 CPU 2 本の busy（%）で、
    マシン全体の busy は 2 本分と同じとする（cpu_us = 2 * busy% * CLK / rps に相当）。"""
    t = 1_000_000
    pts = []
    for spec in specs:
        impl, cell, sess, rps, busy, errs, lg = spec[:7]
        size, life = cell.split("-")
        pts.append({"impl": impl, "size": size, "life": life, "model": "closed", "conns": spec[7] if len(spec) > 7 else conns, "rate": None, "t0_ms": t, "t1_ms": t + 10_000,
                    "lg_cpu_pct": lg, "lg_max_core_pct": lg, "round": sess, "rps": rps, "non_2xx": errs, "conn_errors": 0, "lat": LAT, "_busy": busy, **({"profiled": True} if profiled else {})})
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
    smeta = {"kind": "server", "nproc": 8, "machine_type": "c3-standard-8", "vm_id": vm[0], "cpus": cpus, "impls": ["fandhe", "fandhe-aa", "actix"], "port_base": 3200, "parity": {},
             **(smeta_extra or {})}
    cmeta = {"kind": "client", "nproc": 16, "machine_type": "c4-standard-16", "vm_id": vm[1], "oha_version": "oha 1.15.0", "commit": commit, "dirty": dirty,
             "args": {"impls": "fandhe fandhe-aa actix", "cells": "x", "conns": "256", "duration_s": 10, "warmup_s": 2, "runs": 3,
                      "open_connections": 256, "open_runs": 0, "perf_secs": 0, "ws_hold": 0, "sessions": 24, **(args_extra or {})}}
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


SWEEP_CONNS = (64, 128, 256, 512)


def sweep_doc(unsat=(), missing=(), drop_conns=None, run=None, harness_args=None, machine_types=None, tool=None, q_errors=()):
    cases = []
    for impl in ("fandhe", "actix"):
        for cell in j.CELLS:
            s, lf = cell.split("-")
            if (impl, cell) in missing:
                continue
            bad = (impl, cell) in unsat
            pts = []
            for c in SWEEP_CONNS:
                if drop_conns == c:
                    continue
                # 未飽和の組は c=512 で 8% 伸びる。それ以外は c=128 以降が平ら
                rps = {64: 98000.0, 128: 100000.0, 256: 100000.0, 512: 108000.0 if bad else 100500.0}[c]
                pts.append({"connections": c, "rps": rps, "server_cpu_pct": 99.0, "loadgen_cpu_pct": 20.0, "non_2xx": 0,
                            "conn_errors": 2 if (c == 512 and (impl, cell) in q_errors) else 0})
            cases.append({"id": "m1-%s-%s-%s" % (impl, s, lf), "target": impl, "metric": "M1",
                          "axes": {"response_size": j.SIZE_AXIS[s], "connection_lifetime": j.LIFE_AXIS[lf]}, "sweep": pts})
    # M5 の healthy 行（同じ軸・metric=M1）は無視される
    cases.append({"id": "m5-fandhe-healthy", "target": "fandhe", "metric": "M1", "axes": {"response_size": "plaintext_small", "connection_lifetime": "keep_alive"},
                  "sweep": [{"connections": 64}]})
    doc = {"cases": cases, "run": {"commit_sha": "a" * 40, "dirty": False},
           "harness": {"load_tool": {"name": "oha", "version": "1.15.0"},
                       "args": {"server_cpus": "1,2", "duration_s": 10, "warmup_s": 2, "runs": 3}},
           "environment": {"machine_types": {"server": "c3-standard-8", "client": "c4-standard-16"}}}
    if run is not None:
        doc["run"].update(run)
    if harness_args is not None:
        doc["harness"]["args"].update(harness_args)
    if machine_types is not None:
        doc["environment"]["machine_types"].update(machine_types)
    if tool is not None:
        doc["harness"]["load_tool"] = tool
    return {k: v for k, v in doc.items() if v is not None}


class Judge(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)

    def run_judge(self, specs, sweep=None, cells="small-ka", extra_args=(), profiled=False):
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs, profiled=profiled)
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep or sweep_doc()))
        out = self.d / "out.json"
        rc = j.main(["judge", "--allow-unverified-vm", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(out), "--cells", cells, "--boot", "400", "--fp-reps", "60", *extra_args])
        return rc, (json.loads(out.read_text()) if out.exists() else None)

    def test_pass_when_equal(self):
        rc, doc = self.run_judge(specs_for("small-ka", wobble=0.1))
        # セル単位は PASS でも、4 セルのうち 1 つしか測っていない回は全体を PASS にしない（8.1 節 手順 6）
        self.assertEqual(rc, 2)
        c = doc["cells"][0]
        self.assertEqual((doc["overall"]["verdict"], doc["overall"]["reason_codes"], c["verdict"]), ("BLOCKED", ["cells_not_measured"], "PASS"))
        self.assertEqual(c["arms"]["fandhe"]["adopted"], 24)
        self.assertGreaterEqual(c["ratios"]["rps_fandhe_over_actix"], c["ratios"]["rps_threshold_min"])
        self.assertIsNotNone(c["t_used"])

    def test_all_four_cells_pass_gives_overall_pass(self):
        cells = ("small-ka", "large-ka", "small-rc", "large-rc")
        sp = [r for c in cells for r in specs_for(c, wobble=0.1)]
        rc, doc = self.run_judge(sp, sweep=sweep_doc(), cells=" ".join(cells))
        self.assertEqual((rc, doc["overall"]["verdict"]), (0, "PASS"))

    def test_profiled_sessions_never_pass_but_keep_other_verdicts(self):
        # プロファイル採取ありの回（#1311）。PASS 相当は BLOCKED(profiled_sessions) に落ち、採取なしの結果 JSON は従来のまま
        cells = ("small-ka", "large-ka", "small-rc", "large-rc")
        sp = [r for c in cells for r in specs_for(c, wobble=0.1)]
        rc, doc = self.run_judge(sp, cells=" ".join(cells), profiled=True)
        self.assertEqual((rc, doc["overall"]["verdict"]), (2, "BLOCKED"))
        self.assertIn("profiled_sessions", doc["overall"]["reason_codes"])
        self.assertTrue(all(c["verdict"] == "PASS" for c in doc["cells"]))
        rc, doc = self.run_judge([r for c in cells for r in specs_for(c, f=80.0, wobble=0.1)], cells=" ".join(cells), profiled=True)
        self.assertEqual((rc, doc["overall"]["verdict"]), (1, "FAIL"))
        self.assertIn("profiled_sessions", doc["overall"]["reason_codes"])
        rc, doc = self.run_judge(sp, cells=" ".join(cells))
        self.assertEqual((rc, doc["overall"]["verdict"], doc["overall"]["reason_codes"]), (0, "PASS", []))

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
        self.assertEqual((rc, doc["cells"][0]["verdict"]), (2, "PASS"))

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

    def test_q_side_conn_errors_alone_block_fandhe_and_out_of_scope_actix(self):
        # ADR-1 8.5 節（#1262）で Q 側の条件 4 を現状維持とした規則を固定する
        rc, doc = self.run_judge(specs_for("small-rc", wobble=0.1), sweep=sweep_doc(q_errors={("fandhe", "small-rc")}), cells="small-rc")
        self.assertEqual((rc, doc["cells"][0]["verdict"], doc["cells"][0]["reason_code"]), (2, "BLOCKED", "unsaturated"))
        rc, doc = self.run_judge(specs_for("small-rc", wobble=0.1), sweep=sweep_doc(q_errors={("actix", "small-rc")}), cells="small-rc")
        self.assertEqual((rc, doc["cells"][0]["verdict"], doc["overall"]["verdict"], doc["overall"]["reason_codes"]),
                         (2, "OUT_OF_SCOPE", "BLOCKED", ["unsaturated"]))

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
        rc = j.main(["judge", "--allow-unverified-vm", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
        doc = json.loads((self.d / "o.json").read_text())
        self.assertEqual((rc, doc["cells"][0]["arms"]["fandhe"]["excluded_by_reason"]), (2, {"no_cpu_samples": 24}))

    def judge_with(self, **kw):
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs_for("small-ka", wobble=0.1), **kw)
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        return j.main(["judge", "--allow-unverified-vm", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka",
                       "--boot", "200", "--fp-reps", "30", *kw.pop("extra", ())])

    def test_provenance_mismatches_are_refused(self):
        # 別版のスイープ、c=256 以外のセッション、固定 CPU の違い、dirty は判定せず入力不正（exit 4）にする
        self.assertEqual(self.judge_with(commit="b" * 40), 4)
        self.assertEqual(self.judge_with(conns=64), 4)
        self.assertEqual(self.judge_with(cpus="0,1"), 4)
        self.assertEqual(self.judge_with(dirty=True), 4)
        self.assertEqual(self.judge_with(), 2)  # 受理（入力不正 4 ではない）。1 セルのみのため全体は BLOCKED

    def test_build_info_commit_must_match(self):
        bi = self.d / "build-ref.json"
        bi.write_text(json.dumps({"commit": "c" * 40, "sha256": {}}))
        (self.d / "run").mkdir(exist_ok=True)
        write_slice(self.d / "run", specs_for("small-ka", wobble=0.1))
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        args = ["judge", "--allow-unverified-vm", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"]
        self.assertEqual(j.main(args + ["--build-info", str(bi)]), 4)
        bi.write_text(json.dumps({"commit": "a" * 40, "sha256": {"fandhe": "x"}}))
        self.assertEqual(j.main(args + ["--build-info", str(bi)]), 2)  # 受理（入力不正 4 ではない）。1 セルのみのため全体は BLOCKED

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
        self.assertEqual(j.main(["judge", "--allow-unverified-vm", "--sweep", str(self.d / "none"), "--run-dir", str(self.d), "--out", str(self.d / "o.json")]), 4)
        self.assertEqual(j.main(["judge", "--allow-unverified-vm", "--sweep", "a", "--run-dir", str(self.d), "--out", str(self.d / "o.json"), "--cells", "bogus"]), 4)


def sweep_specs(cells=("small-ka",), drop=None, windows=3, rps_by=None):
    """事前のスイープの生ログ用: fandhe・actix の各 c で windows 窓。rps_by は {c: rps}（既定は c=128 以降が平ら）。"""
    rps_by = rps_by or {64: 98000.0, 128: 100000.0, 256: 100000.0, 512: 100500.0}
    out = []
    for impl in ("fandhe", "actix"):
        for cell in cells:
            for c in SWEEP_CONNS:
                if drop == (impl, cell, c):
                    continue
                out += [(impl, cell, w, rps_by[c], 99, 0, 20.0, c) for w in range(windows)]
    return out


class SweepLogs(unittest.TestCase):
    def test_incomplete_sweep_logs_are_refused(self):
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, sweep_specs())
            cl = Path(t) / "client-1.out"
            cl.write_text("\n".join(l for l in cl.read_text().splitlines() if "client_done" not in l) + "\n")
            with self.assertRaises(j.InputFail):
                j.preflight_from_logs(t, ("small-ka",))

    def test_complete_logs_are_evaluated_with_meta(self):
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, sweep_specs())
            pre, raws, meta = j.preflight_from_logs(t, ("small-ka",))
            self.assertEqual(pre[("fandhe", "small-ka")]["status"], "saturated")
            self.assertEqual(set(pre[("fandhe", "small-ka")]["rps_by_conns"]), {"64", "128", "256", "512"})
            self.assertEqual(meta["server_cpus"], ["1,2"])
            self.assertEqual(len(raws), 2)

    def test_sweep_without_the_requested_grid_is_refused(self):
        # c=256・512 だけで c=64・128 が無い入力、窓が 3 未満・超過の入力、要求したセルが無い入力は拒否する
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, [s for s in sweep_specs() if s[7] in (256, 512)])
            with self.assertRaises(j.InputFail):
                j.preflight_from_logs(t, ("small-ka",))
        for kw in ({"windows": 2}, {"windows": 4}):
            with tempfile.TemporaryDirectory() as t:
                write_slice(t, sweep_specs(**kw))
                with self.assertRaises(j.InputFail):
                    j.preflight_from_logs(t, ("small-ka",))
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, sweep_specs())
            with self.assertRaises(j.InputFail):
                j.preflight_from_logs(t, ("small-ka", "large-ka"))
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, sweep_specs(drop=("actix", "small-ka", 128)))
            with self.assertRaises(j.InputFail):
                j.preflight_from_logs(t, ("small-ka",))

    def test_judge_with_sweep_dir_end_to_end(self):
        with tempfile.TemporaryDirectory() as t:
            sw, run = Path(t) / "sweep", Path(t) / "run"
            sw.mkdir()
            run.mkdir()
            write_slice(sw, sweep_specs())
            write_slice(run, specs_for("small-ka", wobble=0.1))
            out = Path(t) / "o.json"
            rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(out), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
            self.assertEqual(rc, 2)  # 1 セルだけの測定は全体 BLOCKED（cells_not_measured）
            # 欠けたスイープは判定せず入力不正
            write_slice(sw, sweep_specs(drop=("fandhe", "small-ka", 64)))
            self.assertEqual(j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(out), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"]), 4)

    def test_recreated_vm_between_sweep_and_sessions_is_refused(self):
        # 同じマシン種で VM を作り直して --resume した場合（スイープは旧 VM、セッションは新 VM）は、再計測を要求して拒否する
        for kw in ({"vm": ("sv0000000000000b", "cl0000000000000a")}, {"vm": ("sv0000000000000a", "cl0000000000000b")}, {"vm": ("None", "cl0000000000000a")}):
            with tempfile.TemporaryDirectory() as t:
                sw, run = Path(t) / "sweep", Path(t) / "run"
                sw.mkdir()
                run.mkdir()
                write_slice(sw, sweep_specs(), **kw)
                write_slice(run, specs_for("small-ka", wobble=0.1))
                rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(Path(t) / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
                self.assertEqual(rc, 4, kw)

    def test_sessions_from_different_vms_are_refused(self):
        with tempfile.TemporaryDirectory() as t:
            sw, run = Path(t) / "sweep", Path(t) / "run"
            sw.mkdir()
            run.mkdir()
            write_slice(sw, sweep_specs())
            write_slice(run, specs_for("small-ka", n=12, wobble=0.1), k="1")
            write_slice(run, specs_for("large-ka", n=12, wobble=0.1), k="2", vm=("sv0000000000000b", "cl0000000000000a"))
            rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(Path(t) / "o.json"), "--cells", "small-ka large-ka", "--boot", "200", "--fp-reps", "30"])
            self.assertEqual(rc, 4)

    def test_sweep_logs_with_other_commit_or_dirty_are_refused(self):
        for kw in ({"commit": "b" * 40}, {"dirty": True}, {"cpus": "0,1"}):
            with tempfile.TemporaryDirectory() as t:
                sw, run = Path(t) / "sweep", Path(t) / "run"
                sw.mkdir()
                run.mkdir()
                write_slice(sw, sweep_specs(), **kw)
                write_slice(run, specs_for("small-ka", wobble=0.1))
                rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(Path(t) / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
                self.assertEqual(rc, 4, kw)


class DiagnosticSweep(unittest.TestCase):
    """再起動・採取ありのスイープ（drive の --restart・--profile、#1322）は値を残したまま diagnostic にし、判定に使わない。"""
    CELLS = ("small-ka", "large-ka", "small-rc", "large-rc")

    def judge(self, t, args_extra):
        sw, run = Path(t) / "sweep", Path(t) / "run"
        sw.mkdir()
        run.mkdir()
        write_slice(sw, sweep_specs(cells=self.CELLS), args_extra=args_extra)
        write_slice(run, [r for c in self.CELLS for r in specs_for(c, wobble=0.1)])
        out = Path(t) / "o.json"
        rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(out), "--cells", " ".join(self.CELLS), "--boot", "200", "--fp-reps", "30"])
        return rc, json.loads(out.read_text())

    def test_default_sweep_is_not_marked(self):
        with tempfile.TemporaryDirectory() as t:
            rc, doc = self.judge(t, None)
            self.assertEqual((rc, doc["overall"]["verdict"]), (0, "PASS"))
            self.assertFalse(any("diagnostic" in v or "measured_status" in v for v in doc["preflight"].values()))

    def test_restart_or_profile_sweep_blocks_every_cell_and_keeps_values(self):
        for extra in ({"restart": "cell"}, {"profile": "on"}, {"restart": "cell", "profile": "on"}):
            with tempfile.TemporaryDirectory() as t:
                rc, doc = self.judge(t, extra)
                self.assertEqual((rc, doc["overall"]["verdict"]), (2, "BLOCKED"), extra)
                self.assertEqual(doc["overall"]["reason_codes"], ["diagnostic_sweep"], extra)
                self.assertTrue(all(c["reason_code"] == "diagnostic_sweep" for c in doc["cells"]), extra)
                v = doc["preflight"]["fandhe/large-rc"]
                self.assertEqual((v["status"], v["measured_status"], v["diagnostic"]), ("diagnostic", "saturated", sorted(extra)))
                self.assertEqual(v["rps_by_conns"]["256"], 100000.0)  # 再計算用の値は残す
                self.assertIn("server_cpu", v["conditions"])
                md = j.render(doc)
                self.assertIn("BLOCKED", md)
                self.assertIn("large-rc / fandhe の事前のスイープ: diagnostic", md)

    def test_resume_refuses_sweep_measured_with_other_settings(self):
        # run --resume が回収済みのスイープを再利用するのは、再起動・採取・タグの始まりが今回の要求と同じときだけ
        cases = ((None, ("off", "off", 0)), ({"restart": "cell"}, ("cell", "off", 0)), ({"profile": "on"}, ("off", "on", 0)),
                 ({"restart": "cell", "profile": "on", "profile_tag_base": 2000}, ("cell", "on", 2000)))
        wants = [w for _, w in cases]
        for extra, have in cases:
            with tempfile.TemporaryDirectory() as t:
                write_slice(t, sweep_specs(), args_extra=dict({"sessions": 0}, **(extra or {})))
                cl = str(Path(t) / "client-1.out")
                self.assertEqual(j.sweep_settings(cl), have)
                for want in wants:
                    rc = j.main(["sweep-check", "--client-out", cl, "--restart", want[0], "--profile", want[1], "--tag-base", str(want[2])])
                    self.assertEqual(rc, 0 if want == have else 4, (extra, want))
        with tempfile.TemporaryDirectory() as t:  # セッションのログ・META の無いログはスイープとして受け付けない
            write_slice(t, sweep_specs())
            with self.assertRaises(j.InputFail):
                j.sweep_settings(str(Path(t) / "client-1.out"))
            (Path(t) / "client-1.out").write_text("")
            self.assertEqual(j.main(["sweep-check", "--client-out", str(Path(t) / "client-1.out")]), 4)

    def test_preflight_cli_exits_blocked_for_diagnostic_sweep(self):
        for extra, want in ((None, 0), ({"profile": "on"}, 2), ({"restart": "cell"}, 2)):
            with tempfile.TemporaryDirectory() as t:
                write_slice(t, sweep_specs(cells=self.CELLS), args_extra=extra)
                buf = io.StringIO()
                with redirect_stdout(buf), redirect_stderr(io.StringIO()):
                    rc = j.main(["preflight", "--sweep-dir", t])
                self.assertEqual(rc, want, extra)
                doc = json.loads(buf.getvalue())
                self.assertEqual({v["status"] for v in doc.values()}, {"diagnostic"} if extra else {"saturated"}, extra)


class ArenaSetting(unittest.TestCase):
    """serve --malloc-arena-max（#1320）の回。値は結果に残し、PASS にしない。未指定なら従来どおり。"""
    CELLS = ("small-ka", "large-ka", "small-rc", "large-rc")

    def judge(self, t, slices, sweep_extra=None):
        sw, run = Path(t) / "sweep", Path(t) / "run"
        sw.mkdir()
        run.mkdir()
        write_slice(sw, sweep_specs(cells=self.CELLS), smeta_extra=sweep_extra)
        for k, (cells, extra) in enumerate(slices, 1):
            write_slice(run, [r for c in cells for r in specs_for(c, wobble=0.1)], k=str(k), smeta_extra=extra)
        out = Path(t) / "o.json"
        with redirect_stderr(io.StringIO()):
            rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(out), "--cells", " ".join(self.CELLS), "--boot", "200", "--fp-reps", "30"])
        return rc, (json.loads(out.read_text()) if out.exists() else None)

    def test_unset_keeps_verdict_and_records_unset(self):
        with tempfile.TemporaryDirectory() as t:
            rc, doc = self.judge(t, [(self.CELLS, None)])
            self.assertEqual((rc, doc["overall"]["verdict"], doc["overall"]["reason_codes"]), (0, "PASS", []))
            self.assertEqual(doc["environment"]["malloc_arena_max"], ["unset"])
            self.assertFalse(any("malloc_arena_max" in r for r in doc["sessions"]))

    def test_set_value_blocks_overall_and_keeps_cells(self):
        with tempfile.TemporaryDirectory() as t:
            rc, doc = self.judge(t, [(self.CELLS, {"malloc_arena_max": "1"})])
            self.assertEqual((rc, doc["overall"]["verdict"]), (2, "BLOCKED"))
            self.assertIn("malloc_arena_max_set", doc["overall"]["reason_codes"])
            self.assertTrue(all(c["verdict"] == "PASS" for c in doc["cells"]))
            self.assertEqual(doc["environment"]["malloc_arena_max"], ["1"])
            self.assertTrue(all(r["malloc_arena_max"] == "1" for r in doc["sessions"]))
        with tempfile.TemporaryDirectory() as t:  # FAIL は FAIL のまま
            sw, run = Path(t) / "sweep", Path(t) / "run"
            sw.mkdir()
            run.mkdir()
            write_slice(sw, sweep_specs(cells=self.CELLS))
            write_slice(run, [r for c in self.CELLS for r in specs_for(c, f=80.0, wobble=0.1)], smeta_extra={"malloc_arena_max": "2"})
            with redirect_stderr(io.StringIO()):
                rc = j.main(["judge", "--sweep-dir", str(sw), "--run-dir", str(run), "--out", str(Path(t) / "o.json"), "--cells", " ".join(self.CELLS),
                             "--boot", "200", "--fp-reps", "30"])
            doc = json.loads((Path(t) / "o.json").read_text())
            self.assertEqual((rc, doc["overall"]["verdict"]), (1, "FAIL"))
            self.assertIn("malloc_arena_max_set", doc["overall"]["reason_codes"])

    def test_mixed_values_between_slices_are_refused(self):
        half = (self.CELLS[:2], self.CELLS[2:])
        for extras in (({"malloc_arena_max": "1"}, None), ({"malloc_arena_max": "1"}, {"malloc_arena_max": "2"})):
            with tempfile.TemporaryDirectory() as t:
                rc, doc = self.judge(t, list(zip(half, extras)))
                self.assertEqual((rc, doc), (4, None), extras)

    def test_sweep_with_value_is_diagnostic(self):
        with tempfile.TemporaryDirectory() as t:
            rc, doc = self.judge(t, [(self.CELLS, None)], sweep_extra={"malloc_arena_max": "1"})
            self.assertEqual((rc, doc["overall"]["reason_codes"]), (2, ["diagnostic_sweep"]))
            self.assertEqual(doc["preflight"]["fandhe/large-rc"]["diagnostic"], ["malloc_arena_max"])
        with tempfile.TemporaryDirectory() as t:
            write_slice(t, sweep_specs(cells=self.CELLS), smeta_extra={"malloc_arena_max": "1"})
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                self.assertEqual(j.main(["preflight", "--sweep-dir", t]), 2)

    def test_arena_check_compares_recorded_value(self):
        with tempfile.TemporaryDirectory() as t:
            plain, set1 = Path(t) / "a", Path(t) / "b"
            plain.mkdir()
            set1.mkdir()
            write_slice(plain, specs_for("small-ka", n=2))
            write_slice(set1, specs_for("small-ka", n=2), smeta_extra={"malloc_arena_max": "1"})
            cases = ((plain, "unset", 0), (plain, "1", 4), (set1, "1", 0), (set1, "2", 4), (set1, "unset", 4), (Path(t) / "none", "unset", 4))
            for d, want, rc in cases:
                with redirect_stderr(io.StringIO()):
                    self.assertEqual(j.main(["arena-check", "--server-log", str(d / "server-1.log"), "--want", want]), rc, (d.name, want))


class Preflight(unittest.TestCase):
    def test_statuses(self):
        pre = j.preflight(sweep_doc(unsat={("actix", "large-rc")}, missing={("fandhe", "small-rc")}))
        self.assertEqual(pre[("fandhe", "small-ka")]["status"], "saturated")
        self.assertEqual(pre[("actix", "large-rc")]["status"], "unsaturated")
        self.assertEqual(pre[("actix", "large-rc")]["reasons"], ["rps_growth"])
        self.assertNotIn(("fandhe", "small-rc"), pre)  # 欠落は judge 側で missing 扱い

    def test_q_side_conn_errors_alone_make_cell_unsaturated(self):
        # ADR-1 8.5 節（#1262）: Q だけのエラーも条件 4 を落とす（P と Q の合算）
        pre = j.preflight(sweep_doc(q_errors={("fandhe", "small-rc")}))
        r = pre[("fandhe", "small-rc")]
        self.assertEqual((r["status"], r["reasons"], r["conditions"]["errors"]["value"]), ("unsaturated", ["errors"], 2))
        self.assertFalse(r["point_saturation"]["256"]["saturated"])
        self.assertFalse(r["point_saturation"]["512"]["saturated"])

    def test_grid_without_all_four_conns_is_missing(self):
        for c in SWEEP_CONNS:
            pre = j.preflight(sweep_doc(drop_conns=c))
            self.assertEqual(pre[("fandhe", "small-ka")]["status"], "missing", c)

    def test_real_baseline_matches_adr(self):
        p = ROOT / "benches" / "reports" / "issue1091-baseline.json"
        pre = j.preflight(json.loads(p.read_text()))
        self.assertTrue(all(v["status"] == "saturated" for v in pre.values()))
        self.assertEqual(len(pre), 8)

    def test_saturated_peak_reproduces_adr_section7_ratios(self):
        # ADR 7 章の「飽和点の最大値同士」の列（0.959・0.999・0.938・0.992）を #1091 の結果 JSON から再現する。最大値の定義がずれたら落ちる
        p = ROOT / "benches" / "reports" / "issue1091-baseline.json"
        pre = j.preflight(json.loads(p.read_text()))
        want = {"small-ka": 0.959, "small-rc": 0.999, "large-ka": 0.938, "large-rc": 0.992}
        for cell, ratio in want.items():
            r = pre[("fandhe", cell)]["saturated_peak_rps"] / pre[("actix", cell)]["saturated_peak_rps"]
            self.assertAlmostEqual(r, ratio, places=3, msg=cell)

    def test_unsaturated_points_are_not_a_peak(self):
        # c=512 だけ RPS が突出し（直前からの伸び 20%）、c=256 の次の点への伸びも 3% 超: c=512 は平らな部分でなく最大値にしない
        pts = {64: 98000.0, 128: 100000.0, 256: 100000.0, 512: 120000.0}
        doc = sweep_doc()
        for case in doc["cases"]:
            if case["id"] == "m1-fandhe-small-ka":
                case["sweep"] = [{"connections": c, "rps": r, "server_cpu_pct": 99.0, "loadgen_cpu_pct": 20.0, "non_2xx": 0, "conn_errors": 0} for c, r in pts.items()]
        ent = j.preflight(doc)[("fandhe", "small-ka")]
        self.assertEqual(ent["saturated_peak_rps"], 100000.0)
        self.assertFalse(ent["point_saturation"]["512"]["saturated"])
        self.assertFalse(ent["point_saturation"]["256"]["saturated"])
        self.assertTrue(ent["point_saturation"]["128"]["saturated"])
        # エラーのある点・サーバが 95% 未満の点も最大値から外れる
        for case in doc["cases"]:
            if case["id"] == "m1-fandhe-small-ka":
                case["sweep"] = [{"connections": c, "rps": 100000.0 + c, "server_cpu_pct": 90.0 if c == 512 else 99.0, "loadgen_cpu_pct": 20.0,
                                  "non_2xx": 5 if c == 128 else 0, "conn_errors": 0} for c in SWEEP_CONNS]
        ent = j.preflight(doc)[("fandhe", "small-ka")]
        self.assertFalse(ent["point_saturation"]["512"]["saturated"])
        self.assertFalse(ent["point_saturation"]["128"]["saturated"])
        self.assertFalse(ent["point_saturation"]["64"]["saturated"])  # 次の点（c=128）にエラーがあり合算で落ちる
        self.assertEqual(ent["saturated_peak_rps"], 100256.0)


class SweepJsonProvenance(unittest.TestCase):
    """--sweep（結果 JSON）でも、セッションと同じ測定条件であることを必須にする。欠測も拒否する。"""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)
        (self.d / "run").mkdir()
        write_slice(self.d / "run", specs_for("small-ka", wobble=0.1))

    def rc(self, doc):
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(doc))
        return j.main(["judge", "--allow-unverified-vm", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "100", "--fp-reps", "20"])

    def test_matching_sweep_passes(self):
        self.assertEqual(self.rc(sweep_doc()), 2)  # 受理（4 ではない）

    def test_each_mismatch_is_refused(self):
        self.assertEqual(self.rc(sweep_doc(run={"commit_sha": "b" * 40})), 4)
        self.assertEqual(self.rc(sweep_doc(run={"dirty": True})), 4)
        self.assertEqual(self.rc(sweep_doc(harness_args={"server_cpus": "0,1"})), 4)
        self.assertEqual(self.rc(sweep_doc(harness_args={"duration_s": 20})), 4)
        self.assertEqual(self.rc(sweep_doc(harness_args={"warmup_s": 5})), 4)
        self.assertEqual(self.rc(sweep_doc(harness_args={"runs": 1})), 4)
        self.assertEqual(self.rc(sweep_doc(machine_types={"server": "c3-standard-4"})), 4)
        self.assertEqual(self.rc(sweep_doc(machine_types={"client": "c4-standard-8"})), 4)
        self.assertEqual(self.rc(sweep_doc(tool={"name": "oha", "version": "1.14.0"})), 4)

    def test_json_sweep_without_vm_identity_is_refused_unless_allowed(self):
        # 結果 JSON は VM の識別子を持たないため、同じ VM 組かを確認できない。明示したときだけ受け付け、結果に unverified を残す
        sw = self.d / "sweep.json"
        sw.write_text(json.dumps(sweep_doc()))
        args = ["judge", "--sweep", str(sw), "--run-dir", str(self.d / "run"), "--out", str(self.d / "o.json"), "--cells", "small-ka", "--boot", "100", "--fp-reps", "20"]
        self.assertEqual(j.main(args), 4)
        self.assertEqual(j.main(args + ["--allow-unverified-vm"]), 2)  # 受理（4 ではない）
        self.assertIn("unverified", json.loads((self.d / "o.json").read_text())["environment"]["vm_identity"])

    def test_missing_fields_are_refused(self):
        for path in (("run", "commit_sha"), ("run", "dirty"), ("harness", "args", "server_cpus"), ("harness", "args", "duration_s"),
                     ("harness", "args", "warmup_s"), ("environment", "machine_types", "server"), ("environment", "machine_types", "client"),
                     ("harness", "args", "runs"), ("harness", "load_tool")):
            doc = sweep_doc()
            node = doc
            for k in path[:-1]:
                node = node[k]
            del node[path[-1]]
            self.assertEqual(self.rc(doc), 4, path)


class TRecorded(unittest.TestCase):
    def test_t_is_recorded_even_when_the_sweep_blocks_the_verdict(self):
        # 事前のスイープが未飽和・欠落でも、番兵と対象の A/A がそろえば T を JSON に残す（判定は BLOCKED / 対象外のまま）
        for sweep, code in ((sweep_doc(unsat={("fandhe", "small-ka")}), "unsaturated"), (sweep_doc(missing={("actix", "small-ka")}), "preflight_missing"),
                            (sweep_doc(unsat={("actix", "small-ka")}), "reference_unsaturated")):
            with tempfile.TemporaryDirectory() as t:
                d = Path(t)
                (d / "run").mkdir()
                write_slice(d / "run", specs_for("small-ka", wobble=0.1))
                (d / "sw.json").write_text(json.dumps(sweep))
                j.main(["judge", "--allow-unverified-vm", "--sweep", str(d / "sw.json"), "--run-dir", str(d / "run"), "--out", str(d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
                c = json.loads((d / "o.json").read_text())["cells"][0]
                self.assertEqual(c["reason_code"], code)
                self.assertEqual(c["t"]["rps"]["verdict"], "determined")
                self.assertIsNotNone(c["t_used"])
                self.assertIsNone(c["ratios"])

    def test_t_is_not_computed_when_aa_has_too_few_adopted_sessions(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t)
            (d / "run").mkdir()
            write_slice(d / "run", specs_for("small-ka", n=10, wobble=0.1))
            (d / "sw.json").write_text(json.dumps(sweep_doc()))
            j.main(["judge", "--allow-unverified-vm", "--sweep", str(d / "sw.json"), "--run-dir", str(d / "run"), "--out", str(d / "o.json"), "--cells", "small-ka", "--boot", "200", "--fp-reps", "30"])
            c = json.loads((d / "o.json").read_text())["cells"][0]
            self.assertEqual((c["t"], c["reason_code"]), ({}, "unsaturated"))


class TCap(unittest.TestCase):
    """判定に使う T（RPS・CPU/req の大きい方）が 5% を超えたセルは BLOCKED（t_too_wide）。ちょうど 5% は判定する（10 章、#1294）。"""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)
        orig = j.derive_t
        self.addCleanup(setattr, j, "derive_t", orig)
        self.t = {}

        def fake(a, b, seed, boot, fp_reps):  # T の値だけを差し替える（境界をデータの作り方に依存させない）
            metric = seed.rsplit(":", 1)[1]
            cell = seed.rsplit(":", 2)[1]
            t = self.t.get((cell, metric), self.t.get(metric))
            return {"verdict": "determined", "t": t, "t0": t, "n": 20, "m": 10, "ratio_a2_over_a": 1.0, "mde": t / 3, "ci95": [1.0, 1.0]}
        j.derive_t = fake

    def judge(self, specs, cells="small-ka"):
        run = self.d / "run"
        run.mkdir(exist_ok=True)
        write_slice(run, specs)
        (self.d / "sw.json").write_text(json.dumps(sweep_doc()))
        out = self.d / "o.json"
        rc = j.main(["judge", "--allow-unverified-vm", "--sweep", str(self.d / "sw.json"), "--run-dir", str(run), "--out", str(out), "--cells", cells, "--boot", "200", "--fp-reps", "30"])
        return rc, json.loads(out.read_text())

    def test_cap_boundary(self):
        self.assertEqual(j.T_CAP, 0.05)
        for t, ok in ((0.045, True), (0.05, True), (0.05 + 1e-12, True), (0.0505, False), (0.055, False), (0.09, False)):
            self.assertEqual(j.t_within_cap(t), ok, t)

    def test_exceeds_flag_and_verdict_agree_at_the_boundary(self):
        # 0.5% 刻みを足し上げた 5%（0.05 より僅かに大きい浮動小数点値）でも、t_exceeds_5pct と判定が食い違わない
        acc = 0.0
        for _ in range(10):
            acc += 0.005
        self.assertNotEqual(acc, 0.05)
        for t, blocked in ((acc, False), (0.05, False), (0.05 - 1e-12, False), (0.0505, True), (0.055, True)):
            self.t = {"rps": t, "cpu_us": 0.02}
            rc, doc = self.judge(specs_for("small-ka", wobble=0.1))
            c = doc["cells"][0]
            self.assertEqual(c["t_exceeds_5pct"], blocked, t)
            self.assertEqual(c["reason_code"] == "t_too_wide", blocked, t)
            self.assertEqual(c["t_exceeds_5pct"], not j.t_within_cap(c["t_used"]), t)
            self.assertEqual("T が 5% を超えた" in j.render(doc), blocked, t)

    def test_exactly_5pct_is_judged(self):
        self.t = {"rps": 0.05, "cpu_us": 0.02}
        rc, doc = self.judge(specs_for("small-ka", wobble=0.1))
        c = doc["cells"][0]
        self.assertEqual((c["verdict"], c["reason_code"], c["t_used"]), ("PASS", None, 0.05))
        self.assertAlmostEqual(c["ratios"]["rps_threshold_min"], 0.95)

    def test_below_5pct_is_judged(self):
        self.t = {"rps": 0.045, "cpu_us": 0.045}
        rc, doc = self.judge(specs_for("small-ka", wobble=0.1))
        self.assertEqual(doc["cells"][0]["verdict"], "PASS")

    def test_over_5pct_on_either_metric_is_blocked_t_too_wide(self):
        for t in ({"rps": 0.055, "cpu_us": 0.02}, {"rps": 0.02, "cpu_us": 0.055}, {"rps": 0.09, "cpu_us": 0.065}):
            self.t = t
            rc, doc = self.judge(specs_for("small-ka", wobble=0.1))
            c = doc["cells"][0]
            self.assertEqual((c["verdict"], c["reason_code"], c["t_exceeds_5pct"]), ("BLOCKED", "t_too_wide", True), t)
            # 比は参考として残す（判定には使わない）
            self.assertIn("判定に使わない", c["ratios"]["note"])
            self.assertAlmostEqual(c["ratios"]["rps_fandhe_over_actix"], 1.0, places=2)
            self.assertIn("参考 ", j.render(doc))

    def test_over_5pct_is_blocked_not_fail_even_when_slower(self):
        # T が広すぎるセルは目標と比べない。FAIL にも PASS にもしない
        self.t = {"rps": 0.06, "cpu_us": 0.02}
        rc, doc = self.judge(specs_for("small-ka", f=90.0, a=100.0, wobble=0.1))
        self.assertEqual((rc, doc["cells"][0]["reason_code"]), (2, "t_too_wide"))

    def test_four_cells_with_one_wide_t_is_overall_blocked(self):
        cells = ("small-ka", "large-ka", "small-rc", "large-rc")
        self.t = {"rps": 0.02, "cpu_us": 0.02, ("large-rc", "rps"): 0.09}
        rc, doc = self.judge([r for c in cells for r in specs_for(c, wobble=0.1)], cells=" ".join(cells))
        v = {c["cell"]: c["verdict"] for c in doc["cells"]}
        self.assertEqual(v, {"small-ka": "PASS", "large-ka": "PASS", "small-rc": "PASS", "large-rc": "BLOCKED"})
        self.assertEqual((rc, doc["overall"]["verdict"], doc["overall"]["reason_codes"]), (2, "BLOCKED", ["t_too_wide"]))

    def test_fail_elsewhere_still_wins_over_wide_t(self):
        self.t = {"rps": 0.02, "cpu_us": 0.02, ("large-rc", "rps"): 0.09}
        sp = specs_for("small-ka", f=90.0, wobble=0.1) + specs_for("large-rc", wobble=0.1)
        rc, doc = self.judge(sp, cells="small-ka large-rc")
        self.assertEqual((rc, doc["overall"]["verdict"]), (1, "FAIL"))


class VerifyBuild(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)
        for n, body in (("fandhe", b"bin-F"), ("fandhe-aa", b"bin-F"), ("actix", b"bin-A"), ("profile.json", b"{}")):
            (self.d / n).write_bytes(body)
        self.bins = "fandhe=%s,fandhe-aa=%s,actix=%s" % tuple(self.d / n for n in ("fandhe", "fandhe-aa", "actix"))
        self.ref = self.d / "ref.json"
        self.write_ref()

    def write_ref(self, **over):
        doc = {"commit": "a" * 40, "build_profile_sha256": j.sha256_of(self.d / "profile.json"),
               "sha256": {n: j.sha256_of(self.d / n) for n in ("fandhe", "fandhe-aa", "actix")}}
        doc.update(over)
        self.ref.write_text(json.dumps(doc))

    def verify(self):
        return j.verify_build(self.ref, self.bins, self.d / "profile.json")

    def test_intact_build_is_reusable(self):
        self.assertEqual(self.verify(), "a" * 40)

    def test_overwritten_binary_is_refused(self):
        # 同じ commit の別構成で fandhe だけ上書きされた: 保存済みのハッシュと食い違い、番兵とも byte 同一でなくなる
        (self.d / "fandhe").write_bytes(b"bin-F-other-config")
        with self.assertRaises(j.InputFail):
            self.verify()
        # 番兵まで同じ内容で上書きされても、保存済みのハッシュと食い違う
        (self.d / "fandhe-aa").write_bytes(b"bin-F-other-config")
        with self.assertRaises(j.InputFail):
            self.verify()
        (self.d / "actix").write_bytes(b"other")
        (self.d / "fandhe").write_bytes(b"bin-F")
        (self.d / "fandhe-aa").write_bytes(b"bin-F")
        with self.assertRaises(j.InputFail):
            self.verify()

    def test_changed_profile_missing_file_or_bad_ref_are_refused(self):
        (self.d / "profile.json").write_bytes(b'{"x": 1}')
        with self.assertRaises(j.InputFail):
            self.verify()
        self.write_ref()
        (self.d / "actix").unlink()
        with self.assertRaises(j.InputFail):
            self.verify()
        (self.d / "actix").write_bytes(b"bin-A")
        self.write_ref(commit="short")
        with self.assertRaises(j.InputFail):
            self.verify()
        self.write_ref(build_profile_sha256="")
        with self.assertRaises(j.InputFail):
            self.verify()

    def test_sentinel_hash_differing_from_target_is_refused(self):
        (self.d / "fandhe-aa").write_bytes(b"different")
        self.write_ref()
        with self.assertRaises(j.InputFail):
            self.verify()

    def test_cli_prints_commit_or_fails(self):
        self.assertEqual(j.main(["verify-build", "--ref", str(self.ref), "--bins", self.bins, "--profile", str(self.d / "profile.json")]), 0)
        (self.d / "actix").write_bytes(b"other")
        self.assertEqual(j.main(["verify-build", "--ref", str(self.ref), "--bins", self.bins, "--profile", str(self.d / "profile.json")]), 4)


if __name__ == "__main__":
    unittest.main()

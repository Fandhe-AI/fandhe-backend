"""adr1-judge.sh run の採取ありの回（--profile・--sweep-profile）が、計測の前に perf-setup（準備と試し採り）を行うことの検査（イシュー #1334）。
- 偽の run.sh で run を回し、perf-setup は偽の perf・sudo・uname を置いた閉じた PATH で実際に実行する（gcloud・oha・VM は使わない）
- 終了コード 2 は判定の BLOCKED とも共通なので、標準エラーの「エラー:」と判定の成果物の有無で見分けられることを確かめる
標準ライブラリだけで動く。"""
import os
import shlex
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
sys.path.insert(0, str(ROOT / "scripts" / "tests"))
import session_profile as sp  # noqa: E402
import test_bench_adr1_resume as resume  # noqa: E402
from test_bench_commit_compare_perf import BAD_PERF, BASH, PERF, fake, make_vm_bin, plan_lines  # noqa: E402

PROFILE = ("--cells", "large-rc", "--profile", "on")
SWEEP = ("--sweep-only", "--sweep-profile", "on")
PERF_SETUP = "-- bash benches/adr1-judge.sh perf-setup"


class Adr1Perf(resume.RunCase):
    def setUp(self):
        super().setUp()
        self.bin, self.log, self.tmp = (self.t / x for x in ("bin", "log", "tmp"))
        for d in (self.bin, self.log, self.tmp):
            d.mkdir()
        make_vm_bin(self.bin)

    def set_perf(self, perf):
        (self.bin / "perf").unlink(missing_ok=True)
        (self.log / "perf").unlink(missing_ok=True)
        if perf:
            fake(self.bin, "perf", PERF[perf])

    def logged(self, name):
        p = self.log / name
        return p.read_text().splitlines() if p.exists() else []

    def go(self, out, perf, *extra, args=PROFILE):
        self.set_perf(perf)
        return self.run_adr1(self.t / out, *extra, args=args, env_extra={"FAKE_VM_PATH": str(self.bin), "FAKE_LOG": str(self.log), "TMPDIR": str(self.tmp)})

    def vm(self, *argv, **kw):
        env = {k: v for k, v in os.environ.items() if k != "BASELINE_SERVER_CPUS"}
        env.update(PATH=str(self.bin), HOME=str(self.home), TMPDIR=str(self.tmp), FAKE_LOG=str(self.log), **kw)
        return subprocess.run([BASH, str(self.script), *argv], env=env, capture_output=True, text=True, timeout=60)

    def assert_probed_once_first(self, calls):
        kinds = [c[0] if c[0] == "measure" else c[2] for c in calls if c[0] == "measure" or "perf-setup" in c[2]]
        self.assertEqual(kinds.count(PERF_SETUP), 1)
        self.assertEqual(kinds[0], PERF_SETUP)
        self.assertGreater(len(kinds), 1)

    def test_perf_setup_result(self):
        for perf, ok in [("ok", True)] + [(x, False) for x in BAD_PERF]:
            with self.subTest(perf=perf):
                self.set_perf(perf)
                p = self.vm("perf-setup")
                self.assertEqual(p.returncode, 0 if ok else 2, p.stderr)
                self.assertEqual("エラー: perf で採取できない" in p.stderr, not ok)
                self.assertEqual(list(self.tmp.iterdir()), [])

    def test_probe_matches_serve_perf_conditions(self):
        """試し採りの引数が、serve に渡る CPU と既定の SessionProfiler が作る perf の引数に一致する。"""
        b = self.home / "baseline-build"
        b.mkdir()
        (b / "bins-judge").write_text("fandhe=/x\n")
        fake(self.bin, "hostname", "echo server-addr\n")
        fake(self.bin, "lscpu", "echo 0,0,0\n")
        fake(self.bin, "python3", 'printf "%s\\n" "$@" >"${FAKE_LOG}/serve"\n')
        for cpus in (None, "3,4"):
            with self.subTest(cpus=cpus):
                kw = {"BASELINE_SERVER_CPUS": cpus} if cpus else {}
                p = self.vm("serve", "--max-seconds", "60", "--profile", **kw)
                self.assertEqual(p.returncode, 0, p.stderr)
                serve = self.logged("serve")
                got = serve[serve.index("--cpus") + 1]
                self.assertEqual(got, cpus or "1,2")
                self.set_perf("ok")
                self.assertEqual(self.vm("perf-setup", **kw).returncode, 0)
                probe = shlex.split(self.logged("perf")[0])
                want = sp.SessionProfiler(str(self.t / "p"), "r", got).argv(probe[probe.index("-o") + 1])
                self.assertEqual(["perf"] + probe, want + ["--", "sleep", "1"])

    def test_run_probes_once_before_the_first_measure(self):
        for name, args, n in (("on", ("--cells", "large-rc small-rc", "--profile", "on"), 3), ("ab", ("--cells", "large-rc", "--profile", "ab"), 2), ("sweep", SWEEP, 1)):
            with self.subTest(args=args):
                p, calls = self.go(name, "ok", args=args)
                self.assertEqual(p.returncode, 0 if name == "sweep" else 2, p.stderr)
                self.assertNotIn("エラー:", p.stderr)  # 終了コード 2 は判定の BLOCKED
                self.assertTrue((self.t / name / ("sweep-preflight.json" if name == "sweep" else "adr1-judge.json")).is_file())
                self.assert_probed_once_first(calls)
                serves = [c[1] for c in calls if c[0] == "measure"]
                self.assertEqual(len(serves), n)
                self.assertTrue(any(s.endswith(" --profile") for s in serves))
                self.assertFalse([s for s in serves if "--profile-" in s])  # 周波数・スタックの採り方は試し採りと同じ既定のまま

    def test_run_stops_before_measure_when_perf_is_unusable(self):
        for i, perf in enumerate(BAD_PERF):
            for kind, args in (("prof", PROFILE), ("sweep", SWEEP)):
                with self.subTest(perf=perf, kind=kind):
                    name = "ng-%s-%d" % (kind, i)
                    p, calls = self.go(name, perf, args=args)
                    self.assertEqual(p.returncode, 2, p.stderr)
                    self.assertRegex(p.stderr, r"(?m)^エラー: run: サーバ VM で perf .*計測を始めない")
                    self.assertEqual(calls[-1][2], PERF_SETUP)
                    self.assertEqual(self.measures(calls, ""), [])
                    files = [str(x.relative_to(self.t / name)) for x in (self.t / name).rglob("*") if x.is_file()]
                    self.assertEqual(files, ["build-ref.json"])  # 判定・preflight・プロファイルの成果物を残さない

    def test_resume_after_probe_failure(self):
        self.assertEqual(self.go("again", "nosample")[0].returncode, 2)
        p, calls = self.go("again", "ok", "--resume")
        self.assertNotIn("エラー:", p.stderr)
        self.assert_probed_once_first(calls)
        self.assertTrue((self.t / "again" / "adr1-judge.json").is_file())

    def test_resume_probes_only_when_a_measurement_remains(self):
        self.go("r", "ok")
        # すべて済み: perf が使えなくても試し採りせず、判定まで進む
        p, calls = self.go("r", "fail", "--resume")
        self.assertEqual(p.returncode, 2, p.stderr)
        self.assertNotIn("エラー:", p.stderr)
        self.assertEqual((self.perf_setups(calls), self.measures(calls, "")), ([], []))
        # 残りのセルあり: スイープは測り直さず、セッションの前に 1 回だけ
        two = ("--cells", "large-rc small-rc", "--profile", "on")
        p, calls = self.go("r", "ok", "--resume", args=two)
        self.assertNotIn("エラー:", p.stderr)
        self.assert_probed_once_first(calls)
        self.assertEqual([c[2].split("--cells ")[1].split()[0] for c in self.measures(calls, "")], ["small-rc"])
        (self.t / "r" / "profile" / "small-rc.tar.gz").unlink()  # プロファイルが未回収のセルは測り直すので、失敗すれば止まる
        p, calls = self.go("r", "fail", "--resume", args=two)
        self.assertIn("計測を始めない", p.stderr)
        self.assertEqual(self.measures(calls, ""), [])

    def test_sweep_only_resume_without_measurement_does_not_probe(self):
        self.go("s", "ok", args=SWEEP)
        (self.t / "s" / "profile" / "sweep.tar.gz").unlink()  # 回収だけが残っている
        p, calls = self.go("s", "fail", "--resume", args=SWEEP)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual((self.perf_setups(calls), self.measures(calls, "")), ([], []))
        self.assertTrue((self.t / "s" / "profile" / "sweep.tar.gz").is_file())

    def test_run_without_profile_does_not_touch_perf(self):
        for name, args in (("plain", ("--cells", "large-rc")), ("sweep", ("--sweep-only",))):
            with self.subTest(args=args):
                p, calls = self.go("np-" + name, None, args=args)
                self.assertNotIn("エラー:", p.stderr)
                self.assertTrue(self.measures(calls, ""))
                self.assertEqual(self.perf_setups(calls), [])
                self.assertEqual(self.logged("sudo"), [])
                self.assertFalse((self.t / ("np-" + name) / "profile").exists())

    def test_dry_run_plan(self):
        def plan(*args):
            p, calls = self.go("dry", None, "--dry-run", args=args)
            self.assertEqual((p.returncode, calls), (0, []), p.stderr)
            return plan_lines(p.stdout, self.t)
        for plain, prof in (((), ("--profile", "on")), ((), ("--profile", "ab")), (("--sweep-only",), SWEEP)):
            base, got = plan(*plain), plan(*prof)
            self.assertFalse([x for x in base if "perf" in x])
            at = [k for k, x in enumerate(got) if "perf-setup" in x]
            self.assertEqual(at, [3])  # ビルドの 3 行の直後 = 最初の計測の直前
            self.assertIn("measure(sweep", got[4])
            rest = [x.replace("profile=on", "profile=off") for x in got if "perf-setup" not in x and "計画: profile(" not in x]
            self.assertEqual(rest, base)


if __name__ == "__main__":
    unittest.main()

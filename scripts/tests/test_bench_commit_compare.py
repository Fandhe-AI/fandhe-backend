"""benches/lib/commit_compare.py のオフライン検査（合成ログ・一時 git リポジトリのみ。標準ライブラリだけで動き、計測・gcloud・oha は使わない。イシュー #1263）。"""
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
sys.path.insert(0, str(ROOT / "scripts" / "tests"))
import adr1_judge as j  # noqa: E402
import commit_compare as cc  # noqa: E402
from test_bench_adr1_judge import write_slice  # noqa: E402

CELL = "large-ka"


def sess_specs(n=24, a=95.0, b=100.0, bb=100.0, x=100.0, wobble=0.5, busy=99, bad=()):
    """各腕の RPS（千）を中心に決定的な小さなばらつきを付けたセッション列。bad: (arm, session) の busy を 80 にする。"""
    out = []
    for i in range(n):
        w = ((i * 7) % 5 - 2) * wobble
        for arm, v in (("fandhe-a", a), ("fandhe-b", b), ("fandhe-bb", bb), ("actix", x)):
            out.append((arm, CELL, i, (v + w) * 1000, 80 if (arm, i) in bad else busy, 0, 20.0))
    return out


def pair_dir(root, name, specs, **kw):
    d = Path(root) / name
    d.mkdir()
    write_slice(d, specs, **kw)
    return str(d)


class SessionTests(unittest.TestCase):
    def test_ratios_and_aa(self):
        with tempfile.TemporaryDirectory() as t:
            d = pair_dir(t, "s", sess_specs())
            r = cc.analyze_sessions(j.load_sessions(d)[0], CELL, "seed")
        self.assertEqual((r["n_total"], r["n_valid"], r["low_n"]), (24, 24, False))
        rps = {k: v["rps"]["median"] for k, v in r["ratios"].items()}
        self.assertAlmostEqual(rps["fandhe-a/fandhe-b"], 0.95, delta=0.01)
        self.assertAlmostEqual(rps["fandhe-bb/fandhe-b"], 1.0, delta=0.01)
        self.assertAlmostEqual(rps["fandhe-b/actix"], 1.0, delta=0.01)
        self.assertAlmostEqual(rps["fandhe-a/actix"], 0.95, delta=0.01)
        self.assertEqual(r["ratios"]["fandhe-a/fandhe-b"]["rps"]["frac_above_1"], 0.0)
        self.assertEqual(len(r["ratios"]["fandhe-a/actix"]["rps"]["ci95"]), 2)

    def test_session_with_any_excluded_arm_is_dropped(self):
        with tempfile.TemporaryDirectory() as t:
            d = pair_dir(t, "s", sess_specs(bad={("actix", 3)}))
            r = cc.analyze_sessions(j.load_sessions(d)[0], CELL, "seed")
        self.assertEqual((r["n_total"], r["n_valid"]), (24, 23))
        self.assertEqual(r["excluded"][0]["session"], 3)
        self.assertIn("actix", r["excluded"][0]["reasons"])
        self.assertEqual(r["ratios"]["fandhe-a/actix"]["rps"]["n"], 23)

    def test_low_n_is_flagged(self):
        with tempfile.TemporaryDirectory() as t:
            d = pair_dir(t, "s", sess_specs(n=10))
            r = cc.analyze_sessions(j.load_sessions(d)[0], CELL, "seed")
        self.assertTrue(r["low_n"])

    def test_missing_required_arm_is_rejected(self):
        with tempfile.TemporaryDirectory() as t:
            d = pair_dir(t, "s", [s for s in sess_specs() if s[0] != "actix"])
            with self.assertRaises(j.InputFail):
                cc.analyze_sessions(j.load_sessions(d)[0], CELL, "seed")

    def test_extra_arm_gets_ratios_against_actix_and_b(self):
        specs = sess_specs() + [("fandhe-c", CELL, i, 98000.0, 99, 0, 20.0) for i in range(24)]
        with tempfile.TemporaryDirectory() as t:
            r = cc.analyze_sessions(j.load_sessions(pair_dir(t, "s", specs))[0], CELL, "seed")
        self.assertIn("fandhe-c/actix", r["ratios"])
        self.assertIn("fandhe-c/fandhe-b", r["ratios"])

    def test_deterministic(self):
        with tempfile.TemporaryDirectory() as t:
            recs = j.load_sessions(pair_dir(t, "s", sess_specs()))[0]
        self.assertEqual(cc.analyze_sessions(recs, CELL, "s"), cc.analyze_sessions(recs, CELL, "s"))


class AcrossPairsTests(unittest.TestCase):
    def build(self, t, a_vals, bb=100.0, slices=False):
        specs = []
        for i, a in enumerate(a_vals):
            specs.append(pair_dir(t, "p%d" % i, sess_specs(a=a, bb=bb)))
        ns = type("N", (), {"pair": specs, "cell": CELL, "seed": "x"})
        return cc.build_result(ns)

    def test_ab_separable_when_beyond_aa_and_same_side(self):
        with tempfile.TemporaryDirectory() as t:
            doc = self.build(t, [95.0, 95.5, 94.5])
        self.assertTrue(doc["ab"]["same_side_all_pairs"])
        self.assertTrue(doc["ab"]["exceeds_aa_band"])
        self.assertLess(doc["aa"]["max_abs_dev"], 0.01)
        spread = doc["across_pairs"]["fandhe-a/fandhe-b"]["rps"]["spread"]
        self.assertGreater(spread, 0)
        self.assertEqual(doc["across_pairs"]["fandhe-a/fandhe-b"]["rps"]["n_pairs"], 3)

    def test_ab_not_separable_when_inside_aa(self):
        with tempfile.TemporaryDirectory() as t:
            doc = self.build(t, [100.0, 100.0], bb=96.0)  # 番兵が B から 4% ずれる = A/A 幅が大きい
        self.assertFalse(doc["ab"]["exceeds_aa_band"])

    def test_ab_mixed_sides_not_separable(self):
        with tempfile.TemporaryDirectory() as t:
            doc = self.build(t, [95.0, 105.0])
        self.assertFalse(doc["ab"]["same_side_all_pairs"])
        self.assertFalse(doc["ab"]["exceeds_aa_band"])


class WindowTests(unittest.TestCase):
    def test_slice_windows_median_and_ratio(self):
        specs = [(arm, CELL, 0, v * 1000, 99, 0, 20.0) for arm, vals in
                 (("fandhe-a", (96, 97, 98)), ("fandhe-b", (100, 101, 99)), ("actix", (100, 100, 100))) for v in vals]
        with tempfile.TemporaryDirectory() as t:
            d = Path(t) / "sl"
            d.mkdir()
            write_slice(d, specs)
            with self.assertRaises(j.InputFail):  # --sessions なしの出力は windows=False では拒否されない（META の sessions は 24）ため同一 round の重複で落ちる
                j.load_sessions(str(d))
            recs = j.load_sessions(str(d), windows=True)[0]
        r = cc.analyze_windows(recs, CELL)
        self.assertEqual(r["windows"]["fandhe-a"], 3)
        self.assertAlmostEqual(r["ratios"]["fandhe-a/actix"]["rps"], 0.97)
        self.assertAlmostEqual(r["ratios"]["fandhe-b/actix"]["rps"], 1.0)
        self.assertAlmostEqual(r["ratios"]["fandhe-a/fandhe-b"]["rps"], 0.97, places=2)

    def test_invalid_window_is_dropped(self):
        specs = [("fandhe-a", CELL, 0, 100000.0, 99, 0, 20.0), ("fandhe-a", CELL, 0, 50000.0, 70, 0, 20.0), ("actix", CELL, 0, 100000.0, 99, 0, 20.0)]
        with tempfile.TemporaryDirectory() as t:
            d = Path(t) / "sl"
            d.mkdir()
            write_slice(d, specs)
            recs = j.load_sessions(str(d), windows=True)[0]
        r = cc.analyze_windows(recs, CELL)
        self.assertEqual((r["windows"]["fandhe-a"], r["windows_dropped"]["fandhe-a"]), (1, 1))


class RefTests(unittest.TestCase):
    def make(self, t, same_bb=True):
        paths = {}
        for n, c in (("fandhe-a", b"aaa"), ("fandhe-b", b"bbb"), ("fandhe-bb", b"bbb" if same_bb else b"bbx"), ("actix", b"xxx")):
            p = Path(t) / n
            p.write_bytes(c)
            paths[n] = str(p)
        return paths

    def test_write_and_verify_roundtrip_and_tamper(self):
        with tempfile.TemporaryDirectory() as t:
            paths = self.make(t)
            ref = str(Path(t) / "ref.json")
            cc.write_ref(["%s=%s=%s" % (n, "c" * 40, p) for n, p in paths.items()], ["k=v"], ref)
            bins = ",".join("%s=%s" % kv for kv in paths.items())
            self.assertEqual(len(cc.verify_ref(ref, bins)["arms"]), 4)
            Path(paths["actix"]).write_bytes(b"tampered")
            with self.assertRaises(j.InputFail):
                cc.verify_ref(ref, bins)
            with self.assertRaises(j.InputFail):
                cc.verify_ref(ref, bins.replace("actix=", "other=", 1))

    def test_sentinel_must_be_identical_to_b(self):
        with tempfile.TemporaryDirectory() as t:
            paths = self.make(t, same_bb=False)
            with self.assertRaises(j.InputFail):
                cc.write_ref(["%s=%s=%s" % (n, "c" * 40, p) for n, p in paths.items()], [], str(Path(t) / "r.json"))


class RefsCheckTests(unittest.TestCase):
    def git(self, repo, *a):
        subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", *a], check=True, capture_output=True)

    def commit(self, repo, files, msg):
        for f, c in files.items():
            p = Path(repo) / f
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(c)
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-q", "-m", msg)
        return subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()

    BASE = {"benches/refs/actix-ref/src/main.rs": "fn main() {}\n#[cfg(test)]\nmod tests { fn a() {} }\n",
            "benches/refs/actix-ref/Cargo.toml": "[package]\n",
            "benches/refs/Cargo.toml": "[workspace]\nmembers = [\"actix-ref\"]\n[profile.bench-compare]\nlto = true\n",
            "Cargo.toml": "[workspace]\n[profile.bench-compare]\nlto = true\n", "rust-toolchain.toml": "stable\n",
            "benches/refs/Cargo.lock": "[[package]]\nname = \"actix-web\"\nversion = \"4.0.0\"\n"}

    def test_test_only_and_member_changes_are_not_binary_affecting(self):
        with tempfile.TemporaryDirectory() as t:
            self.git(t, "init", "-q")
            a = self.commit(t, self.BASE, "a")
            b = self.commit(t, {"benches/refs/actix-ref/src/main.rs": "fn main() {}\n#[cfg(test)]\nmod tests { fn b() {} }\n",
                                "benches/refs/Cargo.toml": self.BASE["benches/refs/Cargo.toml"].replace('["actix-ref"]', '["actix-ref", "alloc-ref"]'),
                                "benches/refs/Cargo.lock": self.BASE["benches/refs/Cargo.lock"] + "[[package]]\nname = \"alloc-ref\"\nversion = \"0.0.0\"\n"}, "b")
            r = cc.refs_check(t, a, b)
        self.assertEqual(r["binary_affecting_diff"], [])
        self.assertEqual(r["files"]["benches/refs/actix-ref/src/main.rs"], "differs_in_tests_only")
        self.assertEqual(r["lock_added"], ["alloc-ref"])

    def test_source_profile_and_lock_changes_are_flagged(self):
        with tempfile.TemporaryDirectory() as t:
            self.git(t, "init", "-q")
            a = self.commit(t, self.BASE, "a")
            b = self.commit(t, {"benches/refs/actix-ref/src/main.rs": "fn main() { println!(); }\n#[cfg(test)]\nmod tests {}\n",
                                "Cargo.toml": "[workspace]\n[profile.bench-compare]\nlto = false\n",
                                "benches/refs/Cargo.lock": self.BASE["benches/refs/Cargo.lock"].replace("4.0.0", "4.0.1")}, "b")
            r = cc.refs_check(t, a, b)
        for f in ("benches/refs/actix-ref/src/main.rs", "Cargo.toml", "benches/refs/Cargo.lock"):
            self.assertIn(f, r["binary_affecting_diff"])
        self.assertEqual(r["lock_changed_or_removed"], ["actix-web"])

    def test_cli_exit_code(self):
        with tempfile.TemporaryDirectory() as t:
            self.git(t, "init", "-q")
            a = self.commit(t, self.BASE, "a")
            b = self.commit(t, {"rust-toolchain.toml": "nightly\n"}, "b")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(cc.main(["refs-check", "--repo", t, "--a", a, "--b", a]), 0)
                self.assertEqual(cc.main(["refs-check", "--repo", t, "--a", a, "--b", b]), 1)


class CliTests(unittest.TestCase):
    def test_analyze_renders_and_writes_json(self):
        with tempfile.TemporaryDirectory() as t:
            d1, d2 = pair_dir(t, "p1", sess_specs()), pair_dir(t, "p2", sess_specs(a=96.0))
            out = Path(t) / "o.json"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = cc.main(["analyze", "--pair", d1, "--pair", d2, "--out", str(out)])
            doc = json.loads(out.read_text())
        self.assertEqual(rc, 0)
        self.assertEqual(doc["schema"], cc.SCHEMA)
        self.assertIn("A / B", buf.getvalue())
        self.assertIn("A/A 番兵", buf.getvalue())

    def test_bad_input_exit_code(self):
        with tempfile.TemporaryDirectory() as t, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cc.main(["analyze", "--pair", t]), cc.EXIT_INPUT)


if __name__ == "__main__":
    unittest.main()

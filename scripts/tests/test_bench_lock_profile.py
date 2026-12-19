"""benches/lib/lock_profile.py のオフライン検査（合成のプロファイルだけ。標準ライブラリで動き、計測・gcloud は使わない。イシュー #1320〜#1322）。
#1313 の生の tar での再現は、環境変数 LOCK_PROFILE_1313_TAR に tar のパスを渡したときだけ確かめる（tar はリポジトリに入れない）。"""
import csv
import gzip
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import lock_profile as lp  # noqa: E402
import session_profile as sp  # noqa: E402

ARMS = ("glibc", "glibcaa", "mimalloc", "jemalloc")


def vm(window=10.0, vol=40000, nonvol=2500, task_ok=True):
    return {"window_s": window, "pinned_cores": 2, "ctxt_per_s": 9500.0,
            "cpu": {"all": {}, "pinned": {"user": 6.0, "nice": 0.0, "system": 8.0, "idle": 1.2, "iowait": 0.0, "irq": 0.0, "softirq": 5.4, "steal": 0.0}},
            "task_ctxt": {"voluntary": vol, "nonvoluntary": nonvol} if task_ok else {"unavailable": "task"}}


def folded(lock=0, futex=0, other=1000):
    """fold_lines の形式（クラス;comm;根…葉 回数）。ロック待ちは葉でなく途中の枠、futex は名前の前方一致だけを数える"""
    lines = {
        "server;tokio-rt-worker;start;handle;malloc": other,
        "idle;swapper;cpu_startup;do_idle": 100,
        # 包含で数える: 葉は futex 側でも、スタックの途中に __lll_lock_wait_private がある
        "server;tokio-rt-worker;start;realloc;__lll_lock_wait_private;entry_SYSCALL_64;__x64_sys_futex;do_futex;futex_wait": lock,
        # 名前に futex を含むが前方一致でない枠だけ（数えない）
        "server;tokio-rt-worker;start;<std::sys::sync::mutex::futex::Mutex>::lock_contended;__x64_sys_futex;do_futex_x": 7,
        # comm やクラスが futex で始まっても数えない（枠だけを見る）
        "other;futexd;main;poll": 3,
        "server;tokio-rt-worker;start;cfree;futex_wake": futex,
    }
    return "".join("%s %d\n" % kv for kv in sorted(lines.items()) if kv[1] > 0).encode()


def write_session(run, tag, impl, lock=0, futex=0, perf="recorded", fold="ok", gz=True, corrupt=False, other=1000, **vmkw):
    d = Path(run) / tag / impl
    d.mkdir(parents=True)
    (d / "meta.json").write_text("{}")  # pack は meta.json のある窓だけを拾う（tar には入らない）
    prof = {"schema": sp.SCHEMA, "impl": impl, "tag": tag, "perf": {"status": perf}, "window_s": vmkw.get("window", 10.0), "vm": vm(**vmkw),
            "fold": {"status": fold}}
    (d / "profile.json").write_text(json.dumps(prof))
    (d / "vm.json").write_text("{}")
    if gz:
        (d / "stacks.folded.gz").write_bytes(b"not gzip" if corrupt else gzip.compress(folded(lock, futex, other), mtime=0))


def client_out(path, rps_by):
    """alloc-compare / adr1-judge の drive-sessions と同じ形の BL-POINT（round = セッション番号、profile_tag なし）。"""
    lines = ['BL-META {"kind": "client", "args": {"sessions": 8}}']
    for (impl, sess), v in sorted(rps_by.items()):
        lines.append("BL-POINT " + json.dumps({"impl": impl, "size": "large", "life": "rc", "model": "closed", "conns": 256, "round": sess, "rps": v,
                                              "profiled": True}))
    Path(path).write_text("\n".join(lines) + '\nBL-META {"kind": "client_done"}\n')


def run_main(args):
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        rc = lp.main(args)
    return rc, out.getvalue(), err.getvalue()


def rows_of(text):
    return list(csv.DictReader(io.StringIO(text)))


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t, True)
        self.run_dir = self.t / "bench-profile" / "20260101T000000Z"
        self.run_dir.mkdir(parents=True)

    def pack(self):
        tar = self.t / "p.tar.gz"
        sp.pack(self.run_dir, str(tar))
        return tar


class Definitions(Base):
    def test_lock_futex_and_ctxt_follow_issue1313(self):
        write_session(self.run_dir, "s0000-large-rc", "fandhe", lock=20, futex=30, vol=42504, window=10.468)
        rc, out, err = run_main(["--input", str(self.pack())])
        self.assertEqual(rc, 0, err)
        (r,) = rows_of(out)
        total = 1000 + 100 + 20 + 7 + 3 + 30  # 全クラス（idle・other を含む）が分母
        self.assertEqual(int(r["samples"]), total)
        self.assertEqual(float(r["lll_lock_wait_pct"]), round(100.0 * 20 / total, 3))
        self.assertEqual(float(r["futex_pct"]), round(100.0 * (20 + 30) / total, 3))  # futex_wait と futex_wake の枠。lock_contended 等は数えない
        self.assertEqual(float(r["server_vol_ctxt_per_s"]), 4060.4)  # #1313 の CSV 1 行目と同じ値（42504 / 10.468）
        self.assertEqual((r["state"], r["session"], r["cell"], r["profile_tag"]), ("ok", "0", "large-rc", "s0000-large-rc"))
        self.assertEqual((r["rps"], r["slow"]), ("", ""))  # RPS を渡さなければ遅い回は出さない

    def test_thresholds_use_unrounded_values(self):
        # ロック待ち 10/1999 = 0.50025%（表示は 0.5）、自発的 ctxt/s 60000/9.99999 = 6000.006（表示は 6000.0）は閾値を超える
        write_session(self.run_dir, "s0000-large-rc", "fandhe", lock=10, other=1879, vol=60000, window=9.99999)
        # 9/1999 = 0.450% と、ちょうど 6000/s（60000/10）は超えない
        write_session(self.run_dir, "s0001-large-rc", "fandhe", lock=9, other=1880, vol=90000)
        write_session(self.run_dir, "s0002-large-rc", "fandhe", lock=30, other=1879, vol=60000, window=10.0)
        co = self.t / "c.out"
        client_out(co, {("fandhe", s): (50000.0 if s < 3 else 60000.0) for s in range(7)})
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(co)])
        self.assertEqual(rc, 0, err)
        rows = {int(r["session"]): r for r in rows_of(out)}
        self.assertEqual((rows[0]["samples"], rows[0]["lll_lock_wait_pct"], rows[0]["server_vol_ctxt_per_s"]), ("1999", "0.5", "6000.0"))
        self.assertEqual([rows[s]["signature"] for s in (0, 1, 2)], ["1", "0", "0"])
        rc, out, _ = run_main(["--input", str(self.pack()), "--client-out", str(co), "--format", "summary"])
        (s,) = rows_of(out)
        # slow_vol_ctxt は回 0（6000.006）と回 1（9000）。ちょうど 6000/s の回 2 は数えない
        self.assertEqual((s["signature"], s["slow_signature"], s["slow_vol_ctxt"]), ("1", "1", "2"))

    def test_tar_and_extracted_dir_give_the_same_rows(self):
        write_session(self.run_dir, "s0000-large-rc", "fandhe", lock=5)
        write_session(self.run_dir, "s0001-large-rc", "actix")
        tar = self.pack()
        ex = self.t / "ex"
        ex.mkdir()
        import tarfile
        with tarfile.open(tar) as tf:
            for m in tf.getmembers():
                p = ex / m.name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(tf.extractfile(m).read())
        a, b = run_main(["--input", str(tar)]), run_main(["--input", str(ex)])
        self.assertEqual((a[0], b[0]), (0, 0))
        self.assertEqual(a[1], b[1])
        self.assertEqual(len(rows_of(a[1])), 2)

    def test_unreadable_sessions_are_blank_not_zero(self):
        write_session(self.run_dir, "s0000-large-rc", "fandhe", lock=50, perf="unavailable")
        write_session(self.run_dir, "s0001-large-rc", "fandhe", fold="partial")
        write_session(self.run_dir, "s0002-large-rc", "fandhe", gz=False)
        write_session(self.run_dir, "s0003-large-rc", "fandhe", corrupt=True)
        write_session(self.run_dir, "s0004-large-rc", "fandhe", lock=50, task_ok=False)
        write_session(self.run_dir, "s0005-large-rc", "fandhe", lock=50, vol=90000)
        co = self.t / "c.out"
        client_out(co, {("fandhe", s): 60000.0 for s in range(5)} | {("fandhe", 5): 50000.0, ("fandhe", 6): 50000.0})
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(co)])
        self.assertEqual(rc, 0, err)
        rows = {int(r["session"]): r for r in rows_of(out)}
        want = {0: "perf_unavailable", 1: "fold_partial", 2: "fold_unavailable", 3: "fold_truncated", 4: "ok", 5: "ok", 6: "no_profile"}
        self.assertEqual({s: r["state"] for s, r in rows.items()}, want)
        for s in (0, 1, 2, 3, 6):
            self.assertEqual((rows[s]["samples"], rows[s]["lll_lock_wait_pct"], rows[s]["signature"]), ("", "", ""), s)
        self.assertEqual(rows[0]["server_vol_ctxt_per_s"], "4000.0")  # VM の指標は perf が無くても残る
        self.assertEqual((rows[4]["server_vol_ctxt_per_s"], rows[4]["signature"]), ("", ""))
        self.assertEqual((rows[5]["slow"], rows[5]["signature"], rows[6]["slow"]), ("1", "1", "1"))
        rc, out, _ = run_main(["--input", str(self.pack()), "--client-out", str(co), "--format", "summary", "--label", "b1"])
        (s,) = rows_of(out)
        # state=ok でも task_ctxt が読めない回（4）は measured に入れず unavailable・ctxt_unavailable に数える
        self.assertEqual({k: s[k] for k in ("source", "sessions", "measured", "unavailable", "slow", "slow_signature", "slow_unavailable", "ctxt_unavailable")},
                         {"source": "b1", "sessions": "7", "measured": "1", "unavailable": "6", "slow": "2", "slow_signature": "1", "slow_unavailable": "1",
                          "ctxt_unavailable": "2"})
        self.assertEqual(s["slow_undetermined"], "0")


class AllocCompareArms(Base):
    """alloc-compare.sh run --profile の成果物（4 腕・同じタグ形式・client-1.out の round）が同じように読める。"""

    def test_four_arms_with_own_medians(self):
        rps = {}
        for s in range(8):
            for i, arm in enumerate(ARMS):
                slow = arm in ("glibc", "glibcaa") and s == 3
                write_session(self.run_dir, "s%04d-large-rc" % s, arm, lock=40 if slow else 1, vol=80000 if slow else 30000)
                rps[(arm, s)] = (52000.0 if slow else 60000.0 + i * 100 + s)
        co = self.t / "client-1.out"
        client_out(co, rps)
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(co), "--format", "summary"])
        self.assertEqual(rc, 0, err)
        got = {r["impl"]: (r["sessions"], r["measured"], r["slow"], r["slow_signature"], r["slow_vol_ctxt"]) for r in rows_of(out)}
        self.assertEqual(got, {"glibc": ("8", "8", "1", "1", "1"), "glibcaa": ("8", "8", "1", "1", "1"),
                               "mimalloc": ("8", "8", "0", "0", "0"), "jemalloc": ("8", "8", "0", "0", "0")})
        # プロファイルは 8 回そろっても、RPS が欠けた回は遅速を決められない（「消えた」の 0/80 に紛れさせない）
        part = self.t / "client-part.out"
        client_out(part, {k: v for k, v in rps.items() if k != ("mimalloc", 5)})
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(part), "--format", "summary"])
        self.assertEqual(rc, 0, err)
        got = {r["impl"]: (r["measured"], r["slow"], r["slow_undetermined"]) for r in rows_of(out)}
        self.assertEqual((got["mimalloc"], got["jemalloc"]), (("8", "0", "1"), ("8", "0", "0")))
        rc, out, _ = run_main(["--input", str(self.pack()), "--client-out", str(co)])
        r = next(x for x in rows_of(out) if x["impl"] == "mimalloc" and x["session"] == "0")
        self.assertEqual((r["median_src"], r["rps"], r["cpu_us_per_req"]), ("own", "60200.0", ""))  # client.out だけなら CPU/req は空欄


class SweepWindows(Base):
    """#1322 のスイープの採取（タグはスイープ内の通し番号 + --sweep-tag-base、POINT に profile_tag）。窓ごとの接続数が列に出る。"""

    def test_sweep_tags_map_to_conns(self):
        lines = ['BL-META {"kind": "client", "args": {"sessions": 0, "profile": "on", "profile_tag_base": 1000}}']
        n = 1000
        for impl in ("fandhe", "actix"):
            for c in (64, 128, 256, 512):
                for _ in range(3):
                    tag = "s%04d-large-rc" % n
                    write_session(self.run_dir, tag, impl, lock=30 if (impl, c) == ("fandhe", 256) else 0)
                    lines.append("BL-POINT " + json.dumps({"impl": impl, "size": "large", "life": "rc", "model": "closed", "conns": c, "round": 0,
                                                          "rps": 60000.0, "profiled": True, "profile_tag": tag}))
                    n += 1
        co = self.t / "sweep-client-1.out"
        co.write_text("\n".join(lines) + '\nBL-META {"kind": "client_done"}\n')
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(co), "--label", "a1"])
        self.assertEqual(rc, 0, err)
        rows = rows_of(out)
        self.assertEqual(len(rows), 24)
        hot = [(r["impl"], r["conns"]) for r in rows if float(r["lll_lock_wait_pct"]) > 0.5]
        self.assertEqual(hot, [("fandhe", "256")] * 3)
        self.assertTrue(all(r["state"] == "ok" and r["source"] == "a1" for r in rows))


class ReferenceMedian(Base):
    def test_ref_median_replaces_own_and_missing_impl_is_blank(self):
        for s in range(4):
            write_session(self.run_dir, "s%04d-large-rc" % s, "fandhe")
            write_session(self.run_dir, "s%04d-large-rc" % s, "actix")
        co, ref = self.t / "c.out", self.t / "ref.json"
        client_out(co, {(i, s): 58000.0 for i in ("fandhe", "actix") for s in range(4)})
        ref.write_text(json.dumps({"schema": "adr1-judge/v1", "sessions": [
            {"impl": "fandhe", "cell": "large-rc", "session": s, "rps": 61000.0, "cpu_us": 35.5, "pinned_cpu_us": 32.2} for s in range(5)]}))
        rc, out, err = run_main(["--input", str(self.pack()), "--client-out", str(co), "--ref-judge-json", str(ref)])
        self.assertEqual(rc, 0, err)
        rows = rows_of(out)
        f = [r for r in rows if r["impl"] == "fandhe"]
        a = [r for r in rows if r["impl"] == "actix"]
        self.assertTrue(all((r["median_src"], r["median_rps"], r["slow"]) == ("ref", "61000.0", "1") for r in f))  # 58000 < 61000 x 0.975
        self.assertTrue(all((r["median_src"], r["median_rps"], r["slow"]) == ("ref", "", "") for r in a))  # 参照に無い系統は自分で補わない
        rc, out, _ = run_main(["--input", str(self.pack()), "--client-out", str(co), "--ref-judge-json", str(ref), "--format", "summary"])
        self.assertEqual({r["impl"]: r["slow_undetermined"] for r in rows_of(out)}, {"actix": "4", "fandhe": "0"})


class Formats(Base):
    def test_issue1313_format_matches_the_committed_header_and_order(self):
        for s in (1, 0):
            for impl in ("fandhe-aa", "actix", "fandhe"):
                write_session(self.run_dir, "s%04d-large-rc" % s, impl, lock=2)
        judge = self.t / "j.json"
        judge.write_text(json.dumps({"schema": "adr1-judge/v1", "sessions": [
            {"impl": i, "cell": "large-rc", "session": s, "rps": 60000.0 + s, "cpu_us": 35.94214, "pinned_cpu_us": 32.15} for i in ("fandhe", "fandhe-aa", "actix")
            for s in (0, 1)]}))
        rc, out, err = run_main(["--input", str(self.pack()), "--judge-json", str(judge), "--format", "issue1313"])
        self.assertEqual(rc, 0, err)
        header = (ROOT / "benches/reports/data/issue1313/sessions-lock.csv").read_text().splitlines()[0]
        lines = out.splitlines()
        self.assertEqual(lines[0], header)
        self.assertEqual([ln.split(",")[:2] for ln in lines[1:]], [["actix", "0"], ["fandhe", "0"], ["fandhe-aa", "0"], ["actix", "1"], ["fandhe", "1"], ["fandhe-aa", "1"]])
        self.assertEqual(lines[1].split(",")[3], "35.942")
        self.assertEqual(run_main(["--input", str(self.pack()), "--format", "issue1313"])[0], 1)  # RPS なしは拒否

    def test_bad_inputs_exit_1_or_2(self):
        write_session(self.run_dir, "s0000-large-rc", "fandhe")
        tar = self.pack()
        self.assertEqual(run_main(["--input", str(tar), "--label", "a/b"])[0], 1)
        self.assertEqual(run_main(["--input", str(self.t / "none.tar.gz")])[0], 1)
        empty = self.t / "empty"
        empty.mkdir()
        self.assertEqual(run_main(["--input", str(empty)])[0], 1)
        out = self.t / "o.csv"
        out.write_text("x")
        self.assertEqual(run_main(["--input", str(tar), "--out", str(out)])[0], 1)  # 既存の出力先は上書きしない
        with redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as cm:
                lp.main(["--input", str(tar), "--slow-factor", "1.5"])
        self.assertEqual(cm.exception.code, 2)


@unittest.skipUnless(os.environ.get("LOCK_PROFILE_1313_TAR"), "LOCK_PROFILE_1313_TAR が無い（#1313 の生の tar はリポジトリ外）")
class Reproduce1313(unittest.TestCase):
    def test_sessions_lock_csv_is_reproduced_byte_for_byte(self):
        data = ROOT / "benches/reports/data/issue1313"
        rc, out, err = run_main(["--input", os.environ["LOCK_PROFILE_1313_TAR"], "--judge-json", str(data / "adr1-judge.json"), "--format", "issue1313"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, (data / "sessions-lock.csv").read_text())


if __name__ == "__main__":
    unittest.main()

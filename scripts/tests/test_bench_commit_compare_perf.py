"""commit-compare.sh run --profile が、計測の前に perf-setup（準備と試し採り）を行うことの検査（イシュー #1330）。
- 偽の benches/infra/run.sh・perf・sudo・uname を置いた作業用の benches で、perf-setup と run を実際に回す（gcloud・oha・VM は使わない）
- PATH は必要なコマンドの symlink だけに閉じる（検査機に perf があっても本物を呼ばず、実際の sudo・apt も動かさない）
標準ライブラリだけで動く。"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
import session_profile as sp  # noqa: E402

A, B = "a" * 40, "b" * 40
BASH = shutil.which("bash")
PERF_SETUP = "-- bash benches/commit-compare.sh perf-setup"
# 偽の run.sh。呼び出しを記録し、perf-setup だけは渡されたコマンドを「VM」（閉じた PATH）で実際に実行する。
# measure は記録だけして失敗させる（確かめるのは計測に到達したかどうかと、その順序まで）
FAKE_RUNSH = r"""#!/usr/bin/env bash
set -euo pipefail
cmd="$1"; id="$2"; shift 2
printf '%s\t%s\t%s\n' "${cmd}" "${BENCH_SERVER_CMD:-}" "$*" >>"${FAKE_CALLS}"
case "${cmd}" in
    prepare | put) ;;
    exec)
        shift # --
        case "$*" in
            *perf-setup*) cd "${FAKE_TREE}"; PATH="${FAKE_VM_PATH}" exec "$@" ;;
            *unpack* | *verify-build*) ;;
            *build-ref.json*) cat "${FAKE_TREE}/vm-build-ref.json" ;;
            *) echo "偽の run.sh: 想定外の exec: $*" >&2; exit 1 ;;
        esac ;;
    measure) echo "偽の run.sh: 計測に到達" >&2; exit 7 ;;
    *) echo "偽の run.sh: 想定外のサブコマンド: ${cmd}" >&2; exit 1 ;;
esac
"""
# 偽の perf。record は引数を記録して $1 をデータへ書き、script は本物と同じく空・無いデータを拒み（255）、記録の中身に応じて $2 を出す。
# 版ごとの出力の桁揃え（5.15・6.1 は行末に空白、6.8・6.12 は桁幅 7）と、0 件のとき何も出さず 0 で終わることは、実物の perf で確かめた
_SCRIPT = """case "$1" in
script)
    echo "$*" >>"${FAKE_LOG}/perf-script"
    [ "$2" = -i ] && [ -s "$3" ] && [ "$4 $5" = "-F pid" ] || exit 255
    %s ;;
record)
    echo "$*" >>"${FAKE_LOG}/perf"
    printf '%%s\\n' "$@" >"${FAKE_LOG}/perf-argv"
    while [ $# -gt 0 ]; do [ "$1" = -o ] && %s; shift; done ;;
*) exit 129 ;;
esac
"""
PERF = {
    "ok": _SCRIPT % ("printf '      0 \\n   1234 \\n'", 'echo data >"$2"'),
    "ok-one": _SCRIPT % ("printf '    0 \\n'", 'echo data >"$2"'),
    "fail": 'echo "$*" >>"${FAKE_LOG}/perf"\necho "perf_event_paranoid" >&2\nexit 255\n',
    "nodata": _SCRIPT % ("echo 0", ":"),
    "empty": _SCRIPT % ("echo 0", ': >"$2"'),
    "nosample": _SCRIPT % (":", 'echo header >"$2"'),
    "unreadable": _SCRIPT % ("echo 0; exit 255", 'echo header >"$2"'),
    "garbage": _SCRIPT % ("echo 'cpu-clock 12 events'", 'echo header >"$2"'),
}
BAD_PERF = (None, "fail", "nodata", "empty", "nosample", "unreadable", "garbage")


def fake(bindir, name, body):
    p = bindir / name
    p.write_text("#!%s\n%s" % (BASH, body))
    p.chmod(0o755)


def plan_lines(stdout, tmp):
    """計画の行。一時ディレクトリの場所に perf・profile などの語があっても検査が左右されないよう、パスを伏せる。"""
    for d in (tmp.resolve(), tmp):
        stdout = stdout.replace(str(d), "<tmp>")
    return stdout.splitlines()


def make_vm_bin(bindir):
    """サーバ VM に見せる閉じた PATH（必要なコマンドの symlink と、偽の uname・sudo だけ）。test_bench_adr1_perf.py も使う。"""
    (bindir / "bash").symlink_to(BASH)
    for c in ("dirname", "mktemp", "rm", "rmdir", "sed", "awk", "cat", "grep", "tr"):
        (bindir / c).symlink_to(shutil.which(c))
    fake(bindir, "uname", 'case "$1" in -s) echo Linux ;; *) echo 0.0.0-test ;; esac\n')
    fake(bindir, "sudo", 'echo "$*" >>"${FAKE_LOG}/sudo"\n')


class PerfSetup(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t, True)
        b = self.t / "benches"
        (b / "infra").mkdir(parents=True)
        for f in ("commit-compare.sh", "baseline-2host.sh"):
            (b / f).symlink_to(ROOT / "benches" / f)
        (b / "lib").symlink_to(ROOT / "benches" / "lib")
        (b / "infra" / "run.sh").write_text(FAKE_RUNSH)
        self.bin, self.tmp, self.log, self.home = (self.t / x for x in ("bin", "tmp", "log", "home"))
        for d in (self.bin, self.tmp, self.log, self.home):
            d.mkdir()
        make_vm_bin(self.bin)
        arms = [("fandhe-a", A), ("fandhe-b", B), ("fandhe-bb", B), ("actix", B)]
        args = []
        for name, commit in arms:
            (self.t / name).write_text("fandhe-b" if name == "fandhe-bb" else name)
            args += ["--arm", "%s=%s=%s" % (name, commit, self.t / name)]
        subprocess.run([sys.executable, "-I", str(ROOT / "benches/lib/commit_compare.py"), "write-ref", *args, "--out", str(self.t / "vm-build-ref.json")],
                       check=True, capture_output=True, timeout=60)
        (self.t / "bins.tgz").write_text("x")

    def fake(self, name, body):
        fake(self.bin, name, body)

    def env(self, **kw):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("CC_", "BENCH_", "BASELINE_", "COMMIT_COMPARE_"))}
        e.update(HOME=str(self.home), TMPDIR=str(self.tmp), FAKE_LOG=str(self.log), FAKE_TREE=str(self.t), FAKE_VM_PATH=str(self.bin),
                 FAKE_CALLS=str(self.log / "calls"), **kw)
        return e

    def logged(self, name):
        p = self.log / name
        return p.read_text().splitlines() if p.exists() else []

    def perf_setup(self, perf, **kw):
        (self.log / "perf").unlink(missing_ok=True)
        (self.bin / "perf").unlink(missing_ok=True)
        if perf:
            self.fake("perf", PERF[perf])
        return subprocess.run([BASH, str(self.t / "benches/commit-compare.sh"), "perf-setup"], env=self.env(PATH=str(self.bin), **kw),
                              capture_output=True, text=True, timeout=60)

    def run_cc(self, name, perf, *extra):
        (self.log / "calls").unlink(missing_ok=True)
        (self.bin / "perf").unlink(missing_ok=True)
        if perf:
            self.fake("perf", PERF[perf])
        p = subprocess.run([BASH, str(self.t / "benches/commit-compare.sh"), "run", "rid-1", "--out-dir", str(self.t / name), "--a", A, "--b", B,
                            "--sessions", "8", "--bins-tar", str(self.t / "bins.tgz"), *extra], env=self.env(), capture_output=True, text=True, timeout=60)
        return p, [ln.split("\t") for ln in self.logged("calls")]

    def test_perf_setup_result(self):
        for perf, ok in [("ok", True), ("ok-one", True)] + [(x, False) for x in BAD_PERF]:
            with self.subTest(perf=perf):
                p = self.perf_setup(perf)
                self.assertEqual(p.returncode, 0 if ok else 2, p.stderr)
                self.assertEqual("perf で採取できない" in p.stderr, not ok)
                self.assertEqual("サンプルが 0 件" in p.stderr, perf == "nosample")
                self.assertEqual("サンプルを読み取れない" in p.stderr, perf == "garbage")
                self.assertEqual(len(self.logged("perf")), 1 if perf else 0)
                self.assertEqual(list(self.tmp.iterdir()), [])  # 一時ファイルを残さない
        self.assertIn("apt-get install -y -qq linux-tools-0.0.0-test linux-tools-common", self.logged("sudo"))
        self.assertIn("sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0", self.logged("sudo"))

    def test_unusable_tmpdir_fails(self):
        self.fake("perf", PERF["ok"])
        e = self.env(PATH=str(self.bin))
        e["TMPDIR"] = str(self.t / "missing")
        p = subprocess.run([BASH, str(self.t / "benches/commit-compare.sh"), "perf-setup"], env=e, capture_output=True, text=True, timeout=60)
        self.assertEqual(p.returncode, 2, p.stderr)
        self.assertEqual(self.logged("perf"), [])

    def test_probe_matches_serve_perf_conditions(self):
        """試し採りの引数が、serve に渡る CPU と既定の SessionProfiler が作る perf の引数に一致する（片方だけ変えると失敗する）。"""
        work = self.home / "commit-compare"
        work.mkdir()
        (work / "bins-compare").write_text("fandhe-b=/x,actix=/y\n")
        self.fake("hostname", "echo server-addr\n")
        self.fake("lscpu", "echo 0,0,0\n")
        for cpus in (None, "3,4"):
            with self.subTest(cpus=cpus):
                kw = {"BASELINE_SERVER_CPUS": cpus} if cpus else {}
                self.fake("python3", 'printf "%s\\n" "$@" >"${FAKE_LOG}/serve"\n')
                p = subprocess.run([BASH, str(self.t / "benches/commit-compare.sh"), "serve", "--max-seconds", "60", "--profile"],
                                   env=self.env(PATH=str(self.bin), **kw), capture_output=True, text=True, timeout=60)
                self.assertEqual(p.returncode, 0, p.stderr)
                serve = self.logged("serve")
                got = serve[serve.index("--cpus") + 1]
                self.assertEqual(got, cpus or "1,2")
                self.assertFalse([x for x in serve if x.startswith(("--profile-freq", "--profile-callgraph"))])
                self.assertEqual(self.perf_setup("ok", **kw).returncode, 0)
                probe = self.logged("perf-argv")
                data = probe[probe.index("-o") + 1]
                want = sp.SessionProfiler(str(self.t / "prof"), "r", got).argv(data)
                self.assertEqual(["perf"] + probe, want + ["--", "sleep", "1"])

    def test_run_with_profile_probes_before_measure(self):
        for mode in ("on", "ab"):
            with self.subTest(mode=mode):
                p, calls = self.run_cc("ok-" + mode, "ok", "--profile", mode)
                self.assertEqual(p.returncode, 7, p.stderr)  # 偽の measure の終了コード = 計測まで進んだ
                i = [k for k, c in enumerate(calls) if c[2] == PERF_SETUP]
                m = [k for k, c in enumerate(calls) if c[0] == "measure"]
                self.assertEqual((len(i), len(m)), (1, 1))
                self.assertLess(i[0], m[0])
                self.assertIn("drive-sessions", calls[m[0]][2])
                self.assertIn("--profile " + mode, calls[m[0]][2])
                serve = calls[m[0]][1]
                self.assertTrue(serve.startswith("bash benches/commit-compare.sh serve ") and serve.endswith(" --profile"), serve)

    def test_run_stops_before_measure_when_perf_is_unusable(self):
        for perf in BAD_PERF:
            with self.subTest(perf=perf):
                p, calls = self.run_cc("ng-%s" % perf, perf, "--profile", "on")
                self.assertEqual(p.returncode, 2, p.stderr)
                self.assertIn("計測を始めない", p.stderr)
                self.assertEqual(calls[-1][2], PERF_SETUP)
                self.assertFalse([c for c in calls if c[0] == "measure"])

    def test_run_without_profile_does_not_touch_perf(self):
        p, calls = self.run_cc("plain", None)
        self.assertEqual(p.returncode, 7, p.stderr)
        self.assertFalse([c for c in calls if c[0] == "exec" and "perf-setup" in c[2]])
        m = [c for c in calls if c[0] == "measure"]
        self.assertEqual(len(m), 1)
        self.assertNotIn("--profile", m[0][1] + m[0][2])
        self.assertEqual(self.logged("sudo"), [])
        self.assertFalse((self.t / "plain" / "profile").exists())

    def test_dry_run_plan(self):
        def plan(*extra):
            p, calls = self.run_cc("dry", None, "--slices", "--dry-run", *extra)
            self.assertEqual((p.returncode, calls), (0, []), p.stderr)
            return plan_lines(p.stdout, self.t)
        plain = plan()
        self.assertFalse([x for x in plain if "perf" in x or "profile" in x])
        for mode in ("on", "ab"):
            prof = plan("--profile", mode)
            s = [k for k, x in enumerate(prof) if "perf-setup" in x]
            m = [k for k, x in enumerate(prof) if "measure(" in x]
            self.assertEqual(len(s), 1)
            self.assertEqual(s[0] + 1, m[0])
            # 増えるのは perf-setup と回収の 2 行だけで、他の行は --profile なしと同じ
            self.assertEqual([x for x in prof if "perf-setup" not in x and "profile(" not in x], plain)

    def test_probe_is_defined_once(self):
        for f in ("adr1-judge.sh", "alloc-compare.sh", "commit-compare.sh", "baseline-2host.sh"):
            text = (ROOT / "benches" / f).read_text()
            self.assertNotRegex(text, r"(?m)^\s*perf record ")
            self.assertIn('source "${BENCH_DIR}/lib/perf-setup.sh"', text)
        self.assertEqual(len(re.findall(r"(?m)^\s*perf record ", (ROOT / "benches/lib/perf-setup.sh").read_text())), 1)
        for f in ("adr1-judge.sh", "alloc-compare.sh", "commit-compare.sh"):
            self.assertRegex((ROOT / "benches" / f).read_text(), r"(?m)^\s*perf_probe ")
        self.assertNotIn("perf_probe", (ROOT / "benches/baseline-2host.sh").read_text())  # 失敗しても続行する側は試し採りしない


if __name__ == "__main__":
    unittest.main()

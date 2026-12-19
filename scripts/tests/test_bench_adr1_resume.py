"""adr1-judge.sh run --resume の、別の --out-dir へ写したスイープを使い回す経路の検査（イシュー #1320）。
- 偽の benches/infra/run.sh を置いた作業用の benches で run を実際に回す（gcloud・oha・VM は使わない）
- 確かめること: スイープを測り直さない・sweep-check と build-ref.json の照合が通る・
  MALLOC_ARENA_MAX の記録が無いスイープでも --malloc-arena-max 付きの続きを拒否しない
標準ライブラリだけで動く。"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benches" / "lib"))
sys.path.insert(0, str(ROOT / "scripts" / "tests"))
import session_profile as sp  # noqa: E402
from test_bench_adr1_judge import specs_for, sweep_specs, write_slice  # noqa: E402

COMMIT = "a" * 40
CELLS = ("small-ka", "large-ka", "small-rc", "large-rc")
# 偽の run.sh。呼び出しを 1 行ずつ記録し、run が使うサブコマンドにだけ応える（未知の呼び出しは失敗させて検査で気づく）
FAKE_RUNSH = r"""#!/usr/bin/env bash
set -euo pipefail
cmd="$1"; id="$2"; shift 2
printf '%s\t%s\t%s\n' "${cmd}" "${BENCH_SERVER_CMD:-}" "$*" >>"${FAKE_CALLS}"
case "${cmd}" in
    exec)
        case "$*" in
            *perf-setup*) # FAKE_VM_PATH があれば、渡されたコマンドを「VM」（閉じた PATH）で実際に実行する
                [ -n "${FAKE_VM_PATH:-}" ] || exit 0
                shift
                cd "$(dirname "$0")/../.."
                PATH="${FAKE_VM_PATH}" exec "$@" ;;
            *verify-build*) cat "${FAKE_FIX}/commit" ;;
            *build-ref.json*) cat "${FAKE_FIX}/vm-build-ref.json" ;;
            *profile-fold*) echo "folded=1 ok=1" ;;
            *profile-pack*)
                [[ "$*" =~ bench-profile-[a-z-]+\.tar\.gz ]]
                cp "${FAKE_FIX}/profile.tar.gz" "${FAKE_HOME}/${BASH_REMATCH[0]}"
                echo "files=2 sha256=$(python3 -I -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "${FAKE_FIX}/profile.tar.gz")" ;;
            *) echo "偽の run.sh: 想定外の exec: $*" >&2; exit 1 ;;
        esac ;;
    measure)
        mkdir -p "${BENCH_INFRA_OUT_BASE}/${id}"
        case "$*" in
            *"sweep-drive --install-oha --profile on"*) src="${FAKE_FIX}/sweep-prof" ;;
            *sweep-drive*) src="${FAKE_FIX}/sweep" ;;
            *" drive --cells small-rc "*) src="${FAKE_FIX}/sess-small-rc" ;;
            *" drive --cells large-rc "*)
                arena=unset
                if [[ "${BENCH_SERVER_CMD}" =~ --malloc-arena-max\ ([0-9]+) ]]; then arena="${BASH_REMATCH[1]}"; fi
                src="${FAKE_FIX}/sess-${arena}" ;;
            *) echo "偽の run.sh: 想定外の measure: $*" >&2; exit 1 ;;
        esac
        cp "${src}/client-1.out" "${BENCH_INFRA_OUT_BASE}/${id}/client.out"
        cp "${src}/server-1.log" "${BENCH_INFRA_OUT_BASE}/${id}/server.log" ;;
    get) cp "${FAKE_HOME}/$1" "$2" ;;
    *) echo "偽の run.sh: 想定外のサブコマンド: ${cmd}" >&2; exit 1 ;;
esac
"""


def build_ref(commit=COMMIT, fandhe="1" * 64):
    return json.dumps({"commit": commit, "build_profile_sha256": "0" * 64, "sha256": {"fandhe": fandhe, "fandhe-aa": fandhe, "actix": "2" * 64}}) + "\n"


class RunCase(unittest.TestCase):
    """偽の run.sh で run を回す土台（検査は持たない。test_bench_adr1_perf.py も使う）。"""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t, True)
        b = self.t / "benches"
        (b / "infra").mkdir(parents=True)
        for f in ("adr1-judge.sh", "baseline-2host.sh"):
            (b / f).symlink_to(ROOT / "benches" / f)
        (b / "lib").symlink_to(ROOT / "benches" / "lib")
        (b / "infra" / "run.sh").write_text(FAKE_RUNSH)
        self.fix, self.home, self.base = self.t / "fix", self.t / "home", self.t / "infra-out"
        for d in (self.fix, self.home, self.base, self.fix / "sweep"):
            d.mkdir()
        (self.fix / "commit").write_text(COMMIT + "\n")
        (self.fix / "vm-build-ref.json").write_text(build_ref())
        # スイープは通常の手順（sessions=0・再起動なし・採取なし）。server META に MALLOC_ARENA_MAX の記録は無い
        write_slice(self.fix / "sweep", sweep_specs(cells=CELLS), args_extra={"sessions": 0})
        for arena in ("unset", "1", "2"):
            d = self.fix / ("sess-" + arena)
            d.mkdir()
            write_slice(d, specs_for("large-rc", n=10, wobble=0.1), profiled=True,
                        smeta_extra=None if arena == "unset" else {"malloc_arena_max": arena})
        for d in ("sweep-prof", "sess-small-rc"):
            (self.fix / d).mkdir()
        write_slice(self.fix / "sweep-prof", sweep_specs(cells=CELLS), profiled=True, args_extra={"sessions": 0, "profile": "on"})
        write_slice(self.fix / "sess-small-rc", specs_for("small-rc", n=10, wobble=0.1), profiled=True)
        sd = self.t / "prof" / "20260101T000000Z" / "s0000-large-rc" / "fandhe"
        sd.mkdir(parents=True)
        (sd / "meta.json").write_text("{}")
        (sd / "profile.json").write_text(json.dumps({"schema": sp.SCHEMA}))
        sp.pack(sd.parents[1], str(self.fix / "profile.tar.gz"))
        self.calls = self.t / "calls.tsv"
        self.script = b / "adr1-judge.sh"

    def run_adr1(self, out, *extra, args=("--cells", "large-rc", "--profile", "on"), env_extra=None):
        self.calls.write_text("")
        env = dict(os.environ, FAKE_CALLS=str(self.calls), FAKE_FIX=str(self.fix), FAKE_HOME=str(self.home), BENCH_INFRA_OUT_BASE=str(self.base),
                   BENCH_GIT_REF=COMMIT, ADR1_SESSIONS="10", **(env_extra or {}))
        p = subprocess.run(["bash", str(self.script), "run", "rid-1", "--out-dir", str(out), *args, *extra],
                           env=env, capture_output=True, text=True, timeout=300)
        calls = [ln.split("\t") for ln in self.calls.read_text().splitlines()]
        return p, calls

    @staticmethod
    def measures(calls, what):
        return [c for c in calls if c[0] == "measure" and what in c[2]]

    @staticmethod
    def perf_setups(calls):
        return [c for c in calls if c[0] == "exec" and "perf-setup" in c[2]]

    def copy_b1(self, b1, dst):
        (dst / "sweep").mkdir(parents=True)
        for f in ("sweep/client-1.out", "sweep/server-1.log", "build-ref.json"):
            shutil.copy2(b1 / f, dst / f)

    def first_block(self):
        b1 = self.t / "b1"
        p, calls = self.run_adr1(b1, "--malloc-arena-max", "1")
        self.assertEqual(p.returncode, 2, p.stderr)  # 採取あり・MALLOC_ARENA_MAX ありは設計どおり BLOCKED
        sw = self.measures(calls, "sweep-drive")
        self.assertEqual(len(sw), 1)
        self.assertNotIn("malloc-arena-max", sw[0][1])  # スイープの serve には渡さない
        self.assertTrue((b1 / "adr1-judge.json").is_file())
        self.assertEqual(len(self.perf_setups(calls)), 1)
        return b1


class ResumeCopiedSweep(RunCase):
    def test_copied_sweep_is_reused_with_and_without_arena(self):
        b1 = self.first_block()
        for arena in ("2", None):
            with self.subTest(arena=arena):
                out = self.t / ("b-" + (arena or "default"))
                self.copy_b1(b1, out)
                before = {f: (out / f).read_bytes() for f in ("sweep/client-1.out", "sweep/server-1.log", "build-ref.json")}
                extra = ("--malloc-arena-max", arena) if arena else ()
                p, calls = self.run_adr1(out, "--resume", *extra)
                self.assertEqual(p.returncode, 2, p.stderr)
                self.assertNotIn("エラー", p.stderr)  # die_usage（終了コード 2）ではなく、判定の BLOCKED で終わった
                self.assertEqual(self.measures(calls, "sweep-drive"), [])  # (i) スイープは測り直さない
                self.assertFalse([c for c in calls if c[0] in ("prepare", "detach", "status")])  # ビルドも省く
                sess = self.measures(calls, "drive --cells large-rc")
                self.assertEqual(len(sess), 1)
                self.assertEqual("--malloc-arena-max %s" % arena in sess[0][1], bool(arena))
                self.assertEqual({f: (out / f).read_bytes() for f in before}, before)  # (ii) 写したスイープと来歴は変えない
                doc = json.loads((out / "adr1-judge.json").read_text())
                self.assertEqual(doc["environment"]["malloc_arena_max"], [arena or "unset"])
                self.assertEqual("malloc_arena_max_set" in doc["overall"]["reason_codes"], bool(arena))
                self.assertIn("profiled_sessions", doc["overall"]["reason_codes"])
                self.assertNotEqual(doc["preflight"]["fandhe/large-rc"]["status"], "diagnostic")  # (iii) スイープは通常扱いのまま
                self.assertTrue((out / "profile" / "large-rc.tar.gz").is_file())
                # 完了した out-dir の続きは測り直さない。記録と違う MALLOC_ARENA_MAX の要求は止める
                p2, calls2 = self.run_adr1(out, "--resume", *extra)
                self.assertEqual(p2.returncode, 2, p2.stderr)
                self.assertNotIn("エラー", p2.stderr)
                self.assertFalse([c for c in calls2 if c[0] == "measure"])
                other = () if arena else ("--malloc-arena-max", "2")
                p3, calls3 = self.run_adr1(out, "--resume", *other)
                self.assertEqual(p3.returncode, 2)
                self.assertIn("MALLOC_ARENA_MAX の記録が要求と違う", p3.stderr)
                self.assertFalse([c for c in calls3 if c[0] == "measure"])

    def test_copied_sweep_is_refused_when_build_or_sweep_settings_differ(self):
        b1 = self.first_block()
        out = self.t / "b-ref"
        self.copy_b1(b1, out)
        (out / "build-ref.json").write_text(build_ref(fandhe="3" * 64))
        p, calls = self.run_adr1(out, "--resume", "--malloc-arena-max", "2")
        self.assertEqual(p.returncode, 2)
        self.assertIn("build-ref.json", p.stderr)
        self.assertFalse([c for c in calls if c[0] == "measure"])
        out = self.t / "b-diag"
        self.copy_b1(b1, out)
        cl = out / "sweep" / "client-1.out"
        cl.write_text(cl.read_text().replace('"sessions": 0', '"sessions": 0, "restart": "cell"', 1))
        p, calls = self.run_adr1(out, "--resume", "--malloc-arena-max", "2")
        self.assertEqual(p.returncode, 2)
        self.assertIn("スイープの設定が一致しない", p.stderr)
        self.assertFalse([c for c in calls if c[0] == "measure"])


if __name__ == "__main__":
    unittest.main()

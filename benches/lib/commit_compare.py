#!/usr/bin/env python3
"""commit 間の RPS 比の食い違いの切り分け（イシュー #1263）の集計。入口は benches/commit-compare.sh。

- analyze:    組（同一 VM 組）ごとのセッション出力と、任意でスライス方式の出力から、腕の対の比を出す。
              セッション方式 = `baseline_2host.py drive --sessions`（同一セッション内で腕の順序を回転・反転）。
              スライス方式 = `--sessions` なしの drive（#1091 と同じ。腕ごとに --runs 回の窓の中央値）
- write-ref / verify-ref: ビルドの来歴（腕ごとの commit・実行ファイルの sha256）の書き出しと、実バイナリとの照合
- refs-check: 2 つの commit 間で、比較先（actix-ref）のビルド結果に効く差が無いかを git の中身から確かめる
- 腕の名前: fandhe-a（古い commit）・fandhe-b（新しい commit）・fandhe-bb（fandhe-b と byte 同一のコピー = A/A 番兵）・actix（比較先）。
  fandhe- で始まる追加の腕（commit 分解用）があれば、actix と fandhe-b に対する比も出す
- 窓の除外は adr1_judge.exclusion_reason と同じ（最小コア busy >= 95%・エラー 0。1 腕でも除外されたセッションはセッション全体を外す）
- 数値は「この VM 組・この日・この commit」の観測値で、環境差で揺れる。区間は参考で、判定の根拠にしない
- 標準ライブラリのみ。終了コード: 0 成功 / 1 refs-check で差あり / 4 入力不正
"""
import argparse
import json
import random
import re
import statistics
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import adr1_judge as j  # noqa: E402

SCHEMA = "commit-compare/v1"
ACTIX, A, B, AA = "actix", "fandhe-a", "fandhe-b", "fandhe-bb"
LABEL = {A: "A", B: "B", AA: "B'", ACTIX: "actix"}
METRICS = ("rps", "cpu_us")
BOOT = 2000
N_MIN = j.N_MIN
EXIT_INPUT = j.EXIT_INPUT


def label(arm):
    return LABEL.get(arm, arm)


def ratio_keys(arms):
    """出す比の (分子, 分母) の並び。fandhe- の腕は actix に対する比、B 以外の fandhe- の腕は B に対する比も出す。"""
    fa = [x for x in arms if x.startswith("fandhe-")]
    out = [(x, ACTIX) for x in fa if ACTIX in arms]
    if B in arms:
        out += [(x, B) for x in fa if x != B]
    return out


def key_of(num, den):
    return "%s/%s" % (num, den)


def quartiles(vals):
    if len(vals) < 2:
        return (vals[0], vals[0]) if vals else (None, None)
    q = statistics.quantiles(vals, n=4, method="inclusive")
    return q[0], q[2]


def boot_ci(vals, seed, reps=BOOT):
    """中央値の 95% ブートストラップ区間（参考）。値が 2 つ未満なら None。"""
    if len(vals) < 2:
        return None
    rng = random.Random(seed)
    n = len(vals)
    meds = sorted(statistics.median([vals[rng.randrange(n)] for _ in range(n)]) for _ in range(reps))
    return [meds[int(0.025 * reps)], meds[int(0.975 * reps) - 1]]


def stat_of(vals, seed):
    if not vals:
        return None
    q1, q3 = quartiles(vals)
    return {"n": len(vals), "median": statistics.median(vals), "q1": q1, "q3": q3, "ci95": boot_ci(vals, seed)}


def session_table(recs, cell):
    """session -> {arm: rec}（cell のものだけ）。"""
    by = {}
    for r in recs:
        if r["cell"] == cell:
            by.setdefault(r["session"], {})[r["impl"]] = r
    return by


def analyze_sessions(recs, cell, seed):
    by = session_table(recs, cell)
    if not by:
        raise j.InputFail("セル %s のセッションが無い" % cell)
    arms = sorted({a for per in by.values() for a in per})
    if ACTIX not in arms or B not in arms:
        raise j.InputFail("腕に %s と %s が要る（実際: %s）" % (ACTIX, B, ", ".join(arms)))
    profiled = sorted(s for s, per in by.items() if any(r.get("profiled") for r in per.values()))
    valid, excluded = [], []
    for s in sorted(by):
        per = by[s]
        miss = [a for a in arms if a not in per]
        bad = {a: j.exclusion_reason(per[a]) for a in arms if a in per and j.exclusion_reason(per[a])}
        if miss or bad:
            excluded.append({"session": s, "missing": miss, "reasons": bad})
        else:
            valid.append(per)
    out = {"cell": cell, "arms": arms, "n_total": len(by), "n_valid": len(valid), "excluded": excluded,
           "low_n": len(valid) < N_MIN, "abs": {}, "ratios": {}}
    if profiled:
        out["profiled_sessions"] = len(profiled)
        # 採取（perf・サンプリング割り込み）は RPS を下げ、ab では採取あり・なしが混ざる。比は診断用で採取の影響を含む
        out["warnings"] = ["プロファイル採取ありのセッションが %d 件。この比は採取の影響を含む診断用" % len(profiled)]
    for a in arms:
        out["abs"][a] = {m: statistics.median([per[a][m] for per in valid]) for m in METRICS} if valid else None
    for num, den in ratio_keys(arms):
        k = key_of(num, den)
        out["ratios"][k] = {}
        for m in METRICS:
            vals = [per[num][m] / per[den][m] for per in valid if per[den][m]]
            st = stat_of(vals, "%s|%s|%s" % (seed, k, m))
            if st is not None:
                st["frac_above_1"] = sum(1 for v in vals if v > 1) / len(vals)
            out["ratios"][k][m] = st
    return out


def analyze_windows(recs, cell):
    """スライス方式: 腕ごとの有効な窓の RPS の中央値と、腕の対の比（腕ごとの中央値同士）。"""
    arms = sorted({r["impl"] for r in recs if r["cell"] == cell})
    abs_, n_win, dropped = {}, {}, {}
    for a in arms:
        rs = [r for r in recs if r["impl"] == a and r["cell"] == cell]
        ok = [r for r in rs if not j.exclusion_reason(r)]
        dropped[a] = len(rs) - len(ok)
        n_win[a] = len(ok)
        abs_[a] = {m: statistics.median([r[m] for r in ok]) for m in METRICS} if ok else None
    ratios = {}
    for num, den in ratio_keys(arms) if ACTIX in arms else []:
        if abs_.get(num) and abs_.get(den):
            ratios[key_of(num, den)] = {m: abs_[num][m] / abs_[den][m] for m in METRICS}
    return {"cell": cell, "arms": arms, "windows": n_win, "windows_dropped": dropped, "abs": abs_, "ratios": ratios}


def across_pairs(pairs, key, metric="rps"):
    """組ごとの中央値の並びと、組間のばらつき（最大 - 最小）。"""
    meds = [p["sessions"]["ratios"][key][metric]["median"] for p in pairs
            if key in p["sessions"]["ratios"] and p["sessions"]["ratios"][key].get(metric)]
    if not meds:
        return None
    return {"pair_medians": meds, "median": statistics.median(meds), "spread": max(meds) - min(meds), "n_pairs": len(meds)}


def aa_summary(pairs):
    """A/A 番兵（B'/B）の幅。組ごとの |中央値 - 1| の最大と、区間の半幅の最大。"""
    key = key_of(AA, B)
    devs, halves = [], []
    for p in pairs:
        st = p["sessions"]["ratios"].get(key, {}).get("rps")
        if not st:
            continue
        devs.append(abs(st["median"] - 1))
        if st["ci95"]:
            halves.append((st["ci95"][1] - st["ci95"][0]) / 2)
    if not devs:
        return None
    return {"max_abs_dev": max(devs), "max_ci_half_width": max(halves) if halves else None, "n_pairs": len(devs)}


def ab_summary(pairs, aa):
    """A/B（fandhe-a / fandhe-b）の RPS 比が、A/A の幅より大きく、かつ全組で同じ側かの機械的な目安。判定ではない。"""
    ac = across_pairs(pairs, key_of(A, B))
    if not ac or not aa:
        return None
    meds = ac["pair_medians"]
    same_side = all(m > 1 for m in meds) or all(m < 1 for m in meds)
    min_dev = min(abs(m - 1) for m in meds)
    return {"pair_medians": meds, "same_side_all_pairs": same_side, "min_abs_dev": min_dev,
            "exceeds_aa_band": same_side and min_dev > aa["max_abs_dev"]}


def load_dir(path, windows):
    try:
        return j.load_sessions(path, windows=windows)[0]
    except j.InputFail:
        raise
    except (OSError, ValueError, KeyError) as e:
        raise j.InputFail("%s を読めない: %s" % (path, e))


def build_result(a):
    pairs = []
    for i, spec in enumerate(a.pair, 1):
        sess, _, sl = spec.partition(",")
        p = {"name": "pair%d" % i, "sessions_dir": Path(sess).name}
        p["sessions"] = analyze_sessions(load_dir(sess, False), a.cell, "%s|pair%d" % (a.seed, i))
        if sl:
            p["slices"] = analyze_windows(load_dir(sl, True), a.cell)
        pairs.append(p)
    keys = sorted({k for p in pairs for k in p["sessions"]["ratios"]})
    across = {k: {m: across_pairs(pairs, k, m) for m in METRICS} for k in keys}
    aa = aa_summary(pairs)
    return {"schema": SCHEMA, "cell": a.cell, "seed": a.seed, "pairs": pairs, "across_pairs": across, "aa": aa, "ab": ab_summary(pairs, aa)}


def pct(x):
    return "-" if x is None else "%.4f" % x


def render(doc):
    L = ["# commit 間比較（%s）" % doc["cell"], "",
         "数値は観測値で環境差により揺れる。区間（95%）は参考で、判定の根拠にしない。", ""]
    for p in doc["pairs"]:
        s = p["sessions"]
        L += ["## %s（セッション方式）" % p["name"], ""] + ["- 警告: %s" % w for w in s.get("warnings", [])] + [""] * bool(s.get("warnings")) + [
              "- 有効セッション %d / %d%s、除外 %d" % (s["n_valid"], s["n_total"], "（N < %d: 参考のみ）" % N_MIN if s["low_n"] else "", len(s["excluded"])), "",
              "| 比（RPS） | 中央値 | 四分位 | 95% 区間（参考） | 1 超のセッション割合 |", "|---|---:|---|---|---:|"]
        for k, v in s["ratios"].items():
            st = v.get("rps")
            if st:
                ci = "-" if not st["ci95"] else "%s〜%s" % (pct(st["ci95"][0]), pct(st["ci95"][1]))
                L.append("| %s | %s | %s〜%s | %s | %.2f |" % (" / ".join(label(x) for x in k.split("/")), pct(st["median"]), pct(st["q1"]), pct(st["q3"]), ci, st["frac_above_1"]))
        if "slices" in p:
            L += ["", "### %s（スライス方式。腕ごとの窓の中央値同士）" % p["name"], "", "| 比（RPS） | 値 |", "|---|---:|"]
            for k, v in p["slices"]["ratios"].items():
                L.append("| %s | %s |" % (" / ".join(label(x) for x in k.split("/")), pct(v["rps"])))
        L.append("")
    L += ["## 組間のばらつき（RPS 比の組別中央値）", "", "| 比 | 組別中央値 | 中央値 | 最大 - 最小 |", "|---|---|---:|---:|"]
    for k, v in doc["across_pairs"].items():
        r = v.get("rps")
        if r:
            L.append("| %s | %s | %s | %s |" % (" / ".join(label(x) for x in k.split("/")), ", ".join(pct(m) for m in r["pair_medians"]), pct(r["median"]), pct(r["spread"])))
    if doc["aa"]:
        L += ["", "- A/A 番兵（B'/B）の幅: 組ごとの |中央値 - 1| の最大 %s、区間の半幅の最大 %s" % (pct(doc["aa"]["max_abs_dev"]), pct(doc["aa"]["max_ci_half_width"]))]
    if doc["ab"]:
        ab = doc["ab"]
        L += ["- A/B の組別中央値 %s: 全組が同じ側 = %s、最小の |中央値 - 1| = %s、A/A の幅を超える = %s（機械的な目安。判定ではない）" % (
            ", ".join(pct(m) for m in ab["pair_medians"]), ab["same_side_all_pairs"], pct(ab["min_abs_dev"]), ab["exceeds_aa_band"])]
    return "\n".join(L) + "\n"


# --- refs-check ---------------------------------------------------------------------------------

REF_DIR = "benches/refs/actix-ref"
BUILD_FILES = ("Cargo.toml", "benches/refs/Cargo.toml", "rust-toolchain.toml")
MEMBERS_RE = re.compile(r"^members\s*=\s*\[.*?\]", re.S | re.M)
TEST_MARK = "#[cfg(test)]"


def check_rev(rev):
    if not REV_RE.fullmatch(rev or ""):
        raise j.InputFail("リビジョンの形式が不正（先頭の - も不可）: %r" % (rev or "")[:40])


def git_show(repo, rev, path):
    r = subprocess.run(["git", "-C", repo, "show", "%s:%s" % (rev, path)], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def git_files(repo, rev, d):
    r = subprocess.run(["git", "-C", repo, "ls-tree", "-r", "--name-only", rev, "--", d], capture_output=True, text=True)
    if r.returncode != 0:
        raise j.InputFail("git ls-tree に失敗: %s %s" % (rev[:8], d))
    return sorted(r.stdout.split())


def strip_tests(text):
    """`#[cfg(test)]` 行から後ろ（テストモジュール）を落とす。テストはバイナリに入らない。"""
    out = []
    for line in text.splitlines():
        if line.strip() == TEST_MARK:
            break
        out.append(line)
    return "\n".join(out)


def profile_text(text):
    """Cargo.toml の [profile.*] 節だけ（ビルド結果に効く部分）。"""
    if text is None:
        return None
    keep, on = [], False
    for line in text.splitlines():
        if line.startswith("["):
            on = line.startswith("[profile")
        if on:
            keep.append(line)
    return "\n".join(keep)


def lock_packages(text):
    """名前 -> {(版, source, checksum, 依存の並び)}。版だけでなく Git 依存の commit（source）・checksum・依存の辺も比べるため。"""
    pk = {}
    for blk in (text or "").split("[[package]]")[1:]:
        f, deps, in_deps = {}, [], False
        for line in blk.splitlines():
            if in_deps:
                if line.startswith("]"):
                    in_deps = False
                elif line.strip():
                    deps.append(line.strip().rstrip(",").strip('"'))
            elif line.startswith("dependencies = ["):
                in_deps = not line.rstrip().endswith("]")
                deps += [x.strip().strip('"') for x in line.split("[", 1)[1].rstrip("]").split(",") if x.strip()]
            elif " = " in line and not line.startswith("["):
                k, _, v = line.partition(" = ")
                f[k] = v.strip().strip('"')
        if "name" in f:
            pk.setdefault(f["name"], set()).add((f.get("version"), f.get("source"), f.get("checksum"), tuple(deps)))
    return pk


def build_text(path, text):
    """ビルド結果に効く部分。Cargo.toml は [profile.*] 節、benches/refs/Cargo.toml は継承される package 設定・依存解決（resolver・patch・
    workspace.dependencies）を含めて全体を比べ、メンバの増減（members）だけを除く。"""
    if text is None:
        return None
    if path == "benches/refs/Cargo.toml":
        return MEMBERS_RE.sub("", text)
    return profile_text(text) if path.endswith("Cargo.toml") else text


def refs_check(repo, a, b):
    check_rev(a)
    check_rev(b)
    files, diffs = {}, []
    for f in sorted(set(git_files(repo, a, REF_DIR)) | set(git_files(repo, b, REF_DIR))):
        ta, tb = git_show(repo, a, f), git_show(repo, b, f)
        if ta == tb:
            st = "identical"
        elif ta is not None and tb is not None and f.endswith(".rs") and strip_tests(ta) == strip_tests(tb):
            st = "differs_in_tests_only"
        else:
            st = "differs"
            diffs.append(f)
        files[f] = st
    build = {}
    for f in BUILD_FILES:
        ta, tb = git_show(repo, a, f), git_show(repo, b, f)
        same = build_text(f, ta) == build_text(f, tb)
        build[f] = "identical" if same else "differs"
        if not same:
            diffs.append(f)
    pa, pb = lock_packages(git_show(repo, a, "benches/refs/Cargo.lock")), lock_packages(git_show(repo, b, "benches/refs/Cargo.lock"))
    changed = sorted(n for n in pa if n in pb and pa[n] != pb[n]) + ["-" + n for n in sorted(pa) if n not in pb]
    added = sorted(n for n in pb if n not in pa)
    if changed:
        diffs.append("benches/refs/Cargo.lock")
    return {"a": a, "b": b, "files": files, "build_files": build, "lock_changed_or_removed": changed, "lock_added": added,
            "binary_affecting_diff": diffs, "note": "lock_added は新しいメンバの依存で、actix-ref の依存閉包に入るかは `cargo tree -p actix-ref` で確かめる"}


# --- ビルドの来歴 ---------------------------------------------------------------------------------


ARM_RE = re.compile(r"[a-z][a-z0-9-]{2,13}")
REV_RE = re.compile(r"[0-9A-Za-z_][0-9A-Za-z._/^~@{}-]*")
REQUIRED = (B, AA, ACTIX)


def check_names(names):
    """腕の名前が許可パターンに一致し、重複せず、必須の腕（fandhe-b・fandhe-bb・actix）があること。パス結合に使うため fail-closed。"""
    for n in names:
        if not ARM_RE.fullmatch(n):
            raise j.InputFail("腕の名前が不正: %r" % n[:40])
    if len(set(names)) != len(names):
        raise j.InputFail("腕の名前が重複している")
    for r in REQUIRED:
        if r not in names:
            raise j.InputFail("必須の腕が無い: %s" % r)


def sha256_file(path):
    return j.sha256_of(path)


def write_ref(arms, meta, out):
    """arms: ["名前=commit=パス"]。fandhe-bb は fandhe-b と byte 同一でなければならない（A/A 番兵）。"""
    rows = []
    check_names([x.split("=", 2)[0] for x in arms])
    for spec in arms:
        name, commit, path = spec.split("=", 2)
        if not re.fullmatch(r"[0-9a-f]{40}", commit):
            raise j.InputFail("%s の commit が 40 桁の SHA でない" % name)
        p = Path(path)
        if not p.is_file():
            raise j.InputFail("実行ファイルが無い: %s" % name)
        rows.append({"name": name, "commit": commit, "sha256": sha256_file(p), "bytes": p.stat().st_size})
    by = {r["name"]: r for r in rows}
    if AA in by and B in by and by[AA]["sha256"] != by[B]["sha256"]:
        raise j.InputFail("%s が %s と byte 同一でない" % (AA, B))
    doc = {"schema": SCHEMA, "arms": rows, "meta": dict(m.split("=", 1) for m in meta)}
    Path(out).write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return doc


def verify_ref(ref, bins):
    """bins: "名前=パス,..."。来歴の sha256 と実バイナリが全腕で一致し、番兵が対象と同一であること。"""
    doc = json.loads(Path(ref).read_text(encoding="utf-8"))
    check_names([r["name"] for r in doc["arms"]])
    want = {r["name"]: r for r in doc["arms"]}
    if want[AA]["sha256"] != want[B]["sha256"]:
        raise j.InputFail("来歴の %s が %s と同一でない" % (AA, B))
    got = {}
    for kv in bins.split(","):
        k, _, v = kv.partition("=")
        got[k] = v
    if set(got) != set(want):
        raise j.InputFail("腕の集合が来歴と違う: 来歴 %s / 実際 %s" % (sorted(want), sorted(got)))
    for k, v in got.items():
        if not Path(v).is_file() or sha256_file(v) != want[k]["sha256"]:
            raise j.InputFail("%s の sha256 が来歴と一致しない" % k)
    if sha256_file(got[AA]) != sha256_file(got[B]):
        raise j.InputFail("実バイナリの %s が %s と byte 同一でない" % (AA, B))
    return doc


def check_ref(ref, expect):
    """来歴の腕の並びと各腕の commit が、要求（名前=commit の並び）と完全一致すること。"""
    doc = json.loads(Path(ref).read_text(encoding="utf-8"))
    got = [(r["name"], r["commit"]) for r in doc["arms"]]
    want = [tuple(e.split("=", 1)) for e in expect]
    if got != want:
        raise j.InputFail("来歴が要求と違う。来歴: %s / 要求: %s" % (", ".join("%s=%s" % (n, c[:8]) for n, c in got), ", ".join("%s=%s" % (n, c[:8]) for n, c in want)))


def bins_line(ref, d, fmt):
    """来歴の腕名（検証済み）から bins-compare（名前=パス,...）か、pack 用のパス列（bin/名前、番兵を除く）を作る。"""
    names = [r["name"] for r in json.loads(Path(ref).read_text(encoding="utf-8"))["arms"]]
    check_names(names)
    if fmt == "pack":
        return " ".join("bin/%s" % n for n in names if n != AA)
    return ",".join("%s=%s/bin/%s" % (n, d, n) for n in names)


# --- CLI ----------------------------------------------------------------------------------------


def main(argv):
    ap = argparse.ArgumentParser(prog="commit_compare.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    an = sub.add_parser("analyze")
    an.add_argument("--pair", action="append", required=True, help="<セッション dir>[,<スライス dir>]。組ごとに繰り返す")
    an.add_argument("--cell", default="large-ka")
    an.add_argument("--seed", default="commit-compare-1263")
    an.add_argument("--out", default="")
    rc = sub.add_parser("refs-check")
    rc.add_argument("--repo", required=True)
    rc.add_argument("--a", required=True)
    rc.add_argument("--b", required=True)
    wr = sub.add_parser("write-ref")
    wr.add_argument("--arm", action="append", required=True, help="名前=commit=実行ファイルのパス")
    wr.add_argument("--meta", action="append", default=[], help="キー=値")
    wr.add_argument("--out", required=True)
    ck = sub.add_parser("check-ref")
    ck.add_argument("--ref", required=True)
    ck.add_argument("--arm", action="append", required=True, help="名前=commit（並びも照合する）")
    bl_ = sub.add_parser("bins-line")
    bl_.add_argument("--ref", required=True)
    bl_.add_argument("--dir", required=True)
    bl_.add_argument("--format", choices=("bins", "pack"), default="bins")
    vr = sub.add_parser("verify-ref")
    vr.add_argument("--ref", required=True)
    vr.add_argument("--bins", required=True)
    ns = ap.parse_args(argv)
    try:
        if ns.cmd == "write-ref":
            write_ref(ns.arm, ns.meta, ns.out)
            return 0
        if ns.cmd == "check-ref":
            check_ref(ns.ref, ns.arm)
            return 0
        if ns.cmd == "bins-line":
            print(bins_line(ns.ref, ns.dir, ns.format))
            return 0
        if ns.cmd == "verify-ref":
            doc = verify_ref(ns.ref, ns.bins)
            print(" ".join("%s=%s" % (r["name"], r["sha256"][:12]) for r in doc["arms"]))
            return 0
        if ns.cmd == "analyze":
            doc = build_result(ns)
            if ns.out:
                Path(ns.out).write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n", encoding="utf-8")
            sys.stdout.write(render(doc))
            return 0
        res = refs_check(ns.repo, ns.a, ns.b)
        print(json.dumps(res, indent=1, sort_keys=True, ensure_ascii=False))
        return 1 if res["binary_affecting_diff"] else 0
    except (j.InputFail, j.bl.Fail, OSError, ValueError, KeyError) as e:
        print("エラー: %s" % e, file=sys.stderr)
        return EXIT_INPUT


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

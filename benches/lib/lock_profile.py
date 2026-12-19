#!/usr/bin/env python3
"""回ごとのロック待ちの指標を CSV にする（イシュー #1320〜#1322。定義は benches/reports/issue1313-large-rc-profile.md 3.3 節）。
- 入力: `profile-pack` の tar.gz か展開済みディレクトリ（`<タグ>/<系統>/profile.json`・`stacks.folded.gz`）を 1 つ。
  任意で RPS（`adr1-judge/v1` の JSON か client.out の `BL-POINT`）を足すと、遅い回とシグネチャの列も出す
- 指標: 全サンプル数、`__lll_lock_wait_private` の枠を含むサンプルの割合、名前が `futex` で始まる枠を含むサンプルの割合
  （どちらも全クラスの全サンプルに対する %）、サーバの自発的・非自発的 ctxt/s（`vm.task_ctxt` を `vm.window_s` で割る）
- 読めない回は state に理由を入れ、値は空欄にする（0 として数えない）
- 終了コード: 0 成功 / 1 入力不正・匿名化検査の失敗 / 2 使い方の誤り
標準ライブラリのみ。VM・GCP には触らない。"""
import argparse
import csv
import io
import json
import math
import os
import re
import statistics
import sys
import tarfile
import zlib
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import profile_compare as pc  # noqa: E402
import session_profile as sp  # noqa: E402

LOCK_FRAME = "__lll_lock_wait_private"
FUTEX_PREFIX = "futex"
SLOW_FACTOR = 0.975
SIG_LOCK_PCT = 0.5
SIG_VOL_CTXT = 6000.0
LABEL_RE = re.compile(r"[A-Za-z0-9._-]{1,40}")
COLUMNS = ("source", "impl", "cell", "session", "conns", "profile_tag", "state", "samples", "lll_lock_wait_pct", "futex_pct",
           "server_vol_ctxt_per_s", "server_nonvol_ctxt_per_s", "ctxt_per_s", "window_s", "pinned_idle_cpu_s", "pinned_softirq_cpu_s",
           "rps", "cpu_us_per_req", "pinned_cpu_us_per_req", "median_rps", "median_src", "slow", "signature")
# #1313 の data/issue1313/sessions-lock.csv と同じ列（--format issue1313。slow_0975 は --slow-factor 0.975 のときの名前）
COLUMNS_1313 = ("impl", "session", "rps", "cpu_us_per_req", "pinned_cpu_us_per_req", "slow_0975", "lll_lock_wait_pct", "futex_pct",
                "server_vol_ctxt_per_s", "server_nonvol_ctxt_per_s", "ctxt_per_s", "pinned_idle_cpu_s", "pinned_softirq_cpu_s")
# 出力するときだけ丸める桁数。行の値は丸めずに持ち、遅い回・シグネチャ・集計の判定は丸める前の値で行う
ROUND_DIGITS = {"lll_lock_wait_pct": 3, "futex_pct": 3, "server_vol_ctxt_per_s": 1, "server_nonvol_ctxt_per_s": 1, "rps": 1, "median_rps": 1,
                "cpu_us_per_req": 3, "pinned_cpu_us_per_req": 3}
SUMMARY_COLUMNS = ("source", "impl", "cell", "sessions", "measured", "unavailable", "slow", "slow_signature", "slow_vol_ctxt", "signature",
                   "slow_unavailable", "ctxt_unavailable", "slow_undetermined")


class LockError(Exception):
    pass


def scan_folded(gz):
    """畳み込み（gzip）を流して読み、(全サンプル数, ロック待ちを含む数, futex を含む数) を返す。上限超過・壊れた入力は None。"""
    d = zlib.decompressobj(31)
    buf, raw_n, lines = b"", 0, 0
    acc = [0, 0, 0]

    def eat(chunk):
        nonlocal lines
        for ln in chunk.split(b"\n"):
            if not ln:
                continue
            lines += 1
            if lines > pc.MAX_FOLD_LINES:
                return False
            try:
                key, cnt = ln.decode("utf-8", "replace").rsplit(" ", 1)
                cnt = int(cnt)
            except ValueError:
                continue
            if cnt <= 0:
                continue
            frames = key.split(";")[2:]  # 先頭 2 つはクラスと comm（fold_lines の形式）
            acc[0] += cnt
            if LOCK_FRAME in frames:
                acc[1] += cnt
            if any(f.startswith(FUTEX_PREFIX) for f in frames):
                acc[2] += cnt
        return True
    data = gz
    try:
        while data:
            out = d.decompress(data, 1 << 20)
            raw_n += len(out)
            if raw_n > pc.MAX_FOLD_RAW:
                return None
            buf += out
            cut = buf.rfind(b"\n")
            if cut >= 0:
                if not eat(buf[:cut]):
                    return None
                buf = buf[cut + 1:]
            data = d.unconsumed_tail
        out = d.flush()
        raw_n += len(out)
        if raw_n > pc.MAX_FOLD_RAW:
            return None
        buf += out
    except zlib.error:
        return None
    if not d.eof or d.unused_data or (buf and not eat(buf)):
        return None
    return tuple(acc)


def _num(x):
    return x if isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) else None


def session_metrics(ent):
    """プロファイル 1 件（{ファイル名: bytes}）から指標の辞書を作る。読めない値は None、理由は state。"""
    m = dict.fromkeys(("samples", "lll_lock_wait_pct", "futex_pct", "server_vol_ctxt_per_s", "server_nonvol_ctxt_per_s", "ctxt_per_s",
                       "window_s", "pinned_idle_cpu_s", "pinned_softirq_cpu_s"))
    pj = ent.get("profile.json")
    try:
        prof = json.loads(pj) if isinstance(pj, bytes) else None
    except ValueError:
        prof = None
    if not isinstance(prof, dict) or prof.get("schema") != sp.SCHEMA:
        return dict(m, state="no_profile")
    vm = prof.get("vm") if isinstance(prof.get("vm"), dict) else {}
    w = _num(vm.get("window_s")) or _num(prof.get("window_s"))
    m["window_s"] = w
    m["ctxt_per_s"] = _num(vm.get("ctxt_per_s"))
    tc = vm.get("task_ctxt") if isinstance(vm.get("task_ctxt"), dict) else {}
    for k, col in (("voluntary", "server_vol_ctxt_per_s"), ("nonvoluntary", "server_nonvol_ctxt_per_s")):
        v = _num(tc.get(k))
        m[col] = v / w if v is not None and w else None
    cpu = vm.get("cpu") if isinstance(vm.get("cpu"), dict) else {}
    pin = cpu.get("pinned") if isinstance(cpu.get("pinned"), dict) else {}
    m["pinned_idle_cpu_s"], m["pinned_softirq_cpu_s"] = _num(pin.get("idle")), _num(pin.get("softirq"))
    perf = prof.get("perf") if isinstance(prof.get("perf"), dict) else {}
    fold = prof.get("fold") if isinstance(prof.get("fold"), dict) else {}
    if perf.get("status") != "recorded":
        return dict(m, state="perf_unavailable")
    if fold.get("status") == "partial":
        return dict(m, state="fold_partial")
    if fold.get("status") != "ok" or ent.get("stacks.folded.gz") is None:
        return dict(m, state="fold_unavailable")
    gz = ent["stacks.folded.gz"]
    r = None if gz is pc.OVERSIZE else scan_folded(gz)
    if r is None or not r[0]:
        return dict(m, state="fold_truncated")
    total, lock, futex = r
    m.update(samples=total, lll_lock_wait_pct=100.0 * lock / total, futex_pct=100.0 * futex / total)
    return dict(m, state="ok")


def load_input(path):
    """tar.gz かディレクトリを読み、{(系統, セル, セッション): (タグ, 指標)} を返す。"""
    raw = pc.Raw()
    p = Path(path)
    if p.is_dir() and not p.is_symlink():
        pc.load_dir(p, raw)
    else:
        pc.load_tar(p, raw)
    out = {}
    for (tag, impl), ent in raw.items():
        mt = pc.TAG_PARSE.match(tag)
        if mt and sp.IMPL_RE.fullmatch(impl):
            out[(impl, mt.group(2), int(mt.group(1)))] = (tag, session_metrics(ent))
    if not out:
        raise LockError("プロファイルが 1 件も無い")
    return out


def load_cpu(judge_jsons):
    """adr1-judge/v1 の sessions から CPU/req（µs）を {(系統, セル, セッション): (cpu_us, pinned_cpu_us)} で返す。"""
    out = {}
    for f in judge_jsons:
        doc = pc._load_json(pc._read_capped(f, 256 << 20), "judge JSON")
        for r in doc.get("sessions") or []:
            if isinstance(r, dict) and isinstance(r.get("session"), int):
                out[(r.get("impl"), r.get("cell"), r["session"])] = (_num(r.get("cpu_us")), _num(r.get("pinned_cpu_us")))
    return out


def load_conns(judge_jsons, client_outs):
    """回ごとの接続数を {(系統, セル, セッション): conns} で返す。キーの作り方は profile_compare.load_rps と同じ（スイープはタグの通し番号）。"""
    out = {}
    for f in judge_jsons:
        doc = pc._load_json(pc._read_capped(f, 256 << 20), "judge JSON")
        for r in doc.get("sessions") or []:
            if isinstance(r, dict) and isinstance(r.get("session"), int):
                out[(r.get("impl"), r.get("cell"), r["session"])] = _num(r.get("conns"))
    for f in client_outs:
        for pt in sp.log_lines(f, "POINT"):
            if not isinstance(pt, dict) or pt.get("model", "closed") != "closed":
                continue
            cell = "%s-%s" % (pt.get("size"), pt.get("life"))
            mt = pc.TAG_PARSE.match(str(pt["profile_tag"])) if "profile_tag" in pt else None
            key = int(mt.group(1)) if mt else pt.get("round")
            out[(pt.get("impl"), cell, key)] = _num(pt.get("conns"))
    return out


def medians(rps):
    by = {}
    for (impl, cell, _), v in rps.items():
        by.setdefault((impl, cell), []).append(v)
    return {k: statistics.median(v) for k, v in by.items()}


def build_rows(prof, rps, cpu, ref_med, slow_factor, sig_lock, sig_ctxt, label, conns=None):
    """プロファイルと RPS の和集合の各回を 1 行にする。
    - 遅い回: RPS < 中央値 x slow_factor。中央値は ref_med（他の回の RPS）があればそれを、無ければ同じ入力の系統・セルの全回
    - signature: ロック待ち > sig_lock かつ自発的 ctxt/s > sig_ctxt。どちらかが欠けたら空欄"""
    own = medians(rps)
    rows = []
    for key in sorted(set(prof) | set(rps), key=lambda k: (k[1], k[2], k[0])):
        impl, cell, sess = key
        tag, m = prof.get(key, ("s%04d-%s" % (sess, cell), {"state": "no_profile"}))
        row = dict.fromkeys(COLUMNS)
        row.update(m, source=label, impl=impl, cell=cell, session=sess, profile_tag=tag, conns=(conns or {}).get(key))
        if key in rps:
            row["rps"] = rps[key]
            src, med = ("ref", ref_med.get((impl, cell))) if ref_med is not None else ("own", own.get((impl, cell)))
            row["median_src"] = src
            if med is not None:
                row["median_rps"] = med
                row["slow"] = int(rps[key] < med * slow_factor)
        cu = cpu.get(key)
        if cu:
            row["cpu_us_per_req"], row["pinned_cpu_us_per_req"] = cu
        lk, vc = row.get("lll_lock_wait_pct"), row.get("server_vol_ctxt_per_s")
        row["signature"] = None if lk is None or vc is None else int(lk > sig_lock and vc > sig_ctxt)
        rows.append(row)
    return rows


def summarize(rows, sig_ctxt):
    """系統・セルごとの数。
    - measured: シグネチャを決められた回（state=ok かつロック待ちと自発的 ctxt/s の両方がある）。unavailable はそれ以外の全回
    - ctxt_unavailable: 自発的 ctxt/s が欠けた回（state=ok でも task_ctxt が読めない回を含む）
    - slow_undetermined: RPS か中央値が無く、遅い回かどうかを決められない回（RPS を渡さなければ全回）
    - slow_vol_ctxt: 遅い回かつ自発的 ctxt/s > sig_ctxt（ロック待ちを使わない #1321 の「消えた」の数え方）"""
    out = {}
    for r in rows:
        e = out.setdefault((r["source"], r["impl"], r["cell"]), dict.fromkeys(SUMMARY_COLUMNS[3:], 0))
        e["sessions"] += 1
        ok = r["state"] == "ok" and r["signature"] is not None
        e["measured"] += ok
        e["unavailable"] += not ok
        e["ctxt_unavailable"] += r["server_vol_ctxt_per_s"] is None
        e["slow_undetermined"] += r["slow"] is None
        e["slow"] += r["slow"] == 1
        e["slow_signature"] += r["slow"] == 1 and r["signature"] == 1
        vc = r["server_vol_ctxt_per_s"]
        e["slow_vol_ctxt"] += r["slow"] == 1 and vc is not None and vc > sig_ctxt
        e["signature"] += r["signature"] == 1
        e["slow_unavailable"] += r["slow"] == 1 and r["signature"] is None
    return [dict(zip(SUMMARY_COLUMNS[:3], k), **v) for k, v in sorted(out.items())]


def to_csv(rows, columns, header=True, rename=None):
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator="\n")
    if header:
        w.writerow(columns)
    for r in rows:
        cells = []
        for c in columns:
            k = (rename or {}).get(c, c)
            v = r.get(k)
            cells.append("" if v is None else (round(v, ROUND_DIGITS[k]) if k in ROUND_DIGITS else v))
        w.writerow(cells)
    return buf.getvalue()


def run(ns):
    if not LABEL_RE.fullmatch(ns.label):
        raise LockError("--label は英数字・._- の 1〜40 文字")
    prof = load_input(ns.input)
    rps = pc.load_rps(ns.judge_json, ns.client_out) if (ns.judge_json or ns.client_out) else {}
    ref = medians(pc.load_rps(ns.ref_judge_json, ns.ref_client_out)) if (ns.ref_judge_json or ns.ref_client_out) else None
    rows = build_rows(prof, rps, load_cpu(ns.judge_json), ref, ns.slow_factor, ns.sig_lock_pct, ns.sig_vol_ctxt, ns.label,
                      load_conns(ns.judge_json, ns.client_out))
    if ns.format == "issue1313":
        if ns.slow_factor != 0.975 or not rps:
            raise LockError("--format issue1313 は RPS の入力と --slow-factor 0.975 で使う")
        rows = sorted(rows, key=lambda r: (r["session"], r["impl"]))
        text = to_csv(rows, COLUMNS_1313, not ns.no_header, {"slow_0975": "slow"})
    elif ns.format == "summary":
        text = to_csv(summarize(rows, ns.sig_vol_ctxt), SUMMARY_COLUMNS, not ns.no_header)
    else:
        text = to_csv(rows, COLUMNS, not ns.no_header)
    pc.leak_check(text)
    if ns.out:
        pc.write_new(ns.out, text)
    else:
        sys.stdout.write(text)


def main(argv):
    ap = argparse.ArgumentParser(prog="lock_profile.py", description="回ごとのロック待ち・futex・ctxt/s を CSV にする")
    ap.add_argument("--input", required=True, help="profile-pack の tar.gz か展開済みディレクトリ（1 つ）")
    ap.add_argument("--label", default="-", help="source 列に入れる名前（ブロック名など）")
    ap.add_argument("--judge-json", action="append", default=[])
    ap.add_argument("--client-out", action="append", default=[])
    ap.add_argument("--ref-judge-json", action="append", default=[], help="遅い回の中央値を他の回（同じ日の既定設定など）から取る")
    ap.add_argument("--ref-client-out", action="append", default=[])
    ap.add_argument("--slow-factor", type=float, default=SLOW_FACTOR)
    ap.add_argument("--sig-lock-pct", type=float, default=SIG_LOCK_PCT)
    ap.add_argument("--sig-vol-ctxt", type=float, default=SIG_VOL_CTXT)
    ap.add_argument("--format", choices=("rows", "summary", "issue1313"), default="rows")
    ap.add_argument("--no-header", action="store_true")
    ap.add_argument("--out", help="出力先（絶対パス・既存でないこと）。省略すると標準出力")
    ns = ap.parse_args(argv)
    if not (0 < ns.slow_factor <= 1) or not all(math.isfinite(x) and x >= 0 for x in (ns.sig_lock_pct, ns.sig_vol_ctxt)):
        ap.error("--slow-factor は (0, 1]、--sig-* は有限で 0 以上")
    try:
        run(ns)
    except (LockError, pc.CompareError, sp.ProfileError, OSError, ValueError, tarfile.TarError, EOFError) as e:
        print("エラー: %s" % sp.anon_text(e, 200), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

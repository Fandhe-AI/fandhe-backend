#!/usr/bin/env python3
"""速い回と遅い回のセッション別プロファイルを比べて匿名化した集計（Markdown・JSON）を作る（イシュー #1312）。
- 入力: RPS（`adr1-judge/v1` の JSON または client.out の `BL-POINT`）と、`profile-pack` の tar.gz か展開済みディレクトリ。
- 遅い回: 系統・セルごとの RPS 中央値 x slow_factor 未満。差は診断の手がかりで、原因の断定ではない。
- 終了コード: 0 成功 / 1 入力不正・匿名化検査の失敗・対応するプロファイル無し / 2 使い方の誤り
標準ライブラリのみ。VM・GCP には触らない。"""
import argparse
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
import session_profile as sp  # noqa: E402

SCHEMA = "profile-compare/v1"
SLOW_FACTOR = 0.975
TOP = 15
MIN_SHARE = 0.05
LOW_N = 3
MAX_JSON_BYTES = 8 << 20
MAX_FOLD_BYTES = 64 << 20
MAX_FOLD_RAW = 256 << 20
MAX_FOLD_LINES = 2_000_000
MAX_MEMBERS = 20000
MAX_TAR_BYTES = 1 << 30
MAX_RAW_TOTAL = 512 << 20  # 読み込んだプロファイルを保持する合計バイト数の上限
MAX_TAR_EXPANDED = 1 << 30  # tar の全メンバ（対象外を含む）の展開後サイズの合計の上限
MEMBER_RE = re.compile(r"^(s\d{4,}-[a-z0-9-]{1,40})/([a-z][a-z0-9-]{2,13})/(profile\.json|stacks\.folded\.gz)$")
TAG_PARSE = re.compile(r"^s(\d{4,})-([a-z0-9-]{1,40})$")
LEAK_RE = re.compile(sp.IP_PATTERN + r"|/home/|/Users/|/root/")
UNAVAIL = ("no_profile", "perf_unavailable", "fold_partial", "fold_unavailable", "fold_truncated")
OVERSIZE = object()
CLASSES = ("server", "kthread", "other", "idle")


class CompareError(Exception):
    pass


def _pos(x):
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and x > 0


def _load_json(raw, what):
    try:
        v = json.loads(raw)
    except ValueError:
        raise CompareError("%s が JSON として読めない" % what)
    if not isinstance(v, dict):
        raise CompareError("%s が JSON オブジェクトでない" % what)
    return v


def _check_file(path, cap):
    p = Path(path)
    if p.is_symlink() or not p.is_file():
        raise CompareError("入力が通常ファイルでない")
    if p.stat().st_size > cap:
        raise CompareError("入力が大きすぎる")
    return p


def _read_capped(path, cap):
    return _check_file(path, cap).read_bytes()


# --- RPS ----------------------------------------------------------------------------------


def _put(rps, impl, cell, session, v):
    """検証を通って登録できたら True を返す。"""
    if not _pos(v) or not isinstance(impl, str) or not sp.IMPL_RE.fullmatch(impl) or not isinstance(cell, str) \
            or not sp.TAG_RE.fullmatch(cell) or not isinstance(session, int) or isinstance(session, bool) or session < 0:
        return False
    k = (impl, cell, session)
    if k in rps:
        raise CompareError("同じ (系統, セル, セッション) の RPS が重複している: %s" % sp.anon_text(k))
    rps[k] = float(v)
    return True


def load_rps(judge_jsons, client_outs, profiled=None):
    """RPS の辞書を返す。profiled（set）を渡すと、採取ありの (系統, セル, セッション) を入れる。"""
    rps = {}
    for f in judge_jsons:
        doc = _load_json(_read_capped(f, 256 << 20), "judge JSON")
        if doc.get("schema") != "adr1-judge/v1" or not isinstance(doc.get("sessions"), list):
            raise CompareError("judge JSON が adr1-judge/v1 でない")
        for r in doc["sessions"]:
            if isinstance(r, dict):
                ok = _put(rps, r.get("impl"), r.get("cell"), r.get("session"), r.get("rps"))
                if ok and profiled is not None and r.get("profiled") is True:
                    profiled.add((r.get("impl"), r.get("cell"), r.get("session")))
    for f in client_outs:
        _check_file(f, 1 << 30)
        for pt in sp.log_lines(f, "POINT"):
            if isinstance(pt, dict) and pt.get("model", "closed") == "closed":
                cell = "%s-%s" % (pt.get("size"), pt.get("life"))
                key = pt.get("round")
                if "profile_tag" in pt:
                    # スイープの窓（baseline_2host.py の sweep_rounds）は round が共通。タグの通し番号をセッション番号にする
                    m = TAG_PARSE.match(str(pt["profile_tag"]))
                    if not m or m.group(2) != cell:
                        raise CompareError("POINT の profile_tag がセルと合わない: %s" % sp.anon_text(pt["profile_tag"], 60))
                    key = int(m.group(1))
                ok = _put(rps, pt.get("impl"), cell, key, pt.get("rps"))
                if ok and profiled is not None and pt.get("profiled") is True:
                    profiled.add((pt.get("impl"), cell, key))
    return rps


# --- プロファイルの読み込み -------------------------------------------------------------------


def _member_ok(name):
    parts = name.split("/")
    if name.startswith("/") or ".." in parts or "\\" in name or "\0" in name:
        raise CompareError("tar のメンバ名が不正")
    return MEMBER_RE.match(name)


class Raw(dict):
    """{(tag, impl): {ファイル名: bytes}}。保持した合計バイト数を total に持つ。"""
    total = 0


def _add(raw, tag, impl, fname, data):
    if isinstance(data, bytes):
        raw.total += len(data)
        if raw.total > MAX_RAW_TOTAL:
            raise CompareError("プロファイルの保持量が上限を超えた")
    ent = raw.setdefault((tag, impl), {})
    if fname in ent:
        raise CompareError("同じ (セッション, 系統) のプロファイルが重複している: %s" % sp.anon_text("%s/%s" % (tag, impl)))
    ent[fname] = data


def load_tar(path, raw):
    _check_file(path, MAX_TAR_BYTES)
    with tarfile.open(path, "r:gz") as tf:
        n = 0
        expanded = 0
        for m in tf:
            n += 1
            if n > MAX_MEMBERS:
                raise CompareError("tar のメンバ数が多すぎる")
            expanded += max(m.size, 0)  # 展開（読み飛ばし）の前にヘッダで数え、超えたらアーカイブ全体を拒否する
            if expanded > MAX_TAR_EXPANDED:
                raise CompareError("tar の展開後の合計サイズが上限を超えた")
            mt = _member_ok(m.name.rstrip("/") if m.isdir() else m.name)
            if m.isdir():
                continue
            if not m.isreg():
                raise CompareError("tar に通常ファイル以外のメンバがある")
            if not mt:
                continue
            tag, impl, fname = mt.groups()
            cap = MAX_FOLD_BYTES if fname.endswith(".gz") else MAX_JSON_BYTES
            data = OVERSIZE if m.size > cap else tf.extractfile(m).read()
            if data is OVERSIZE and not fname.endswith(".gz"):
                raise CompareError("tar の profile.json が大きすぎる")
            _add(raw, tag, impl, fname, data)


def load_dir(path, raw):
    root = Path(path)
    if root.is_symlink() or not root.is_dir():
        raise CompareError("--profile-dir がディレクトリでない")
    for sd in root.glob("*"):
        if sd.is_symlink():
            raise CompareError("プロファイルのセッションのディレクトリが symlink")
        if sd.is_dir():
            for idr in sd.glob("*"):
                if idr.is_symlink():
                    raise CompareError("プロファイルの系統のディレクトリが symlink")
    for f in sorted(root.glob("*/*/*")):
        rel = f.relative_to(root).as_posix()
        mt = MEMBER_RE.match(rel)
        if not mt:
            continue
        if f.is_symlink() or not f.is_file():
            raise CompareError("プロファイルのファイルが通常ファイルでない")
        tag, impl, fname = mt.groups()
        cap = MAX_FOLD_BYTES if fname.endswith(".gz") else MAX_JSON_BYTES
        if f.stat().st_size > cap:
            if not fname.endswith(".gz"):
                raise CompareError("profile.json が大きすぎる")
            _add(raw, tag, impl, fname, OVERSIZE)
        else:
            _add(raw, tag, impl, fname, f.read_bytes())


def read_folded(gz):
    """(leaf 数の辞書 {(class, sym): n}, 総数) を返す。上限超過・不正は None（呼び出し側が fold_truncated とする）。"""
    d = zlib.decompressobj(31)
    buf, raw_n, lines = b"", 0, 0
    leaf, total = {}, 0

    def eat(chunk):
        nonlocal lines, total
        for ln in chunk.split(b"\n"):
            if not ln:
                continue
            lines += 1
            if lines > MAX_FOLD_LINES:
                return False
            try:
                key, cnt = ln.decode("utf-8", "replace").rsplit(" ", 1)
                cnt = int(cnt)
            except ValueError:
                continue
            if cnt <= 0:
                continue
            parts = key.split(";")
            k = (parts[0], parts[-1])
            leaf[k] = leaf.get(k, 0) + cnt
            total += cnt
        return True
    data = gz
    try:
        while data:
            out = d.decompress(data, 1 << 20)
            raw_n += len(out)
            if raw_n > MAX_FOLD_RAW:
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
        if raw_n > MAX_FOLD_RAW:
            return None
        buf += out
    except zlib.error:
        return None
    if not d.eof or d.unused_data:
        return None
    if buf and not eat(buf):
        return None
    return leaf, total


def parse_session(ent):
    """プロファイル 1 件を読む。schema が違う・読めないときは None。"""
    pj = ent.get("profile.json")
    if not isinstance(pj, bytes):
        return None
    try:
        prof = json.loads(pj)
    except ValueError:
        return None
    if not isinstance(prof, dict) or prof.get("schema") != sp.SCHEMA:
        return None
    try:
        vmm = sp.vm_metrics(prof)
    except (TypeError, AttributeError, ValueError, KeyError):
        return None
    rec = {"state": None, "vm": vmm, "leaf": None, "total": 0, "kinds": {}, "kernel_pct": None}
    vm = prof.get("vm") if isinstance(prof.get("vm"), dict) else {}
    w = vm.get("window_s")
    tc = vm.get("task_ctxt")
    nv = tc.get("nonvoluntary") if isinstance(tc, dict) else None
    rec["vm"]["nv_ctxt_per_s"] = round(nv / w, 1) if isinstance(nv, (int, float)) and _pos(w) else None
    perf = prof.get("perf") if isinstance(prof.get("perf"), dict) else {}
    fold = prof.get("fold") if isinstance(prof.get("fold"), dict) else {}
    if perf.get("status") != "recorded":
        rec["state"] = "perf_unavailable"
    elif fold.get("status") == "partial":
        rec["state"] = "fold_partial"
    elif fold.get("status") != "ok":
        rec["state"] = "fold_unavailable"
    else:
        gz = ent.get("stacks.folded.gz")
        if gz is None:
            rec["state"] = "fold_unavailable"
        elif gz is OVERSIZE or (r := read_folded(gz)) is None or not r[1]:
            rec["state"] = "fold_truncated"
        else:
            rec["state"] = "ok"
            rec["leaf"], rec["total"] = r
            srv = prof.get("server") if isinstance(prof.get("server"), dict) else {}
            kp = srv.get("kernel_pct")
            rec["kernel_pct"] = float(kp) if isinstance(kp, (int, float)) and not isinstance(kp, bool) and math.isfinite(kp) else None
            for t in prof.get("top_self") or []:
                if isinstance(t, dict) and isinstance(t.get("sym"), str) and t.get("kind") in ("kernel", "user"):
                    rec["kinds"][(t.get("class"), t["sym"])] = t["kind"]
    return rec


def load_profiles(tars, dirs):
    raw = Raw()
    for t in tars:
        load_tar(t, raw)
    for d in dirs:
        load_dir(d, raw)
    out = {}
    for (tag, impl), ent in raw.items():
        m = TAG_PARSE.match(tag)
        rec = parse_session(ent)
        if m and rec and sp.IMPL_RE.fullmatch(impl):
            out[(impl, m.group(2), int(m.group(1)))] = rec
    return out


# --- 集計 --------------------------------------------------------------------------------


def _med(v):
    v = [x for x in v if x is not None]
    return round(statistics.median(v), 4) if v else None


def class_shares(rec):
    t = rec["total"]
    cs = {c: 0 for c in CLASSES}
    for (c, _), n in rec["leaf"].items():
        cs[c] = cs.get(c, 0) + n
    out = {c: 100.0 * cs.get(c, 0) / t for c in CLASSES}
    kp = rec["kernel_pct"]
    out["server-kernel"] = out["server"] * kp / 100.0 if kp is not None else None
    out["server-user"] = out["server"] * (100.0 - kp) / 100.0 if kp is not None else None
    return out


VM_ROWS = (("steal_rate", "steal", "% (固定コア)", 100), ("softirq_rate", "softirq", "% (固定コア)", 100),
           ("irq_rate", "irq", "% (固定コア)", 100), ("ctxt_per_s", "ctxt/s", "/s", 1),
           ("nic_irq_pinned_frac", "NIC 割り込みの固定コア割合", "%", 100), ("net_rx_pinned_per_s", "NET_RX（固定コア）", "/s", 1),
           ("nv_ctxt_per_s", "サーバの nonvoluntary ctxt/s", "/s", 1))


def _row(kind, name, unit, fast, slow, sym_kind=None):
    f, s = _med(fast), _med(slow)
    return {"kind": kind, "name": sp.anon_text(name, 100), "sym_kind": sym_kind, "unit": unit, "fast": f, "slow": s,
            "n_fast": sum(x is not None for x in fast), "n_slow": sum(x is not None for x in slow),
            "delta": round(s - f, 4) if f is not None and s is not None else None}


def build_rows(fast, slow, top, min_share):
    rows = []
    ff = [r for r in fast if r["state"] == "ok"]
    sf = [r for r in slow if r["state"] == "ok"]
    if ff and sf:
        fc, scs = [class_shares(r) for r in ff], [class_shares(r) for r in sf]
        for c in CLASSES + ("server-kernel", "server-user"):
            rows.append(_row("class", c, "% (全サンプル)", [x[c] for x in fc], [x[c] for x in scs]))
        kinds = {}
        for r in ff + sf:
            for k, v in r["kinds"].items():
                kinds.setdefault(k, v)
        keys = {k for r in ff + sf for k in r["leaf"] if k[0] != "idle"}
        fr = []
        for k in keys:
            fv = [100.0 * r["leaf"].get(k, 0) / r["total"] for r in ff]
            sv = [100.0 * r["leaf"].get(k, 0) / r["total"] for r in sf]
            a, b = _med(fv), _med(sv)
            if max(a, b) >= min_share:
                fr.append((abs(b - a), k, fv, sv))
        fr.sort(key=lambda x: (-x[0], x[1]))
        for _, k, fv, sv in fr[:top]:
            rows.append(_row("function", "%s:%s" % k, "% (全サンプル)", fv, sv, kinds.get(k, "?")))
    for key, name, unit, mul in VM_ROWS:
        def vals(g):
            return [r["vm"][key] * mul if isinstance(r["vm"].get(key), (int, float)) and math.isfinite(r["vm"][key]) else None for r in g]
        rows.append(_row("vm", name, unit, vals(fast), vals(slow)))
    return rows


def compare(rps, profiles, slow_factor, top, min_share, profiled=frozenset()):
    cells = {}
    for (impl, cell, sess), v in rps.items():
        cells.setdefault(cell, {}).setdefault(impl, {})[sess] = v
    # 採取ありの回は perf の負荷で系統的に遅くなる。採取あり・なしが混ざる (系統, セル) は採取ありの回だけで中央値と閾値を出す
    mixed = set()
    for cell, per in cells.items():
        for impl, ses in per.items():
            on = {s: v for s, v in ses.items() if (impl, cell, s) in profiled}
            if on and len(on) < len(ses):
                per[impl] = on
                mixed.add((impl, cell))
    used = set()
    out_cells = []
    for cell in sorted(cells):
        impls, slow_by = [], {}
        for impl in sorted(cells[cell]):
            ses = cells[cell][impl]
            med = statistics.median(ses.values())
            thr = med * slow_factor
            slow_ids = sorted(s for s, v in ses.items() if v < thr)
            slow_by[impl] = set(slow_ids)
            groups = {"fast": [], "slow": []}
            unav = {k: 0 for k in UNAVAIL}
            for s in sorted(ses):
                rec = profiles.get((impl, cell, s))
                if rec is None:
                    unav["no_profile"] += 1
                    continue
                used.add((impl, cell, s))
                if rec["state"] != "ok":
                    unav[rec["state"]] += 1
                groups["slow" if s in slow_by[impl] else "fast"].append(rec)
            nf, ns = len(groups["fast"]), len(groups["slow"])
            insuf = nf == 0 or ns == 0
            # CPU の比較は解析できた (state == ok) 標本の数で判定する。片群が全件未取得なら CPU 行は出せない
            cpu_insuf = (not insuf) and (not any(r["state"] == "ok" for r in groups["fast"]) or not any(r["state"] == "ok" for r in groups["slow"]))
            impls.append({
                "impl": impl, "sessions": len(ses), "median_rps": round(med, 2), "threshold_rps": round(thr, 2), "slow_sessions": slow_ids,
                "n_fast": len(ses) - len(slow_ids), "n_slow": len(slow_ids),
                "n_prof_fast": sum(r["state"] == "ok" for r in groups["fast"]), "n_prof_slow": sum(r["state"] == "ok" for r in groups["slow"]),
                "n_vm_fast": sum(any(x is not None for x in r["vm"].values()) for r in groups["fast"]),
                "n_vm_slow": sum(any(x is not None for x in r["vm"].values()) for r in groups["slow"]),
                "profiled_only": (impl, cell) in mixed,
                "unavailable": unav, "status": "insufficient" if (insuf or cpu_insuf) else "ok", "cpu_insufficient": cpu_insuf, "low_n": (not insuf) and (not cpu_insuf) and min(sum(r["state"] == "ok" for r in groups["fast"]), sum(r["state"] == "ok" for r in groups["slow"])) < LOW_N,
                "rows": [] if insuf else build_rows(groups["fast"], groups["slow"], top, min_share)})
            # VM 指標は項目ごとの有限な標本数で低標本を判定する（steal だけ少ない場合を見逃さない）
            impls[-1]["low_n_vm"] = [r["name"] for r in impls[-1]["rows"] if r["kind"] == "vm" and min(r["n_fast"], r["n_slow"]) < LOW_N]
        common = set.intersection(*[set(cells[cell][i]) for i in cells[cell]]) if len(cells[cell]) >= 2 else set()
        co = sorted(s for s in common if all(s in slow_by[i] for i in slow_by))
        out_cells.append({"cell": cell, "co_slow_sessions": co, "impls": impls})
    if not used:
        raise CompareError("RPS の記録に対応するプロファイルが 1 件も無い")
    return {"schema": SCHEMA, "params": {"slow_factor": slow_factor, "top": top, "min_share": min_share},
            "orphan_profiles": len(set(profiles) - used), "cells": out_cells}


# --- 出力 --------------------------------------------------------------------------------


def _fmt(v):
    return "-" if v is None else ("%.3f" % v if abs(v) < 1000 else "%.1f" % v)


def _esc(s):
    return re.sub(r"[|`\r\n\\]", "_", s)


def render_md(doc):
    L = ["# 速い回と遅い回のプロファイル比較（%s）" % SCHEMA, "",
         "> 遅い回 = 系統・セルごとの RPS 中央値 x %s 未満。差は診断の手がかりで、原因の断定ではない。" % doc["params"]["slow_factor"], ""]
    for c in doc["cells"]:
        for i in c["impls"]:
            L += ["## %s / %s" % (c["cell"], i["impl"]), "",
                  "- 全 %d 回（速い %d・遅い %d）、RPS 中央値 %s、閾値 %s、遅い回: %s" % (
                      i["sessions"], i["n_fast"], i["n_slow"], i["median_rps"], i["threshold_rps"], i["slow_sessions"] or "なし"),
                  "- 使えたプロファイル: 速い %d・遅い %d、VM 指標: 速い %d・遅い %d、未取得: %s" % (
                      i["n_prof_fast"], i["n_prof_slow"], i["n_vm_fast"], i["n_vm_slow"],
                      ", ".join("%s=%d" % kv for kv in i["unavailable"].items() if kv[1]) or "なし")]
            if i["profiled_only"]:
                L.append("- 警告: 採取ありと採取なしの回が混ざるため、中央値・閾値は採取ありの回だけで計算した")
            if i["status"] == "insufficient":
                if not i["cpu_insufficient"]:
                    L += ["- 速い回か遅い回のプロファイルが 0 件のため比較できない（insufficient）", ""]
                    continue
                L.append("- 不足（insufficient）: 速い回か遅い回の解析できたプロファイルが 0 件のため、CPU の比較行は出さない（VM 指標のみ）")
            if i["low_n"]:
                L.append("- 注意: 片方の群が %d 件未満（低標本）" % LOW_N)
            if i["low_n_vm"]:
                L.append("- 注意: VM 指標の標本が %d 件未満（低標本）の項目: %s" % (LOW_N, ", ".join(_esc(x) for x in i["low_n_vm"])))
            L += ["", "| 種別 | 項目 | 速い回 | 遅い回 | 差（遅い - 速い） |", "|---|---|---|---|---|"]
            for r in i["rows"]:
                nm = _esc(r["name"]) + (" (%s)" % r["sym_kind"] if r["sym_kind"] else "")
                L.append("| %s | %s [%s] | %s | %s | %s |" % (r["kind"], nm, _esc(r["unit"]), _fmt(r["fast"]), _fmt(r["slow"]), _fmt(r["delta"])))
            L.append("")
        L += ["セル %s で全系統が遅いセッション: %s" % (c["cell"], c["co_slow_sessions"] or "なし"), ""]
    L.append("RPS 記録に対応しないプロファイル: %d" % doc["orphan_profiles"])
    return "\n".join(L) + "\n"


def leak_check(*texts):
    for t in texts:
        if LEAK_RE.search(t):
            raise CompareError("匿名化検査に失敗（IPv4 またはホームのパスが残っている）。出力しない")


def check_out(path):
    p = Path(path)
    if not p.is_absolute() or ".." in p.parts:
        raise CompareError("出力先は絶対パス・`..` なしであること")
    if os.path.lexists(p):
        raise CompareError("出力先が既にある")
    return p


def write_new(path, text):
    p = check_out(path)
    fd = os.open(str(p), os.O_CREAT | os.O_EXCL | os.O_WRONLY | getattr(os, "O_NOFOLLOW", 0), 0o644)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)


def run(ns):
    profiled = set()
    rps = load_rps(ns.judge_json, ns.client_out, profiled)
    if not rps:
        raise CompareError("RPS の記録が無い")
    doc = sp.anon_walk(compare(rps, load_profiles(ns.profile_tar, ns.profile_dir), ns.slow_factor, ns.top, ns.min_share, profiled))
    js = json.dumps(doc, indent=1, ensure_ascii=False) + "\n"
    md = render_md(doc)
    leak_check(js, md)
    if ns.out_json and ns.out_md and os.path.normpath(ns.out_json) == os.path.normpath(ns.out_md):
        raise CompareError("--out-json と --out-md が同じパス")
    for o in (ns.out_json, ns.out_md):
        if o:
            check_out(o)
    if ns.out_json:
        write_new(ns.out_json, js)
    if ns.out_md:
        write_new(ns.out_md, md)
    sys.stdout.write(md if ns.md else js)


def main(argv):
    ap = argparse.ArgumentParser(prog="profile_compare.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("compare", help="速い回と遅い回のプロファイルを比べる")
    c.add_argument("--judge-json", action="append", default=[])
    c.add_argument("--client-out", action="append", default=[])
    c.add_argument("--profile-tar", action="append", default=[])
    c.add_argument("--profile-dir", action="append", default=[])
    c.add_argument("--slow-factor", type=float, default=SLOW_FACTOR)
    c.add_argument("--top", type=int, default=TOP)
    c.add_argument("--min-share", type=float, default=MIN_SHARE)
    c.add_argument("--out-json")
    c.add_argument("--out-md")
    c.add_argument("--md", action="store_true", help="Markdown を標準出力へ出す（既定は JSON）")
    ns = ap.parse_args(argv)
    if not (ns.judge_json or ns.client_out) or not (ns.profile_tar or ns.profile_dir):
        ap.error("RPS（--judge-json か --client-out）とプロファイル（--profile-tar か --profile-dir）が要る")
    if not (0 < ns.slow_factor <= 1) or ns.top < 1 or not math.isfinite(ns.min_share) or ns.min_share < 0:
        ap.error("--slow-factor は (0, 1]、--top は 1 以上、--min-share は有限で 0 以上")
    try:
        run(ns)
    except (CompareError, sp.ProfileError, OSError, ValueError, tarfile.TarError, EOFError) as e:
        print("エラー: %s" % sp.anon_text(e, 200), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""結果 JSON（fandhe-bench-result）の検証本体。入口は benches/validate-result.sh。

- 終了コード: 0 妥当 / 1 不正（スキーマ・意味・サイズ・未知の版）/ 2 使い方の誤り
- スキーマは major ごとのローカルファイルだけを使い、リモート $ref は取得しない。
- 注意: このディレクトリへ標準ライブラリ・jsonschema と同名の .py を置かない。
"""
import json
import operator
import re
import sys
from pathlib import Path

MAX_BYTES = 2 * 1024 * 1024
SCHEMA_DIR = Path(__file__).resolve().parent.parent / "schema"
OPS = {"ge": operator.ge, "lt": operator.lt, "eq": operator.eq}


def _no_remote(uri):
    raise LookupError("リモート参照は許可しない: " + uri)


def load_validator(major):
    from jsonschema import Draft202012Validator
    from referencing import Registry

    path = SCHEMA_DIR / ("bench-result-v%s.schema.json" % major)
    if not path.is_file():
        return None
    schema = json.loads(path.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema, registry=Registry(retrieve=_no_remote))


def semantic_errors(doc):
    errs = []
    cases = doc.get("cases", [])
    tnames = [t.get("name") for t in doc.get("targets", [])]
    for n in sorted({x for x in tnames if tnames.count(x) > 1}, key=str):
        errs.append("targets[].name が重複: %s" % n)
    targets = set(tnames)
    ids = [c.get("id") for c in cases]
    for i in sorted({x for x in ids if ids.count(x) > 1}):
        errs.append("cases[].id が重複: %s" % i)
    by_id = {c.get("id"): c for c in cases}
    for c in cases:
        cid = c.get("id")
        if c.get("target") not in targets:
            errs.append("case %s: target %r が targets[].name に無い" % (cid, c.get("target")))
        conds = c.get("saturation", {}).get("conditions", {})
        unmet = set()
        for key, cd in conds.items():
            v, t, op, met = cd.get("value"), cd.get("threshold"), cd.get("op"), cd.get("met")
            if v is not None and op in OPS and isinstance(v, (int, float)) and isinstance(t, (int, float)):
                if OPS[op](v, t) != met:
                    errs.append("case %s: 条件 %s の met=%s が value=%s %s threshold=%s と食い違う" % (cid, key, met, v, op, t))
            if met is False:
                unmet.add(key)
            if key == "errors" and v is not None and isinstance(v, (int, float)):
                parts = (cd.get("non_2xx"), cd.get("conn_errors"))
                if all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in parts) and v != sum(parts):
                    errs.append("case %s: errors.value=%s が non_2xx + conn_errors=%s と一致しない" % (cid, v, sum(parts)))
        sat = c.get("saturation", {})
        if sat.get("status") == "saturated" and sat.get("unsaturated_reasons"):
            errs.append("case %s: saturated なのに unsaturated_reasons が非空" % cid)
        if sat.get("status") == "unsaturated" and set(sat.get("unsaturated_reasons", [])) != unmet:
            errs.append("case %s: unsaturated_reasons が met=false の条件集合と一致しない" % cid)
        if c.get("metric") == "M1p":
            ld0 = c.get("load") or {}
            if ld0.get("model") != "open" or not isinstance(ld0.get("rate_rps"), (int, float)):
                errs.append("case %s: M1p は load.model=open かつ load.rate_rps が必須" % cid)
        if c.get("metric") == "M1p" and isinstance(c.get("result"), dict):
            ref = by_id.get(c["result"].get("reference_case"))
            if ref is None or ref.get("metric") != "M1" or ref.get("saturation", {}).get("status") != "saturated":
                errs.append("case %s: reference_case が saturated の M1 ケースを指さない" % cid)
            else:
                res = c["result"]
                if ref.get("target") != c.get("target") or ref.get("axes") != c.get("axes"):
                    errs.append("case %s: reference_case と target・axes が一致しない" % cid)
                base, frac, tr = (ref.get("result") or {}).get("rps"), res.get("load_fraction"), res.get("target_rate_rps")
                if all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in (base, frac, tr)):
                    if abs(tr - base * frac) > max(1.0, 0.01 * base * frac):
                        errs.append("case %s: target_rate_rps=%s が基準 RPS %s × load_fraction %s と整合しない" % (cid, tr, base, frac))
            ld_rate = (c.get("load") or {}).get("rate_rps")
            tr2 = c["result"].get("target_rate_rps")
            if all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in (ld_rate, tr2)) and ld_rate != tr2:
                errs.append("case %s: load.rate_rps=%s が result.target_rate_rps=%s と一致しない" % (cid, ld_rate, tr2))
        if c.get("metric") == "M2" and isinstance(c.get("result"), dict):
            rd, ld = c["result"].get("pipeline_depth"), (c.get("load") or {}).get("pipeline_depth")
            if rd is not None and rd != ld:
                errs.append("case %s: result.pipeline_depth=%s が load.pipeline_depth=%s と一致しない" % (cid, rd, ld))
    return errs


def _reject_constant(name):
    # JSON 仕様外の NaN / Infinity / -Infinity を不正として扱う
    raise ValueError("JSON 仕様外の定数 %s" % name)


def _parse_float(text):
    # 1e999 のような指数表記のオーバーフローで非有限値になる数を不正として扱う
    v = float(text)
    if v in (float("inf"), float("-inf")):
        raise ValueError("非有限の数値 %s" % text[:40])
    return v


def _no_dup_keys(pairs):
    # json.loads は重複キーを後勝ちで黙って受理するため、不正として弾く
    d = {}
    for k, v in pairs:
        if k in d:
            raise ValueError("重複キー %r" % k)
        d[k] = v
    return d


def validate_file(path):
    p = Path(path)
    if not p.is_file():
        print("%s: ファイルが無い" % path, file=sys.stderr)
        return 2
    if p.stat().st_size > MAX_BYTES:
        print("%s: 不正: %d バイト超（上限 %d）" % (path, p.stat().st_size, MAX_BYTES))
        return 1
    try:
        doc = json.loads(p.read_text(encoding="utf-8"), parse_constant=_reject_constant, parse_float=_parse_float,
                         object_pairs_hook=_no_dup_keys)
    except (ValueError, UnicodeDecodeError) as e:
        print("%s: 不正: JSON として読めない (%s)" % (path, e))
        return 1
    ver = doc.get("schema_version") if isinstance(doc, dict) else None
    m = re.fullmatch(r"([0-9]+)\.[0-9]+", ver) if isinstance(ver, str) else None
    if not m:
        print("%s: 不正: schema_version が major.minor 形式でない" % path)
        return 1
    validator = load_validator(m.group(1))
    if validator is None:
        print("%s: 不正: 未知の major 版 %s" % (path, m.group(1)))
        return 1
    errs = ["%s: %s" % ("/".join(str(x) for x in e.absolute_path) or "(root)", e.message[:300])
            for e in sorted(validator.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path)))]
    if not errs:
        errs = semantic_errors(doc)
    if errs:
        print("%s: 不正" % path)
        for e in errs:
            print("  - " + e)
        return 1
    print("%s: OK" % path)
    return 0


def main(argv):
    if not argv:
        print("usage: validate_result.py <result.json>...", file=sys.stderr)
        return 2
    rc = 0
    for f in argv:
        r = validate_file(f)
        rc = max(rc, r) if r != 2 else 2
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

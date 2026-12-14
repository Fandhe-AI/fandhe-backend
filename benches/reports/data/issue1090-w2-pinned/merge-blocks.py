#!/usr/bin/env python3
"""同じ VM 組・同じ CPU 固定・同じ系統で続けて回した 2 つ以上の run-dir を、完了したペアだけ連結して 1 つの run-dir にする。
#1090 の w2 CPU 固定（0,1）の解析だけに使った臨時の道具（aa-mde.sh の正式な手順ではない）。
使い方: python3 merge-blocks.py <新しい出力 dir> <run-dir 1> <run-dir 2> ...
その後: bash benches/aa-mde.sh analyze --run-dir <出力 dir> --out <json>"""
import json, sys, os, shutil
out, rds = sys.argv[1], sys.argv[2:]
os.makedirs(out)
sess, order, base, metas = [], [], 0, []
for rd in rds:
    m = json.load(open(os.path.join(rd, "meta.json")))
    m["schedule"] = json.load(open(os.path.join(rd, "schedule.json"))); metas.append(m)
    arms = m["harness"]["arms"]
    ss = [json.loads(l) for l in open(os.path.join(rd, "sessions.jsonl"))]
    by_pair = {}
    for o in m["schedule"]["order"]:
        by_pair.setdefault(o["pair"], []).append(o["index"])
    have = {s["order_index"] for s in ss}
    keep = sorted(i for p, idx in by_pair.items() if len(idx) == len(arms) and all(i in have for i in idx) for i in idx)
    remap = {i: base + k for k, i in enumerate(keep)}
    for s in sorted(ss, key=lambda s: s["order_index"]):
        if s["order_index"] in remap:
            s["order_index"] = s["session"] = remap[s["order_index"]]; sess.append(s)
    for o in m["schedule"]["order"]:
        if o["index"] in remap:
            order.append(dict(o, index=remap[o["index"]], pair=o["pair"] + base // len(arms)))
    print(rd, "kept", len(keep), "of", len(ss), file=sys.stderr)
    base += len(keep)
m = metas[0]
assert all(x["environment"]["binary_sha256_by_arm"] == m["environment"]["binary_sha256_by_arm"] for x in metas)
m["harness"]["seed"] = "+".join(x["harness"]["seed"] for x in metas)
m["harness"]["sessions_per_arm"] = base // len(m["harness"]["arms"])
# 静穏未達（BLOCKED）の件数は各ブロックの blocked.jsonl の行数（なければ meta の値）を合算し、
# blocked.jsonl も連結して残す（analyze は blocked.jsonl の行数で meta の値を上書きするため）。
blocked_lines = []
blocked_total = 0
for rd, x in zip(rds, metas):
    bp = os.path.join(rd, "blocked.jsonl")
    lines = [l for l in open(bp).read().splitlines() if l.strip()] if os.path.exists(bp) else []
    n = len(lines) if lines else x["harness"].get("blocked_events", 0)
    # blocked.jsonl がなく meta の件数だけあるブロックは、件数分の印の行で埋めて analyze の再計数とずれないようにする
    blocked_lines += lines or ['{"note": "meta のみの記録"}'] * n
    blocked_total += n
m["harness"]["blocked_events"] = blocked_total
m["harness"]["merged_blocks"] = len(metas)
m["schedule"]["order"] = order
sch = m.pop("schedule")
json.dump(m, open(os.path.join(out, "meta.json"), "w"), indent=2, sort_keys=True)
json.dump(sch, open(os.path.join(out, "schedule.json"), "w"), indent=2, sort_keys=True)
if blocked_lines:
    with open(os.path.join(out, "blocked.jsonl"), "w") as f:
        f.write("\n".join(blocked_lines) + "\n")
os.makedirs(os.path.join(out, "bin"))
with open(os.path.join(out, "sessions.jsonl"), "w") as f:
    for s in sess: f.write(json.dumps(s, sort_keys=True) + "\n")

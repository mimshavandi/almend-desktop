#!/usr/bin/env python3
"""Before/after of the artifact pilot: the 2026-12-17 baseline (runs.csv) against a new run.

Usage: before_after.py <baseline runs.csv> <out dir> <model>=<run dir> ...
Each run dir holds `trajectories.jsonl` from `dn eval artifacts --trajectories`. Writes
`before_after.md`, `before_after.json` and `runs.csv`. Standard library only. Passes are
compared on the same rounds (run_idx) both sides have, so a shorter baseline is not penalised.
"""
import collections, csv, json, math, statistics, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "autofa-pilot-20261217" / "tools"))
from summarize import MECHANISMS

def wilson(k, n):
    if n == 0:
        return (0.0, 0.0)
    z, p = 1.96, k / n
    d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return (round(100 * (c - h), 1), round(100 * (c + h), 1))

def pct(k, n):
    return f"{k}/{n} ({100*k/n:.0f}%, {wilson(k,n)[0]}–{wilson(k,n)[1]})" if n else "–"

def main(base_csv, out, specs):
    out = Path(out); out.mkdir(parents=True, exist_ok=True)
    base = collections.defaultdict(list)
    for r in csv.DictReader(open(base_csv)):
        base[r["model"]].append({**r, "run": int(r["run"]), "pass": int(r["pass"])})
    res, rows, md = {}, [], ["# Artifact pilot, before and after", ""]
    for spec in specs:
        name, d = spec.split("=", 1)
        new = []
        for line in open(Path(d) / "trajectories.jsonl"):
            r = json.loads(line); a = r["almend"]
            usage_in, usage_out = a.get("input_tokens", 0), a.get("output_tokens", 0)
            mech = [k for k, t in MECHANISMS.items() if t(a["log"], a["stop"])]
            new.append({"task": r["task_id"], "run": r["run_idx"], "pass": int(a["pass"]), "stop": a["stop"],
                        "steps": a["steps"], "in": usage_in, "out": usage_out, "wall_ms": a.get("wall_ms", 0.0),
                        "mech": mech, "skills": [c["skill"] for c in a["log"] if c.get("skill")]})
            rows.append([name, r["task_id"], r["run_idx"], int(a["pass"]), a["stop"], a["steps"], usage_in, usage_out,
                         round(a.get("wall_ms", 0.0)), ";".join(mech), ";".join(new[-1]["skills"])])
        old = base[name]
        per_task = collections.Counter(r["task"] for r in new)
        done = min(per_task.values()) if len(per_task) == 10 else 0  # complete rounds in the new run
        rounds = min(max(r["run"] for r in old) + 1, done)
        o = [r for r in old if r["run"] < rounds]; n = [r for r in new if r["run"] < rounds]
        res[name] = {"rounds": rounds, "before": [sum(r["pass"] for r in o), len(o)], "after": [sum(r["pass"] for r in n), len(n)],
                     "after_all": [sum(r["pass"] for r in new), len(new)]}
        md += [f"## {name} (same {rounds} rounds, 10 tasks each)", "",
               f"- before: {pct(*res[name]['before'])}", f"- after: {pct(*res[name]['after'])}"]
        if len(new) != len(n):
            md.append(f"- after, all {len(new)} runs: {pct(*res[name]['after_all'])}")
        md += ["", "| task | before | after |", "|---|---|---|"]
        tasks = sorted({r["task"] for r in n})
        for t in tasks:
            bo = [r["pass"] for r in o if r["task"] == t]; af = [r["pass"] for r in n if r["task"] == t]
            md.append(f"| {t} | {sum(bo)}/{len(bo)} | {sum(af)}/{len(af)} |")
        stops_b = collections.Counter(r["stop"] for r in o); stops_a = collections.Counter(r["stop"] for r in n)
        md += ["", "| stop | before | after |", "|---|---|---|"]
        for s in sorted(set(stops_b) | set(stops_a)):
            md.append(f"| {s} | {stops_b[s]} | {stops_a[s]} |")
        mb = collections.Counter(m for r in o for m in r["known_mechanisms"].split(";") if m)
        ma = collections.Counter(m for r in n for m in r["mech"])
        md += ["", "| mechanism (runs showing it) | before | after |", "|---|---|---|"]
        for m in MECHANISMS:
            md.append(f"| {m} | {mb[m]} | {ma[m]} |")
        if new:
            md += ["", f"After, per run: median {statistics.median(r['in'] + r['out'] for r in new):.0f} tokens "
                   f"(in+out), median wall time {statistics.median(r['wall_ms'] for r in new)/1000:.1f} s, "
                   f"median {statistics.median(r['steps'] for r in new):.0f} steps. Before: not recorded."]
        md.append("")
    (out / "before_after.md").write_text("\n".join(md) + "\n")
    (out / "before_after.json").write_text(json.dumps(res, indent=1) + "\n")
    with open(out / "runs.csv", "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["model", "task", "run", "pass", "stop", "steps", "input_tokens", "output_tokens", "wall_ms", "known_mechanisms", "skills"])
        w.writerows(rows)
    print("\n".join(md))

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3:])

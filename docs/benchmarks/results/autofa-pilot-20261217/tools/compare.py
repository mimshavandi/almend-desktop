#!/usr/bin/env python3
"""Write runs.csv and classification.md: each run's pass, stop and known mechanisms, and how AutoFA's
taxonomy labels line up with them. Usage: compare.py <out dir> <name>=<run dir>:<classification jsonl> ..."""
import collections, csv, json, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from summarize import MECHANISMS, load

def main(out, specs):
    out = Path(out); out.mkdir(parents=True, exist_ok=True)
    rows, cross, labels, totals = [], collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter), {}
    for spec in specs:
        name, rest = spec.split("=", 1)
        rundir, cls = rest.split(":", 1)
        runs = load(Path(rundir) / "trajectories.jsonl")
        byid = {(r["task"], r["run"]): r for r in runs}
        for r in runs:
            mech = [k for k, t in MECHANISMS.items() if t(r["log"], r["stop"])]
            r["mech"] = mech
            rows.append([name, r["task"], r["run"], int(r["pass"]), r["stop"], r["steps"], ";".join(mech)])
        n_ok = n_err = 0
        for line in open(cls):
            c = json.loads(line)
            if not c.get("incident_id"):
                n_err += 1
                continue
            parts = c["incident_id"].split(":")
            key = (parts[-2], int(parts[-1]))
            run = byid.get(key)
            if c.get("status") != "ok" or run is None:
                n_err += 1
                continue
            n_ok += 1
            code = c.get("selected_code") or "none"
            labels[name][f"{code} ({c.get('decision')})"] += 1
            for m in run["mech"] or ["no_known_mechanism"]:
                cross[m][code] += 1
        totals[name] = (n_ok, n_err)
    with open(out / "runs.csv", "w", newline="") as f:
        w = csv.writer(f); w.writerow(["model", "task", "run", "pass", "stop", "steps", "known_mechanisms"]); w.writerows(rows)
    L = ["# AutoFA taxonomy classification against the hand-made mechanism labels", ""]
    for name, (ok, err) in totals.items():
        L += [f"## {name}: {ok} classified, {err} not", ""]
        for k, v in labels[name].most_common():
            L.append(f"- {v} × {k}")
        L.append("")
    L += ["## Known mechanism (rows) against AutoFA's code (columns), failed runs that were classified", ""]
    codes = sorted({c for m in cross.values() for c in m})
    L += ["| mechanism | " + " | ".join(codes) + " |", "|---|" + "---|" * len(codes)]
    for m, cc in sorted(cross.items()):
        L.append(f"| {m} | " + " | ".join(str(cc.get(c, 0)) for c in codes) + " |")
    (out / "classification.md").write_text("\n".join(L) + "\n")
    print("\n".join(L))

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])

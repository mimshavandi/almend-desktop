#!/usr/bin/env python3
"""Summaries of the artifact pilot runs: pass rates, stops and the known failure mechanisms.

Reads `<dir>/trajectories.jsonl` for each run directory given, writes `summary.json` and
`summary.md` to the output directory. Standard library only. The mechanism labels are plain
string rules over each run's tool-call log: the hand-made baseline that AutoFA's findings are
compared with.
"""
import collections
import json
import re
import sys
from pathlib import Path

TOOLS = {"artifact_create", "artifact_update", "artifact_rewrite", "artifact_guide"}

# name: (description, test over one run's log and stop)
def missing_fields(log, stop):
    return any(not c["ok"] and "missing `" in c["output"] for c in log)

def extra_or_conflicting_fields(log, stop):
    return any(
        not c["ok"]
        and (
            "leave out `" in c["output"]
            or "not both" in c["output"]
            or "is given as `doc` only" in c["output"]
            or "unknown" in c["output"]
        )
        for c in log
    )

def tool_name_as_title(log, stop):
    return any(
        c["name"] == "artifact_create"
        and isinstance(c["arguments"], dict)
        and str(c["arguments"].get("title", "")).strip().lower() in TOOLS
        for c in log
    )

def guide_name_is_a_tool(log, stop):
    return any(
        c["name"] == "artifact_guide"
        and isinstance(c["arguments"], dict)
        and str(c["arguments"].get("name", "")) in TOOLS
        for c in log
    )

def unknown_guide(log, stop):
    return any(not c["ok"] and "There is no guide called" in c["output"] for c in log)

def wrong_artifact_id(log, stop):
    return any(
        not c["ok"] and ("not an artifact id" in c["output"] or "artifact ID not found" in c["output"])
        for c in log
    )

def retry_loop_to_stop(log, stop):
    return stop in ("repeated_call", "tool_errors")

MECHANISMS = {
    "missing_fields": missing_fields,
    "extra_or_conflicting_fields": extra_or_conflicting_fields,
    "tool_name_as_title": tool_name_as_title,
    "guide_name_is_a_tool_name": guide_name_is_a_tool,
    "unknown_guide_name": unknown_guide,
    "wrong_artifact_id": wrong_artifact_id,
    "retry_loop_to_stop": retry_loop_to_stop,
}


def load(path):
    runs = []
    for line in open(path):
        r = json.loads(line)
        a = r["almend"]
        runs.append(
            {
                "task": r["task_id"],
                "run": r["run_idx"],
                "model": r["model"],
                "pass": a["pass"],
                "stop": a["stop"],
                "steps": a["steps"],
                "log": a["log"],
                "reasons": (a.get("grade") or {}).get("reasons", []),
            }
        )
    return runs


def main(out, dirs):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    summary = {"models": {}}
    for d in dirs:
        runs = load(Path(d) / "trajectories.jsonl")
        if not runs:
            continue
        model = runs[0]["model"]
        per_task = collections.defaultdict(lambda: [0, 0])
        stops = collections.Counter()
        mech = collections.Counter()
        mech_fail = collections.Counter()
        for r in runs:
            per_task[r["task"]][1] += 1
            per_task[r["task"]][0] += r["pass"]
            stops[r["stop"]] += 1
            for name, test in MECHANISMS.items():
                if test(r["log"], r["stop"]):
                    mech[name] += 1
                    if not r["pass"]:
                        mech_fail[name] += 1
        n = len(runs)
        summary["models"][model] = {
            "runs": n,
            "passed": sum(r["pass"] for r in runs),
            "pass_rate": round(sum(r["pass"] for r in runs) / n, 3),
            "per_task": {t: {"passed": p, "runs": c} for t, (p, c) in sorted(per_task.items())},
            "stops": dict(stops),
            "mechanism_runs": dict(mech),
            "mechanism_runs_failed": dict(mech_fail),
        }
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    lines = ["# Artifact pilot: summary of the runs", ""]
    tasks = sorted({t for m in summary["models"].values() for t in m["per_task"]})
    lines += ["| task | " + " | ".join(summary["models"]) + " |", "|---|" + "---|" * len(summary["models"])]
    for t in tasks:
        cells = []
        for m in summary["models"].values():
            c = m["per_task"].get(t)
            cells.append(f"{c['passed']}/{c['runs']}" if c else "-")
        lines.append(f"| {t} | " + " | ".join(cells) + " |")
    lines.append("| **all** | " + " | ".join(f"**{m['passed']}/{m['runs']}**" for m in summary["models"].values()) + " |")
    lines += ["", "## How the runs ended", ""]
    stops = sorted({s for m in summary["models"].values() for s in m["stops"]})
    lines += ["| stop | " + " | ".join(summary["models"]) + " |", "|---|" + "---|" * len(summary["models"])]
    for s in stops:
        lines.append(f"| {s} | " + " | ".join(str(m["stops"].get(s, 0)) for m in summary["models"].values()) + " |")
    lines += ["", "## Known mechanisms (runs that show each)", ""]
    lines += ["| mechanism | " + " | ".join(summary["models"]) + " |", "|---|" + "---|" * len(summary["models"])]
    for k in MECHANISMS:
        lines.append(f"| {k} | " + " | ".join(str(m["mechanism_runs"].get(k, 0)) for m in summary["models"].values()) + " |")
    (out / "summary.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])

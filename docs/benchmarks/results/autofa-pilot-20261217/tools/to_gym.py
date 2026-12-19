#!/usr/bin/env python3
"""Write a NeMo Gym style run folder (Responses-API rollouts) from a trajectories.jsonl made by
`dn eval artifacts`. Usage: to_gym.py <run dir> <out dir>"""
import json, sys
from pathlib import Path

def main(src, out):
    src, out = Path(src), Path(out)
    out.mkdir(parents=True, exist_ok=True)
    meta = json.loads((src / "eval_metadata.json").read_text())
    (out / "eval_metadata.json").write_text(json.dumps(meta) + "\n")
    tasks = {}
    with open(out / "rollouts.jsonl", "w") as w:
        for line in open(src / "trajectories.jsonl"):
            r = json.loads(line)
            ti = tasks.setdefault(r["task_id"], len(tasks))
            output = []
            for s in r["steps"]:
                if s["source"] == "agent":
                    for c in s.get("tool_calls") or []:
                        output.append({"type": "function_call", "call_id": c["id"], "name": c["name"],
                                       "arguments": json.dumps(c["arguments"]), "id": "fc_" + c["id"], "status": "completed"})
                    if s.get("message"):
                        output.append({"type": "message", "role": "assistant", "id": f"m{s['step_id']}", "status": "completed",
                                       "content": [{"type": "output_text", "text": s["message"], "annotations": []}]})
                elif s["source"] == "tool":
                    output.append({"type": "function_call_output", "call_id": s["tool_call_id"], "output": s["message"]})
                else:
                    output.append({"type": "message", "role": "assistant", "id": f"e{s['step_id']}", "status": "completed",
                                   "content": [{"type": "output_text", "text": "[" + s["message"] + "]", "annotations": []}]})
            rec = {
                "_ng_task_index": ti, "_ng_rollout_index": r["run_idx"], "task_id": r["task_id"],
                "reward": r["reward"],
                "responses_create_params": {"input": [{"role": "user", "content": r["question"]}], "tools": [], "model": meta["model"]},
                "response": {"id": "resp_" + str(ti) + "_" + str(r["run_idx"]), "model": meta["model"], "object": "response",
                             "output": output, "status": "completed"},
            }
            w.write(json.dumps(rec) + "\n")

if __name__ == "__main__":
    main(*sys.argv[1:3])

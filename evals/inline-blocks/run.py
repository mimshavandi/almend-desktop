#!/usr/bin/env python3
"""Inline-block generation eval: Llama 3.2 3B through llama-server, with and without
schema-constrained decoding. Rust (dn-blocks) judges every output. "Right component" means a valid block of the
expected component type; it does not check that the numbers or labels match the request.

  cargo build -p dn-blocks --examples
  python3 evals/inline-blocks/run.py MODEL.gguf [--port 8099] [--out results.json]
"""
import json, subprocess, sys, time, urllib.request, os, argparse, signal

ap = argparse.ArgumentParser()
ap.add_argument("model"); ap.add_argument("--port", type=int, default=8099)
ap.add_argument("--out", default="results.json"); ap.add_argument("--runs", type=int, default=1)
a = ap.parse_args()
here = os.path.dirname(os.path.abspath(__file__))
root = os.path.abspath(os.path.join(here, "..", ".."))
schema = json.load(open(os.path.join(root, "crates/dn-blocks/schema/inline_blocks_v1.json")))
prompts = json.load(open(os.path.join(here, "prompts.json")))
checker = os.path.join(root, "target/debug/examples/check_lines")

SYSTEM = """You turn a request into ONE inline block for a chat, as a single JSON object and nothing else.
Shape: {"version":"1.0","createSurface":{"surfaceId":"b1","catalogId":"almend.app:inline-blocks/v1","components":[ONE component]}}
The one component always has "id":"root" and "component" is exactly one of:
- Chart: {"id":"root","component":"Chart","kind":"bar"|"line"|"pie","title":"..","unit":"..","points":[{"label":"..","value":number}]}
- KPI: {"id":"root","component":"KPI","label":"..","value":"..","unit":"..","delta":"+8%","trend":"up"|"down"|"flat"}
- Table: {"id":"root","component":"Table","columns":[".."],"rows":[[cell,..]]}  (every row has one cell per column)
- Status: {"id":"root","component":"Status","level":"ok"|"warning"|"error"|"info","title":"..","text":".."}
- ActionButton: {"id":"root","component":"ActionButton","label":"..","action":{"event":{"name":"send_message"}}}  (the label is the message the button sends)
- Form: {"id":"root","component":"Form","fields":[{"name":"snake_case","label":"..","kind":"text"|"email"|"number"|"choice","options":[".."]}],"submitLabel":"..","action":{"event":{"name":"submit_form"}}}  (options only for kind choice)
Use only these fields. Output the JSON object only."""

def post(path, body):
    r = urllib.request.Request(f"http://127.0.0.1:{a.port}{path}", json.dumps(body).encode(), {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r, timeout=300))

srv = subprocess.Popen(["llama-server", "-m", a.model, "--port", str(a.port), "-c", "4096", "-ngl", "99", "--no-webui"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    for _ in range(120):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{a.port}/health", timeout=2); break
        except Exception: time.sleep(1)
    out = {"model": os.path.basename(a.model), "runs": []}
    for mode in ("unconstrained", "constrained"):
        rows = []
        for item in prompts:
            for _ in range(a.runs):
                body = {"messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": item["p"]}],
                        "temperature": 0, "max_tokens": 700}
                if mode == "constrained":
                    body["response_format"] = {"type": "json_schema", "json_schema": {"name": "block", "strict": True, "schema": schema}}
                t = time.time()
                try:
                    r = post("/v1/chat/completions", body); text = r["choices"][0]["message"]["content"]
                    toks = r["usage"]["completion_tokens"]; err = None
                except Exception as e:
                    text, toks, err = "", 0, str(e)
                rows.append({"p": item["p"], "want": item["c"], "text": text, "tokens": toks, "secs": round(time.time() - t, 2), "error": err})
        judged = subprocess.run([checker], input="\n".join(json.dumps(x["text"]) for x in rows) + "\n", capture_output=True, text=True).stdout.splitlines()
        assert len(judged) == len(rows), f"checker returned {len(judged)} lines for {len(rows)} outputs"
        for x, j in zip(rows, judged):
            k, _, rest = j.partition("\t"); x["valid"] = k == "ok"; x["got"] = rest if x["valid"] else None; x["problem"] = None if x["valid"] else rest
            x["right"] = x["valid"] and x["got"] == x["want"]
        n = len(rows)
        out["runs"].append({"mode": mode, "n": n, "valid": sum(x["valid"] for x in rows), "right_component": sum(x["right"] for x in rows),
                            "mean_secs": round(sum(x["secs"] for x in rows) / n, 2), "mean_tokens": round(sum(x["tokens"] for x in rows) / n, 1), "rows": rows})
        print(mode, "valid", out["runs"][-1]["valid"], "/", n, "right", out["runs"][-1]["right_component"], "secs", out["runs"][-1]["mean_secs"], "tokens", out["runs"][-1]["mean_tokens"], flush=True)
    json.dump(out, open(a.out, "w"), indent=1)
finally:
    srv.send_signal(signal.SIGTERM)

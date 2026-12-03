"""Reduces SkillSpector's JSON reports to what dn-skillscan's agreement test compares.

Usage: python -I reduce.py RAW_DIR OUT_DIR. For each RAW_DIR/<target>.json it writes
OUT_DIR/<target>.json with the target, the risk score and recommendation, whether the run
succeeded and was complete, and every finding's rule id, severity, confidence, file and line
(one entry per occurrence). Paths are relative to the scanned target. It refuses to write
anything that still holds an absolute path or the local user's name.
"""
import getpass, json, pathlib, re, sys

raw, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
ABS = re.compile(r"(/Users/|/home/|/private/|/var/folders/|/tmp/|[A-Za-z]:\\\\)")
for src in sorted(raw.rglob("*.json")):
    target = src.relative_to(raw).as_posix()[: -len(".json")]
    d = json.loads(src.read_text())
    findings = []
    for issue in d.get("issues", []):
        occ = issue.get("occurrences") or [issue.get("location") or {}]
        for o in occ:
            findings.append({
                "rule": issue["id"],
                "severity": issue["severity"].lower(),
                "confidence": issue["confidence"],
                "file": o.get("file"),
                "line": o.get("start_line"),
            })
    findings.sort(key=lambda f: (f["file"] or "", f["line"] or 0, f["rule"]))
    comp = d.get("analysis_completeness") or {}
    reduced = {
        "target": target,
        "score": d["risk_assessment"]["score"],
        "recommendation": d["risk_assessment"]["recommendation"].lower(),
        "execution_successful": d.get("execution_successful"),
        "complete": comp.get("status") in (None, "complete") if isinstance(comp, dict) else None,
        "completeness_status": comp.get("status") if isinstance(comp, dict) else None,
        "findings": findings,
    }
    text = json.dumps(reduced, indent=2, ensure_ascii=False) + "\n"
    user = getpass.getuser().lower()
    if ABS.search(text) or (len(user) > 2 and user in text.lower()):
        sys.exit(f"absolute path or local name left in {target}")
    dst = out / f"{target}.json"
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text(text)
print("reduced", len(list(out.rglob("*.json"))))

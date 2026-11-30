# Golden cases: SkillSpector's own results

dn-skillscan is ported from NVIDIA SkillSpector (ADR-0023). These files say what SkillSpector itself reports on its own test inputs, so `tests/golden.rs` can measure how closely the port agrees.

Python never runs in CI or in the app. The results here were made **once**, by the run below, and are only read by the test.

## What's here

| Path | What |
|---|---|
| `inputs/fixtures/` | SkillSpector's `tests/fixtures/`, unchanged: 33 skills and the files around them |
| `inputs/patterns/` | its `tests/unit/data/patterns/*.txt`, unchanged: 8 snippets, each scanned as a single file |
| `inputs/evasion/<label>/snippet.py` | its `tests/evasion_corpus/corpus.py`: each of the 31 equivalent spellings and 12 false-positive neighbours written as one file. The ADR counted 45 entries; the pinned commit has 43. |
| `expected/<target>.json` | its result for each of the 84 targets, reduced by `tools/reduce.py`: score, recommendation, whether it ran and was complete, and every finding's rule, severity, confidence, file and line |
| `requirements.txt` | the run's Python packages, exported from SkillSpector's `uv.lock` with their SHA-256 hashes |
| `tools/` | the scripts the run used: `run-golden.sh`, `run.py`, `reduce.py` |
| `DEVIATIONS.md` | every (target, file, rule) where the port and SkillSpector disagree, with the reason |
| `NOTICE` | the inputs' and results' licence; the licence text itself is the crate's `LICENSE-APACHE-2.0` |

## The run (2026-11-29)

- **SkillSpector:** `https://github.com/NVIDIA/SkillSpector` at `aadffa3c4284877924df1b63e559ec3e8318281c` (v2.13.7). The clone's HEAD and `origin` were checked, and its tree was clean.
- **YARA:** only `agent_skills.yar` (Apache-2.0). `--yara-rules-dir` only adds to the built-in rules, so the run used a copy of `src/` with `cryptominers.yar`, `hacktools.yar`, `webshells.yar` and `malware.yar.b64` deleted from `yara_rules/`. No finding from those files is in this data (ADR-0023 §5).
- **Python 3.12.12** in a throwaway virtual environment, outside the repository.
  - `requirements.txt` (74 packages, SHA-256 `32270773df7e81fdb359ec18f224e2a680c2508cc7b6bc0542cbda9a3ea53658`) was installed with `uv pip install --require-hashes --no-deps --only-binary :all:`: every hash checked, wheels only, so no package's build script ran.
  - This install was the only step with network access.
- **Each scan:** `skillspector scan <target> --no-llm --format json`.
  - It ran under `sandbox-exec -p '(version 1)(allow default)(deny network*)'`: no network.
  - `HOME` was a throwaway folder.
  - `SKILLSPECTOR_OSV_DB_PATH` was an empty folder, so OSV used only an empty local snapshot and sent nothing.
  - Every target ran and reported itself complete.
- **Reduced output:** `tools/reduce.py` keeps only what the test compares. It refuses to write a file that still holds an absolute path or the local user's name.

## What the test checks

- **Rule-level agreement** on the rules dn-skillscan has ported, at least 95%. Every disagreement must be in `DEVIATIONS.md`, and every entry there must still happen.
  - So far that's P1, P3 and P4. SkillSpector reports P1 once among these inputs, and the port agrees.
  - The measure grows as families are ported: AST and taint next, then MCP LP/TP/RP and BH.
- **Band agreement** is printed but not yet enforced. With only some families ported the bands can't match. The ADR's 100% target applies once every family is in.

## Not for scanning

These inputs are malicious on purpose. The CI `skill-scan` job (ADR-0023 §7) must leave `crates/dn-skillscan/tests/golden/` out of `--all-skills`, and nothing may load them as skills.

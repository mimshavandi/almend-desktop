#!/bin/sh
# The one-time golden run (ADR-0023 §5). Never run in CI or by the app.
#
#   WORK   a throwaway folder outside the repository, holding:
#            src/    SkillSpector's src/ at the pinned commit, with yara_rules/ holding
#                    only agent_skills.yar (the other four files deleted)
#            venv/   Python 3.12 with requirements.txt installed:
#                    uv pip install --require-hashes --no-deps --only-binary :all: -r requirements.txt
#            run.py  this folder's run.py, next to meta/skillspector-2.13.7.dist-info/METADATA
#                    ("Metadata-Version: 2.1", "Name: skillspector", "Version: 2.13.7")
#   Run from this folder: WORK=/path/to/work ./tools/run-golden.sh
# Each scan runs under sandbox-exec with no network, --no-llm, and OSV pointed at an empty
# local snapshot. Then: python -I tools/reduce.py "$WORK/raw" expected
set -eu
: "${WORK:?set WORK}"
here=$(pwd)
mkdir -p "$WORK/home" "$WORK/osv-empty" "$WORK/raw"
cd inputs
targets=$( (find fixtures -name SKILL.md -exec dirname {} \; ; ls -d patterns/*.txt; ls -d evasion/*) | sort )
for t in $targets; do
  mkdir -p "$(dirname "$WORK/raw/$t")"
  COLUMNS=200 HOME="$WORK/home" SKILLSPECTOR_OSV_DB_PATH="$WORK/osv-empty" \
    sandbox-exec -p '(version 1)(allow default)(deny network*)' \
    "$WORK/venv/bin/python" -I "$WORK/run.py" "$WORK/src" scan "$t" --no-llm --format json \
    -o "$WORK/raw/$t.json" >/dev/null 2>"$WORK/raw/$t.err" || true
done
cd "$here"

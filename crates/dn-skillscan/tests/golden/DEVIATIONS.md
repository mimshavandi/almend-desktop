# Deviations from SkillSpector

Every (target, file, rule) where dn-skillscan and SkillSpector's golden results disagree, on the rules ported so far. `tests/golden.rs` reads this list:
- a disagreement missing from it fails the test;
- an entry that no longer happens fails the test too.

Format, one per line:

    - `target` `file` `rule` ours|theirs: why

`ours` means only dn-skillscan reports it; `theirs` means only SkillSpector does.

Expected sources of deviation once more families are ported: Python's `ast` against tree-sitter (ADR-0023 §5), and the parts each rule file says aren't ported yet, such as P2, P9 and the letter-spacing view.

## Current

None. On P1, P3 and P4 the port agrees with every golden finding.

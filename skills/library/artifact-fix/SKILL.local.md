---
name: artifact-fix
description: "Fix or change an artifact that already exists: read it, find the part, make the smallest replace, check it."
allowed-tools:
  - artifact.*
license: Apache-2.0
---
To fix or change an artifact that exists, do not write it again:

1. Use the lines you already have: the fix message shows the lines around the error, and a saved edit shows its changed lines. Call `artifact_view` (with its `id`) only for lines you have not seen. The numbers are not part of the text.
2. Find the handler or the text the person means. Check what it is connected to.
3. `artifact_update`: `old_str` copied exactly from the lines you read, one to five lines; `new_str` the changed text. One cause, one update.
4. If the answer lists "nearest lines", copy them exactly and call again. A saved edit shows the changed lines: check them there, then say in one sentence what you changed.

`artifact_rewrite` is only for an artifact of up to 150 lines, or after two failed updates.

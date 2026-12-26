---
name: artifact-fix
description: "Fix or change an artifact that already exists: read it, find the part, make the smallest replace, check it."
allowed-tools:
  - artifact.*
license: Apache-2.0
---
To fix or change an artifact that exists, do not write it again:

1. `artifact_view` with its `id`. Read the lines. The numbers are not part of the text.
2. Find the handler or the text the person means. Check what it is connected to.
3. `artifact_update`: `old_str` copied exactly from the lines you read, one to five lines; `new_str` the changed text. One cause, one update.
4. If the answer lists "nearest lines", copy them exactly and call again. Then `artifact_view` the changed lines and say in one sentence what you changed.

`artifact_rewrite` is only for an artifact of up to 150 lines, or after two failed updates.

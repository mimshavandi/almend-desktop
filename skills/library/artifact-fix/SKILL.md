---
name: artifact-fix
description: "Fix or change an artifact that already exists: read it, find the part, make the smallest replace, check it."
allowed-tools:
  - artifact.*
license: Apache-2.0
---
Use this when the person says something in an artifact does not work or should change ("the arrows don't work", "make the button blue", "add a total"). Do not write the artifact again: change the part that matters.

1. **Use what you have, then read.** The fix message shows the lines around the error, and a saved edit shows its changed lines: start from those. For lines you have not seen, call `artifact_view` with the artifact's `id`. It shows the latest version with line numbers (200 lines at a time; the answer says where to continue with `start`). The numbers and the `| ` after them are not part of the text. An artifact of several files lists them: give the `path` of the one you need.
2. **Find the part.** Name the thing the person talked about, then find where the page handles it: the handler (`onClick`, `onKeyDown`, `addEventListener`), the state that holds it, the text or style they mean. Read the lines around it. Check how the handler is connected before you change its body: a key handler on an element that never has focus, a state that is set but never read, a name that does not match.
3. **Make the smallest replace.** Call `artifact_update` with `old_str` copied from the lines you read (without the numbers) and the changed text in `new_str`. Take enough lines to make `old_str` match one place only, usually one to five. One cause, one update. If there are two problems, make two updates.
4. **Check it.** If the answer says `old_str` was not found, it lists the nearest real lines: copy them exactly and call again. Do not retype from memory. A saved edit shows the changed lines: check that the change is there and nothing else moved. Then say in a sentence what was wrong and what you changed.

Do not call `artifact_rewrite` for a fix. It is for an artifact of up to 150 lines, or after two `artifact_update` calls on it failed; a larger artifact is refused. Never repeat a call that failed with the same text.

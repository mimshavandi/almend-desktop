# Design note: tool results on a Node

**Status:** Proposed · **Issue:** #783 · **Builds on:** [connect-on-node.md](connect-on-node.md) (§3), ADR-0022 Amendment A, ADR-0014 §6a

## Where things stand

A job on a Node can ask for a tool of a connected service. The call is held, a desktop's signed answer allows it, and the Node runs it once. What the tool returned is **discarded**: only "ran" or "failed" is recorded, so nothing a service returned reaches an add-on. The same is true on the desktop (`run_approved` records only the outcome). Returning results is a new feature, not a gap in an old one.

It needs three things before it ships: a **grant**, a **delivery channel**, and **what the add-on keeps is removable**.

## The design

### 1. The grant: one per add-on and server, signed by a desktop

- It rides in the add-on's signed consent (`dn-addon-consent`), in the `origins` list, as the entry `mcp:<server>` (ADR-0022 §1's origin id for a Connect server). No new message kind and no new protocol minor: signing, the nonce, the replay check and "signer is a current member" are the consent's own.
- For a server without data rules the entry only says "this add-on may read this server's results on this Node". `cloud` is not offered for it (a missing or false `cloud` is no consent, as today).
- **Without the entry**, `hold_tool` refuses: "‹add-on› isn't allowed to read what ‹service› returns on ‹Node›". No call is held, so nobody is asked to approve a call whose answer the add-on couldn't use.
- **Re-checked when the call runs**, against the stored consent at that moment. A grant taken away while a call waits cancels the call; nothing runs, nothing is returned.
- Granting `tools.call` doesn't grant this. One lets a job ask, the other lets it read the answer.

### 2. Delivery: the result is stored with the held call, and read on the job's next run

A job cannot wait for a held call (it may be answered hours later), so a result can't come back as the return value.

- After `execute`, `finish` stores the result on the held call's row, size-limited (for example 256 KiB, truncated with a flag), only if the grant still holds.
- A new host call, `held_results()` (permission `tools.call`), gives a job its own finished calls' results, once each (`taken` set on read), for the same job only.
- **ADR-0013 change:** a new host function in `dn-plugin-api`. It needs an ADR reference, and the lead's go-ahead, before it is written.
- A result nobody reads expires with the call's retention (30 days at most, and when the server or the grant goes).

### 3. Origins and removal

- A result is content from origin `mcp:<server>`. For a server without data rules there is no retention rule, but the result is still tagged on the Node (held row, the add-on's database rows written in that run) so removal can find it.
- **Taking the grant away, removing the server from the Node, or removing the add-on** deletes the stored results and the tagged rows for that pair (ADR-0022 §3's purge, scoped to the add-on for a grant). Content elsewhere stays.
- A Node doesn't forward results to other devices: the held row syncs the call, not its result.
- Phase 2 services (Gmail, Calendar) stay out: they need the whole Amendment A (tags in the add-on's database, cloud consent, `ruled_origins: reviewed`) on the Node first.

### 4. What the person sees

[AddonServerGrant](https://claude.ai/artifact/CBRmBCAbDHBohAxPGqm8sJ), in the Design System: a row "Read what ‹service› returns on ‹Node›" in the Node consent dialog, a Switch in the add-on's **On ‹Node›** card, and "The result goes to ‹add-on›" on the held call. Not built before the owner reviews it.

## Decisions to take

1. **Grant in `origins` (recommended)** or a new `servers` list in the consent. Reusing `origins` costs nothing in the protocol and shares the consent's checks; a new list would need a consent format change.
2. **Delivery by `held_results()` (recommended)** or no results at all (jobs only trigger actions). The second is a legitimate end state if no add-on needs results.
3. **Size and retention limits** above are proposals.

## Tests to write

- A call by an add-on without the grant is refused and nothing is held.
- A grant taken away between hold and run cancels the call; the result is never stored.
- A result is stored only for the add-on and job that asked, and `held_results()` returns it once.
- Taking the grant away, removing the server and removing the add-on each delete the stored result and tagged rows.
- A replaced consent without the entry means no grant (a missing entry is no grant).

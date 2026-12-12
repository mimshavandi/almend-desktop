# Design note: tool results on a Node

**Status:** Accepted (lead, by the owner's delegation, 2026-12-11): the grant, built now; delivery of results, not wanted yet (#786) · **Issue:** #783 · **Builds on:** [connect-on-node.md](connect-on-node.md) (§3), ADR-0022 Amendment A, ADR-0014 §6a

## Where things stand

A job on a Node can ask for a tool of a connected service. The call is held, a desktop's signed answer allows it, and the Node runs it once. What the tool returned is **discarded**: only "ran" or "failed" is recorded, so nothing a service returned reaches an add-on. The same is true on the desktop (`run_approved` records only the outcome). Returning results is a new feature, not a gap in an old one.

It needs three things before it ships: a **grant**, a **delivery channel**, and **what the add-on keeps is removable**.

## The design

### 1. The grant: one per add-on and server, signed by a desktop (built)

- It rides in the add-on's signed consent (`dn-addon-consent`), in the `origins` list, as the entry `mcp:<server>` (ADR-0022 §1's origin id for a Connect server). No new message kind and no new protocol minor: signing, the nonce, the replay check and "signer is a current member" are the consent's own. An origin counts only while a granted `tools_call` request names tools of that server (`mcp.<server>.…`); the consent loader already enforces it.
- It means: the add-on may call this server's tools on this Node (and, if results are ever given back, read what they return).
- **Without the entry**, `hold_tool` refuses: "‹add-on› isn't allowed to use ‹server› on this Node". No call is held, so nobody is asked to approve a call the add-on isn't allowed to make. This closes the gap where any add-on with `tools.call` could ask for any server's tool.
- **Checked again when the call runs**, against the consent in force at that moment: a grant taken away (a new consent without it, the add-on turned off, the signing device removed) refuses the call. A call still waiting for an answer then fails at run with the reason; nothing runs.
- Removing the server from the Node ends its tools, so a call for it is refused at run as "there is no tool".

### 2. Delivery of results: not built (#786)

Jobs stay triggers: what a tool returned is discarded, as now. If results are wanted later, the proposal is the result stored on the held call and read once by the same job through a new host call (an ADR-0013 change), under the same grant. Questions (size, retention, whether any add-on needs it) are in #786.

### 3. What the person sees

[AddonServerGrant](https://claude.ai/artifact/CBRmBCAbDHBohAxPGqm8sJ) in the Design System: a row in the Node consent dialog, a Switch in the add-on's **On ‹Node›** card. The row isn't wired until the owner approves it. Until then a desktop can't ask for the grant, so no job's call to a server is held (it is refused), which is the safe side. The "result goes to" line on the held call is part of the same draft and only applies once results are given back (#786).

## Tests

- An add-on uses a server only with its `mcp:<server>` grant: not without one, not for another server, not another add-on, not after the consent is taken away (built).
- Still to write once a desktop can sign the grant: a hold without the grant is refused with nothing held, end to end; a grant taken away between hold and run cancels the call.

# ADR-0042: Two licences in one repository: free code under PolyForm Shield, paid code under the Elastic License 2.0, unlocked by the licence key

**Status:** Accepted (owner, 2026-12-25); the licence files, trademark policy and FAQ each need the owner's approval and a lawyer's review before they merge · **Date:** 2026-12-25 · **Deciders:** project owner, lead · **Amends:** [ADR-0001](0001-repo-and-crate-layout.md) (one repository instead of a public and a separate one for add-ons), [ADR-0013](0013-plugin-api.md) §1 and §6 (add-ons in the same build, switched on by the key), [ADR-0017](0017-licence-polyform-shield.md) (a second licence for paid code; the first paid add-on is no longer wholly proprietary), [ADR-0014](0014-almend-node.md) §9a and [ADR-0025](0025-node-is-a-role.md) §9 (the paid parts of the Node move under `commercial/`, where the check may no longer be removed) · **Relates to:** [ADR-0016](0016-almend-relay.md), [ADR-0041](0041-licence-service.md)

## Context
Almend's free code is public under PolyForm Shield (ADR-0017): anyone may read, build, change and use it for anything except a competing product. Paid code is handled in two inconsistent ways:
- **The Node and sync between devices** is public, under PolyForm Shield, with its licence check in the same public code. PolyForm Shield lets anyone remove that check for their own non-competing use, so the paid plan rests on goodwill.
- **The first paid add-on** is in a separate repository and is linked into a separate add-on build (ADR-0001, ADR-0013 §1). Nobody outside can read it, so Almend isn't source-available as a whole.
- **Features for teams and organisations** aren't written yet. The Relay is public (ADR-0016), so a company may already run it internally for free, as that isn't competing use.

Other source-available products keep free and paid code in one repository under two licences. n8n, for example, marks paid files and puts them under a separate licence that only allows use with a valid licence key. We want the same: one repository anyone can read, with paid features protected by a licence rather than by hiding the code.

## Decision

### 1. Two licences, split by folder
- **Free code** stays under **PolyForm Shield 1.0.0** (ADR-0017), unchanged.
- **Paid code** lives under **`commercial/`** at the repository root and is licensed under the **Elastic License 2.0** (SPDX `Elastic-2.0`), a standard, published text. In summary, its three limits are the ones we need:
  - no providing the software to others as a hosted or managed service that gives them a substantial set of its features;
  - no moving, changing, disabling or circumventing the licence key, and no removing or obscuring what the key protects;
  - no removing licensing, copyright or other notices.
- **`commercial/LICENSE`** carries the Elastic License 2.0 text with the publisher as licensor. Every crate under `commercial/` sets `license = "Elastic-2.0"` and keeps `publish = false`.
- **The split is by folder, not by file name.** A folder fits Cargo workspaces, review rules and licence scanners better than a marker in file names.
- **We don't write our own licence**, and we don't claim ownership of anyone's changes. Under German copyright law an author can't transfer their copyright, only grant rights to use it, so such a clause would be weak and isn't needed.
- **Contributions** to `commercial/` follow the existing rule (CONTRIBUTING.md): contributors license them to the publisher under Apache-2.0 and sign off their commits, so the publisher can publish them under either licence.

### 2. Every feature in `commercial/` sits behind the key
The Elastic License 2.0 protects what the licence key protects. Code under `commercial/` that a key doesn't gate could be used without paying. So:
- **Each entry point** of a paid feature checks the licence before it runs (a command, a tool, a job, a server route, a view).
- **A review rule** for `commercial/`: a new public function that does user-visible work names the entitlement that gates it, or says why it needs none (for example a pure data type).
- **Verification** stays in `dn-licence` (free code, ADR-0041). **The gate** that refuses to run a paid feature without a valid licence lives in `commercial/`, so it is key functionality in the software the Elastic License 2.0 covers. Whether changing verification in free code to fool that gate is also covered is open question 2; if the lawyer says no, verification moves into `commercial/` too.
- **A type or helper that no key gates goes in free code**, not in `commercial/`, so nothing in `commercial/` is usable without a key.

### 3. What goes where

| Part | Where | Licence |
|---|---|---|
| The app, `dn`, shared crates, the Relay client and server, the share viewer | `crates/`, `apps/` | PolyForm Shield 1.0.0 |
| The licence check (`dn-licence`) and the add-on interface (`dn-plugin-api`) | `crates/` | PolyForm Shield 1.0.0 |
| The Node: the parts the paid plan pays for (sorted in phase 2) | `commercial/` | Elastic License 2.0 |
| Team and Enterprise features: organisation admin, single sign-on, audit, retention controls, and similar | `commercial/`, from their first line | Elastic License 2.0 |
| The paid add-on: its code, its calls to the licence check, the rules engine (mail and calendar reading, sender checks, triage, jobs, the decision model, meeting briefs), its prompts and answer schemas | `commercial/` | Elastic License 2.0 |
| The add-on's held-back test sets (holdout inboxes, prompt-injection tests) and the tool that runs them | separate repository | not published |
| The licence service and the signing tool (ADR-0041) | separate repository | not published |
| Documents that name security weaknesses before they're fixed | separate repository | not published |

- **Why the add-on's prompts are published:** from now on they're compiled into every release build (§4), so anyone can read them from the binary. Keeping their source private protects nothing. Publishing them under the Elastic License 2.0 adds legal protection, and lets people see what the add-on is told.
- **Why the test sets stay private:** published, they stop being fair tests, and attackers would see exactly which injection attempts are checked. They're synthetic (no real mail), so privacy isn't the reason.
- **The Relay stays free code.** What a company pays for in Enterprise is the set of features around it, under `commercial/`.

### 4. One app, with a build switch
- **Our release builds contain the paid code**, switched off until a valid licence turns it on. This replaces ADR-0001's "a build with add-ons is a different build target, not a runtime unlock" and ADR-0013 §1's "the open-source build links no add-ons and contains no add-on code".
- **A Cargo feature, `commercial`,** on the desktop app and `dn`, is on by default. Building with `--no-default-features --features …` without it gives a build with no code from `commercial/` at all, for packagers and anyone who wants only PolyForm Shield code. CI builds and tests both. The README and the FAQ tell packagers how to build without it; with or without it, the app stays source-available.
- **Add-ons keep ADR-0013's rules:** they're in-process crates behind the `Host` API, with the same CI gates (no `unsafe`, banned network, process and FFI crates, no direct `std::net`, `std::process` or `std::fs`). Only where they live and how they're switched on changes. Settings › Add-ons appears in builds with the `commercial` feature.
- **Paid code that's switched off does nothing:** no background tasks, no listeners and no network use until a licence enables it.

### 5. Licence keys stay as they are
- **The key is the signed, offline licence file** of ADR-0013 §6 and ADR-0041: Ed25519, checked on the device, no network needed to check it.
- **Nothing new contacts us.** The Node's automatic refresh near a paid licence's end (ADR-0041) stays as it is. There's no free key that needs an email address.
- **When a licence ends,** paid features pause with a message naming the reason and the date. **Data is never deleted or locked:** it stays viewable, exportable and deletable, and "Delete all" always works (ADR-0013 §6).

### 6. Trademark policy and FAQ
- **A trademark policy** (`TRADEMARKS.md`): changed or rebuilt copies may not be offered under the Almend name or logo, and nobody may sell a rebranded copy of Almend. The licences protect the code; the trademark protects the name.
- **A plain-language FAQ** (`docs/licensing.md`): what each licence allows, with worked examples (using Almend at work, building on the free code, running the Relay inside a company, offering Almend as a hosted service, removing a key check, packaging Almend for a distribution). The FAQ explains and doesn't replace the licences.

### 7. Code already released keeps its licence
A licence on published code can't be withdrawn. Code released under Apache-2.0 (up to and including `v0.1.0-preview.8cd482c`) and Node code released under PolyForm Shield stay usable under those licences in the versions already published. Moving code into `commercial/` protects later versions only, so work that will be paid starts there from now on.

### 8. Product names in public code
Product names may appear in public code under `commercial/` and in the docs this ADR names. Prices and plan terms stay out of this repository; they live on almend.ai and in the licence terms of sale.

### 9. iOS
Before a licence key unlocks anything on iOS, check the App Store rules on unlocking features bought outside the app. Until then, iOS builds are made without the `commercial` feature, so no paid code is compiled into them.

## Options considered

| Option | What it means | Why not chosen |
|---|---|---|
| A. Keep today's split | Free code public, the add-on separate, the Node public with a removable check | Not source-available as a whole; the Node protected only by goodwill |
| B. Write our own paid-code licence | A custom text: production use only with a key, changes owned by us | A custom legal text costs more to get right; the ownership clause is weak under German law |
| C. Put paid code under PolyForm Shield too | One licence for everything | Anyone could remove the key check for their own use |
| **D (chosen). PolyForm Shield for free code, the Elastic License 2.0 for `commercial/`** | **Two standard texts; the key protects paid features** | |

## Trade-offs
- **Competitors can read the paid code and the add-on's approach.** The licence forbids using the code without a key, but ideas aren't protected. The add-on's advantage rests on its tests, tuning and how fast it improves.
- **The Elastic License 2.0 has no general no-competing-products clause**; its protection is the key and the hosted-service ban. Code in `commercial/` that no key gates (pure types, helpers) could be reused elsewhere. §2 keeps that small, and the lawyer may advise also applying PolyForm Shield to `commercial/` (open question 1).
- **Bigger binaries and more code shipped to free users.** Paid code is present but inactive; security fixes in it reach everyone with the next release.
- **Anyone can patch a check out of code they can read.** From now on, paid features are protected by the licence, not by hiding the code.
- **Contributors** see two licences. The FAQ and the folder split keep it simple: outside `commercial/`, nothing changes.

## Consequences
- **ADR-0001:** the separate repository keeps only what §3 lists; the rest of its code moves into `commercial/`. The "different build target" consequence is replaced by §4.
- **ADR-0013 Context and Consequences:** "a different build target" and "the open-source build registers no add-ons" read as builds without the `commercial` feature.
- **ADR-0014 §9a and ADR-0025 §9:** the Node's source stays PolyForm Shield only for its free parts; the paid parts move under `commercial/`, where removing the check isn't allowed.
- **ADR-0013 §1:** "the open-source build links no add-ons" becomes "a build without the `commercial` feature links no add-ons"; release builds link them, switched off until licensed. **§6:** licence logic lives in `commercial/`, calling `dn-licence`; "nothing in the open-source build changes" holds for builds without the `commercial` feature.
- **ADR-0017:** "the paid add-ons and the organisation layer stay proprietary" is replaced by §3 of this ADR. The licence set the lawyer reviews now includes the Elastic License 2.0.
- **Package metadata** for builds with the `commercial` feature names both licences (`LicenseRef-PolyForm-Shield-1.0.0 AND Elastic-2.0`): `tauri.conf.json`, the Flatpak metainfo and the store listings.
- **README, CONTRIBUTING, the app's About screen and almend.ai's "Source available" section** describe the two licences and link the FAQ.
- **The add-on is copied in fresh,** without the separate repository's history, after removing internal ids and internal-process wording from comments and changelogs, and after a security pass that fixes any known weakness first.

## Open questions for the lawyer
1. Should `commercial/` be under the Elastic License 2.0 alone, or under both it and PolyForm Shield, so its users must meet both (adding the no-competing-products limit)?
2. Does the pairing work as intended under German law, including the hosted-service ban and the key clause, and does the key clause cover changes to verification code that lives in free code (§2)?
3. Is the trademark policy enforceable before the "Almend" trademark is registered?

## Action items
1. **Phase 1, documents:** `commercial/LICENSE`, `TRADEMARKS.md`, `docs/licensing.md`, and the README and CONTRIBUTING updates (each needs the owner's approval; lawyer review of the licence pairing first). From the merge of `commercial/LICENSE`, new Team and Enterprise code starts under `commercial/`.
2. **Phase 1, build:** the `commercial` Cargo feature, the empty `commercial/` workspace member, CI for both builds, `deny.toml` and cargo-about accepting `Elastic-2.0` for our own crates (as ADR-0017 does for PolyForm Shield), and the §2 review rule.
3. **Phase 2, the Node:** sort the Node's code into free and paid in a short note, then move the paid parts once the current merge queue has drained. Every commit to the Node code so far comes from the publisher's account, so no outside contributor's consent is needed; later outside contributions are covered by the Apache-2.0 grant in CONTRIBUTING.md.
4. **Phase 3, the paid add-on:** clean up, security pass, copy in under `commercial/`, switch the separate repository to the test sets, the licence service and the signing tool.
5. **iOS:** check the App Store rules (§9) before any key unlocks a feature there.
6. **almend.ai:** update the "Source available" section after phase 1 (owner approves the wording).

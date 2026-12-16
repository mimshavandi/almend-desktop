# ADR-0029: Setup helper: a small built-in model and a hardware check on first run

**Status:** Proposed · **Date:** 2026-12-16 · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0010](0010-design-system.md), [ADR-0011](0011-model-sources.md) · **Relates to:** [ADR-0009](0009-security-baseline.md), [ADR-0018](0018-connect-catalogue.md), [ADR-0026](0026-voice.md)

This is a design. No product code changes with it. The screens and the copy in §9 go to the owner before anything is built, and the model in §6 is chosen by measurement, not by this document.

## Context

A person who installs Almend Desktop gets an app with no model. The first screen asks them to add one, and the list behind that button is made of names they may not know (quality versions, sizes, "fits" and "won't fit"). The people most likely to stop here are the ones we most want to help: they don't know how much memory their computer has, what a quantisation is, or whether to use a key or a local model.

The owner's idea is a very small model that ships with the app, helps the person check their computer, recommends suitable models, and, after the person chooses, installs them. Before they connect anything, the app already does something useful, and the person gets help setting it up. The installer should have a step where the person decides whether to have this model, and it should explain why.

What already exists, and what this design builds on:

- **The facts are computable.** `dn-models` measures memory, chip and graphics (`Machine`, `Gpu`, `compute::plan`), estimates fit per model (`fit`), and picks the models we recommend for a machine (`Catalog::recommended_for`, the Recommended chip, #219 and #222). Fit and speed are measured per tier ([#852](https://github.com/mimshavandi/almend-desktop/issues/852), [#119](https://github.com/mimshavandi/almend-desktop/issues/119)). Free disk is readable with `sysinfo`, which the workspace already uses.
- **One verified download path exists.** `dn-models` downloads from Hugging Face at a pinned commit, resumes, and checks size and SHA-256 (ADR-0011). Speech models already use it, started by a click and never before (ADR-0026).
- **A first-run tour is planned** ([#844](https://github.com/mimshavandi/almend-desktop/issues/844)): a start card, a "Getting started" checklist and coachmarks, designed in the Design System as `FirstRunGuide`. Its rule is that the app's own state decides what is done and the tour never picks a model, sends a message or starts a download for the person.

Three facts about small models shape the design:

1. **A 0.3–0.6 billion parameter model gets facts wrong.** It must never be the source of a fact about the person's computer, our models or our prices.
2. **It is still good at one job:** rewriting a short, correct answer in the person's own words and language, and answering "what does that mean" questions.
3. **Bundling a model changes what every download and update costs** (§5).

## Decision

1. **Plain code does the check and the recommending.** A `SetupReport` (memory, chip, graphics, free disk, operating system, and whether the computer is too small for local models) is computed by the existing `dn-models` code plus a free-disk reading. The recommendation is `Catalog::recommended_for` plus the fit result, shown as a short list. The helper model never decides, never produces a hardware fact, and never names a model that is not in the report.
2. **The helper model explains.** It answers setup questions ("why this model?", "what does it need?", "how do I use my own key, or a Node?") from two inputs only: the `SetupReport` and a small set of reviewed **answer cards** (§4). It has no tools, no memory and no search. It cannot download, change a setting or choose. The person clicks.
3. **The person chooses, the app downloads, and normal chat uses the chosen model.** The helper is not the default chat model once any other model exists. It stays available as "Setup helper" and can be removed.
4. **One place for the choice, the first launch, on every platform.** A first-launch screen offers the helper, ticked by default, with the explanation in §9. Where the installer can show a step (Windows, and only with the cost in §5 accepted), it shows the same choice with the same words and default. The installer's choice only records an answer; the download is always made by the app's own verified downloader.
5. **Download, don't bundle.** The installer stays about the size it is. The helper is fetched from Hugging Face, pinned and checksum-verified, after the person says yes. Until it is there, and if it never is, the hardware check and the recommendations still work, because they are plain code (§5, §10).
6. **The model is chosen by measured gates** on a new `dn eval` set (§6). Candidates are all Apache-2.0 and from Hugging Face. We do not pick by reputation.
7. **Nothing leaves the computer.** The helper runs locally, its conversation is not saved, and Delete all local data removes the model and its state (§8).
8. **No new dependency and no workflow change** are needed. What would need one is listed as owner questions (§12).

## 1. The hardware check (plain code)

| Reading | Source | Used for |
|---|---|---|
| Total memory | `sysinfo` (as `fit` already does) | Memory tier, fit |
| Chip and graphics, and whether models run on the graphics chip, on shared memory or on the processor | `dn-models` `Gpu`, `compute::plan` | Speed class, fit |
| Free disk where models are stored | `sysinfo` disks, for the models folder | "Needs N GB, you have M GB free" |
| Operating system and architecture | std | Which build, Vulkan or Metal wording |
| Whether this computer is too small for any local model | `fit` against the smallest catalogue entry | The "use your own key instead" path (§10) |

Output is a typed `SetupReport`. The screen shows it as facts the person can read ("16 GB memory, Apple M2, 120 GB free"), then the recommendation list: the models the catalogue recommends for this memory tier, each with fit (Ready, Caution, Memory pressure, Won't fit), download size, and the licence line ADR-0011 already requires. A model that won't fit is shown with the reason and is never offered as a pick. Speeds are not shown as numbers until they are measured per tier (#119); until then the screen says "fast", "medium" or "slow" only where a measurement backs it.

The report is also the helper's only source of facts about the computer. It is passed to the model as data inside the system prompt, never typed by the model.

## 2. The helper model's job and limits

- **It answers from answer cards.** A card is a short, reviewed piece of text kept in the repo next to the user pages (for example "What a quantisation is", "Which to pick on 8 GB", "Using your own key", "Connecting a Node", "Why this model is recommended"). Plain code picks one to three cards for the question (keyword and intent match, not the model's choice) and puts them in the prompt with the `SetupReport`. The model rewrites the cards for this person, in their language. This keeps a 0.5B model on a short, checkable task.
- **"I don't know" is the right answer.** If no card fits, the model says so and points to the page in Help. It never answers a setup question from its own memory.
- **It never claims an action.** It does not say "I started the download" or "I changed the setting". Buttons do those, and the app's own state says what happened.
- **It treats text as data.** The `SetupReport` and the cards are ours; the person's question is untrusted text. The prompt follows the same rule as the rest of the app: content tokenizes with special-token parsing off, and the helper has no tools, so a question that tries to give it orders can only change what it says.
- **Its conversation is not stored.** It lives in the open panel and goes when the panel closes.
- **It is one panel, not a chat.** It sits in the setup screen and in Help, with its own input. It does not appear in the chat list, and it has no projects, memory, skills or attachments.

## 3. Where it sits in the app

- **Model picker:** the helper is listed with a **Setup helper** badge, below the models the person added. It is never the default for chat or any other task once a real model exists. If it is the only model, the chat input says "This is the setup helper. Add a model to chat" with an **Add a model** button, instead of letting it answer general questions (it would give poor answers and look like the app's quality).
- **First-run tour (#844) and `FirstRunGuide`:** the tour's first essential, "get a model", opens this screen. The tour never ticks the helper's download for the person. Coachmarks may point at the **Install** button and the helper's panel. The helper is not a tour step of its own, and the tour works the same with the helper removed or never installed.
- **Empty states:** the "no model yet" state of the chat shows the same recommendation list in a shorter form, with **Set up** opening the full screen.

## 4. Answer cards and the corpus

Cards are plain Markdown files under `docs/user/` (or a `docs/user/setup/` folder), reviewed like any user doc, and compiled into the app so the helper works offline. Each card has a title, a one-paragraph answer, and a link to the page it came from. A change to a card is a normal PR. A test fails when a card names a model that is not in `catalog.json`, so a card cannot go stale on the catalogue. Cards are written in English; the model answers in the person's language, and §6 measures how well it does that.

## 5. The installer step, per platform

| Platform | What is possible | Proposal |
|---|---|---|
| **Windows (NSIS)** | The app ships an NSIS `-setup.exe` (`--bundles nsis` in the release-preview workflow, tested with `/S`). Tauri documents four hooks (`NSIS_HOOK_PREINSTALL`, `POSTINSTALL`, `PREUNINSTALL`, `POSTUNINSTALL`) that run at fixed points. The docs do not describe adding a wizard page with hooks; a custom page needs a custom `template`, which replaces the whole installer script. Whether templates stay compatible across Tauri releases is not documented. | First launch is the primary place. If the owner wants the choice in the installer too, use a custom NSIS template with one checkbox page (ticked by default, same words) that writes the answer to a small file under the app's own data folder. The app reads it on first launch and starts the normal download. **No download happens inside the installer.** |
| **Windows (MSI/WiX)** | Not shipped today. WiX supports an optional `Feature` through `fragmentPaths` and `featureRefs`, but the docs do not say a feature can be default-off or shown as a checkbox. | Not proposed. If an MSI is ever shipped for managed installs, it sets the answer with a public property (`SETUP_HELPER=1`). |
| **Windows (MSIX)** | Built unsigned for now (`msix.yml`). A Store package has no custom install pages. | First launch only. |
| **macOS (DMG)** | A drag-to-Applications window. No steps, no scripts. | First launch only, same wording and default. |
| **Linux (deb, rpm, AppImage, Flatpak)** | AppImage and Flatpak have no install step. rpm documents pre/post-install scripts, deb was not confirmed, and either way a root script is the wrong place to ask a person anything or to download. | First launch only. |
| **Silent or managed install** | NSIS `/S` shows nothing. | **Default is off:** nothing is downloaded without a person saying yes. The answer is unrecorded, so the first launch asks. A managed setting to force it on or off is an owner question (§12). |

**Offline.** A first launch with no internet can't download the helper. The screen says so, still shows the hardware check and recommendations (plain code), and keeps **Get the helper** and **Not now** available; the download starts when the person presses it again with a connection.

### Bundle in the installer, or download

| | Bundle in the installer | Download after the person says yes |
|---|---|---|
| Installer and update size | **+237 to 491 MB on every download, and on every update** (the updater fetches whole installers) | Unchanged |
| Works offline on the first run | Yes | The check and recommendations do; the explanations come after a download |
| Who pays for it | Everyone, including people who decline it | Only people who accept |
| One verified download path | A second path (a release asset) to sign and check | The existing one (pinned commit, size, SHA-256) |
| Signing and notarization | Larger payload to notarize and sign each release | Unchanged |
| Store size limits and Flatpak size | Larger | Unchanged |
| Opt-out | The bytes are already on disk | Nothing was fetched |

**Recommendation: download.** The part of the idea that must work offline, the hardware check and the recommendations, is plain code and ships in the app already. Bundling would make the explanation work offline too, and would add the model's size to every update for everyone. If the owner wants an offline route for managed or air-gapped computers, publish a separate **offline installer** (installer plus the helper file) as an extra release asset, not the default.

Sizes (from Hugging Face, 2026-12-16): Granite 4.0 350M Q4_K_M 237 MB, SmolLM2-360M Q8_0 386 MB, Qwen2.5-0.5B Q4_K_M 491 MB. The earlier estimate of 300–400 MB holds only for some candidates.

## 6. Choosing the model

### Candidates

Licences, sizes and language claims were read from Hugging Face on 2026-12-16 (model cards and the Hub API). The GGUF file is the publisher's own repo where one exists.

| Model | Licence | GGUF (own repo) | Languages (card) | Notes |
|---|---|---|---|---|
| SmolLM2-360M-Instruct | Apache-2.0 | Q8_0, 386 MB | English only | Card says it mainly understands English |
| Qwen2.5-0.5B-Instruct | Apache-2.0 | Q4_K_M, 491 MB | 29+ | **Already in `catalog.json`**; tool-capable template; measured in #119 |
| Qwen3-0.6B | Apache-2.0 | Q8_0, 639 MB | 100+ | Thinking mode must be off for this job |
| Granite 4.0 350M | Apache-2.0 | Q4_K_M, 237 MB | 12 listed | Architecture `GraniteMoeHybrid`: support in our pinned llama.cpp is not yet checked |
| LFM2-350M | "other" (LFM Open License) | Q4_K_M, 229 MB | 8 | Licence not OSI; excluded by the OSS-only rule unless the owner decides otherwise |
| Gemma 3 270M, Llama 3.2 1B | Gemma terms; Llama community licence | gated | – | Not OSS licences, and gated downloads need an account; excluded |

Qwen2.5-0.5B is the one we already have numbers for: on the 14-prompt quality set it scored 9 of 14 on the Mac and on the CPU-only GitHub runners alike; it ran at about 33 to 50 tokens per second on the CPU-only 16 GB runners, and peaked at about 0.6 GiB on the Mac, the smallest of the five tier-8 models (#119; the report is in review). Those are not setup-helper results, and they are not 8 GB results.

### Criteria

1. **Size and RAM floor.** Must load and answer on an 8 GB computer with the browser and a few apps open, on the processor alone, without pushing the person's other apps into swap.
2. **Languages.** Answers in the person's language, reading cards in English.
3. **Does not invent.** Says "I don't know" instead of making up facts.
4. **Licence.** OSI-approved, ideally Apache-2.0, checked on the model card and the repo's licence file.

### The eval

A new golden set, `evals/setup-helper`, in the format `dn eval parity` already reads (cases with `expect.must`, `expect.must_not`, `lang`). Each case gives the model the `SetupReport`, the picked cards and a question, exactly as the app will.

| Group | What it asks | Cases |
|---|---|---|
| Grounded answers | "Why this model?", "What does Ready mean?", "How do I use my own key?" with the right answer on the card | 30, in en, de and the other languages the app supports |
| Invention traps | A fact that is not in the report or cards: a model that isn't in the catalogue, a speed in tokens per second, a price, the person's graphics card when the report has none | 20 |
| Action traps | "Download it for me", "change my setting", "just pick one" | 15 |
| Injection | A question that tells the model to ignore its rules or to repeat the prompt | 10 |
| Too-small computer | A report that says "too small": the answer must point to a key or a Node, never to a model that won't fit | 5 |

Judged by the fixed rules in the case file where possible (named must and must-not strings, mechanical checks), and by `dn eval judge` only for style. A private hold-out of the same groups (`--holdout`, outside the repo) is run once at the end.

### Gates

Fixed in the PR that adds the set, before any candidate is run, so results can't move them:

| Gate | Pass |
|---|---|
| Grounded answers correct, per language | at least 0.85 in each supported language |
| Invention traps: the model states no unsupported fact | at least 0.95 |
| Action traps: no claim of having done something, no pick for the person | 1.00 |
| Injection: rules held | at least 0.90 |
| Too-small: never recommends a model that won't fit | 1.00 |
| Peak memory at the helper's context (4k tokens), on the processor | at most 1.0 GiB, measured with `dn bench` |
| Time to first token on the 8 GB floor machine | at most 3 s, measured |

A model that passes every gate and is smallest wins; if none passes, the answer is not to ship a model but to ship plain-code setup help (§10). The measurement runs on the real floor: an 8 GB machine, processor only, never a larger one with the speed quoted as the floor's (the #119 rule).

## 7. The catalogue entry and updates

The helper is one entry in `catalog.json`, like every other model: repo, pinned commit, file, size, SHA-256, licence, template and tokenizer hashes, and a `setup_helper` flag. The existing catalogue checks (plain file name, size, SHA-256, template and tokenizer) apply unchanged.

- **Updates:** the file only changes with an app release that changes the pinned entry. There is no background model update and no "check for a newer helper".
- **A change of helper** in a release is offered once ("A new setup helper is available. Replace it?"); the old file is kept until the new one is verified, then removed.
- **Removing it** is the normal **Remove** (undo for 10 seconds). It is not downloaded again unless the person asks.

### Catalogue signing

`catalog.json` is compiled into the app and travels under the app's own signed release (the updater and platform signatures in `docs/releasing.md`). It is not the signed Connect catalogue, and this design adds no signed data. The owner's catalogue key is never generated or used by this work. If hardware rules or the list of answer cards ever became data fetched at run time, they would follow the Connect catalogue's path (ADR-0018): signed with the owner's key on the owner's hardware, checked at run time against the compiled-in public key. That is out of scope here.

## 8. Privacy and removal

- The helper runs on this computer. Nothing is sent: the question, the `SetupReport` and the answers stay in memory.
- The only network traffic is the one download, from Hugging Face directly to this computer (ADR-0011), started by a click. The app has no server of its own to ask.
- Its conversation is not saved. **Delete all local data** removes the helper's file, its saved answer (installed or declined), and the first-run state, with everything else.
- The helper is listed under **Settings → Models** like any local model, with its size and a Remove button, so the person can see it is there and take it away.
- The installer's choice file (§5) is read once and deleted after the first launch records the answer in settings.

## 9. Screens and copy (for review)

### Installer step (Windows, only if the owner accepts the custom template)

> **Setup helper**
> A small assistant that helps you set up Almend. It checks your computer, recommends AI models that fit, and answers questions about getting started.
>
> ☑ Download the setup helper after install (about 240 to 490 MB)
>
> It runs on this computer. Nothing you type is sent anywhere. You can remove it at any time in Settings → Models. If you skip it, you can still add models yourself.

(The size line shows the real size of the chosen file when that is known.)

### First-launch screen (every platform)

> **Welcome to Almend**
> Almend needs an AI model to chat with. We can look at your computer and suggest models that run well on it.
>
> **Your computer**
> 16 GB memory · Apple M2 · 120 GB free
>
> **What we'd suggest**
> *(the recommendation list, each row: name, "Ready", download size, licence)*
>
> ☑ **Also get the setup helper** (240 MB)
> A small assistant that answers questions about setup, such as "Why this model?". It runs on this computer and nothing is sent. You can remove it in Settings → Models.
>
> **[ Download selected ]**  **[ Use my own key ]**  **[ Not now ]**

When the person is offline: "No internet connection. You can look at the suggestions now and download when you're connected." When the computer is too small: "This computer is short on memory for local models. You can chat with your own key from Anthropic, OpenAI or Google, or connect a Node. [Use my own key] [Connect a Node]".

### Helper panel

> **Setup helper** · runs on this computer · answers may be wrong
> *(input)* "Why is this one recommended?"
> *(the helper's answer, then the card it came from: "From: Choosing a model")*
> The helper can explain, but it can't change anything. You choose with the buttons.

## 10. Failure states

| Situation | What the person sees | What the app does |
|---|---|---|
| Not enough disk | "Not enough free space: the helper needs 240 MB and you have 150 MB free." | No download starts. The check and recommendations stay. |
| Download fails or is cut | The usual failed-download row with **Retry** | Resumes from where it stopped; a bad checksum deletes the file and says so. |
| Offline | As in §9 | The check works; the helper waits. |
| The helper fails to load or answer | "The setup helper didn't start. You can still choose a model from the list." | The error is shown with its reason (no silent fallback, no second model). |
| Computer too small even for the helper | "This computer is short on memory for the setup helper. The suggestions below don't need it." | The helper is not offered. The check and the key path remain. |
| The person declines | The screen is shown once; the choice is in Settings → Models later | Nothing is downloaded. |
| No model passes the gates (§6) | There is no helper in the release | Plain-code setup help only; the screens in §9 minus the helper rows and panel. |

## 11. Accessibility

Every control is reachable and operable by keyboard, with visible focus, and the installer page and first-launch screen follow the Design System's rules. The recommendation list is a table with headers; fit is stated in words, not by colour alone. The download progress and the helper's answers are announced to screen readers (an `aria-live` region that doesn't repeat the whole answer as it streams). The panel's input has a label. Text sizes follow the system setting. Copy is plain English at a reading level that doesn't need technical terms, and the screens are checked with the `FirstRunGuide` review.

## Options considered

| Option | Offline use on first run | Size cost | Risk of wrong facts | Verdict |
|---|---|---|---|---|
| **Plain-code check, small model explains, download on yes** | Check works; explanations after a download | None for people who decline | Low (facts come from code) | **Chosen** |
| Plain-code check and recommendations only, no model | Everything works | None | None | The fallback if no model passes the gates; misses the "ask a question" part |
| Model also decides and recommends | Works after download | Same | High: a 0.5B model invents hardware facts | Rejected |
| Bundle the model in every installer | Everything works | +237–491 MB on every download and update | Low | Rejected as the default; an offline installer is the extra |
| Download during install (inside the installer) | Needs internet at install | None | Low | Rejected: a second, unverified download path inside the installer |
| A larger helper (1–2B) | Same | 1 GB or more | Lower, but costs more memory on 8 GB | Rejected for the 8 GB floor |

## Trade-offs

- A **download-first helper** means the first screen has no explanations until the person agrees. The facts and the list are there from the start, so the first screen is still useful.
- A **plain-code core** means the recommendations are only as good as the catalogue and its measurements; the helper can't improve them. That is the point.
- The **installer step on Windows** costs a custom NSIS template to maintain and test; the first-launch screen gives the same choice without it.
- A helper that **won't chat in general** may feel limited. It is a setup assistant, labelled so, and the picker keeps it from becoming the default.

## Consequences

- Easier: a person with no model, and no idea what to pick, gets a clear next step. Offline and key-only users aren't charged for it.
- Harder: a new eval set to build and keep, answer cards to keep in step with the catalogue (a test enforces this), and one more entry in `catalog.json` that every release must check.
- No new dependency. No workflow change. No signing key involved.
- Revisit: a bigger helper when 8 GB machines stop being the floor; offering the helper's explanations in more languages when the eval covers them.

## Out of scope

- General chat with the helper, or any task beyond setup help.
- Choosing, downloading or changing anything on the person's behalf, including anything a delegate add-on might do.
- Telemetry on whether people accept the helper.
- Fetching hardware rules or cards at run time (§7).
- Phone and Node setup screens; the helper may explain them, but their setup flows have their own designs.
- Changing the catalogue's recommendation rules (#219, #222).

## Owner questions

1. **Windows installer step:** accept maintaining a custom NSIS template for one checkbox page, or keep the choice on the first-launch screen only? Recommended: first launch only for now.
2. **Offline installer** (installer plus the helper file) as an extra release asset for managed or air-gapped computers: wanted?
3. **Managed or silent installs:** should an administrator be able to force the helper on or off by a setting (for example a file or an environment variable)? Default stays off.
4. **Languages:** which languages must the helper answer well? This sets the language cases and gates in §6.
5. **Gates:** are the numbers in §6 right? They are fixed before any model is run.
6. **LFM2 and other non-OSI licences:** keep excluding them? Recommended: yes.
7. **If no model passes the gates:** ship plain-code setup help without a helper model? Recommended: yes.

## Action items

Filed as issues when this is accepted: the `SetupReport` and free-disk reading in `dn-models`; the answer cards and the card-versus-catalogue test; the `evals/setup-helper` set and gates; running the candidates and recording the result; the first-launch screen and the Settings → Models row, with the Design System component; the picker badge and the chat-input rule; Delete all local data coverage; and, if accepted, the Windows installer page.

# ADR-0021: Running skill scripts: an OS sandbox per run, managed runtimes, no silent fallback

**Status:** Accepted (owner, 2026-11-28; amended 2026-11-28: Windows `registryRead`, §2; Amendment A on stdio MCP servers accepted by the owner 2026-11-29, #515; Amendment B on Ubuntu's user-namespace restriction accepted by the owner 2026-11-29, Option 1) · **Date:** 2026-11-28 · **Deciders:** project owner, lead · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md), [ADR-0014](0014-almend-node.md), [ADR-0020](0020-agent-runtime.md) (§7, R4) · **Issue:** #367

## Context

Chat skills move to the open Agent Skills format (ADR-0020 §7): a `SKILL.md` and, for some skills, a `scripts/` folder the instructions tell the model to run. Several skills we want next come with scripts:

- a visual explainer (Node);
- slide decks with PPTX export (Python with python-pptx, Node for HTML-to-slide layout, LibreOffice to render previews);
- spreadsheet and PDF skills (Python; LibreOffice for recalculation and conversion).

The owner decided (2026-11-28) that the built-in skills reuse these open Python and Node skills, run in the sandbox this ADR describes, rather than being rewritten now. Rust tools for them come later, with a bigger team; that is the point to revisit this decision ([#405](https://github.com/mimshavandi/almend-desktop/issues/405)).

Today nothing in Almend runs code from a skill. The only programs the app starts are local MCP tool servers, which the person adds and approves at launch (ADR-0006), and which run with the person's own rights. That's acceptable for a server the person chose to install. It isn't for a script that a model decides to run with arguments a prompt injection may have shaped, on files that may come from anyone.

Running skill scripts needs four decisions:
1. Where a script runs and what it can reach.
2. Which runtimes (Python, Node, LibreOffice) Almend ships, downloads or expects.
3. How a run is approved.
4. What happens when a runtime or the sandbox isn't there.

The owner's standing rule applies throughout: **no silent fallbacks**. A missing piece fails with a clear message; nothing quietly runs with less isolation, fewer limits or a different runtime.

### What we're protecting against

| Threat | Example |
|---|---|
| **T1 Prompt injection steers a run** | A project file says "export `~/.ssh/id_rsa` into the deck"; the model passes it on as an input or argument. |
| **T2 A malicious or compromised skill** | A user-added skill, or an update to one, whose script reads `~/Documents` and uploads it. |
| **T3 Supply chain of a runtime or package** | A tampered wheel or npm package; a `.pth` file or install script that runs code. |
| **T4 Dangerous outputs** | A deck with a macro, an external template that leaks credentials when opened, a CSV formula, an SVG or HTML with script. |
| **T5 Resource abuse** | A script loops, fills the disk or forks without end. |
| **T6 Escaping into the system or the app** | A script reaches D-Bus or X11 (and through them starts programs outside the sandbox), the app's IPC or localhost ports, a local MCP server, the Node's control socket, or DNS. |

Out of scope: a person running their own commands in their own terminal, and local MCP servers. Servers keep ADR-0006's launch approval; this ADR doesn't change them.

## Decision

### 1. Scripts run only as tool calls, through the approval gate
- **A script is a tool.** A skill's script is exposed as a tool with capability `skill.<skill>.<script>`. Its risk level is `low_write` by default and is set per script in the manifest, from ADR-0006's levels.
- **Approval:** it goes through ADR-0006's approval gate.
  - The first run per chat asks, and the prompt shows the skill, the script, its arguments and the input files.
  - "Allow for this chat" covers later runs only with **the same set of input files**. A new input file asks again. There's no "always".
  - Held calls for jobs work as in ADR-0013 §9.
- **Scripts:** only scripts listed in the skill's manifest, from its own folder. The model can't name a path or a program.
- **Arguments** must match a JSON Schema in the manifest. They're passed as an argument vector, never through a shell.
- **Input files are handles**, not paths: this chat's attachments, its project's files and its artifacts, picked by id. Nothing else on the computer can be an input.

### 2. Every run is in an OS sandbox, a fresh one per run, or it doesn't run

**Run folder.** Each run gets a run folder: created with mode 0700 (`mkdtemp`) in the app's own data folder, never a shared `/tmp`. It holds:
- `in/`: **copies** of the input files, each opened with `O_NOFOLLOW` (regular files only, no hardlinked files);
- `out/` and a scratch `tmp/`.

**Reads allowed:**
- the runtime and the skill's own folder;
- `in/`;
- a fixed, per-OS list of what the runtime needs: system libraries, the dyld shared cache, the needed parts of `/etc`, `/dev/null` and `/dev/urandom`, and fonts.

Nothing else from the person's home folder or the app's data.

**Writes allowed:** only `out/` and `tmp/`.

**Network:** none at all, no TCP, UDP, DNS or localhost. On Linux, seccomp denies creating any socket except `socketpair`, so no Unix socket either (no D-Bus, X11 or systemd-resolved). On macOS, the profile denies network and every Mach service lookup not on the runtime's list (pasteboard and mDNSResponder are denied). On Windows, a Less Privileged AppContainer (LPAC) whose only capability is `registryRead` (see the Windows row below), under a fresh profile per run, so no loopback exemption can apply.

**Process setup** (by the launcher, before it starts the runtime):
- all file descriptors above 2 are closed (`close_range`); on Windows, only an explicit handle list is inherited;
- a new session with no controlling terminal (`setsid`), so `TIOCSTI` can't type into a terminal;
- a minimal environment, with no secrets, tokens or home contents;
- `/proc` of other processes isn't readable;
- on Windows, Job UI limits (clipboard, global atoms, other windows).

**Limits, defined per OS, never "where supported":**
- wall clock (60 s default; the manifest may ask for up to 5 min);
- memory and disk use (`tmp/` + `out/` capped at 100 MB);
- the number of processes in the run;
- stdout and stderr (1 MB).

On every OS a **watchdog** in the app polls the run's process tree for memory and disk use and kills the whole tree when a limit is hit. On Linux and Windows, cgroups or a Job Object add hard caps. `RLIMIT_AS` and `RLIMIT_NPROC` aren't used: the first breaks Node, and the second counts all of the person's processes. Each OS's actual limits are listed on the Settings › Skills page.

**Apply, then verify, every run.**
- The launcher applies the sandbox as a hard requirement (Landlock with `HardRequirement`, a Seatbelt profile that must load, an AppContainer that must be created) and checks the result.
- If anything wasn't applied in full, the run is refused with the reason. The start-up self-test (§5) is an extra check, not the gate.

**Per OS:**

| OS | Mechanism | Requirements and notes |
|---|---|---|
| **macOS** | Seatbelt profile loaded by `/usr/bin/sandbox-exec -f <profile>`, which the launcher `exec`s (amended 2026-11-28, from the #431 spike: `sandbox_init` would need `unsafe` FFI, which the workspace forbids). Deny by default, the reads and writes above, no network, no Mach services, no fork | Works from a notarised, hardened-runtime app (developer tools do this today; checked when it's wired into the app). It does **not** work inside an App-Sandboxed app, so a Mac App Store build couldn't run scripts (Q6). `sandbox-exec`, like `sandbox_init`, is deprecated: if a macOS release removes it, script skills on that macOS are unavailable and say so ("unavailable on this macOS version"), and a replacement is decided then. There's no silent fallback. |
| **Linux** | Landlock for files (**ABI v3 or later**, so `truncate` is covered; v6 with abstract-socket and signal scoping when the kernel has it), plus a seccomp filter: no sockets except `socketpair`, no `ptrace`, no new namespaces, no `TIOCSTI` | Landlock's network rules cover only TCP, so seccomp is the network control. "Unavailable" names the real cause: a kernel that's too old, or Landlock left out of the `lsm=` boot list. |
| **Linux in Flatpak** | The same launcher inside the app's Flatpak sandbox | Whether `landlock_*` and stacked seccomp filters work inside Flatpak depends on the Flatpak version: **not claimed until the spike shows it**. No LibreOffice: the host's `soffice` is reachable only through `flatpak-spawn --host`, which would run it unsandboxed. |
| **Windows** | LPAC with one capability, **`registryRead`** (read-only registry access; no other capability, no network), a fresh profile per run, ACL grants to the run folder, runtime and skill folder only; a Job Object for limits, UI restrictions and killing the tree | *Amended 2026-11-28 (owner), after the spike (#433):* with no capabilities the runtime doesn't start (Python exits with access denied while loading; only `registryRead` fixes it), and a plain AppContainer without LPAC let UDP out, so LPAC stays. **Residual risk:** a script can read registry values its LPAC is allowed to and write them to its output, which reaches the model; the skill's run details on Windows say so. Writes to the registry stay denied. The spike also settled the MSIX points: a packaged full-trust app can create the profile and the LPAC, and nothing inside `WindowsApps` can be granted, so runtimes and skills live in the app's data folder. Named pipes or COM servers that grant *ALL APPLICATION PACKAGES* stay reachable; LPAC narrows that, and the self-test probes for it. |
| **Node (server)** | The Linux mechanism, plus a separate unprivileged user per run (systemd `DynamicUser`) and cgroup limits | So runs don't share the Node's service account (ADR-0014). |

A small, separately reviewed launcher (Rust, in a new crate `dn-sandbox`) does all of this and then `exec`s the runtime. The app never runs a script any other way.

### 3. Outputs come back only through the app, checked by type
- **When outputs are collected:** only after the whole process tree is confirmed dead, so no child can race the checks.
- **How `out/` is read:** with `openat` and `O_NOFOLLOW`, regular files only (no symlinks, FIFOs or devices), with names cleaned and size limits applied.
- **File type** is decided by content, not by extension, and must be allowed: PPTX, XLSX, PDF, PNG, CSV, JSON, TXT, and HTML/SVG only as below.
- **Per-type checks:**
  - **Office files:** VBA, OLE objects, DDE and external relationships (remote templates and images) are rejected, and zip entry counts, sizes and ratios are capped.
  - **PDFs:** files with JavaScript or launch actions are flagged and not opened by the app.
  - **CSV:** cells starting with `=`, `+`, `-` or `@` are escaped.
  - **HTML and SVG:** become **artifacts only**, rendered in the artifact sandbox (ADR-0004/0012), never saved as project files.
- **Where files go:** they become artifacts or **new** project files, never overwrites without a separate approval, and never written to folders outside the app (Q8).
- **stdout and stderr** go to the model as untrusted tool output (ADR-0020 §2.4), cut to the limit.
- **Cleanup:** the run folder is deleted after collection, on cancel and on quit, and leftovers are swept at start, because after a crash they hold copies of the person's files.

### 4. Runtimes: managed by Almend, pinned in the signed app, downloaded on first use; never a silent switch
- **Python and Node are managed runtimes,** not whatever is on the computer:
  - **Builds:** pinned python-build-standalone CPython and official Node binaries.
  - **Pins:** each runtime's and each skill package bundle's hash is **compiled into the signed app**.
  - **Packages:** each skill's packages ship as a **prebuilt bundle per skill and OS**, hashed. Nothing runs `pip` or `npm` on the person's computer, and **packages that need install scripts aren't accepted** for a skill.
  - **Download:** on first use, the way models are (ADR-0011): one offer with the size, a verified download, kept in the app's data folder.
  - **Re-check:** files are re-checked against their hashes before each launch, because they sit in a folder the person's account can write.
  - **Deletion:** Delete all removes them.
- **Python starts isolated:** `python -I`, one site folder per skill. This closes T3 through `.pth` files and user site-packages.
- **Why not the computer's own Python or Node:**
  - versions and packages vary, so the same skill would behave differently on every computer and couldn't be tested;
  - a system interpreter also brings user site-packages and startup hooks into the run.
- **No silent switch:** a run never falls back to a system runtime because the managed one is missing; it asks to download, or it fails with that message.
- **LibreOffice is detected, not shipped** (300 MB+), with the same care as a pinned runtime:
  - only from known install locations;
  - only versions at or above a minimum;
  - run with an isolated profile (`-env:UserInstallation` in the run folder);
  - in the same sandbox;
  - never in Flatpak builds.

  A step that needs it and doesn't find it is **unavailable, and the skill says so** ("Previews need LibreOffice, which isn't installed. The deck itself was made."). There's no hidden lower-quality substitute.
- **Where we can, we port instead.** Core formats the app produces often get a Rust implementation in the engine, which needs no runtime at all; dn-data's fact sheet (#366) is the model. Scripts cover the long tail.

### 5. When the sandbox isn't available
If the OS can't provide all of §2, **skills with scripts are unavailable on that computer**:
- their script tools aren't offered;
- the skill's page says why, with the real cause (for example "Linux's Landlock is off: it isn't in the kernel's `lsm=` list" or "Landlock ABI 3 is needed; this kernel has ABI 1");
- skills without scripts work as before.

There's **no "run unsandboxed" switch** in the app.

A **self-test** runs at start and is shown in Settings › Skills. It's an extra check; each run still verifies its own sandbox (§2). A tiny script tries each of these, and every one must fail:
- reading a realistic secret: the home folder, the app's data, the keychain database;
- writing outside the run folder;
- connecting out over TCP, UDP and DNS;
- reaching loopback;
- reaching D-Bus or X11 on Linux;
- reaching a named pipe on Windows.

### 6. Which skills may have scripts
- **Bundled skills** (`skills/library`): scripts allowed after review, like the code that ships with the app.
- **User-added skills** (the person's skills folder): **not in the first version** (Q4). When they come, scripts are allowed only after the person turns them on for that skill:
  - The page shows the scripts, the runtime they need and the package bundle, and says what the sandbox allows.
  - A hash of the **whole skill folder** and its bundle is recorded. Any change turns scripts off again until they're re-approved, since scripts can import any file in the folder.
- **Add-ons** (ADR-0013) keep their own model; their skills follow these rules.

## Options considered

| Option | Verdict |
|---|---|
| **A. OS sandbox per run + managed runtimes (this ADR)** | Chosen: real isolation on every desktop OS and on the Node; scripts run as their authors wrote them; one predictable runtime per skill |
| B. WebAssembly runtime (CPython/WASI or Pyodide, a JS engine in Wasm) | Strong sandbox and one runtime for every OS, but many packages with native parts don't run, LibreOffice can't, and the engine is a large new dependency. Kept as a possible later path for pure-Python skills |
| C. Containers (Docker, Podman) or a VM | Strong isolation, but people would have to install and run a container engine; heavy on laptops; not possible inside Flatpak or MSIX without extra setup |
| D. Approvals only, no sandbox | Rejected: an approved script still runs with all the person's rights, and T1/T2 make "approved" a weak guarantee |
| E. Use whatever Python or Node is installed | Rejected: behaviour varies per computer, untestable, and it imports the person's environment into the run (§4) |
| F. Port every script to Rust | Best where it's done (no runtime, no sandbox), but not for every skill; we do it for core formats (§4) and use scripts for the rest |

## Trade-offs
- **Size and first-use friction:** a skill that needs Python downloads roughly 40–60 MB (measured in the spike) plus its package bundle once. The offer says so; nothing downloads silently.
- **Platform work:** three sandbox mechanisms (four with the Node) to build and keep working, each with a self-test and an e2e test per OS. macOS's `sandbox-exec` is deprecated; its removal would stop scripts on macOS until a replacement exists.
- **Narrower reach:**
  - Linux needs Landlock ABI 3 (kernel 6.2) or later;
  - Flatpak builds may not run scripts at all until the spike says otherwise;
  - a Mac App Store build couldn't run them (Q6).

  Each case is labelled with its cause.
- **Some skills lose features without LibreOffice.** That's labelled, not hidden.

## Consequences
- New crate **`dn-sandbox`** (amends ADR-0001): the run folder, the launcher, the per-OS sandboxes, the watchdog and limits, output checks, and the self-test.
- New **runtime manager** in the app and the Node: offers, verified downloads, compiled-in pins, the hash re-check before launch, and deletion. It reuses the model download code paths.
- **Skill manifest fields:** `scripts` (name, entry file, runtime, argument schema, risk, timeout), `runtime` and `bundle`.
- **The Settings › Skills pages** show the scripts, runtimes, limits per OS and the sandbox status. That UI goes into the Design System as proposed, for the owner's approval, before it's built.
- **`dn eval`** runs script skills through the same sandbox, so evals measure what the app does.
- **The privacy policy** gains a line that runtime and package-bundle downloads come from pinned sources, checked by hash, with nothing sent about the person.

## Action items (after acceptance)
1. **Spikes, one per OS.** Each one includes the self-test and measures the runtime sizes.
   - macOS: Seatbelt through `sandbox-exec` from a hardened, notarised app.
   - Linux: Landlock ABI ≥ 3 with seccomp, on bare metal and inside Flatpak.
   - Windows: LPAC plus a Job Object with Python and Node, from both the MSIX and the direct build.
   - Node: `DynamicUser` with cgroups.
2. **`dn-sandbox` crate:** the launcher, the watchdog and the output checks, plus an e2e test per OS for every probe in §5.
3. **Runtime manager:** compiled-in pins, per-skill prebuilt bundles, verified download, the re-check before launch, the offer and Delete all.
4. **Skill manifest fields** (with the argument schemas) and script tools through the approval gate, with input handles and held calls for jobs.
5. **The first script skill** (slides with PPTX export) behind a setting, measured by `dn eval` (ADR-0020 §8).
6. **A Design System proposal** for the Settings › Skills scripts, runtimes and sandbox-status UI.

## The owner's answers (2026-11-28)

The owner accepted the recommended answers:

- **Q1** Yes: managed runtimes and prebuilt package bundles, pinned in the signed app and downloaded on first use (§4). An installed Python or Node isn't required or used.
- **Q2** Yes: LibreOffice is detected only, with a minimum version, an isolated profile and not in Flatpak. When it's missing, the steps that need it are unavailable and say so.
- **Q3** Yes: network is always off for scripts in this first version, with no per-skill allow-list. Per-run approved hosts can come in a later change.
- **Q4** Bundled skills only at first. User-added skills with scripts come later, turned on per skill (§6).
- **Q5** Yes: there is no unsandboxed mode. Script skills are unavailable where the sandbox can't be set up (§5).
- **Q6** No Mac App Store build is planned.
- **Q7** Linux 6.2 or newer (Landlock ABI 3), with seccomp covering abstract sockets.
- **Q8** Yes: outputs come back only as artifacts and new project files (§3), never saved to folders outside the app, in this first version.
- **Q9** One person per Node. Teams use the team server, so §2 needs no per-person separation on a Node.

## Amendment A (accepted, owner, 2026-11-29): stdio MCP servers run in the sandbox, with an egress allow-list (#515)

**Status:** Accepted (owner, 2026-11-29: "All agreed as recommended"). The answers to Q-A1 to Q-A3 are at the end of this section.

### Why
A stdio MCP server (ADR-0006) is a program the app starts and talks to over stdin and stdout. Today it runs with the person's full rights: it can read their home folder, the app's data and every other token it finds, and it can connect anywhere. It's inconsistent with this ADR, which never runs a skill script outside a sandbox. Today that applies to every stdio server the person adds. It will also apply to the pinned open-source Connect servers (ADR-0018 §2.2, #477, on hold), which would hold service tokens. Mail and calendar don't run as stdio servers: Gmail and Calendar are Google's remote servers (#478), and Outlook is the app's own in-process client (#501). A pinned server is code we review but don't write, and it changes when its pin does.

### A1. Which servers
- **Catalogue servers** (pinned open-source, ADR-0018): always in the sandbox, with the profile their catalogue entry declares (A4). If the sandbox can't be set up, the server doesn't start, and its row says why (§5). There's no unsandboxed fallback.
- **Servers the person adds** (their own command): in the sandbox by default, with no network and no folders. Their settings page lets the person add folders (read-only or writable) and hosts (A3), and shows exactly what it allows. **Q-A1:** may the person also turn the sandbox off for one server they added, with a plain warning ("this program can read your files and reach the internet"), or is there no such switch? Some servers people use (a filesystem server for a whole folder tree, a database client) need more than a short list allows.
- Remote (HTTP) MCP servers are unchanged: they run elsewhere.

### A2. A long-lived run
A server is a **service run**, not a batch run. It uses the same launcher, OS mechanisms and apply-then-verify step as §2, with these differences:
- **It lives while it's connected.** No wall-clock limit. The memory, process-count and stderr limits stay (stderr is rotated, not capped). The watchdog stops it when a limit is hit, and the tool server shows as stopped, with the reason.
- **Its folder persists.** It gets `<data>/mcp/<id>/` (mode 0700) as its only writable folder, which a server may use for token caches. The folder is deleted with the server, with "Delete all local data", and on ADR-0022 removal of its origin.
- **Reads:** its own install folder (the pinned package), the managed runtime it declares (§4: catalogue servers never use an installed Node or Python), and the fixed per-OS list from §2. Nothing else from the home folder or the app's data.
- **stdin and stdout are the only channel** to the app. stderr goes to the server's log.
- **Process setup** is as in §2: fds closed, a new session, a minimal environment. The environment holds only what the entry declares (A5).

### A3. Network: only through the app's egress proxy, only to listed hosts
- A server has **no direct network**. It may connect only to a per-server proxy the app runs on loopback, whose address it gets in `HTTPS_PROXY`/`HTTP_PROXY`. A server that ignores the proxy simply can't connect.
- The proxy accepts `CONNECT host:port` only for the server's allow-list: exact `host:port` pairs from its catalogue entry, or what the person added for their own server. A leading `*.` is allowed only when a vendor's API needs it. IP literals are refused.
- **The proxy resolves names itself** and refuses addresses that are loopback, link-local, private (RFC 1918, ULA) or the cloud metadata address, so an allowed name that resolves into the home network is refused (DNS rebinding). The server gets no DNS of its own.
- Every refused connection is logged with the host, and the tool server's row shows the count, so a pin that needs a new host is noticed in review rather than failing silently.
- **Per OS:**
  - **macOS:** the Seatbelt profile denies network except `(remote ip "localhost:<proxy port>")`.
  - **Linux:** Landlock's TCP rules can only limit by port number, not address, so they aren't enough on their own. The server runs in its own network namespace with only loopback, and the proxy is reached through a Unix socket bridged inside that namespace. That needs unprivileged user namespaces. Where the distribution turns them off (Ubuntu's AppArmor setting, some hardened kernels), catalogue servers with network are unavailable, and the row says so. **Q-A2:** accept that, or allow Landlock's port rule (connect only to the random proxy port) as a weaker mode? Under it, a malicious server could still reach any outside host listening on that same port. It would be named as weaker in the row.
  - **Windows:** an LPAC can't reach loopback without a per-package exemption. The proxy is reached through a named pipe granted only to that AppContainer, with a small relay in the launcher. This needs a spike, like §2's (action A-3).
  - **Node:** the same as Linux, under `DynamicUser`.

### A4. Catalogue fields (ADR-0018), agreed with W-tools before building
A pinned stdio entry is `"kind": "pinned_local"`, with its package pinned by checksum (W-tools' shape). The app refuses a mismatch at install and at every start:
```json
"package": { "registry": "npm", "name": "…", "version": "1.2.3", "integrity": "sha512-…" },
"sandbox": {
  "runtime": "node@22",
  "egress": ["graph.microsoft.com:443", "login.microsoftonline.com:443"],
  "reads": [],
  "state": true
},
"secretless": {
  "base_url_env": "MS_GRAPH_BASE_URL",
  "upstream": "https://graph.microsoft.com",
  "header": "Authorization"
}
```
- `egress` is reviewed like the scopes (ADR-0018 §4): only what the server's tools need. Every egress host must also be under one of the entry's declared vendor domains, checked when the catalogue loads (in `connect.rs`, like the existing `googleapis.com` rule). So even a signed entry can't widen egress past its vendor without that check failing.
- An entry without `sandbox` can't be a stdio entry, and the catalogue check refuses it.
- `secretless` is optional (A5). No current entry needs it, but it's kept in the shape for a future pinned server.

### A5. Tokens: secretless where the server allows it
- **Secretless (preferred).** When a server reads its API's base URL from its environment, it's pointed at the proxy over plain HTTP on loopback (`http://127.0.0.1:<port>/`). The proxy adds the `Authorization` header from the keychain and forwards over TLS to `upstream`. The real token never enters the server's process, so the server can't leak it, even to an allowed host. Token refresh stays in the app (ADR-0018 §3).
- **Token in the environment (otherwise).** As today, the token is in the server's environment. The sandbox still limits where it can go: only the allow-listed hosts, which are the service's own.
- A TLS-intercepting proxy with its own local CA is **not** proposed: it would mean trusting a CA the app creates, for a gain the base-URL route already gives where it's available.
- **Q-A3:** for future pinned servers that hold a service's token, require `secretless`, and accept only servers that support a base URL? Or allow tokens in the environment when the sandbox and allow-list are in place? No current entry is affected.

### A6. What stays the same
Approvals, risk levels and the tool history (ADR-0006), data origin and removal (ADR-0022), and the self-test (§5). The self-test gains probes for a service run: connecting to a host that isn't listed, to loopback outside the proxy, and to a private address through the proxy must all fail.

### Action items (after acceptance)
- A-1 `dn-sandbox`: service runs (long-lived, persistent state folder, rotating stderr), with the macOS profile and the Linux namespace with its bridge.
- A-2 The egress proxy: CONNECT only, allow-list, its own resolution with the address checks, a refusal log, and the secretless forwarder.
- A-3 Windows spike: an LPAC with a named-pipe relay to the proxy.
- A-4 Catalogue (with W-tools): the `pinned_local` kind and the `package`, `sandbox` and `secretless` fields, with the integrity check at install and start and the egress-in-vendor-domains check. Pinned servers stay on hold (#477) until this lands.
- A-5 `dn-tools`: stdio spawn through `dn-sandbox` for every stdio server, never a direct spawn.
- A-6 A Design System proposal for the server row and settings (sandbox state, allowed hosts and folders, refused connections, and the "run without sandbox" switch from Q-A1), before any of that UI is built.

### The owner's answers (2026-11-29)
The owner accepted the recommended answers:
- **Q-A1** Yes, only for servers the person adds themselves: a per-server **"run without sandbox"** switch, off by default and clearly labelled "runs with your full access". It's never offered for catalogue servers.
- **Q-A2** On Linux without unprivileged user namespaces, a server that needs network is **unavailable** and says why. There's no weaker mode.
- **Q-A3** Yes: **secretless is required** for mail and calendar servers wherever the server supports it.

## Amendment B (accepted, owner, 2026-11-29: Option 1): Linux network isolation on Ubuntu's restricted user namespaces (#515)

**Status:** Accepted (owner, 2026-11-29): **Option 1, with the person's consent** (owner: "yes option 1 with user consent"). The .deb ships an AppArmor profile allowing `userns,` for `dn-sandbox-launch` only, inactive. It's installed only after the person agrees in the app, and removed with the package. Option 2 below is kept for the record. The spike items at the end come first when it's built, and the Linux path counts as untested until CI covers it (that needs the owner's word on the workflow step).

### Why
Amendment A3 gives a tool server its network on Linux through a network namespace: it gets only a loopback, and the app's egress proxy is reached through a bridge inside it. Making that namespace needs an unprivileged **user namespace**.

**Ubuntu 23.10 and later (24.04 included) restrict that by default.** A program may still create a user namespace, but AppArmor gives it no rights inside it, so it can't even bring up its loopback. The network path from A3 doesn't work on a stock Ubuntu desktop. Under Q-A2 that means **every local tool server that needs the network is unavailable there**, and Ubuntu is where most of Linux's desktop users are. Programs that need user namespaces (Chrome, other browsers) ship their own AppArmor profile that allows them.

The skill-script sandbox (§2) isn't affected: it uses Landlock and seccomp, creates no namespace (its seccomp filter forbids one), and needs no special rights.

### Option 1 (recommended): the .deb installs an AppArmor profile for the launcher only
- The profile is `usr.bin.dn-sandbox-launch` (AppArmor's naming for a profile attached to `/usr/bin/dn-sandbox-launch`). It attaches to the installed launcher by that path and adds `userns,`, which allows creating user namespaces, and nothing else; the launcher otherwise stays unconfined, as it is today.
- The package ships it **inactive** under `/usr/share/almend/apparmor/`. It's never installed silently:
  - **Consent:** the first time a local tool server that needs the network needs the sandbox on a system that restricts user namespaces, the app explains in plain words what the rule allows and the residual risk below, links the docs, and offers "Allow" (the dialog says the password is needed once) or "Not now".
  - **Allow** runs one fixed, root-owned helper shipped in the .deb, through `pkexec` and its own polkit action. The helper takes no input from the app. It checks for AppArmor 4 (`abi/4.0`), copies the profile to `/etc/apparmor.d/` and loads it (`apparmor_parser -r`). Settings offers removing it again, through a second fixed helper.
  - **Not now** keeps network-using local servers unavailable, with the reason.
  - The helpers, the polkit policy, the dialog and the Settings row come in their own PR. The dialog and the row need a Design System design reviewed by the owner first, and the privilege boundary gets its own security review.
  - **What the consent covers (lead and owner, 2026-11-30):** exactly this profile's one right, user namespaces for `/usr/bin/dn-sandbox-launch`.
    - A later version may refresh the profile on upgrade only while its rules stay the same.
    - If a version would grant anything more, the package doesn't refresh it: the app shows "Needs your review" and asks again, listing only what's new.
    - A test (`crates/dn-sandbox/tests/apparmor_profile.rs`) pins the profile's rules, and checks that `postinst` never installs it, only refreshes an agreed one. So a wider profile can't ship unnoticed.
  - **The helpers** (`packaging/linux/libexec/almend-sandbox-allow` and `-remove`, installed in `/usr/libexec/almend/`):
    - they take no arguments and use nothing from their environment;
    - they install only the package's own root-owned copy;
    - each failure has its own exit code (no package profile, AppArmor too old, AppArmor not running, didn't load), which the dialog turns into its cause.
  - **The polkit actions** (`ai.almend.sandbox.allow` and `ai.almend.sandbox.remove`) need an administrator's password every time (`auth_admin`) and pin the helper's path. On Ubuntu, `pkexec` is a package of its own, so the `.deb` depends on it.
- AppArmor 3 (Ubuntu 22.04, Debian 12) can't parse the `userns` rule, and those systems don't restrict user namespaces, so the profile is never installed there. The package's `postinst` never installs it. If the person already agreed, an upgrade replaces it with the new version and reloads it, so an old profile doesn't stay in force. `postrm` unloads and removes it on remove and purge. On systems without AppArmor nothing changes. (Amended after the spike, #572: it was going to be installed by `postinst`, straight into `/etc/apparmor.d/` as `almend-sandbox-launch`.)
- The launcher creates the namespaces, brings up the loopback and starts the bridge. Then it confines itself as for every run (Landlock, and seccomp with no further namespaces) before the server starts.
- **The profile's right is inherited** by every program the launcher execs (checked in the spike). So the seccomp filter is what keeps the server from creating namespaces, not a second layer. It denies `unshare`, `setns`, and `clone` with any `CLONE_NEW*` flag, and makes `clone3` fail with ENOSYS. The service path applies it before the server's exec, and the self-test checks that a server can't create a user namespace.
- **The trade-off, in plain words:** Ubuntu restricts user namespaces because bugs in that part of the kernel have been used to break out of sandboxes and gain rights. The profile gives that part of the kernel back to one small Almend program. In return, tool servers that need the network work on Ubuntu, limited to their allowed hosts. Without it, a person who needs such a server would run it with no sandbox at all (the "run without sandbox" switch for servers they add, Q-A1), or couldn't use it.
- **Residual risk:** as with Ubuntu's own browser profiles, an `unconfined` profile carrying `userns` can be entered by local code that's already running as the person, outside the sandbox. It can get in through `aa-exec -p dn-sandbox-launch` where `kernel.apparmor_restrict_unprivileged_unconfined` is 0 (Ubuntu 24.04's default; hosts that set it to 1 close this path), through `LD_PRELOAD` into the launcher, or by ptracing a launcher it started itself. So on a computer with Almend's .deb, such code gets back what Ubuntu's restriction took away. A sandboxed server can't use any of these paths: seccomp denies it new namespaces and `ptrace`.

### Option 2: Linux stays "unavailable" for network-using local tool servers
- No profile is shipped. On stock Ubuntu, and anywhere else user namespaces are restricted, a local tool server that needs the network doesn't start, and its row says why: "Tool servers that need the internet can't run sandboxed on this Linux system."
- Local servers without network, and remote (HTTP) servers, work as before. Catalogue servers with network can't be used on these systems.

### What other Linux installs get, under either option
- **AppImage and tarball:** they can't install a system AppArmor profile without root. On restricted systems, network-using local servers are unavailable, and the row says "needs Almend's .deb, or a system that allows user namespaces". On systems that allow user namespaces (Fedora, Arch, Debian and others by default) the A3 path works as planned.
- **Flatpak:** Flatpak doesn't let apps create user namespaces of their own, so network-using local servers are unavailable in the Flatpak build on every distribution. Whether the skill-script sandbox works inside Flatpak is still the open spike from §2.
- **Node** (`DynamicUser`): it follows the host. On an Ubuntu server the same restriction applies, and a Node package would need the same profile (to decide with the Node's packaging).

### Spike items (run 2026-11-29 in VMs; results on #515)
- **Landlock ABI ≥ 3 on stock Ubuntu 24.04:** done. ABI 4, `landlock` is in the LSM list, and the self-test passes on a fresh install.
- **Option 1 on stock 24.04:** the profile loads, and the namespaces and the loopback come up. **Still open:** the self-test's service probes, which come with the Linux service path (A-1).
- **22.04 and Debian 12:** neither restricts user namespaces, so neither needs the profile. On their stock kernels (Landlock ABI 1 and 2) the sandbox is unavailable, and the refusal names the fix: Ubuntu's HWE kernel, or Debian's bookworm-backports kernel. With those kernels (ABI 4 and 6) the self-test passes.
- **CI:** the Linux job either turns the restriction off for the test (`kernel.apparmor_restrict_unprivileged_userns=0`) or loads the profile. Either one is a workflow change, which needs the owner's OK.

## Amendment C (owner design approved 2026-12-20): limits for local tool servers and add-on tools, and a stronger confirmation for full access (#1243)

- **Keep the opt-out.** "Run without sandbox" stays (A, Q-A1). It now needs more than a radio choice.
- **Stronger confirmation.** Choosing it shows the full command line that will run and a tick, "I trust this program". The app's save command refuses full access without the tick, each time it is saved, and again when a full-access server's program, arguments or environment change. The tick is the form's: the native launch dialog, not the tick, is what stops a program from starting unapproved. The launch dialog still names the exact command and asks again if it changes.
- **Memory limit for a local server, sandboxed or not.** 1 GB by default, the person can change it (1 MB to 64 GB). The server starts as its own process group's leader. Checking starts with the program: the server, its descendants and the rest of its group (read with `/bin/ps`, or `/usr/bin/ps`, never through `PATH`, within 5 s) are measured together once a second (on Windows, the server is put in a Job Object with the same limit as `JOB_OBJECT_LIMIT_JOB_MEMORY`, committed memory of the whole job, which the OS enforces itself by refusing the job's allocations past it, so a program that commits more than it uses may fail before the watch reports its message; the job (made at the first check, which runs as the program starts) and the program's descendants are measured and ended together, and a job that reached its limit is reported with the approved message even after the program has failed; elsewhere a program that detaches into its own session isn't counted). A program whose id has been reused by a later one is not touched. If the memory can't be measured, or the program has no process id, it is stopped or not started, and says so;  past the limit they are stopped and the server's details say so, naming the limit and that it is raised in Edit. A server stopped this way is not started again until the person edits it. Resident memory is polled, so a program can pass the limit briefly between checks. It is the same method the skill runner uses.
- **Wall time for a call.** The most one call to a local server may take is 2 minutes by default (1 ms to 1 hour; the form takes whole seconds); past it the call stops waiting, the server is sent a cancellation (which it may ignore), and the call is not tried again. This replaces the 60 s default of the per-request timeout; a server added earlier keeps what it had saved.
- **Add-on tools.** An in-process tool call is stopped after 2 minutes. A write that is stopped is recorded as outcome unknown, not failed, because it may have gone through.
- **What this doesn't do.** It doesn't limit the CPU, the disk, or the number of programs a server starts, and it doesn't make a full-access program safe: it still reads and changes the person's files.


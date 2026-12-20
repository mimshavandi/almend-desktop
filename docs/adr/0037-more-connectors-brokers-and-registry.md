# ADR-0037: More connectors: a larger signed catalogue

**Status:** Proposed. Nothing here is built, and no code changes with this document. The questions in §5 are for the project owner. · **Date:** 2026-12-20 · **Deciders:** project owner, lead · **Extends:** [ADR-0018](0018-connect-catalogue.md) (the Connect catalogue) · **Relates to:** ADR-0006 (tools and approvals), ADR-0009 (security baseline), ADR-0021 (running skill scripts, the sandbox), ADR-0022 (data origin and retention), ADR-0023 (the skill and tool-server scanner)

## Context

People want Almend to work with more of the services they use. Today there are two ways to get a service in:

- **Connect** ([ADR-0018](0018-connect-catalogue.md)): a signed catalogue of reviewed tool servers. The catalogue on `main` has seven entries, all vendor-hosted remote servers: Linear, Notion, Sentry, Cloudflare, Hugging Face, Gmail and Google Calendar (`apps/desktop/connect/catalogue.json`, format 1, serial 3). The format has one kind of entry (`vendor_remote`) and two ways to sign in (OAuth with self-registration, or the person's own OAuth app at Google or Microsoft); the pinned local server and the API-token entry that ADR-0018 describes are not in the format yet (`crates/dn-tools/src/catalogue.rs`).
- **Add a tool server yourself** (Settings → Tools → Add tool server): a program on the computer (a system dialog shows the exact command before it first starts, and the person chooses a sandbox or "run without sandbox") or a remote HTTPS server by its address, with optional headers and sign-in in the browser. Nothing in this flow says who runs the server.

**Considered and not adopted:** hosted connector services. They hold the person's sign-ins and relay calls outside the person's computer, so data passes through a third party, stored copies can't follow our retention rules (ADR-0022), and the app would need credentials of its own to give each person a connection. That doesn't fit Almend's promise that data goes between the service and the app. The comparison is kept privately.

This ADR proposes growing the signed catalogue from the official MCP Registry and other open sources. Facts about the registry and the candidate servers are from their own pages and repositories, checked on 2026-12-20; what could not be confirmed is marked.

## 1. The signed catalogue from open sources

### 1.1 What the official MCP Registry is and isn't

(`registry.modelcontextprotocol.io`, read-only API checked 2026-12-20.)

- A public list of servers with their address (`remotes`) or package (npm, PyPI, NuGet, Cargo, OCI, MCPB), repository, version and status (`active`, `deprecated`, `deleted`). Listing is open; the API needs no key. It is labelled "preview", with the `v0.1` API frozen since 2025-10-24, and has no stated uptime promise or published rate limit.
- A namespace is checked: a GitHub login for `io.github.<name>/*`, a DNS record or well-known file for a domain name. Package ownership is checked through a marker in the package.
- **It does no code review or scan.** Its moderation policy says it won't remove low-quality servers or servers with vulnerabilities, only illegal content, malware, spam and broken servers, and runs a best-effort sweep of package references against a malware advisory database. Live entries include third-party proxies and connector services, so a vendor's name in an entry proves nothing.
- Entries have no structured sign-in field and no filter for "remote" or "package"; both are done on our side.
- Registry metadata is dedicated to the public domain (CC0) with no warranty, and an app may not imply it is the registry.

So the registry is a **discovery feed**. Trust comes from our review and our pin, never from being listed.

### 1.2 Selection criteria

An entry may be proposed only if all of these hold. Anything else is excluded with its reason noted.

1. **Well known:** a service people use daily, or a widely used reference server. Several servers for one service: one is chosen, the others are named in the review note.
2. **Maintained:** the vendor, or an open-source project with a release or commit in the last six months and a way to report security problems. For a hosted server, the vendor's own documentation names it.
3. **Direct:** it runs locally in our sandbox, or talks directly to the vendor. Never through a hosted connector service or proxy. Registry entries that are proxies of another company's service are out.
4. **Licence:** for a local server, a permissive licence on the repository's own licence file (MIT, Apache-2.0, BSD, ISC); the file, not the registry entry, is what is checked. For a hosted server, the vendor's terms at a public address, as ADR-0018 already requires.
5. **No registered client of ours needed:** the server's sign-in lets a client register itself (ADR-0018 §2.1). Servers that only allow marketplace-listed or pre-registered apps (Slack, Figma) wait for an owner decision on registered apps (§5).
6. **Not reading Google or Microsoft mail, calendar or files:** those stay on the direct, device-held routes of ADR-0018 §2.

### 1.3 Review steps for each entry

1. **Source check.** The vendor's page confirms who runs it and how sign-in works, as the catalogue README requires; for a local server, the repository, the release tag and the package are the ones the registry names.
2. **Licence and ownership check** on the licence file, and the registry's namespace proof (a GitHub organisation or a verified domain), recorded in the review note.
3. **Pin.** Local: version plus a checksum of the package (or container digest); remote: the exact address. The pin is part of the signed entry.
4. **Tool review.** The tools are listed from a real connection. Each gets a risk level (only ever stricter than the app would give it, as today); tools that send, write money, delete or run code are `approval_required`, and `only_listed_tools` is set for any entry with such tools (ADR-0018 and the catalogue README).
5. **Scan the tool descriptions** with the skill scanner (ADR-0023). The crate has a function for text that isn't on disk, such as a tool server's description, but nothing calls it for tool servers on `main` (tracked in the AISVS assessment's issue about finishing the scanner wiring). Until it does, the reviewer runs it by hand on the listed descriptions and records the result; the entry isn't listed with a High finding.
6. **Data metadata.** `data` says in plain words where the person's data goes; `data_rules` is set where ADR-0022 requires it; for a local server, the sandbox settings (hosts, folders, programs) are the narrowest that work and are in the entry.
7. **Second look at what the server can reach:** a server with shell, file or browsing power (below) is reviewed with its sandbox settings and gets a high-risk note in the entry text.
8. **Record** the review (date, sources, scanner result, decision) in the pull request that adds the entry.

### 1.4 Signing in batches

The catalogue is signed by hand with the owner's key (`scripts/connect/sign-catalogue.mjs`; the key stays on the owner's own hardware; the release workflows refuse a stale signature). So entries are added in **batches**: a pull request adds the entries and their review notes, the reviewer and the owner read them, and the owner signs once for the batch. Serial goes up with each signed catalogue. Suggested batch size: up to ten entries.

### 1.5 Update and revocation

Today a catalogue reaches people only inside an app release. That is too slow for a revoked entry (for example a package found to be malicious). Options for the owner (§5):

- **App releases only (today).** No new network request. A bad entry stays until the next release. An entry that stops meeting the rules is marked "no longer reviewed" in the next catalogue (ADR-0018 §4).
- **A signed catalogue file fetched from our own static address, opt-in.** The app checks the signature with the key it already has, refuses a serial that isn't higher (the format already says this: `serial`), and keeps tool rules for removed entries as they are. It costs one small request that reveals the person's address to our host, so it is off until the person turns it on, and the request carries nothing else.
- **A short signed revocation list** on the same terms: ids and versions to stop offering or to turn off, never anything to install.

What happens when an entry is revoked and already installed: it is marked "no longer reviewed" and the person is offered removal; it is never removed or switched off silently (ADR-0018 §4), except that a revoked *package* for a local server is not started again until the person confirms, because an unsafe package is a different risk from a changed vendor.

### 1.6 What must be built

- **A `pinned_local` kind of entry** (ADR-0018 §2.2): package type, identifier, version, checksum, and sandbox settings, using the existing sandboxed stdio path (`StdioSandbox::Sandboxed`).
- **A way to run `npx`, `uvx` or a container image**: the person needs the runtime installed, or Almend provides managed runtimes (ADR-0021 §4, not built). Wave 2 below depends on this.
- **An API-token sign-in** (an entry whose sign-in is a personal access token stored in the keychain), if any token-only server is listed. Today `SignIn` is only OAuth or the person's own Google or Microsoft app.
- **The scanner wired for tool descriptions** (above).
- **Review tooling:** a script that lists a server's tools from a real connection and prints the draft entry, so reviews are repeatable.

### 1.7 First batch: 20 candidates

From the registry and each project's own repository and vendor pages, checked 2026-12-20. "Remote" means a vendor-hosted server reached directly; "local" means a package run in our sandbox. Licences are from the repository's licence file. Auth type for several remotes could not be confirmed from the pages read; those are marked "check", and no entry is listed until its sign-in is confirmed to work with self-registration.

**Wave 1: remote, no runtime needed (can start once the catalogue knows how to sign in to each):**

| # | Service | Maintainer | Kind | Licence or terms | Latest activity | Notes and risks |
|---|---|---|---|---|---|---|
| 1 | GitHub | Vendor | Remote (also local container) | MIT (repo) | v2.4.1, 2026-12-17 | Sign-in on the remote: registry shows a token header; OAuth not confirmed. Write tools (merge, push, delete); a read-only route exists. Issue text can carry injected instructions. |
| 2 | Atlassian (Jira, Confluence) | Vendor | Remote | Apache-2.0 (repo holds docs only; the server is the vendor's) | commit 2026-11-30 | OAuth 2.1 or an API token, per its README (the server is the vendor's). Write and edit tools. |
| 3 | Asana | Vendor | Remote | Vendor terms | v2 server current; the older route shuts down 2026-05-11 | No registry entry; documented by the vendor. Sign-in may need an app id: check. |
| 4 | Todoist | Vendor | Remote | MIT (repo) | v26.1.0, 2026-12-19 | Sign-in: check (OAuth on the remote per its docs; client registration not stated). Delete and complete tools. Repository moved to `todoist/todoist-mcp`. |
| 5 | Airtable | Vendor | Remote | Vendor terms | registry entry dated 2026-05-08, not re-verified | Vendor page not read (404); sign-in unconfirmed. Creates and updates records and bases. |
| 6 | Supabase | Vendor | Remote (also local npm) | Apache-2.0 (repo) | v0.22.0, 2026-12-16 | SQL execution, migrations, project create and delete: high risk; read-only mode to confirm. |
| 7 | Stripe | Vendor | Remote | MIT (repo) | commit 2026-12-19 | Refunds, writes and, per its docs, money movement with confirmation in the dashboard. High risk: read-only scope first. Refresh tokens expire after 14 days per its docs. From 2027-01-11 it stops accepting full-access secret keys and restricted non-agent keys, so only OAuth or an agent key work. |
| 8 | Canva | Vendor | Remote | Vendor terms | registry entry dated 2026-09-25, not re-verified | Vendor page not readable; sign-in and tools unconfirmed. Hold until checked. |
| 9 | Context7 (library docs) | Vendor | Remote or local npm | MIT | 4.9.15, 2026-12-18 | Sends the library name queried to the vendor, which shows what the person works on. No sign-in needed. |
| 10 | GitLab | Vendor | Remote (also self-hosted) | Vendor terms (repo licence not confirmed) | GA per its docs | Sign-in with an `mcp` scope or a token. Writes to merge requests and findings; has a read-only header. |

**Wave 2: local, in the sandbox (needs a runtime and the `pinned_local` kind):**

| # | Server | Maintainer | Package | Licence | Latest activity | Notes and risks |
|---|---|---|---|---|---|---|
| 11 | Filesystem | MCP project | npm | The repo's licence file says a move from MIT to Apache-2.0 is under way (both permissive; npm field says "see licence file") | npm 2.5.0, 2026-12-18 | Reads, writes, moves and deletes files in allowed folders. The sandbox is the real boundary. |
| 12 | Git | MCP project | PyPI | MIT | 2026.12.18 | Commit, reset and branch operations. |
| 13 | Memory | MCP project | npm | same | 2.2.4, 2026-12-18 | A local knowledge graph; saved text can carry injected instructions. |
| 14 | Sequential Thinking | MCP project | npm | same | 2.2.2, 2026-12-18 | No data, no network. |
| 15 | Time | MCP project | PyPI | MIT | 2026.12.18 | No data, no network. No licence file in its folder (MIT in its package metadata; root file covers it): confirm before listing. |
| 16 | Fetch | MCP project | PyPI | MIT | 2026.12.18 | Fetches any address: reaches the local network unless the sandbox's host list stops it, and returns page text that can carry injected instructions. Needs a host-by-host decision before it is listed. |
| 17 | Playwright | Vendor (Microsoft) | npm | Apache-2.0 | v0.0.88, 2026-12-17 | Drives a browser: arbitrary browsing, script evaluation, downloads. High risk. Needs browser binaries in the sandbox. |
| 18 | MCP Toolbox for Databases | Vendor (Google) | binary or container | Apache-2.0 | v1.21.0, 2026-12-18 | Reads and writes the person's own databases; it touches no Google mail or files. Needs the database host in the sandbox's allow-list. |
| 19 | Shopify Dev MCP | Vendor | npm | ISC | 1.19.8, 2026-12-17 | Docs and schema lookup only; not store administration. The package lists no repository, and the vendor's AI toolkit repository (MIT) is not its source: confirm before listing. |
| 20 | Trello | Community | npm | MIT | v1.8.1, 2026-07-25; last commit 2026-11-30 | The only Trello server found. Pin the scoped npm name `@delorenj/mcp-server-trello`; the unscoped name is another project. Needs the person's key and token (API-token sign-in). Archives and deletes cards. |

**Reserve:** Spotify (community; no release tags), `mcp-atlassian` (community, self-hosted Atlassian), Postgres MCP Pro (community; recent commit but last release 2025-05).

**Excluded, with the reason:** Slack (the official server accepts only marketplace-listed or internal apps), Box (needs an admin-created integration; the community server is archived), PayPal (no activity since 2025-10), Figma (only apps in its client list; the repository has no licence file), Dropbox (no official server found), Microsoft 365 work servers (tenant admin consent; Microsoft data), and every proxy or connector-service entry in the registry.

The registry's full list was not enumerated (searches read the first 100 results). This list is a starting point, not a survey.

## 2. Add any tool server by address, as it works today, with a label

Today the form takes any HTTPS address, optional headers and optional OAuth. That already covers a connector service whose account the person owns. It has one gap: the person isn't told when the address belongs to a connector service.

**Proposed behaviour (for the owner and the design reference, not built):**

- A short list of known connector-service hosts (kept privately, listed by address, no company named here) kept in the app and updated with it. When the entered address's host or its parent domain is on the list, the form shows the help text below before **Add tool server**.
- A person can still add the server. The label never blocks anything.
- For an address not on the list, nothing changes, so no service is blamed or praised by omission. The general line "This server's operator receives what the tools send and return" appears in the form's help for every remote address.

**Proposed help text (wording for the owner, and a marketing and legal read, before use):**

> This address belongs to a connector service. It signs in to your other services for you, keeps those sign-ins on its own servers, and sees the requests and results that pass through it, under its own terms and privacy policy. Almend's rules for mail and calendar (such as removing stored copies after 30 days) can't be applied on that company's side. For Gmail and Google Calendar, use Connect instead.

Short version (for the field's help line): "A connector service. It keeps your sign-ins and sees what passes through it. Use Connect for Gmail and Calendar."

Open point (§5): content that comes through a by-address server isn't tagged as mail or calendar, so ADR-0022's expiry rules don't apply to it. A person could be offered a switch "This server returns my mail or calendar" that turns the rules on for that server.

## 3. Recommendation

Grow the signed catalogue in reviewed batches (§1), and add the label and the mail-or-calendar switch for servers added by address (§2). Start with remote entries; build the pinned local kind and a way to run local packages before the local wave.

## 4. Consequences

- The catalogue grows slowly and visibly; each entry has a review note and a date.
- The format gains new kinds, so old apps refuse a catalogue they can't read (`format` already says so) rather than half-read it.
- The tool scanner becomes part of the review; wiring it for tool servers becomes a dependency.
- Some useful services stay out for now (Slack, Figma, Box, Dropbox) until a decision on registered OAuth apps.

## 5. Questions for the owner

1. Updates and revocation: app releases only, or an opt-in signed catalogue file and revocation list from our static address? (Recommendation: the opt-in file, off by default.)
2. May the catalogue list servers whose sign-in is a personal token stored in the keychain (GitHub on the remote, Trello)? (Recommendation: yes, labelled.)
3. Register OAuth apps for Slack and Figma, or leave them out? (Recommendation: leave out for now.)
4. List community-run servers with no vendor server, labelled and pinned, or vendor-only?
5. High-risk entries (Stripe, Supabase, Playwright): list read-only first, or hold back? (Recommendation: Stripe and Supabase read-only first; Playwright after local runtimes.)
6. Local runtimes: require Node or Python on the person's computer, or build managed runtimes first (ADR-0021)? (Recommendation: remote wave first.)
7. Is the list of known connector-service addresses and the help text's wording acceptable? It needs a marketing and legal read.
8. Add the "returns my mail or calendar" switch for servers added by address? (Recommendation: yes.)
9. Who signs, how often, and how big is a batch? (Recommendation: the owner signs a reviewed batch of up to ten, about once a month.)

## 6. Action items

1. Catalogue format: `pinned_local` kind, an API-token sign-in, review-note fields (ADR-0018 §2).
2. Wire the scanner for tool-server descriptions and the CLI command.
3. A review script that lists tools from a real connection and drafts an entry.
4. First batch of remote entries after sign-in is confirmed per entry; then the local wave.
5. The label and the switch, through the design reference.
6. If chosen: the signed catalogue and revocation fetch, off by default.

## 7. Sources

All pages checked 2026-12-20, through a summarising fetch tool; re-read before quoting.

- **MCP Registry:** `registry.modelcontextprotocol.io` (docs and `/v0.1` API) and `github.com/modelcontextprotocol/registry` (its moderation policy, terms of service, authentication and package-type pages). Candidate versions and licences are from each project's own repository, npm and PyPI pages.

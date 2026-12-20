# ADR-0037: More connectors: hosted brokers or a larger signed catalogue

**Status:** Proposed. Nothing here is built, and no code changes with this document. The questions in §9 are for the project owner. · **Date:** 2026-12-20 · **Deciders:** project owner, lead · **Extends:** [ADR-0018](0018-connect-catalogue.md) (the Connect catalogue) · **Relates to:** ADR-0006 (tools and approvals), ADR-0009 (security baseline), ADR-0021 (running skill scripts, the sandbox), ADR-0022 (data origin and retention), ADR-0023 (the skill and tool-server scanner)

## Context

People want Almend to work with more of the services they use. Today there are two ways to get a service in:

- **Connect** ([ADR-0018](0018-connect-catalogue.md)): a signed catalogue of reviewed tool servers. The catalogue on `main` has seven entries, all vendor-hosted remote servers: Linear, Notion, Sentry, Cloudflare, Hugging Face, Gmail and Google Calendar (`apps/desktop/connect/catalogue.json`, format 1, serial 3). The catalogue format has one kind of entry (`vendor_remote`) and two ways to sign in (OAuth with self-registration, or the person's own OAuth app at Google or Microsoft); the pinned local server and the API-token entry that ADR-0018 describes are not in the format yet (`crates/dn-tools/src/catalogue.rs`).
- **Add a tool server yourself** (Settings → Tools → Add tool server): a program on the computer (a system dialog shows the exact command before it first starts, and the person chooses a sandbox or "run without sandbox") or a remote HTTPS server by its address, with optional headers and sign-in in the browser. Nothing in this flow knows or says who runs the server.

Two other routes could bring many more services quickly:

- **A. Hosted connector brokers.** Companies that hold the sign-in to hundreds of services and offer them as one tool server (Composio, Pipedream, Arcade, Zapier and others).
- **B. A larger signed catalogue,** filled from the official MCP Registry and other open sources, reviewed by us and signed with the owner's catalogue key.

The owner asked for a comparison, a recommendation and a proposed decision. Facts about other companies are from their own pages, checked on 2026-12-20 (sources in §11). Pages were read through a summarising tool and are paraphrased here; wording and numbers should be re-read on the page before they are quoted outside this document. What could not be confirmed is listed, not guessed.

## 1. What a broker is, and what using one means

A broker runs the connection to a service for the app: it holds the person's sign-in to that service, receives the tool calls, makes the calls to the service, and returns the results. From the app, it looks like one remote tool server.

This matters for three promises Almend makes:

1. **"Your data goes between the service and this app; Almend's servers never see it"** (the Connect text today). With a broker, the data also passes through the broker's servers.
2. **Sign-in tokens stay on the person's device or Node** (ADR-0007, ADR-0018 §2.3). With a broker, the tokens are stored in the broker's cloud in every case found below.
3. **The data rules for mail and calendar** (ADR-0022: stored copies and derived data expire after 30 days, everything is purged on disconnect, nothing is used for training). Almend can enforce these on its own storage. It cannot enforce them on a broker's logs.

## 2. Route A: hosted brokers, from their own pages

Each cell is from the company's own page (§11). "Not stated" means the pages checked don't say.

| | **Composio** | **Pipedream** | **Arcade** | **Zapier MCP** |
|---|---|---|---|---|
| **How it is reached** | Remote MCP by URL (Streamable HTTP) at a shared endpoint, with browser sign-in or an API key; per-user URLs from its SDK. | Remote MCP by URL. The app authenticates with its own client credentials plus a header naming each end user; a separate hosted route for personal use exists. | Remote MCP "gateway" by URL (Streamable HTTP), with Arcade sign-in, the customer's own identity provider, or a project key plus a user header. | Remote MCP by URL (Streamable HTTP), with sign-in to the person's own Zapier account or a long-lived connection token. |
| **Whose account the connection belongs to** | The developer's project, or the person's own account on the shared endpoint. | The developer's project (the app has the credentials and names the end user). | The developer's project. | The person's own Zapier account. |
| **Where the person's sign-in tokens live** | Composio's cloud (encrypted at rest). An option keeps them in the customer's own cloud account (enterprise plan). | Pipedream's cloud (encrypted at rest). | Arcade's cloud (encrypted at rest). Self-hosting is offered (Helm; VPC and air-gapped on enterprise). | Zapier holds the credentials. How they are stored is not stated. |
| **Do calls and results pass through the broker?** | Yes in the cloud. "Bring your own cloud" and self-hosting only through its sales team. | Yes (its docs say all requests are made through its servers). Self-hosting is not described. | Yes in the cloud. | Yes. "Dedicated VPC or on-premises deployments are not currently available." |
| **Retention** | Payloads in execution logs deleted after up to one year. Zero data retention is a paid-plan feature; metadata is kept. | Connect "does not store or log request payloads or response bodies"; workflow logs follow plan retention. | Per its Cloud docs: logs configurable, up to one year; "training data" (which can include tool inputs and results) up to five years. Its privacy policy gives no periods. | Each call is recorded in the server's history; retention for it is not stated. Deleting the server deletes its logs. |
| **Training or other use** | Payload data is not used to train models; de-identified metadata may be, and is kept indefinitely. | Terms allow internal use of technical usage data; training on customer data is not mentioned. | No training on content from connected third-party accounts, per the privacy policy; wording elsewhere on "training our AI models" is unclear. | Terms allow de-identified "derived data" for model training, with an opt-out form; company and enterprise accounts are opted out by default. |
| **Region** | US or EU, as separate deployments. | AWS us-east-1; other regions not stated. | United States only. | AWS us-east-1; no EU-only option. |
| **Free tier and pricing** | Free: 10,000 calls a month, 3 members. A $18-per-seat plan (10,000 calls per seat, then $0.005 per call) is listed as "coming soon". | Free is for development only. First paid plan from $99 a month (annual) with 100 end users, plus $2 per extra user. | Free: 2,000 calls a month. Team: $25 a month plus $0.01 per call. | Free: 100 tasks a month. Paid from $19.99 a month (annual, 750 tasks). Each successful call counts as one task, with calls free until 2027-01-05. |
| **Client SDK licence** | MIT (monorepo). | The monorepo is under a "source available" licence that excludes commercial use; its TypeScript SDK repo showed the same text and should be checked by hand. | MIT (`arcade-mcp`, `arcade-py`), Apache-2.0 (`arcade-js`). | `zapier-mcp` is MIT but holds only plugins and skills; the SDK's README says MIT while its package licence points to Zapier's terms, so the two disagree. |
| **Compliance stated** | SOC 2 Type II and ISO 27001, listed on its pricing page under enterprise. | SOC 2 (Type 2 report on request). | "SOC 2 compliant"; the type is not confirmed. | SOC 2 Type II and SOC 3. |
| **Terms that matter for a third-party desktop app** | Customer is the data controller, Composio the processor (its DPA). | Pipedream is a processor under its DPA; the customer needs rights and consent for its own end users' data. | No data processing agreement found. | Use is "for your own internal business purposes"; reselling or hosting the service for others is not allowed. |

Other brokers looked at, in less depth:

- **Nango** (open-code, Elastic License 2.0; free tier of 10 connections; no EU cloud; self-hosting is an enterprise feature, and its free self-host lacks agent tool calls).
- **Merge Agent Handler** (per-user MCP URL; free tier; the Security Gateway "runs inline on the request path"; for Gmail, Calendar and Drive it states it has no OAuth app, so the customer registers one).
- **Paragon** (managed MCP on its infrastructure and a self-hostable MCP server whose repository is archived, with a README saying MIT and a package file saying ISC; no prices or free tier listed).
- **Docker MCP Gateway**, a local comparator rather than a broker: it runs servers in containers on the person's machine. Its GitHub repository is MIT-licensed but archived, and Docker's docs now describe the Gateway as an invite-only feature of its AI governance offer, so it is not an option to build on.
- **Cloudflare Workers** hosts a remote MCP server you write yourself; it is hosting, not a connector service.

Two others were checked and left out: Smithery says its connection services shut down on 2026-10-31, and Klavis's repository is archived and deprecated (its README says the hosted service is not shutting down and existing customers keep access). Smithery's directory is now run by Arcade, which matters when weighing Arcade as independent. Toolhouse, Pica, Workato/Make and the directories were not researched.

**Change of ownership.** Workday announced an agreement to acquire Pipedream on 2025-11-19, and its fiscal 2026 fourth-quarter results release (2026-02-24) reports the purchase as completed (read through a search summary, not the page itself). Pipedream's privacy page calls it "a Workday company". Pipedream's docs now say Workflows is deprecated from 2026-12-17, with workflow data deleted on 2027-04-30; Connect continues. What changes for Connect's terms was not confirmed.

**Security incidents.** Both brokers with the most detail disclosed incidents this year, which bears on "tokens stored in the broker's cloud". Composio's own bulletin (2026-05) describes an attacker reaching internal systems and customer credentials, and Composio revoking OAuth tokens across about 100 toolkits. Pipedream's status page and docs (December 2026) describe an attack on 2026-12-02 and 03, in which API keys of some customers' end users were compromised, and a revocation of all Connect client secrets and user keys on 2026-12-10. Third-party write-ups give connection counts that neither company confirms, so none are repeated here. The encryption-at-rest statements in the table are the vendors' own and pre-date these incidents.

### What A would mean for Almend's own promises

- **Whose account.** Pipedream, Arcade and the per-user routes of Composio need credentials owned by the *developer* of the app (a project, a key). Almend has no server and no account system, and ships one app to everyone: putting such a key in the app would share it with every install, and minting per-user sessions needs a server of ours. A first-party broker integration would need either a backend we run (against "no Almend server") or one broker account that all users share (against "no account"). Routes where the person brings their own broker account work without either: Zapier MCP (the person's own Zapier account), Composio's shared endpoint with browser sign-in or the person's own key, and Pipedream's personal-use route. Those already work through "add a tool server by address" today.
- **Cost to the person.** A free tier exists at each broker, but it needs an account with that company and its limits (2,000 to 10,000 calls a month in the free plans above). Paid plans start at about $19 to $99 a month.
- **Google data.** See §3.

## 3. Google's rules and brokers

Almend connects to Gmail and Google Calendar through Google's own hosted servers, signs in with OAuth in the browser, and keeps tokens on the person's device. Google's pages (§11):

- **Workspace AI Tools Addendum** (last modified 2026-11-24): an AI-driven tool must use a Google MCP; "Google Technical Information" (embeddings, indexes and similar) may be stored at most 30 days; nothing may be kept after the person disconnects; no training, fine-tuning, evaluation datasets or distillation. Its definitions list "proxy" and "third-party service" among the ways to access Google data, and it says the user acknowledges the risks of third-party tools. It has no explicit rule on a service that stores tokens and relays calls. The current developer pages for the hosted Gmail and Calendar servers could not be fetched in this check.
- **API Services User Data Policy:** Limited Use applies to raw, aggregated and derived data; transfers are not allowed unless an exception applies; human access is not allowed unless an exception applies. Restricted scopes (Gmail) need an annual security assessment by a Google-approved assessor, and the page says it applies to apps that access restricted data "from or through a third-party server". It does not say who must be assessed when a broker holds the OAuth client.
- **Own OAuth client:** in Testing status, refresh tokens expire after 7 days; unverified apps are limited to 100 new users in total (per Google's support page on the unverified-app screen); apps made through Personal mode are limited to the author's own account and need no verification.
- **What brokers say:** Arcade's default Google app says it passed verification for restricted scopes but its own docs call default apps for development, testing and personal use; Composio's managed Google app states no verification; Pipedream's docs say nothing about Google verification; Merge states it has no Google app (customers register their own); Nango says a managed app exists but not whether it is verified. None of these pages names Limited Use or the security assessment for its default app (Zapier's help pages carry a generic Limited Use line).

**What this means for us (to confirm with a lawyer, §9):**

- The broker would store tokens and relay Gmail data. The data would then sit in logs we can't purge or shorten: payload logs up to a year (Composio), logs up to a year and "training data" up to five years (Arcade). That can't be squared with ADR-0022's 30-day and purge-on-disconnect rules, which we apply whichever OAuth app is used.
- Whether a broker is a "GWS Access Point", whether handing data to it is a "transfer", and whether its OAuth client needs its own assessment are questions for a lawyer, not conclusions here.
- **Proposed rule:** the catalogue never lists a broker route for Google or Microsoft mail, calendar or files. Those stay on the direct, device-held routes of ADR-0018 §2.

## 4. Route B: growing the signed catalogue from open sources

### 4.1 What the official MCP Registry is and isn't

(`registry.modelcontextprotocol.io`, read-only API checked 2026-12-20.)

- A public list of servers with their address (`remotes`) or package (npm, PyPI, NuGet, Cargo, OCI, MCPB), repository, version and status (`active`, `deprecated`, `deleted`). Listing is open; the API needs no key. It is labelled "preview", with the `v0.1` API frozen since 2025-10-24, and has no stated uptime promise or published rate limit.
- A namespace is checked: a GitHub login for `io.github.<name>/*`, a DNS record or well-known file for a domain name. Package ownership is checked through a marker in the package.
- **It does no code review or scan.** Its moderation policy says it won't remove low-quality servers or servers with vulnerabilities, only illegal content, malware, spam and broken servers, and runs a best-effort sweep of package references against a malware advisory database. Live entries include third-party brokers and proxies, so a vendor's name in an entry proves nothing.
- Entries have no structured sign-in field and no filter for "remote" or "package"; both are done on our side.
- Registry metadata is dedicated to the public domain (CC0) with no warranty, and an app may not imply it is the registry.

So the registry is a **discovery feed**. Trust comes from our review and our pin, never from being listed.

### 4.2 Selection criteria

An entry may be proposed only if all of these hold. Anything else is excluded with its reason noted.

1. **Well known:** a service people use daily, or a widely used reference server. Several servers for one service: one is chosen, the others are named in the review note.
2. **Maintained:** the vendor, or an open-source project with a release or commit in the last six months and a way to report security problems. For a hosted server, the vendor's own documentation names it.
3. **Direct:** it runs locally in our sandbox, or talks directly to the vendor. Never through a third-party broker or proxy. (This is why registry entries from Smithery-like proxies are out.)
4. **Licence:** for a local server, a permissive licence on the repository's own licence file (MIT, Apache-2.0, BSD, ISC); the file, not the registry entry, is what is checked. For a hosted server, the vendor's terms at a public address, as ADR-0018 already requires.
5. **No registered client of ours needed:** the server's sign-in lets a client register itself (ADR-0018 §2.1). Servers that only allow marketplace-listed or pre-registered apps (Slack, Figma) wait for an owner decision on registered apps (§9).
6. **Not reading Google or Microsoft mail, calendar or files:** those stay on the direct routes in §3.

### 4.3 Review steps for each entry

1. **Source check.** The vendor's page confirms who runs it and how sign-in works, as the catalogue README requires; for a local server, the repository, the release tag and the package are the ones the registry names.
2. **Licence and ownership check** on the licence file, and the registry's namespace proof (a GitHub organisation or a verified domain), recorded in the review note.
3. **Pin.** Local: version plus a checksum of the package (or container digest); remote: the exact address. The pin is part of the signed entry.
4. **Tool review.** The tools are listed from a real connection. Each gets a risk level (only ever stricter than the app would give it, as today); tools that send, write money, delete or run code are `approval_required`, and `only_listed_tools` is set for any entry with such tools (ADR-0018 and the catalogue README).
5. **Scan the tool descriptions** with the skill scanner (ADR-0023). The crate has a function for text that isn't on disk, such as a tool server's description, but nothing calls it for tool servers on `main` (tracked in the AISVS assessment's issue about finishing the scanner wiring). Until it does, the reviewer runs it by hand on the listed descriptions and records the result; the entry isn't listed with a High finding.
6. **Data metadata.** `data` says in plain words where the person's data goes; `data_rules` is set where ADR-0022 requires it; for a local server, the sandbox settings (hosts, folders, programs) are the narrowest that work and are in the entry.
7. **Second look at what the server can reach:** a server with shell, file or browsing power (below) is reviewed with its sandbox settings and gets a high-risk note in the entry text.
8. **Record** the review (date, sources, scanner result, decision) in the pull request that adds the entry.

### 4.4 Signing in batches

The catalogue is signed by hand with the owner's key (`scripts/connect/sign-catalogue.mjs`; the key stays on the owner's own hardware; the release workflows refuse a stale signature). So entries are added in **batches**: a pull request adds the entries and their review notes, the reviewer and the owner read them, and the owner signs once for the batch. Serial goes up with each signed catalogue. Suggested batch size: up to ten entries.

### 4.5 Update and revocation

Today a catalogue reaches people only inside an app release. That is too slow for a revoked entry (for example a package found to be malicious). Options for the owner (§9):

- **App releases only (today).** No new network request. A bad entry stays until the next release. An entry that stops meeting the rules is marked "no longer reviewed" in the next catalogue (ADR-0018 §4).
- **A signed catalogue file fetched from our own static address, opt-in.** The app checks the signature with the key it already has, refuses a serial that isn't higher (the format already says this: `serial`), and keeps tool rules for removed entries as they are. It costs one small request that reveals the person's address to our host, so it is off until the person turns it on, and the request carries nothing else.
- **A short signed revocation list** on the same terms: ids and versions to stop offering or to turn off, never anything to install.

What happens when an entry is revoked and already installed: it is marked "no longer reviewed" and the person is offered removal; it is never removed or switched off silently (ADR-0018 §4), except that a revoked *package* for a local server is not started again until the person confirms, because an unsafe package is a different risk from a changed vendor.

### 4.6 What must be built

- **A `pinned_local` kind of entry** (ADR-0018 §2.2): package type, identifier, version, checksum, and sandbox settings, using the existing sandboxed stdio path (`StdioSandbox::Sandboxed`).
- **A way to run `npx`, `uvx` or a container image**: the person needs the runtime installed, or Almend provides managed runtimes (ADR-0021 §4, not built). Wave 2 below depends on this.
- **An API-token sign-in** (an entry whose sign-in is a personal access token stored in the keychain), if any token-only server is listed. Today `SignIn` is only OAuth or the person's own Google or Microsoft app.
- **The scanner wired for tool descriptions** (above).
- **Review tooling:** a script that lists a server's tools from a real connection and prints the draft entry, so reviews are repeatable.

### 4.7 First batch: 20 candidates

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

**Excluded, with the reason:** Slack (the official server accepts only marketplace-listed or internal apps), Box (needs an admin-created integration; the community server is archived), PayPal (no activity since 2025-10), Figma (only apps in its client list; the repository has no licence file), Dropbox (no official server found), Microsoft 365 work servers (tenant admin consent; Microsoft data), and every broker or proxy entry in the registry.

The registry's full list was not enumerated (searches read the first 100 results). This list is a starting point, not a survey.

## 5. Add any tool server by address, as it works today, with a label

Today the form takes any HTTPS address, optional headers and optional OAuth. That already covers route A where the person owns the broker account (§2). It has one gap: the person isn't told when the address belongs to a connector service.

**Proposed behaviour (for the owner and the design reference, not built):**

- A short list of known connector-service hosts (starting with Composio, Pipedream, Arcade, Zapier, Nango, Merge, Paragon) kept in the app and updated with it. When the entered address's host or its parent domain is on the list, the form shows the help text below before **Add tool server**.
- A person can still add the server. The label never blocks anything.
- For an address not on the list, nothing changes, so a new broker isn't blamed or praised by omission. The general line "This server's operator receives what the tools send and return" appears in the form's help for every remote address.

**Proposed help text (wording for the owner, and a marketing and legal read, before use):**

> This address belongs to a connector service. It signs in to your other services for you, keeps those sign-ins on its own servers, and sees the requests and results that pass through it, under its own terms and privacy policy. Almend's rules for mail and calendar (such as removing stored copies after 30 days) can't be applied on that company's side. For Gmail and Google Calendar, use Connect instead.

Short version (for the field's help line): "A connector service. It keeps your sign-ins and sees what passes through it. Use Connect for Gmail and Calendar."

Open point (§9): content that comes through a by-address server isn't tagged as mail or calendar, so ADR-0022's expiry rules don't apply to it. A person could be offered a switch "This server returns my mail or calendar" that turns the rules on for that server.

## 6. Comparing the two routes

| | **A. Brokers** | **B. Signed catalogue** |
|---|---|---|
| **Privacy** | Broker holds sign-in tokens and sees calls and results (all four checked). Logs up to a year; one keeps "training data" up to five years. | Same as today: data goes between the service and the app; local servers run in the sandbox with a host list. The vendor sees what it serves, and the entry says so. |
| **Local-first promise** | Weakest: a third party in the path, usually US-hosted (Composio offers an EU region). A first-party integration would need a backend of ours or a shared key. | Intact. Optional signed updates cost one request to our static host, off until chosen. |
| **Cost to the person** | An account with the broker; free tiers of 2,000 to 10,000 calls a month, paid from about $19 to $99 a month. | None beyond the service's own plan. |
| **Breadth** | Large (hundreds of services per broker); we couldn't verify the counts from primary pages here, so none are claimed. | Small to start (7 now, up to about 20 more per batch), grows with our review time. |
| **Review burden for us** | Low per service; we trust the broker's tools. Their descriptions can change without our review. | High per entry: source, pin, tool review, scan, signing. This is the cost of the promise in ADR-0018. |
| **Google rules** | Data would sit in logs we can't shorten or purge, and whether the broker is permitted and needs its own assessment is open. | Unchanged: ADR-0022 rules apply on our side; Google's servers directly. |
| **Terms risk** | Zapier's terms limit use to the customer's own internal business purposes; Composio's licence is for the customer's use; consumer apps are addressed by none of the four. | Our own review and signing; we carry the review quality. |

## 7. Recommendation

**Choose B, and add the help text for A. Do not build a first-party broker integration.** The lean was checked against the facts above, and it holds, for these reasons:

1. **The facts for A don't fit the app's promises.** Two of the brokers disclosed incidents involving customers' stored credentials this year (§2). Every broker found holds sign-in tokens in its own cloud and passes calls through it. Retention and training wording varies, and the logs can't be bound by ADR-0022. Three of the four need developer-owned credentials, which a desktop app with no server and no accounts can't hold safely.
2. **Where A works, it already works.** A person who owns a Zapier, Composio or Pipedream account can add its address today. The only thing missing is the label in §5, which costs almost nothing.
3. **B keeps what ADR-0018 chose.** The extra review cost is real: each entry needs the steps in §4.3. The batches in §4.4 keep it to a few signing sessions, and the first twenty cover project, code, documents, payments, databases and files.
4. **Two things in B need building before it can grow past remote servers:** the `pinned_local` kind, a way to run local packages, and an API-token sign-in. Until then, wave 1 (remote) is the first batch.

What would change the recommendation: a broker that holds tokens on the person's device or Node (the self-host or "bring your own cloud" options could allow that for an organisation's Node), or a clear statement from Google that a token-holding intermediary is permitted for restricted scopes with no extra assessment.

## 8. Consequences

- The catalogue grows slowly and visibly; each entry has a review note and a date.
- The format gains new kinds, so old apps must refuse a catalogue they can't read (`format` already says so) rather than half-read it.
- The tool scanner becomes part of the review. Wiring it for tool servers becomes a dependency.
- Some highly useful services stay out for now (Slack, Figma, Box, Dropbox) until an owner decision on registered OAuth apps.
- The help text states a data path to people who add a broker's address. That is a statement about other companies, kept factual and checked before shipping.

## 9. Questions for the owner

1. **Direction.** Do you accept B plus the help text, with no first-party broker integration?
2. **Updates and revocation.** App releases only, or an opt-in signed catalogue file and revocation list fetched from our static address? (Recommendation: the opt-in file, off by default; a malicious package is a reason to be able to revoke faster than a release.)
3. **API-token entries.** May the catalogue list servers whose sign-in is a personal token stored in the keychain (GitHub on the remote, Trello)? (Recommendation: yes, labelled, with the token's rights named in the entry.)
4. **Registered OAuth apps beyond Google and Microsoft.** Slack and Figma only allow registered or listed apps. Do we register, or leave them out? (Recommendation: leave them out for now.)
5. **Community-run servers.** List Trello-like servers with no vendor server, with a "community" label, or vendor-only? (Recommendation: a few, labelled and pinned.)
6. **High-risk entries.** Stripe (money movement), Supabase (SQL), Playwright (browsing): list them with every send, delete and run tool `approval_required` and read-only first, or hold them back? (Recommendation: list Stripe and Supabase read-only first; Playwright after local runtimes.)
7. **Local runtimes.** May local entries need Node or Python installed on the person's computer, or should Almend manage runtimes first (ADR-0021)? (Recommendation: start with remote entries; build managed runtimes before the local wave.)
8. **Known-broker label.** Is a list of broker addresses kept in the app acceptable, and is the help text's wording right? It needs a marketing and legal read.
9. **Mail and calendar through a by-address server.** Add a switch that turns ADR-0022's rules on for it? (Recommendation: yes, because the person is the only one who knows.)
10. **Batch cadence and size.** Who signs and how often? (Recommendation: the owner signs a reviewed batch of up to ten, about once a month.)
11. **Lawyer.** Ask counsel the three Google questions in §3 before any broker route touches Google data, even through by-address use.

## 10. Action items

1. Catalogue format: `pinned_local` kind, an API-token sign-in, review-note fields. (Rust; ADR-0018 §2.)
2. Wire the scanner for tool-server descriptions and the CLI command (the open scanner issue from the AISVS assessment).
3. A review script that lists tools from a real connection and drafts an entry.
4. First batch of remote entries (wave 1) after sign-in is confirmed per entry; then the local wave when runtimes exist.
5. The by-address label and the optional "returns my mail or calendar" switch, through the design reference.
6. If chosen: the signed catalogue and revocation fetch, off by default.

## 11. Sources

All pages checked 2026-12-20. Pages were read through a summarising fetch tool; re-read the page before quoting.

- **Composio:** `docs.composio.dev/docs/composio-connect`; `docs.composio.dev/docs/authentication/custom-app-vs-managed-app`; `docs.composio.dev/docs/deployment`; `docs.composio.dev/docs/security/data-retention`; `docs.composio.dev/toolkits/gmail`; `composio.dev/pricing`; `composio.dev/privacy`; `composio.dev/terms`; `composio.dev/blog/composio-may-2026-security-incident`; `composio.dev/legal/dpa`; `github.com/ComposioHQ/composio/blob/next/LICENSE`. Not confirmed: its trust centre and subprocessor list, whether the platform backend is open source.
- **Pipedream:** `pipedream.com/docs/connect/mcp`; `pipedream.com/docs/connect/mcp/developers`; `pipedream.com/docs/connect/managed-auth/oauth-clients`; `pipedream.com/docs/privacy-and-security`; `pipedream.com/pricing`; `pipedream.com/terms`; `github.com/PipedreamHQ/pipedream/blob/master/LICENSE`; `newsroom.workday.com/2025-11-19-Workday-Signs-Definitive-Agreement-to-Acquire-Pipedream`. Also: its status page, `pipedream.com/docs/workflows`, Workday's results release, and Nango's write-up of the Pipedream and Composio incidents. Not confirmed: its subprocessor list, any self-hosting, SSE or Streamable HTTP support and the per-user header details.
- **Arcade:** `docs.arcade.dev/en/operate/governance/mcp-gateways`; `docs.arcade.dev/operate/deploy/arcade-cloud`; `docs.arcade.dev/en/home/auth-providers/google`; `arcade.dev/pricing`; `arcade.dev/privacy`; `arcade.dev/terms`; `github.com/ArcadeAI/arcade-mcp/blob/main/LICENSE`. Not confirmed: the type of its SOC 2 report, any data processing agreement.
- **Zapier MCP:** `docs.zapier.com/mcp/overview/how-connections-work`; `docs.zapier.com/mcp/manage/security`; `docs.zapier.com/mcp/overview/usage`; `zapier.com/pricing`; `zapier.com/legal/terms-of-service`; `zapier.com/legal/data-privacy`; `zapier.com/legal/subprocessors`; `github.com/zapier/zapier-mcp`. Not confirmed: where third-party tokens are stored, how long call inputs and outputs are kept.
- **Others:** `nango.dev/docs/guides/platform/security` and `nango.dev/pricing`; `docs.merge.dev/merge-agent-handler/connectors/authentication` and `merge.dev/pricing/agent-handler`; `useparagon.com/pricing` and its MCP blog post; `docs.docker.com/ai/mcp-gateway/`; `smithery.ai/future`; `github.com/Klavis-AI/klavis`.
- **Google:** `workspace.google.com/terms/ai-tools/` (Workspace AI Tools Addendum); `developers.google.com/terms/api-services-user-data-policy`; `developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification`; `developers.google.com/identity/protocols/oauth2` (token expiry); `support.google.com/cloud/answer/7454865` (unverified app screen). Not confirmed: the hosted Gmail and Calendar server developer pages (not found), the Workspace user data policy page, the Addendum's rule on token-holding intermediaries.
- **MCP Registry:** `registry.modelcontextprotocol.io` (docs and `/v0.1` API) and `github.com/modelcontextprotocol/registry` (its moderation policy, terms of service, authentication and package-type pages). Candidate versions and licences are from each project's own repository, npm and PyPI pages.

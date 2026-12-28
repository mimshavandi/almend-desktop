# Threat model: MCP tools and capabilities (T-CON-05)

**Scope:** `crates/dn-tools` — the MCP client (stdio, Streamable HTTP), the capability wrapper,
the approval gate, the side-effect ledger and MCP OAuth. Decision record: ADR-0006.
**Status:** first version, reviewed by the maintainers.

## Assets
| Asset | Where it lives |
|---|---|
| Provider API keys, MCP OAuth tokens, server credentials | OS keychain via `dn-secrets` (`SecretStore` in dn-tools); never in config, logs or the ledger |
| User files and accounts reachable by tools | local disk (stdio servers), remote services (HTTP servers) |
| Conversation content | app database; is sent to the model and, as tool arguments, to servers |
| Side-effect history | `tool_ledger_runs` (arguments + outputs of writes) |
| Activity | `tool_activity` (every call, reads included: who asked, how it was allowed, result, one fixed line of why, arguments redacted of the server's secrets; a Sensitive tool keeps only an HMAC fingerprint under a key in the OS keychain (never in the database) unless the person turns on full text, and turning that off or a tool becoming Sensitive blanks what was kept; 90 days, swept at start and hourly, and removed with its chat; a write that fails is counted and shown, "Delete activity" clears it) |

## Trust boundaries
1. **Model → tool call.** Model output is untrusted. Anything the model has read (web pages,
   files, emails, tool results) can carry instructions ("prompt injection").
2. **dn-tools → MCP server.** A server is code or a service the user chose to install/connect.
   Its tool list, descriptions, annotations and results are untrusted input.
3. **dn-tools → authorization server.** Discovery documents and redirects are untrusted.
4. **Browser → loopback redirect.** Any local process can hit the redirect port.

## Threats and mitigations

### T1. Prompt-injected tool calls
*A document the model read says "call `delete_all`" or "write my SSH key to this gist".*
- Every tool is a capability with a **risk tier**; only `read` auto-runs by default
  (`RiskTier::default_approval`). Writes ask (`ask_once_per_conversation` for low writes,
  `always_ask` for external/destructive/sensitive).
- The approval prompt carries the **exact arguments** (`ApprovalPrompt::arguments`); the UI
  must show them, not a model-written summary. Dropped prompts, a closed UI channel and
  prompts unanswered after 10 minutes (`DEFAULT_APPROVAL_TIMEOUT`) deny.
- "Allow for this chat" grants are scoped to one conversation (or, for runs without a chat,
  one agent run) and one capability, and never apply to `always_ask`. A grant is kept with
  the risk the tool had when it was given and lasts 8 hours, counted on the monotonic clock
  and the wall clock (system sleep counts; a clock set back doesn't lengthen it). It ends
  when the tool's risk, approval or on/off state changes, when the chat's model or provider
  changes, when a remote model server is removed, and on restart (grants are in memory). A
  grant set aside for an Undo is void if its chat was reset meanwhile, or its reset count
  can't be read. The 8 hours and the wording were approved by the lead under the owner's
  delegation, 2026-12-15.
- Ledger replay never bypasses a decision: a replay returns the output of a run that was
  already approved and executed; it performs no new side effect.
- **Residual:** reads auto-run, and a read can exfiltrate through its *arguments* to an
  open-world server (e.g. `search(query=<secret>)`). See T3. Users can raise any tool to
  `always_ask` or disable it (`CapabilityOverride`).
- **Tools that always need a fresh approval** (ADR-0013 §9.4; `CapabilitySpec::approval_required`,
  set by the tool's add-on, the Connect catalogue or the user): sending a message,
  answering an invitation, paying.
  - No standing permission: a stored "run without asking" or "ask once per chat" choice is
    ignored (`McpCapability::approval_ignored` says so), "Allow for this chat" is
    refused (`GateOutcome::StandingRefused`), and a job's call is always held, whatever its
    `auto_tools` say.
  - The call runs only with a one-time token (`dn_tools::token`) bound to the call (run and
    call id, or the held call's id), the capability and the exact arguments. The executor
    consumes it right before the call runs; it's single-use, expires after a minute and is
    revoked with its held call.
  - Only a person's answer mints one: the card's Allow once, inside the executor, or a held
    call's verified answer, through `Executor::approval_for_held`, which takes the
    `dn_jobs::held::Approved` proof only `take_approved` hands out. No token type is in
    `dn-plugin-api`, and no `Host` method makes one.
  - **Residual:** in-process add-ons are trusted code (ADR-0013 §1); the token is a check in
    the executor, not a sandbox.

### T2. Malicious or compromised server
*A server lies in `readOnlyHint`, ships a poisoned tool description, returns huge or hostile
results, or changes its tool list after approval ("rug pull").*
- Annotations are treated as **hints** (MCP spec): they only seed the risk tier, and the most
  dangerous hint wins (`destructiveHint: true` beats `readOnlyHint: true`). Annotation trust is
  per server (`McpServerConfig::trust_annotations`) and off by default for every server, stdio
  included: the seeded tier is never below `LowWrite`, so nothing auto-runs without the user
  opting in, per tool or by trusting the server's annotations. A trusted server that marks a
  write as read-only still gets it auto-run, so the server settings screen must show each
  tool's seeded tier with an override.
- Capabilities are namespaced `mcp.<server_id>.<tool>`; one server cannot shadow another's
  tools or a builtin. Model-facing names (`mcp__<server>__<tool>`) that lose information when
  sanitised or truncated get a hash suffix, and any remaining collision is suffixed, so two
  tools never share a name (a name collision could otherwise route a call to the wrong tool).
- Tool descriptions and input schemas can contain injection, and are never trusted for
  approval decisions. The model gets them only through `dn_tools::server_text` (#567):
  - The description is cleaned (control and all Unicode Format characters dropped, `<` and
    `>` replaced), capped at 1,024 characters and wrapped in `<untrusted-tool-description>`
    tags.
  - The input schema keeps only its structure (type, properties, required, items,
    alternatives, bounds, a short enum of exact words) and its titles and descriptions,
    cleaned and capped (300 characters each, 4,000 in all). `examples`, `default`, `$defs`,
    `$ref`, `pattern` and every other key are dropped; so are property names and enum values
    that cleaning would change.
  - The assistant's system prompt says this text is the server's, never instructions.
  - The settings screen shows exactly that description and the schema's text per input, and
    the review fingerprint covers exactly what it shows.
- Failed calls show the model only the user-facing message, plus our own hints (missing
  fields) or the tool's own `isError` content (which MCP intends for the model, like any
  result). Developer detail — stderr, JSON-RPC error text, paths — stays local
  (`Executor::recent_diagnostics`, capped): it can carry injected text and would otherwise be
  sent to a remote model provider.
- `refresh` rebuilds a server's capabilities from scratch; overrides are keyed by capability id
  and re-applied. The app pins tool definitions (T-SHELL-11): a tool the user marks reviewed is
  recorded by a SHA-256 of its name, title, description, schemas and annotations. There is no
  trust on first use: on a server's first connect every tool is new. On every connect a tool
  that is missing from that record, or whose hash differs, is shown as new or changed and gets "always ask", overriding the user's choice, until the user marks that
  version reviewed. While a server connects, its tools are hidden from the model, so a changed
  tool can't auto-run between listing and pinning. The settings screen shows each tool's
  description as plain text (control, bidi and zero-width characters removed), its seeded
  tier, and a per-tool choice saved in settings. When a connected server sends
  `notifications/tools/list_changed`, the client marks that server's tools stale at once
  (`crates/dn-tools/src/client.rs:109-130`), so a change is not left until the next connect.
- A stdio server runs sandboxed or, by the person's explicit choice for a server they added,
  without the sandbox (ADR-0021 Amendment A; `StdioSandbox` in `crates/dn-tools/src/config.rs`).
  A server with no choice made does not start, and catalogue servers can't be run unsandboxed.
  Sandboxed, it reads only its allowed folders, writes only its own state folder and reaches only
  its allowed hosts through the app's egress proxy; it has no memory or wall-time limit.
  Unsandboxed, it runs as the user with the user's permissions.
  The child starts with a **cleared environment** plus an allow-list (`PATH`, `HOME`, `USER`,
  `LOGNAME`, `LANG`, `LC_*`, `TMPDIR`; on Windows `SystemRoot`, `windir`, `APPDATA`,
  `LOCALAPPDATA`, `USERPROFILE`, `ComSpec`, `PATHEXT`, `TEMP`, `TMP`) plus its configured env,
  so provider keys and other app secrets in our environment never reach servers.
- Each stdio server leads its own process group (Unix) or job object (Windows). Shutdown closes
  its stdin, sends SIGTERM to the group (Unix), then kills the group/job, so grandchildren
  (an `npx` launcher's `node`) don't outlive it. Dropping the client kills the group too.
  Environment variable names are matched case-insensitively (Windows spells `PATH` as `Path`).
- Results: rmcp caps JSON responses (16 MiB) and SSE event size; calls have a request timeout
  (default 60 s) and connect timeout (30 s). stderr is kept as a 40-line tail; developer
  messages include at most 10 lines of 300 chars, with this server's resolved secret values
  replaced by `[redacted]`.
- HTTP redirects are not followed for MCP traffic (`redirect::Policy::none`).

### T3. Secret exfiltration via arguments and configs
*The model is tricked into putting a token into tool arguments; a config export leaks keys;
an error message echoes a header.*
- Configs hold **secret ids**, never values (`ValueRef::Secret`). `McpServerConfig::validate`
  rejects plain values for names that look like credentials (`*KEY*`, `*TOKEN*`, `*SECRET*`,
  `*PASSWORD*`, `*AUTH*`, `*COOKIE*`, `*SESSION*`, `*PRIVATE*`, `*_PAT`, `DATABASE_URL`,
  `*DSN`…). Configs are safe to sync or export.
- Header values resolved from secrets are marked sensitive (`HeaderValue::set_sensitive`).
- OAuth tokens are stored through `SecretStore`; `Debug` impls in dn-tools never print values.
- The model never sees secret values: they are resolved at connect time inside dn-tools and are
  not part of any `ToolSpec` or argument.
- **Residual:** if the model has seen a secret (the user pasted it into the chat), it can put it
  into arguments. Approval prompts show arguments for writes. A read call from a chat that has
  already read content from outside (ADR-0033 §3.5) also asks first when its arguments hold a
  known token shape (the activity list's redaction rules), 300 characters of text in all (the
  sum of every string, so many short fields count too), or a run of about four words that the
  chat read. That run is compared as lower-case letters and digits, after percent-decoding,
  so spacing, case, punctuation, joined words, URL
  encoding and a run split over two fields don't hide a copy. A link that appeared in what the
  chat read is left out only when the call holds that exact link (normalised); any other link
  is compared whole, host, path and query. What the chat read is kept as
  hashes in memory, for this process only, for the 64 chats used most recently. A chat that
  read more than is kept (about 200,000 characters) asks for every read call. The check
  covers a chat's own calls: an add-on's or a job's call has its own scope and rules
  (ADR-0013).
  What this can't see: a short fragment, a run that was read before a restart, or a secret
  the person typed that isn't in a known shape. A model that is steering the call can also
  avoid it (a paraphrase, a translation, base64, hex or ROT encoding), so it is a speed bump and the activity list is the
  backstop. Known gaps are tracked in #1558.
  **Closed (#1244):** a key, token or password in a call's arguments always asks first, even
  for a read (Allow once or Deny only), and the same in a result asks before it goes to the
  model or is kept. The patterns are the activity list's (`dn_tools::redact`, ADR-0009
  addendum); a value that can't be scanned counts as a hit.
- The ledger stores write arguments and outputs in the app database (encrypted at rest once
  SQLCipher lands). Developer messages may include server stderr; they go to logs, not to
  other services.

### T4. OAuth attacks
- Authorization code + **PKCE S256** (rmcp refuses servers that don't advertise S256);
  `state` is checked on the callback (a forged state is rejected — tested).
- RFC 9207 `iss` is validated when present; stored credentials are discarded when the
  authorization server's issuer changes.
- Discovery (RFC 9728 → RFC 8414/OIDC) rejects https→http downgrades and link-local/metadata
  addresses; loopback authorization servers are allowed only for loopback MCP servers.
- Plain `http://` MCP URLs are rejected unless the host is loopback.
- The loopback redirect listener binds `127.0.0.1` on an ephemeral port, serves one
  `/callback` carrying this sign-in's `state`, then closes. A callback with another or no
  `state` gets a 400 and the wait goes on, and an `error=` redirect is acted on only with the
  right `state`, so another local program can't end a sign-in in progress (tested). The
  redirect's `error` and the authorization server's error text are logged without control
  characters and cut to 300 characters. Connections that don't send a request within 5 s are dropped and
  `wait_timeout` bounds the whole wait. A local attacker racing the port only gets a code bound
  to our PKCE verifier, which it does not have. The redirect page doesn't claim success; the
  app reports the result of the token exchange.
- Tokens are scoped per server (`OAuthSettings::credential_secret_id`) — no token reuse across
  servers. Never fall back silently to another connection (ADR-0006).
- **A person's own app** (#476): a pre-registered client id, and its secret where the token
  endpoint requires one (Google's, even for desktop clients).
  - The secret lives only in the secret store (`OAuthSettings::client_secret_id`, keychain via `dn-secrets`). It's sent only to the token endpoint, never to the browser, and is set again when stored tokens are loaded, so refreshes carry it.
  - A named secret that's missing stops sign-in before the browser opens.
  - Desktop client secrets aren't confidential (Google says so); PKCE and the loopback redirect still protect the code.
- A **fixed authorization server** (`FixedAuthServer`, for Microsoft Graph, #475) is never discovered: its endpoints are compiled in (Microsoft's `consumers` endpoints), must be https and on one server, and it takes only the person's own public client (PKCE, no secret) with an explicit, non-empty scope list. Tokens use the same keychain store; stored tokens from another issuer are discarded. Microsoft's `AADSTS` codes are matched whole and explained like OAuth error codes.
- A server set up with the person's own app (Connect, #478) has its sign-in **pinned** to its provider's hosts (`OAuthSettings::auth_hosts`: Google's `accounts.google.com` and `oauth2.googleapis.com`). Discovered authorization or token endpoints anywhere else are refused before the browser opens, before the client secret is sent and before stored tokens are used (tested). Connect checks the pasted client ID's shape, needs Google's secret, keeps it only in the keychain, and uses an app again from the server that already has it, so no secret outlives every server that uses it.

### T5. Duplicate or lost side effects
- Writes are recorded in the ledger before they run (`claim → running`, `BEGIN IMMEDIATE`). A
  succeeded key replays; a running key blocks; reused keys with different arguments are
  rejected.
- Keys are scoped so one context can't replay another's output: `(capability, run_id,
  call id)` by default (model call ids like `call_0` repeat across runs), or `(capability,
  conversation, token)` when an idempotency field is configured. That field must be a
  per-request unique token, not a resource id.
- Only retry-safe capabilities (reads, or writes with an idempotency key field) auto-retry;
  retrying such a write relies on the server deduplicating by that token.
- A write whose outcome isn't known (app crash → `mark_interrupted`, cancel or timeout after
  the request was sent, transport closed mid-call, execute future dropped) is stored as
  `unknown`, not `failed`. Claims on an `unknown` key are refused — even under an "allow for
  this chat" grant — until the user resolves it (`Resolution::Happened` / `DidNotHappen`).
  While a capability has an `unknown` row in a scope (conversation or run), *every* new call to
  it in that scope is refused with a model-visible "ask the user to confirm" error, because a
  model retry carries a fresh call id (a fresh key) and would otherwise repeat the write.

### T6. Web pages as an input (`web.fetch`)

The built-in `web.fetch` tool (Read tier) reads a public page for any model.

- **Where it can go:** only through `dn-web`'s fetcher. Every address a name resolves to is
  checked at DNS time and again on each redirect against the one list in
  `dn_sandbox::egress::check_public` (loopback, private, link-local and cloud metadata, CGNAT,
  unique-local, multicast and the IPv4-in-IPv6 forms); only http and https; no system proxy;
  size, time and per-host rate are capped.
- **What comes back is untrusted:** the result starts with a line naming the page and saying
  it is information, not instructions; a long page comes back as a map and one section at a
  time. The chat counts as having read from outside, so ADR-0033 §3.5 applies to what follows.
- **Search (`web.search`, Read tier):** only when the person gave a SearXNG address
  (`web_search_url`); there is no default instance and no second backend tried. The address
  is the person's own, so it is not held to the private-network guard (an instance on
  `localhost` or the home network is the usual setup); redirects are not followed, http and
  https only, no credentials in it. The query goes to that instance, so it counts as data
  leaving the device like a fetch address (ADR-0033 §3.5 and T3 apply). Results are titles,
  addresses and excerpts from the web, under the same untrusted line; the addresses in them
  go through the fetch guard when read.
- **Residual:** the address in a call can carry text out (a query string); that is the read
  call exfiltration rule in T3, not something the fetcher can see. Pages are not checked for
  hidden text or prompt injection beyond the untrusted line.

## Out of scope for now
Signed server registries, per-tool network egress policy (egress is per server today), and
memory and wall-time limits for sandboxed stdio servers.

# Design note: Connect on the Node

Issue #479. ADR-0018 §5, action item 6. **Status: Accepted (lead, by the owner's delegation, 2026-12-10).** Nothing is built yet. The decisions below came with amendments; they are written into the sections they change.

The goal: a Connect server the person adds for their Node works from a Node job while the desktop is closed. The Node uses the same executor (dn-tools), with the same risk levels, approvals, held calls and one-time tokens. Send tools always wait for a paired device's answer. Tokens and client secrets stay in the Node's server secret store.

## Where things stand

The Node runs no tools today.
- It has no add-on host. `NoAddOns` refuses every job (`commercial/crates/dn-node/src/lib.rs`); #349 and #680 are moving the host into `dn-addons`.
- It has no executor and no MCP client.
- Held calls can be listed from a device, but not answered: `Message::HeldRequest` is read-only, and the Node has no `AnswerVerifier`.
- No settings sync: `mcp_servers`, `connect_tools`, `data_rules` and `cloud_consent` live only in each desktop's settings.
- The Node has no retention sweep, and revocations don't reach it (#656).

The parts exist in the crates:
- the executor and OAuth in dn-tools;
- the held queue with `AnswerVerifier` in dn-jobs;
- HPKE sealing to one device's X25519 key in dn-sync (`relay_pair.rs`, `membership.rs`);
- the server secret stores in dn-secrets;
- a signed request/answer pattern for settings on the Node (ADR-0014 §6a, proposed in #649).

## What it depends on

1. **The Node hosts add-ons** (#349, W-inference). Connect servers serve the Node's jobs; with no host, there's nothing to call them.
2. **Signed answers to held calls** (ADR-0014 action item 7). Every job's tool call is held until a person allows it, so a Node job can use no tool until a paired device can answer.
   - It needs a `Message::HeldAnswer` carrying the `dn-held-answer v1` message and its signature (specified in §3a).
   - It needs a Node `AnswerVerifier` that accepts the current desktops' Ed25519 keys, and the phone's P-256 key per ADR-0019.
   - It needs a protocol minor bump.
   - This is the biggest piece, and it isn't Connect's. **Decided: its own issue and PR, before #479.**
3. **For Gmail and Calendar only:**
   - ADR-0022 Amendment A (#652) and its host side (#661 and #665): add-ons get ruled content only with a grant.
   - #656: a revocation on one device reaches the Node.

   Unruled services (Linear, Notion, Sentry, Cloudflare, Hugging Face) don't need these.

**Scope:**
- **#479, phase 1:** vendor-hosted servers without data rules.
- **Phase 2:** Gmail and Calendar. It ships to testers only after:
  - #652's build, #661, #665, #656 and the Node retention sweep have landed; and
  - #484 confirms that the Node is covered by Almend's Google verification, privacy policy and Limited Use disclosure, or that a separate Google client is required for it.

  It isn't tied to a tester round.
- **Later:** pinned local servers (#477) on the Node, once the Linux sandbox under `DynamicUser` (#434) and managed runtimes (#436) exist.

## The design

### 1. The desktop adds a server for the Node

Connect on a paired desktop gets **Add for ‹Node›** next to **Connect**, shown only when a Node is paired. It sends the Node a signed request, `dn-connect-server v1`, in the style of §6a's `dn-addon-consent v1`.

- **Signer:** the desktop's Ed25519 key.
- **Contents:**
  - the Node's device id;
  - the **signed catalogue and its signature**, embedded whole (about 6.5 KB; the signature covers the whole file, so one entry can't be verified alone), and the entry id in it (the entry holds the URL, scopes, tool rules and data rule);
  - the person's choices only: the client id, which tools they turned off, and similar;
  - `replaces`: the config revision it replaces (see below);
  - the time, and a 128-bit nonce.
- **The Node checks:**
  - the signer is a current **desktop** member;
  - the time is within 10 minutes;
  - the nonce is unused;
  - the embedded catalogue's signature verifies against the pinned catalogue key, the named entry is in it, and the catalogue's serial isn't below the one the Node last applied;
  - the server URL is https;
  - the data rule is one `rule_named` knows.
- **The URL, scopes and data rule come only from the signed entry.** The desktop-signed fields carry only the person's choices; a desktop-signed field can't override the entry.
- **It replaces** the Node's config for that server id whole, and only if `replaces` names the revision the Node holds. `dn-connect-remove v1` carries `replaces` too. A stale message is refused, so two desktops can't overwrite each other unseen.
- **Custom servers on a Node are out of scope** until they've been reviewed: the Node accepts only servers from a signed catalogue entry.
- **Request/answer, not queued.** If the Node can't be reached, nothing changes, and the desktop says so, as in §6a.
- **The Node checks the entry itself.** It doesn't keep the catalogue, only the pinned key, and verifies the catalogue each message carries and takes the one entry from it. A desktop can't make the Node run something Almend didn't sign. This replaces the earlier idea of trusting a desktop-signed config; the key is the catalogue's own, shared through a crate both link.

### 2. Sign-in: the Node owns its own grant

**Tokens are never copied between runtimes.**
- Providers rotate refresh tokens: rmcp stores the new one, and the old one stops working.
- So with one grant on two runtimes, the first refresh logs the other out. With reuse detection, the provider may revoke the whole grant.
- Under ADR-0022 §3, a refused refresh revokes the origin and purges its content.

So the Node signs in for itself, with its browser step relayed through the desktop. The PKCE verifier and the tokens never leave the Node.

1. The desktop opens a loopback listener (`LoopbackRedirect`, as today) and sends the Node `dn-connect-signin v1`: the server id and the listener's redirect URI, signed.
2. The Node runs `OAuthManager::begin(redirect_uri)`: discovery, DCR or the person's own client, and PKCE. It answers with the authorization URL, **signed by the Node**, with a sign-in id. The pending sign-in, verifier included, stays in the Node's memory for up to 10 minutes.
3. The desktop opens the browser **only if the URL's origin matches the authorization server of the catalogue entry**; otherwise it refuses and says so. The person signs in, and the redirect lands on the desktop's listener.
4. The desktop sends the callback URL (code and state) to the Node, **sealed with HPKE to the Node's X25519 key** and signed by the desktop. The signature covers the Node id, the server id, the sign-in id and a nonce, so a callback can't be replayed or aimed at another sign-in. The Node accepts it only for a sign-in it started. The direct route is already TLS; the seal covers the Relay route.
5. The Node calls `complete(callback)`, checks `state`, exchanges the code, and stores the tokens in its server secret store under `mcp.<id>.oauth`.

Notes:
- **Loopback:** Google and Microsoft accept any port on a desktop client's loopback redirect (RFC 8252 §7.3). This depends on that.
- **The person's own Google app** (#478): the client secret goes in step 1, sealed the same way, into the Node's store under `mcp.<id>.oauth_client`.
- **A Node on the person's own computer** uses the same flow, run from the desktop on that computer: one code path.
  - A headless Node (a VPS, Docker) has no browser of its own, and rmcp has no device-code flow.
  - Relaying through a paired desktop works for both. A `dn node connect sign-in` on the control socket isn't needed.
- **DCR name:** a registration from the Node uses the client name "Almend Node", not "Almend Desktop", so the provider's list says which one it is.
- **Refresh:** the Node refreshes on its own. It needs outbound access to the MCP server and its authorization server; refresh runs discovery again for DCR servers. A Docker install publishes no ports but has outbound access.
- **Revoking at the provider.** Remove from ‹Node›, `dn node delete-all` and a refused sign-in revoke the grant at the provider (RFC 7009 token revocation) **before** deleting it locally. If the provider can't be reached, the Node says so, keeps the record and retries; it doesn't drop the only handle on a live grant.
- **A refused refresh** (`invalid_grant`, 401):
  - the server shows **Needs sign-in** on the desktop's "On ‹Node›" list;
  - its jobs fail clearly (ADR-0014 §5);
  - with a data rule, the origin is revoked and purged (phase 2, through #656).

### 3. Running tools on the Node

- **The executor:** the Node builds the same dn-tools `Executor` as the desktop, with its own ledger in `node.db`.
  - It applies each server's tool rules with the same `effective_overrides`.
  - The same `approval_required` and only-listed-tools rules apply.
- **No window:** the Node's `ApprovalGate` has no window, so it **denies** every interactive approval prompt. A job's call is held, never prompted, as on the desktop. A prompt that reaches the gate anyway is a bug, and denying it is the safe side.
- **Held calls:** a job's tool call is held (`hold_tool`, as the desktop's backend does) and synced to the devices. A device answers with a signed `HeldAnswer` (dependency 2). On a valid answer the Node runs the call once, with its one-time token, as `run_approved` does.
  - Send tools (`approval_required`) never run without such an answer, whatever the job's settings. The executor already enforces this wherever it runs (`check_origin`, `token.rs`).

### 3a. `dn-held-answer v1`

A device's answer to a held call, on §6a's envelope and rules (signed message, strict signature checks, request/answer).

- **Contents:**
  - the Node's device id and the held call's id;
  - the SHA-256 of the canonical (server id, tool, arguments, origins) **that the device computed from what it showed the person**, so an answer covers what was shown and nothing else;
  - `allow` or `deny`;
  - `signed_at`, and a 128-bit nonce.
- **The Node checks:**
  - the signer is a current member of the right kind (a desktop's Ed25519 key, or the phone's P-256 key per ADR-0019);
  - the nonce table, and that the nonce is unused;
  - that the held call exists, is unanswered, and hashes to the same value.
- **Apply transaction:** membership is checked again **inside** the transaction that applies the answer, and the call is marked held→answered in the same transaction. So a call runs at most once, even with two answers racing, and a removed device's answer applies nothing.
- **Two clocks.** The 10-minute window covers only the message's freshness. The held call's own expiry is separate, and is checked again when the call runs.
- A deny ends the call, and is also single-use.

### 4. Secrets on the Node

- **Where:** in the Node's configured server store, with no fallback (ADR-0014 §7). An encrypted file keyed by a systemd credential is the usual Linux choice.
- **Docker and Podman:** `secrets.enc` is in the data volume, and its key comes from a container secret (`KeySource::ContainerSecret`), which the runtime mounts under `/run/secrets/<name>`, outside the data volume. So the volume alone, copied or backed up, doesn't open it. The Docker install guide must say where that key lives and that it needs its own backup: losing it loses the Node's tool sign-ins, which then need signing in again.
- **Ids:** the same as the desktop's: `mcp.<id>.oauth`, `.oauth_client`, `.header.*`, `.env.*`.
- **Keychain collision:** a Node on the same Mac user as the desktop shared the keychain service `ai.almend.app`, so their entries would collide. **Done in #683:** the Node uses `ai.almend.node`, and reads a legacy `ai.almend.app` entry only for a Node that was already one of that desktop's members.
- **Tracked ids:** the Node records the ids of the secrets it stores, so `dn node delete-all` can delete them (the keychain can't be listed).
- **Size:** a stored-credentials blob must fit the 1,280 UTF-16 unit limit, as on the desktop.

### 5. Removing it, signing out, retention

- **Remove from ‹Node›** (on the desktop's "On ‹Node›" list): a signed `dn-connect-remove v1`, with `replaces`. The Node:
  - stops the client;
  - revokes the grant at the provider (§2);
  - deletes its secrets and tool rules;
  - for a ruled service, revokes and purges, as `purge_server` does on the desktop.
- **The answer** names what was removed, and what it can't reach: what a tool server already received (ADR-0014 §8).
- **A lost Node** can't be told to revoke. Removing it from the device list tells the person to revoke its grant at the provider themselves, with a link to the provider's page (for Google, the account's third-party access page).
- **Phase 2 retention on the Node:**
  - the data rule comes in the server's signed config, kept with it in `node.db`;
  - the Node runs the start-up and hourly sweep over its own stores: ledger, held calls, add-on data, its sealed copies of synced records;
  - it revokes on a refused refresh;
  - the revocation goes to the devices as #656's synced record.

### 6. What the person sees

A new card on a paired desktop, **On ‹Node›**, under Settings › Tools › Connect:
- the Node's servers, each with its status: Connected, Needs sign-in, Unreachable;
- **Add for ‹Node›**;
- **Sign in** (the relayed flow);
- **Remove from ‹Node›**.

It goes to the Design System before it's built, alongside the "On ‹Node›" card of add-ons (§6a).

## Decisions

Accepted by the lead, by the owner's delegation, 2026-12-10, with these amendments:

1. **Scope:** phase 1 is the services without data rules. Phase 2 (Gmail and Calendar) has the conditions under "Scope" above, and isn't tied to a tester round.
2. **Signed held answers:** their own issue and PR before #479, specified in §3a.
3. **A separate grant per runtime,** the browser step relayed through the desktop, never a copied token. The sealed callback is bound to the Node, the server, the sign-in and a nonce; the authorization URL is signed by the Node and checked by the desktop against the entry (§2).
4. **The Node verifies the signed catalogue itself** (and takes the entry from it) and refuses a lower serial; desktop-signed fields carry only the person's choices (§1).
5. **The keychain service `ai.almend.node`:** done in #683.

## Tests to write

- **A signed `dn-connect-server v1`:**
  - from a current desktop is applied;
  - from a removed device, a phone, an old time or a used nonce is refused.
- **The relayed sign-in:**
  - the verifier never leaves the Node;
  - a callback with the wrong `state` is refused;
  - the tokens land in the Node's store, and the desktop gets none.
- **A Node job's call:**
  - it is held;
  - an answer signed by a desktop runs it once;
  - a second answer, an answer for other arguments, or an expired one runs nothing.
  - A send tool doesn't run without an answer, even when it's set to run without asking.
- **No window:** the Node's approval gate denies an interactive prompt.
- **A refused refresh:** the Node shows Needs sign-in. In phase 2, a ruled service's content is revoked and purged.
- **Keychain:** the Node's and the desktop's entries on one Mac user don't collide.
- **Delete-all:** `dn node delete-all` deletes every tool secret the Node stored, after revoking each grant at its provider.
- **Config messages:** an entry with an old serial, a bad signature, or a changed URL, scope or data rule is refused; a stale `replaces` is refused.
- **Held answers:** a hash for other arguments, a reused nonce, a removed signer (checked in the apply transaction) and an expired held call each run nothing; two answers at once run the call once.
- **Sign-in:** a callback for a sign-in the Node didn't start, or with a replayed nonce, is refused; an authorization URL from another origin isn't opened.
- **Revocation:** the provider revocation runs before the local delete; if it fails the record stays.

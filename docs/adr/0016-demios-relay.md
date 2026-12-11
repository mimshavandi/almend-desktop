# ADR-0016: Demios Relay: encrypted store-and-forward mailboxes, addressed by public key

**Status:** Accepted (owner, 2026-11-26) · **Date:** 2026-11-25 (amended 2026-11-26: licence, ADR-0017; 2026-12-02: mailbox id binds both keys; Amendment B, node calls, accepted 2026-12-10; Amendment C, call-mailbox exchange, proposed 2026-12-11) · **Deciders:** project owner, lead · **Extends:** [ADR-0009](0009-security-baseline.md), [ADR-0014](0014-demios-node.md), [ADR-0015](0015-encrypted-sharing-and-forms.md) · **Issue:** #207

## Context
Several features need to hand something to a device that isn't online right now:
- a form response, while the owner's computer is off (ADR-0015);
- an approval request or a notification for the phone, while the Node waits (ADR-0014 §4, §6);
- sync between the desktop, the phone and the Node when they aren't online at the same time (ADR-0014 §3);
- an invitation to a shared space (a later feature), for someone who isn't online;
- a webhook from a third-party service (mail, calendar, GitHub) for an add-on, while the user's Node is down.

Each of these could get its own small server. That would mean several services to secure, several retention rules and several privacy sections. This ADR makes it **one service, the Demios Relay**: an encrypted, store-and-forward **mailbox** per device or per purpose, addressed by a public key.

**What the Relay is not.**
- It **never decrypts** what it holds.
- It **runs no jobs** and **holds no keys** that could open a message.
- It isn't a hosted Node (ADR-0014 keeps a hosted Node deferred). It can't act for the user, run a model or answer an approval.

The one exception, webhooks, is stated where it applies (§4.5).

**Naming.** Docs and UI say **Relay** and **mailbox**, never "drop box", to avoid confusion with the Dropbox product.

This ADR decides the design. It doesn't implement it.

## Decision

### 1. Mailboxes
- **A mailbox is addressed by public keys.** Its id is a hash of the owner's X25519 public key (messages are sealed to it) and Ed25519 public key (it signs the owner's requests), whose private keys only the owner holds. Anyone who has the id can know where to deliver. Only the holder of the private keys can pick messages up.
- **Why both keys** (amended 2026-12-02, owner's decision, found in review): the Relay can't check that a creator holds the X25519 key, only the Ed25519 one. If the id covered only the X25519 key, someone who knew it could create that mailbox first under an Ed25519 key of their own, and then refuse or delete the real owner's messages. With both keys in the id, a different Ed25519 key means a different id. An id that has existed, whether closed, ended or idle, is remembered and never created again.
- **Mailboxes are per device and per purpose, not per person.** A device has one for sync and approvals. Each form link has its own (ADR-0015). Each webhook source has its own (§4.5). That way the Relay can't link a user's form mailboxes to their devices by id. It may still link them by timing and network address (§3).
- **A mailbox is created by its owner** with a signed request, which proves possession of the key. The request sets the mailbox's limits within the Relay's maximums (§5).
- **Who may deliver** is set per mailbox:
  - **Restricted** (sync, approvals): the sender must present a **delivery grant**, a short statement signed by the mailbox owner that names the sender's public key and an expiry. Paired devices get grants when they pair (ADR-0014 §2).
  - **Open** (form responses, webhooks, invitations): anyone who has the mailbox address can deliver, within the mailbox's limits (§5). The address is shared only where it's needed: inside an encrypted form bundle, in a webhook URL, or in an invitation link.
- **Every message is sealed before it reaches the Relay,** with HPKE base mode (RFC 9180: X25519, HKDF-SHA256, AES-256-GCM) to the mailbox key, or with the device group key for sync (ADR-0014 §3). The Relay stores the ciphertext, a random message id, the size and the time it arrived. **It stores nothing else.**
- **Pick-up and deletion:**
  1. The owner fetches with a signed request.
  2. It decrypts on its own device.
  3. It **acknowledges** the messages, and the Relay **deletes** them at once.
  4. A message that is never picked up is deleted when its **TTL** runs out (§6).
- **Closing a mailbox** (signed) deletes it with everything in it. New deliveries are refused with "This mailbox is closed".

### 2. Transport and API
- HTTPS only (TLS 1.3), with one small JSON API: create, deliver, fetch, acknowledge, close, and for push, register a push token (§4.2).
- Owner requests are signed with the mailbox key (Ed25519 signatures over the request, with a nonce and a time, to stop replays). **No accounts, passwords or bearer tokens.**
- A device that's online can hold a long-poll or WebSocket connection open, so messages arrive at once. That's an optimisation; fetching works without it.

### 3. What the Relay can still see
The Relay can't read messages, but it isn't blind. It sees:

| It sees | Why | What limits it |
|---|---|---|
| **The mailbox id** | It's the address | Ids are per device or purpose, not per person; nothing in the id names the user |
| **Message sizes** | It stores them | Senders pad to size buckets |
| **Timing**: when messages arrive and when they're fetched | It's a mailbox | Nothing; this is inherent |
| **The sender's and the owner's network addresses** | TCP and TLS | Used in memory for rate limits only, as a salted hash with a daily salt; never stored with messages or logged (§6) |
| **That one owner fetches several mailboxes** | Same connection or address | The app can fetch different mailboxes over separate connections; it can't hide them from a determined operator |
| **Push tokens** for phones that turn push on | It sends the wake-up (§4.2) | Stored only while push is on; deleted when it's turned off or the mailbox closes |
| **For webhooks: the payload, briefly in memory** | The third party sends plaintext (§4.5) | Sealed at once; off per source |

The pairing screen, the share sheet and the webhook setup each say which of these applies, in plain words.

### 4. Use cases

#### 4.1 Form responses (ADR-0015)
Each form link has an **open** mailbox. The respondent's browser seals each response to the form's key and delivers it there. The owner's app or Node fetches, decrypts and acknowledges, and the responses are then deleted from the Relay. The form-specific limits (responses per link, field checks, the review panel and the notice) stay in ADR-0015. The Relay enforces its own limits on top (§5).

#### 4.2 Approval requests and notifications to the phone
- The Node delivers each held approval or notification, sealed, to the phone's **restricted** mailbox (ADR-0014 §6).
- **If the phone turned push on,** the Relay sends a **content-free** wake-up through Apple's or Google's push service ("Something is waiting", nothing more). The phone then fetches from its mailbox or connects to the Node directly.
- **This is the push relay** that ADR-0014 §4 describes. There's no separate service. Push needs the app's push credentials, so for push on the official phone app, it's the Demios-hosted Relay or nothing. A self-hosted Relay can't send official app pushes. Instead it can wake the phone through the user's own UnifiedPush or ntfy server on Android.
- The answer to an approval goes back the same way, signed by the phone, to the Node's mailbox, unless the phone reaches the Node directly.

#### 4.3 Sync when devices aren't online together
- Devices sync directly when they can (ADR-0014 §3). When the other side is offline, a device **delivers its changes to the other devices' restricted mailboxes**, already sealed with the device group key.
- Large items (project files, artifacts) are split into chunks within the size limit (§5).
- A device that has been offline longer than the TTL catches up directly from another device or the Node. The Relay is never the only copy of anything.

#### 4.4 Invitations to shared spaces
- An invitation link carries the inviter's **open** invitation mailbox address and a one-time key. The invitee's app delivers its sealed reply (its public key and name) there, and the inviter's device completes the exchange when it next fetches.
- An invitation mailbox accepts **one** message, and closes after that or after its TTL.
- What shared spaces are, and how members are managed, belongs to their own ADR. This section only says they can use the Relay for invitations.

#### 4.5 Webhooks from third-party services, while the Node is down
Some add-ons react to events: a new mail, a calendar change, a GitHub issue. The third party sends a webhook to a URL. If that URL is the user's Node and the Node is down, the event is lost. So the user can give the third party a **Relay webhook URL** instead.

**Here the Relay sees plaintext, briefly.** The third party sends its payload in the clear over TLS, and the Relay is where TLS ends. The Relay:
1. reads the request in memory;
2. **seals it at once** with HPKE to the webhook mailbox's key, which the Relay doesn't hold;
3. stores only the ciphertext;
4. never writes the plaintext to disk or logs.

**The user decides per source,** in the add-on's settings:
- **Off:** no webhook URL; the add-on polls when the Node is up, or does without.
- **Notify only:** the Relay stores a sealed "this source sent an event at this time" and **discards the body** without storing it. The Node fetches the details from the source when it's back. Many sources send only a change notice anyway.
- **Full payload:** the body is sealed and stored as above.

The setup screen says: "The Relay receives these events in the clear and encrypts them at once. Turn this off to keep them from passing through the Relay."
- **Webhook URLs are unguessable:** a random 128-bit token in the path, one per source. Rotating the token is a click away.
- **Signature checks happen on the Node,** after decryption, with the webhook secret the Node holds (for example GitHub's HMAC). The Relay can't check them, so it can't tell real deliveries from forged ones. Its limits (§5) bound what a forger can do.
- **On a self-hosted Relay,** the plaintext passes only through the user's own machine.

### 5. Abuse controls, without CAPTCHA

| Control | Default (hosted Relay) | Notes |
|---|---|---|
| Size per message | 64 KiB for open mailboxes; 1 MiB for restricted ones | Larger sync items are chunked |
| Messages per mailbox | Open: 1,000; restricted: 10,000 | Deliveries over the limit are refused until the owner fetches |
| Bytes per mailbox | Open: 10 MiB; restricted: 256 MiB | Same |
| Rate per sender address and mailbox | Open: 10 per minute, 100 per hour | Salted address hash, in memory only |
| Rate per sender address, all mailboxes | 600 per hour | Stops one address spraying many mailboxes |
| Delivery to restricted mailboxes | A valid, unexpired delivery grant | Anyone else is refused |
| Invitation mailboxes | One message, then closed | — |
| Close or rotate | Any time, signed by the owner | A flooded form or webhook gets a new mailbox |

- **The owner sees** each mailbox's counts and whether it's refusing deliveries, so a full mailbox is never a silent loss.
- **No CAPTCHA:** it hurts accessibility, and most CAPTCHA services send data to a third party. A browser proof-of-work for open mailboxes could be added later if abuse appears. ADR-0015 lists it as an option.
- **A self-hosted Relay** has the same controls, with limits its operator can change.

### 6. Retention

| What | Kept until |
|---|---|
| A message | It is acknowledged (deleted at once), or its TTL ends |
| TTL | 7 days by default; the mailbox owner can set 1 to 30 days. A form's messages also end 30 days after the form link expires or is closed (ADR-0015) |
| A mailbox | Closed by its owner, or 90 days with no fetch. Its owner is warned in the app before then |
| Push tokens | Until push is turned off or the mailbox closes |
| Network addresses | Never stored. The rate-limit hashes are in memory and rotate daily |
| Logs | Counts and errors only, for 14 days; no mailbox ids with addresses, no message content |
| Webhook plaintext | Only in memory, while it is being sealed |

- **"Delete all local data"** (and ADR-0014's wipe across devices) **closes every mailbox the user owns** on the Relay first, with signed requests, because the keys to close them are deleted with the rest. A mailbox that can't be closed (no network) is listed in the report with the date its messages expire.

### 7. Source code, licence and self-hosting
- **The Relay is in this repository,** client and server, under the same licence as the rest of it: PolyForm Shield 1.0.0 (ADR-0017). The server is a small Rust service, `dn relay run`. Its storage holds only ciphertext and per-mailbox limits. The protocol is fully specified here, so anyone can check what the app sends and what the server keeps.
- **What the licence allows:** anyone can read, build, audit, change and run the Relay, for themselves or their organisation, including on a public address for their own devices and their own form respondents. What it doesn't allow is using it for a product or service that competes with Demios, such as offering a hosted Relay to others. That never lapses.
- **Not gated in code.** The server has no licence check, feature flags or limits tied to who runs it.
- **Anyone can run one.** A user's Node can run its own Relay (`dn node` with the Relay switched on, or `dn relay run` on its own) on a public address. The app then uses that Relay for everything except official phone push (§4.2).
- **The app uses one Relay at a time,** shown in Settings › Node and Settings › Shared links: the Demios-hosted Relay, the user's own, or none.
  - **With none,** the features that need it say so, for example "Forms need a Relay to collect responses while your computer is off". Nothing quietly changes to another route.
- **The Relay is never required for the basics.** Chats, models, tools, a Node on the local network, and direct sync all work without it.

### 8. Cost model (hosted Relay)
The Relay is cheap to run because it deletes what it delivers:
- **Storage** is bounded by the per-mailbox caps (§5) times the number of active mailboxes. In steady state it's far below that, because devices fetch and acknowledge within minutes or hours. Expired messages and idle mailboxes are removed (§6).
- **Bandwidth** is each message in once and out once, plus chunked sync for devices that are rarely online together. Sync is the largest share, and it's bounded by the restricted caps.
- **Push** costs nothing per message from Apple or Google, but needs the developer accounts and the credentials kept in the operator's private configuration.
- **Compute** is small: TLS, signature checks, HPKE for webhooks only, and rate-limit counters.

Quotas on the hosted Relay keep the worst case bounded per mailbox. Whether some uses get larger quotas, and at what price, is a product decision outside this ADR. Which plans include a hosted Relay, and organisation features built on it, are decided outside this ADR. A self-hosted Relay costs its operator only their own machine and bandwidth.

### 9. GDPR roles
- **The Relay's operator** (DigiNote, Inc. for the hosted Relay) **processes ciphertext on the user's behalf**: a processor under Art. 28 for the mailbox contents and their metadata. Encrypted personal data is still personal data for the party that holds the key, so this ADR doesn't claim GDPR doesn't apply.
- **For webhooks with full payload or notify only** (§4.5), the operator **briefly processes plaintext** as a processor, in memory only. The user can turn this off per source.
- **The network addresses used for rate limits** are the operator's own processing, for the security of the service, held in memory as a daily salted hash.
- **Form respondents and invitees** aren't the Relay's users. The form or invitation owner is the controller for what they collect (ADR-0015 §9).
- **A self-hosted Relay** involves no Demios processing at all. Its operator is responsible for it.
- **The privacy policy gets a Relay section** in a separate, later PR for the owner to approve, together with ADR-0015's sharing section and the hosted-service terms. This section is not legal advice.

## Options considered

### One service or several

| Option | Notes |
|---|---|
| **One Relay of mailboxes for every store-and-forward need (chosen)** | One service to secure, one retention rule, one privacy section; per-purpose mailboxes keep uses apart |
| A separate service per feature (form drop point, push relay, sync relay, webhook receiver) | Simpler each, but four services, four sets of limits and four privacy sections |
| No store-and-forward; everything direct | Forms and webhooks would need the owner's computer on; the phone would miss approvals |

### Addressing

| Option | Linkability | Notes |
|---|---|---|
| **Per device and per purpose, by public key (chosen)** | Ids don't link a user's mailboxes; timing and addresses still can | Matches who holds which key |
| One mailbox per person | Every use linked by one id | Simpler; rejected for privacy |
| Accounts with a user name | Fully linked, and needs a password store | Rejected: no Demios account |

### Webhooks while the Node is down

| Option | Relay sees plaintext? | Notes |
|---|---|---|
| **Relay receives and seals at once, per-source switch with "notify only" (chosen)** | Briefly, in memory | Works with any webhook source |
| Third parties encrypt to the user's key | No | No mainstream service supports it |
| Only poll when the Node is up | No | Events while the Node is down arrive late; the user's choice via "Off" |
| A hosted Node receives them | Yes, and keeps them | Deferred (ADR-0014) |

### Abuse controls

| Option | Notes |
|---|---|
| **Per-mailbox caps, rate limits by hashed address, delivery grants for restricted mailboxes, close and rotate (chosen)** | No burden on senders; worst case is a full mailbox that the owner can see |
| CAPTCHA | Rejected: accessibility, and third-party data flows |
| Proof of work | Possible later for open mailboxes |
| Sender accounts | Rejected: respondents and webhook sources have none |

## Trade-offs
- **Metadata stays visible:** mailbox ids, sizes, timing and network addresses at the moment of a request. Per-purpose mailboxes, padding and not storing addresses reduce what that reveals. They don't remove it. A user who wants none of it with Demios runs their own Relay or uses none.
- **Webhooks pass through the Relay in the clear** for an instant. That's the price of receiving events while the Node is down. It's off per source, and "notify only" keeps bodies out.
- **Official phone push needs the hosted Relay.** That's a platform rule. A self-hosted setup can use the user's own Android push server, and on iOS approvals wait until the phone opens the app.
- **TTL and caps** mean a device offline for weeks catches up directly, not from the Relay. That's deliberate: the Relay holds messages in transit, not the user's data.
- **One service for many uses** makes it a bigger target. Per-purpose mailboxes, sealing before delivery, and holding no keys keep a breach to ciphertext plus the metadata above.

## Consequences
- **ADR-0014** points its optional relay and its push at this ADR. A Node can run its own Relay.
- **ADR-0015** uses a Relay mailbox per form link for responses, instead of defining its own store.
- **`dn`** gains `relay run`. **`dn-sync`** gains mailbox delivery and chunking. A shared crate (or module) holds the Relay client: sealing, signing, grants and fetching.
- **The app** shows which Relay is in use, each mailbox's state, and the webhook setting per source, and closes mailboxes in "Delete all".
- **Dependencies:** HPKE, Ed25519 and an HTTP server, the same ones ADR-0015 needs, each to be approved by the lead and recorded in `docs/dependencies.md`.

## Action items (to be filed as issues)
1. Relay server (`dn relay run`): mailboxes, signed owner requests, delivery grants, limits, TTL and deletion.
2. Relay client: sealing, signing, chunking and fetching, shared by the app and the Node.
3. Push wake-ups through the hosted Relay, and UnifiedPush or ntfy for self-hosted Relays.
4. Sync through mailboxes when devices aren't online together (`dn-sync`).
5. Webhook receiver with per-source Off, Notify only and Full payload, and unguessable, rotatable URLs.
6. Self-hosted Relay on the Node or on its own (`dn relay run`, with its install docs), and the app's choice of Relay.
7. "Delete all" closes the user's mailboxes, and reports any it couldn't close.
8. Threat model for the Relay (extends ADR-0009): metadata, webhook plaintext, abuse, and a breach of the operator.
9. Privacy-policy section and hosted-service terms, for owner approval.

## Amendment B: calls between a paired device and its Node (accepted by the lead under the owner's delegation, 2026-12-10)
> **Status of this section: accepted** (lead, by the owner's delegation, 2026-12-10). It fills in the `dn-node-call v1` wrapper that ADR-0014 §6a names, and changes nothing else in this ADR. Issue: #704.

**Why:** ADR-0014 §6a has a paired desktop ask a Node for its add-ons and send it a signed consent. Directly, these are messages on the paired channel. When the Node is out of reach, the same requests must go through the Relay. This section says how, once, so later requests use the same wrapper and don't each invent one.

### B1. What a call is
- **A call** is one request from a paired device to its Node, or one answer back. The request and its answer are the ADR-0014 §6a messages (`AddonsRequest`/`Addons`, `AddonConsent` with `AddonConsentApplied` or `AddonConsentRefused`) and later messages of the same kind. The wrapper carries them as they are.
- **The inner message keeps its own signature.** An `AddonConsent` is still `dn-addon-consent v1`, a newline and the `canonical_json` the Node checks, signed under its own label. The wrapper adds a second signature around it, under a different label, so a consent signed for the direct channel can't be replayed as a wrapper and a wrapper can't be unwrapped into a consent. Nothing inside is trusted because the wrapper was signed.
- **Calls are requests with an answer, not synced records** (§6a). Nothing about them goes into the sync log, and nothing is queued or sent again.

### B2. The wrapper
**The body** is one JSON object in `canonical_json` form, with every field present:

| Field | Meaning |
|---|---|
| `v` | 1 |
| `dir` | `"request"` or `"answer"` |
| `id` | 128 random bits, lowercase hex. An answer repeats its request's `id` |
| `from` | the sender's device id: 64 lowercase hex |
| `to` | the receiver's device id: 64 lowercase hex |
| `minor` | the sender's `PROTOCOL_MINOR` |
| `at` | Unix milliseconds on the sender's clock |
| `re` | for an answer: SHA-256 of the request's signed bytes (below), lowercase hex; `null` in a request |
| `msg` | the inner message, base64 |

**The signed bytes** are exactly, in this order, with nothing between the parts:
1. the label, as ASCII: `dn-node-call v1 request` or `dn-node-call v1 answer`;
2. one newline byte, `0x0A`;
3. the receiver's call mailbox id, 32 raw bytes;
4. the body bytes.

(This is not the pairing wrapper's form, which has no newline, though it signs with the same primitive and key.)

**The sealed plaintext** is the JSON object `{"from": <64 lowercase hex>, "body": <base64 of the body bytes>, "sig": <base64 of the 64-byte Ed25519 signature>}`. `body` is the exact bytes that were signed, so the receiver verifies them before it parses them.

**Sealing:** the plaintext is padded (B3) and sealed with `dn_sync::seal` (HPKE base mode, as in §1) to the receiver's X25519 key from the device list. Its `info` is `dn-node-call v1 seal`, and its associated data is the receiver's call mailbox id and the direction (one byte: 1 request, 2 answer). A message sealed for pairing, sync or another direction doesn't open as a call.

**Delivery:** to the receiver's **call mailbox**, B3. The sender holds a delivery grant for it as for any restricted mailbox (§1).

### B3. The call mailbox, buckets and padding
- **Each device has a call mailbox,** restricted, made and rotated like its sync mailbox (dn-sync §10.2) and kept with the device's record in the device list (Amendment C). It holds calls and nothing else, so the receiver never has to tell a call from a sync envelope.
- **One bucket: every call, request or answer, is padded to 64 KiB.** The padding is a 4-byte big-endian length of the plaintext, the plaintext, and zeros to 65,536 bytes. A receiver refuses a length over 65,532 and any non-zero byte in the padding.
- **The sealed message is therefore exactly 65,584 bytes** (the padding, HPKE's 32-byte encapsulated key and 16-byte tag). A receiver tries to open a message only at exactly that size, and drops any other without trying.
- **The inner message is at most 16 KiB.** Base64, the wrapper's fields and the signature fit in the bucket with room to spare.
- **The mailbox's caps** are 65,584 bytes per message (so the largest call fits) and 16 messages, which is 1 MiB, and a short TTL (one hour). A full mailbox is reported to the sender, who says "Couldn't reach ‹Node›."
- **`AddonsRequest`'s answer is paged by add-on** (ADR-0014 §6a): `Addons` is a summary, and a request naming one add-on returns that add-on in full. A detail that doesn't fit in 16 KiB gets "too large to manage remotely", and is managed at a desktop connected directly.

### B4. What the receiver does
In this order. A message that fails any step is **acknowledged and deleted**, so it can't be fetched again or fill the mailbox. **Nothing is answered to a message that failed step 3**, so the path can't be used to probe the Node.
1. **Opens it** at the exact size, with the call label, its own mailbox id and each direction it accepts (a Node accepts requests, a device accepts answers), and removes the padding strictly.
2. **Parses the plaintext** as `{from, body, sig}`, with nothing else. It reads only `from`, which must be 64 lowercase hex.
3. **`from` is a current member** of the device list. The signature checks against its key under strict Ed25519 verification (as for the consent, §6a), over the signed bytes built with the label of the direction it accepts for this receiver. Nothing else is read before this passes.
4. **Parses `body`** and requires that writing it again with `canonical_json` gives the same bytes. Requires `v` 1, every field present, and `dir` equal to the label that verified. Requires `from` in the body to equal the outer `from`, `to` to be this device, and `re` to be `null` in a request.
5. **`at` is within 10 minutes** of the receiver's clock either way.
6. **`id` is not in the seen table** for this sender.
7. **The inner message is handled as §6a says,** including its own signature and refusals. In `AddonConsent`, the inner `signer` must equal `from` (`malformed` otherwise).
8. **The answer is delivered, then `id` is recorded, then the message is acknowledged.**

**The seen table** is persistent, holds an `id` for 20 minutes, is capped at 128 per sender and 4,096 in all, and **refuses at the cap**: a call that would exceed it is dropped, and nothing already in it is evicted.

**Crash recovery.** The `id` is recorded only after the answer is delivered, so a crash before that leaves the call unseen and the Relay delivers it again. A consent handled twice is safe: when the same signer's consent arrives with a nonce that is now **in force**, the Node answers `AddonConsentApplied` with the current state, not `replayed` (§6a). Anything else a repeat could do is read-only. A new call kind with side effects must be idempotent under redelivery (keyed by its inner nonce or the call's hash) and say so in its own section.

### B5. Answers, correlation and time
- **Who an answer goes to.** The Node seals and delivers an answer only to the key and call mailbox of `from` **as its own device list has them**, never to a key or mailbox carried in the request.
- **An answer** is a call from the Node with `dir: "answer"`, the request's `id`, and `re` = SHA-256 of the **request's signed bytes** (B2), in full: label, mailbox id and body. A device accepts it only if it has a pending request with that `id`, `from` is the Node it asked, `re` equals the hash of the bytes it sent, and it passes B4. A second answer to one `id` is dropped.
- **Waiting:** the desktop waits **30 seconds** with the request shown as sent, then says what §6a says: "‹Node› hasn't confirmed. It applies the change only if it arrives by ‹time›" (the signed time plus 10 minutes). It keeps the pending `id` in memory until then, so a late answer is still matched. It doesn't send again, and forgets the `id` when that time passes or the app closes.
- **Not reachable:** if the Relay refuses the delivery or can't be reached, nothing was sent, and the desktop says "Couldn't reach ‹Node›. Nothing changed."
- **Freshness:** the Node long-polls its call mailbox, or fetches it at least every 10 seconds, while it runs. **The Node's list is the truth.** After any call that got no answer, the desktop reads the list again when the Node is next reachable and shows what's in force.
- **Which route:** the desktop uses the direct channel when it can and the Relay when it can't. A call goes through the Relay only after an `Addons` answer from that Node reported minor 2 or later (§6a).

### B6. What the Relay can see
It sees nothing new in kind (§3):
- **The mailbox ids** of the devices' call mailboxes, which a call is delivered to, and so that two devices of one group are talking, as it can already tell from sync.
- **Sizes: all the same.** Every call is 65,584 bytes, so size says nothing about what a call is. Everything in a call mailbox is a call, so nothing about the framing tells a request from an answer except which mailbox it was delivered to.
- **Timing:** when a call arrives and when its answer does. A consent is followed by an answer within a moment, which a watcher can see.

It can't read a call and can't forge one, as it holds no device key. A forged or replayed call fails at B4. **It can drop or delay a call**, which looks like "no answer" and changes nothing.

### B7. Rules that hold for every call
1. **One signature shape.** Every call is signed by its sender's device key as in B2, and a receiver acts only on a current member's call. That is the only authorisation a read-only request (`AddonsRequest`) has, and a consent has its own on top of it.
2. **An answer goes only to the key and mailbox `from` has in the receiver's own device list,** never to ones named in the request.
3. **In `AddonConsent`, the inner `signer` equals `from`.**
4. **No new identity keys, primitives or crates** (a key pair per mailbox is not a new identity key, Amendment C1). HPKE, Ed25519, SHA-256, `canonical_json` and `dn_sync::seal` are all in already.
5. **It doesn't carry sync, blobs or pairing.** Those have their own forms (§4.3, §10.3, §10.4). The Relay's grant decides who may deliver, not who may ask.

## Amendment C: how two devices learn each other's call mailbox, and how grants are kept (proposed, 2026-12-11)

> **Status of this section: proposed.** The lead gave the go-ahead to write it under the owner's delegation; it needs an independent security review before it is built. Issue: #754. It fills in what Amendment B leaves open ("listed with it in the device's `Add` event" has no event to ride on yet). It changes only the wording of B3 and B7.4 where it says so, and nothing else in this ADR.

**Why:** a call goes through the Relay only if the sender knows the receiver's call mailbox (its id and keys) and holds a delivery grant for it (§1). Amendment B says a device's call mailbox is "listed in its `Add` event", but no device list in code carries mailboxes. This section says how the mailboxes and grants are exchanged, kept fresh and rotated, so a Node paired through a Relay can be managed from a desktop.

### C1. The call mailbox keys
- **Each device has its own call-mailbox key pair** (X25519 and Ed25519), made when the device first needs one and kept in the device's secret store (dn-secrets) under its own name, apart from the device's identity key. The mailbox id is the hash of both public keys (§1), so one key pair is one mailbox.
- **B7.4 "no new keys" means no new identity keys and no new primitives.** It doesn't forbid a key pair per mailbox: §1 already says mailboxes are per device and per purpose, and that is what an id made of two keys means. The call-mailbox keys are the same kinds of keys as a device's other keys and use the same primitives. They never sign or open anything but the mailbox's own requests and the calls sealed to it.
- **The descriptor** is what a device tells another about its call mailbox: `{id, x25519, ed25519, epoch, relay}`, where `epoch` is a counter that starts at 1 and goes up by one each time the keys are replaced (C5) and `relay` is the Relay's `https` address it was made on. It is signed by the device's **identity** key (the one in the device list) as the signed bytes `dn-call-mailbox v1`, a newline byte `0x0A`, the device's id (32 raw bytes) and the descriptor's `canonical_json`. The identity key vouches for the call keys; the call keys never vouch for the identity.
- **The receiver keeps the descriptor with the device's record in its device list** (B5's "its own device list has them" means this), together with the grant it was given for that mailbox (C3). A descriptor with an `epoch` not above the one it already holds is ignored.

### C2. Exchanging them
**Rule: a descriptor and its grant are accepted only inside something that is already authenticated, and are never taken from a call or a mailbox the sender could have been swapped in.**

1. **Pairing through the Relay** (ADR-0014 §4a, dn-sync §10.4):
   - The joiner's join request carries **its descriptor and a grant for the Node** (the grant names the Node's identity key). The Node's confirmation to the joiner's reply mailbox carries **the Node's descriptor and a grant for the joiner**.
   - **The check phrase covers them.** Both sides compute the numbers from a hash under the label `dn-pair v2 check` of both identities **and both descriptors** (id, both keys, epoch, Relay address), so a Relay that swaps a descriptor makes the two screens differ, and the person's yes on matching numbers covers the mailboxes too. A grant is signed by the call key whose id is in the numbers, so it can't be swapped for another.
   - Both sides must send descriptors to use the v2 numbers. If one side doesn't (an older app), the pairing uses the v1 numbers and neither side stores a descriptor: the pairing works as before, and calls through the Relay need C2.2 or a new pairing.
2. **Direct pairing, and any device paired before this amendment:** over the paired TLS channel (mutually authenticated by the pinned identity keys), each side sends `CallMailbox {descriptor, grant}` at protocol **minor 2** and expects the other's. It is signed as in C1 and is sent right after the connection is open, on every connection, so a mailbox that changed is learned at the next direct connect. A peer below minor 2 is never sent it. The check phrase is not changed for a direct pairing: the TLS channel is already bound to the keys the phrase shows, and no Relay is in the path.
3. **Through a call:** `CallMailboxUpdate` (C3, C5), only from a device that is a current member, and only for the sender's own mailbox.

**What a receiver checks:** the descriptor's signature against the sender's identity key from its own device list; the id equals the hash of the two keys; the grant's signature against the descriptor's Ed25519 key, its mailbox is the receiver's own call mailbox, and it names the receiver's identity key. Anything else is dropped without an answer.

### C3. Grants: lifetime and renewal
- **A grant lasts 14 days.** It names the sender's identity key and its expiry (§1), is signed by the mailbox owner's call key, and is held by the sender next to the mailbox's descriptor.
- **It is renewed over the call channel itself:** when less than 7 days remain, and at most once a day, a device sends each peer a call `CallMailboxUpdate {descriptor, grant}` carrying its current descriptor and a **fresh grant for that peer**. The inner message is signed under `dn-call-mailbox v1` by the identity key (C1), so it needs no new form. A receiver replaces the stored grant if the new one expires later. Renewal is idempotent: the same update twice, or an older one after a newer one, changes nothing.
- **Renewal needs the old grant to still work.** A device that has been away for 14 days has lapsed grants on both sides. It re-exchanges them on its next direct connect (C2.2), or by pairing again. The device list says "‹Node› can't be reached through the Relay until this computer connects to it once", never a silent failure.
- **Removing a device revokes its grant.** When a device is removed (ADR-0014 §2), the Node deletes the device's descriptor and grant, stops delivering to its mailbox, and rotates its own call mailbox (C5): the new mailbox has grants only for the devices that remain, so the removed device can no longer deliver to the Node, and it no longer reaches the new one with an old grant, which names another mailbox.

### C4. What this changes about calls
- A call is sealed to the descriptor's X25519 key and delivered to its mailbox with the grant. That replaces B5's "as its own device list has them" with "as its device list has them, from a descriptor that passed C2".
- A device that has no descriptor for a peer, or only a lapsed grant, doesn't send; the window says why (C3) and, when the Node is on the same network, uses the direct channel (B5 "Which route").

### C5. Rotation
A device replaces its call-mailbox keys, and so its mailbox, **only** when:
1. **A device is removed** (the Node rotates, C3).
2. **The Relay reports the mailbox closed, purged or full beyond repair.** An id that has existed is never created again (§1), so a new key pair is the only way back. 
3. **The person asks** ("Reset this computer's Relay mailbox" in Settings › Node), for example after a suspected leak of the device's keychain.
4. **The device moves to another Relay.**

**How: the new mailbox is created first,** with a new key pair and `epoch + 1`. The device then sends each peer, through that peer's call mailbox with the grant it holds, a `CallMailboxUpdate` with the new descriptor and a fresh grant for that peer. It keeps the **old mailbox open for one hour** (the call TTL, B3) so that late calls to it are still read, then closes it.

**How the other side learns it:** from that update (C2.3), or from the next direct connect (C2.2), whichever comes first. A peer that is offline for more than an hour and isn't reachable directly loses the update with the old mailbox. Its next call is refused as "closed", it shows "‹Node› changed its Relay mailbox. Connect to it once on the same network, or pair again", and it asks nothing else. **Nothing falls back to a mailbox the peer didn't sign.**

**What a rotation costs the removed device:** it can't deliver to the Node (its grant named the closed mailbox), can't learn the new descriptor (updates aren't sent to it) and, being off the device list, can't connect directly either.

### C6. What the Relay can see
Nothing new in kind. It sees one more mailbox per device, the ids of both mailboxes when a grant is presented, the sizes and times of calls (B6), and the timing of renewals (about once a week per pair) and rotations. It sees no key, descriptor or grant content: they are inside sealed calls, or inside the pairing messages, which are sealed (ADR-0014 §4a). It can drop an update, which looks like "no answer" and is handled as in C3 and C5.

### C7. Rules that hold for every exchange
1. A descriptor is believed only when signed by the identity key of a current member and carried inside an authenticated channel, a sealed call from a member or the pairing messages covered by the check phrase.
2. A grant is believed only when signed by the call key in the descriptor it came with.
3. Epochs only go up, and nothing is ever sent to a descriptor of a lower epoch than the one held.
4. A device that is not a current member gets no update and no new grant.
5. No new primitive, crate or identity key.

# ADR-0041: The licence service: trials, purchases and renewals, with a short-lived issuing key

**Status:** Accepted (2026-12-24; tidied for this repository 2026-12-28) · **Date:** 2026-12-24 · **Amends:** [ADR-0014](0014-almend-node.md) §9a (an automatic refresh near a paid licence's end) · **Relates to:** [ADR-0013](0013-plugin-api.md) §6 (the signed licence), [ADR-0014](0014-almend-node.md) §9a (the Node needs a licence), [ADR-0017](0017-licence-polyform-shield.md), [ADR-0025](0025-node-is-a-role.md) §9 (a paid plan activates the Node on the first desktop), `crates/dn-licence`

This ADR describes the part of licensing that runs in the app and the protocol between the app and the licence service. How the service is hosted and operated, and its business rules, are not described here.

## Context

The Node (and sync between devices through it) needs a signed licence file, checked offline (ADR-0014 §9a, ADR-0025 §9). Today:

- **`dn-licence` reads and checks format 1**: a JSON envelope `{format, key, payload, signature}`, Ed25519 over the label `almend-licence/1\n` and the canonical payload. `TRUSTED` holds one public key, `2026-1`, whose private half is kept offline. The kinds are `trial`, `founding`, `pro` (the name inside files for the paid kind) and `alpha`.
- **The Node checks it** at start, daily and at the moment it ends (`dn-node/src/licence.rs`), keeps the latest time seen so a clock moved back buys nothing, and pauses (never deletes) when it ends. The desktop takes the Node role when a pasted licence is in force (`node_role_activate`), and a paired device reads the Node's licence state from the Node's status.
- **Every licence is signed by hand,** offline, with a signing tool. There is no way to start a trial from the app, buy, renew or restore, and no Plan screen.

A trial and a purchase have to be signed somewhere online, because anything that lets the app sign its own trial lets it sign itself a paid licence. So:

- a **licence service** issues trials and paid licences;
- **one trial per email**, confirmed by a code sent to that address; the trial is **14 days, with no extension** (ADR-0014 §9a);
- after a trial or a paid period ends, the app goes back to the free plan **with everything kept**: the paid features pause, nothing is deleted, and buying later picks up where it stopped;
- there is **no return offer** and no nagging.

## Decision

### 1. The pieces

| Piece | Where | What it does |
|---|---|---|
| **Root key** | Offline, held by the maintainers. Its public half is the only kind of key in `dn-licence`'s `TRUSTED` list. The existing `2026-1` becomes the first root. | Signs issuing-key certificates, key revocations and special licences (`founding`, `alpha`, replacements). Never on a server. |
| **Issuing key** | Made on the service's server and never leaves it. | Signs `trial` and `pro` licences, and licence withdrawals (§2.4). Lives at most 90 days. |
| **Licence service** | `licence.almend.ai`, a separate process from the hosted Relay. | Email codes, trials, the purchase claim, the payment provider's webhook, refresh, restore, the subscription page link, the withdrawal list. |
| **Payment provider** | A merchant of record, named in the privacy policy. | Checkout in the browser, receipts, tax, renewals, refunds, the customer's subscription page. Card details never reach Almend. |
| **`dn-licence`** | This repository. | Verifies both formats, the certificate chain, the caps and the withdrawal list. No network code. |
| **The app** | This repository. | The Plan screen, a small client for the service, storing the licence where the Node keeps it, and the end-of-trial reminder. |

The service's code is not in this repository. It carries the payment provider's integration and business rules, and pins `dn-licence` by revision. Everything a device runs to check a licence is public here.

### 2. Keys

#### 2.1 The issuing-key certificate

```json
{
  "format": 1,
  "root": "2026-1",
  "body": {
    "id": "svc-2027-01",
    "ed25519": "<64 hex digits>",
    "not_before": 1798761600,
    "not_after": 1806537600,
    "kinds": { "trial": 1209600, "pro": 32832000 },
    "may_withdraw": true
  },
  "signature": "<128 hex digits>"
}
```

- Signed by the root over the label `almend-licence-cert/1\n` and the canonical `body` (the same canonical JSON as licences), so a licence signature can never pass as a certificate or the other way round.
- `not_after − not_before` is at most 90 days; `dn-licence` refuses longer.
- `kinds` maps each kind the key may sign to the longest licence it may sign, in seconds: a trial at most 14 days, `pro` at most 380 days (a year, the 14-day grace of §5 and one day's slack). A certificate can't list `founding` or `alpha`, and licences without an end can't come from an issuing key.
- **One issuing key signs both kinds** (the certificate lists both). Separate keys per kind would sit in the same process on the same server, so they would be stolen together; the certificate's caps and short life do the limiting instead.

#### 2.2 Rotation

- The service makes a new key pair on its server and prints only the public key.
- The maintainers certify it offline with the signing tool and copy the certificate back. The private key never moves.
- A new key is certified **every 60 days**, so two certificates overlap for 30 days and issuing never stops. During an overlap the service signs with the newest certificate in force.
- **The service refuses to start** with a certificate that ends in under 7 days, and refuses to sign with a certificate before its `not_before` or after its `not_after`. An expired certificate stops new issuing only: licences already issued keep working until their own end (§3).

#### 2.3 If the server is lost or broken into

- **Lost:** existing licences keep working everywhere. A new key is made and certified; issuing is down only until then.
- **Broken into:** an attacker with the issuing key can sign trials and `pro` licences within the certificate's caps. Because a licence is checked against the certificate at its own `issued_at`, they could also back-date licences into the certificate's window, so forged files could work until at most the certificate's end plus 380 days. So:
  1. the maintainers sign a **key revocation** offline: `{root, revoked_keys: ["svc-2027-01"], issued_at}` with the label `almend-licence-revoke/1\n`;
  2. the service publishes it in the withdrawal list (§2.4), and every app that refreshes stops accepting licences from that key;
  3. genuine customers' licences from that key are re-issued under a new key by the service (they arrive with the next refresh, or by Restore);
  4. the next app update adds the key's id to `REVOKED_KEYS`, a list built into `dn-licence` next to `TRUSTED`, so a device that never refreshes learns of it with the update. `TRUSTED` itself is unchanged, because the root didn't leak.
- **The root key leaks:** a new root is added to `TRUSTED` in an app update, the old one removed, and every licence re-issued. That is the costly case, which is why the root never goes online.

#### 2.4 Withdrawals

- **Licence withdrawals** (a refund, a chargeback, a licence replaced after a key revocation) are signed by an issuing key whose certificate says `"may_withdraw": true`: `{key, cert, withdrawn: [issue ids], issued_at, signature}` with the label `almend-licence-withdraw/1\n`. An issuing key can withdraw only licences it signed itself, and it can't revoke keys, so a stolen issuing key can't switch off genuine licences from the next key.
- **Key revocations** are signed by the root only (§2.3), each a separate object with its own signature.
- **The list** the service serves is `{revocations: [...], withdrawals: [...]}`, at most 256 KB. The device merges each list it receives into what it already has: revocations accumulate and are never dropped; withdrawals are a union; a withdrawal signed by a revoked key is ignored; an entry is dropped only once every licence it names has ended. So serving an older or partial list can't undo anything.
- The app fetches the list with each refresh (§4.4) and keeps the newest copy it has verified, next to the licence. A licence on the list, or signed by a revoked key, reads "The licence can't be used: it was withdrawn …".
- **Honest limit:** a device that never goes online never learns of a withdrawal. A withdrawn licence works there until its own end. That is accepted: it matches "never phones home".

### 3. The licence file, format 2

Format 2 adds the issuing key's certificate to the envelope. The payload is unchanged.

```json
{
  "format": 2,
  "key": "svc-2027-01",
  "cert": { "format": 1, "root": "2026-1", "body": { … }, "signature": "…" },
  "payload": {
    "entitlements": ["node"],
    "expires_at": 1831507200,
    "issue_id": "P-7Q3K-91XD",
    "issued_at": 1798761600,
    "kind": "pro",
    "licensee": "jo@example.com"
  },
  "signature": "<128 hex digits>"
}
```

`dn-licence::verify` checks, in order, and refuses at the first failure:

1. size (64 KB) and format: 1 or 2; a newer one says "Update Almend";
2. format 1: `key` is a root in `TRUSTED`, and its signature verifies, as today;
3. format 2: `cert.root` is in `TRUSTED`; the certificate's signature verifies with it; `key` equals `cert.body.id`;
4. the licence's signature verifies with the certificate's key;
5. `issued_at` lies inside `[not_before, not_after]`; the kind is listed in `kinds`; and `expires_at − issued_at` is at most that kind's cap (so an issuing key can't sign a licence that never ends);
6. the payload rules of today (`validate`): issue id, licensee, entitlements, trial and alpha must end;
7. its key not in `REVOKED_KEYS` or a revocation the device has, and the licence not withdrawn.

Unknown fields are still refused everywhere. The dates are still checked by `Licence::status` with `checked_now`, unchanged.

- **`licensee`** is the email the trial or purchase was made with. The file stays on the person's own devices (in the Node's secret store) and shows on the Plan screen. The service doesn't keep that address in plain text (§7): for a trial it uses the address just confirmed; for a paid licence, a renewal or a re-issue it reads the buyer's address from the payment provider at the moment it signs.
- **The example** is a paid licence: a year plus the 14-day grace (379 days).
- **`entitlements`** is `["node"]`: sync works through the Node, so the Node covers it. A licensed add-on adds its own id later.
- **Issue ids** are random (`T-` for trials, `P-` for paid), not counters, so they reveal nothing about sales.

### 4. The service

Every request is JSON over HTTPS, `POST` unless noted. **No email, code, token or other personal data goes in a URL.** Request logs are off (§7).

#### 4.1 Email codes (trial and restore)

- `POST /v1/code` `{email, purpose: "trial" | "restore"}` sends an 8-digit code from a send-only address used for nothing else, through the mail provider's authenticated submission. The email holds the code and one sentence, nothing else. The answer is the same whether or not the address has had a trial, so the endpoint can't be used to test addresses.
- A code works for 15 minutes and for 5 tries, and is stored only as a keyed hash. At most 3 codes per address per hour, 10 per network (IPv4 /24, IPv6 /56) per hour, and 200 code emails per hour in all, counted in memory only.
- While a code is pending, asking again sends the same code instead of a new one, and wrong tries are counted per address and network, so nobody can lock another person out of their trial or restore. That leaves at most 15 guesses an hour at one address's code (3 codes of 5 tries). With 8 digits, sustained guessing at that rate has about a 1 in 280,000 chance a day, and every new code reaches that address's inbox. Restore hands over a paid licence, which is why the code is 8 digits rather than 6.
- **Every other endpoint is rate-limited too,** per network and in all, with counters kept only in memory.
- The email is compared after trimming and lower-casing. `name+tag@` counts as its own address.

#### 4.2 Trial

- `POST /v1/trial` `{email, code}`. If the code is right and no trial was ever issued for this address, the service signs a 14-day `trial` licence and returns it; it records only the keyed hash of the address and the trial's dates.
- "This email has already had a trial" is a clear refusal. There is no extension.
- The app verifies the file before it keeps it; a file that doesn't verify changes nothing.

#### 4.3 Purchase

1. The app calls `POST /v1/claim` `{}` and gets `{claim_id, claim_secret, checkout_url}`. It keeps both in its secret store until the licence is stored, so quitting during checkout loses nothing.
2. It opens `checkout_url` (on almend.ai, carrying only `claim_id`) in the default browser. The page runs the provider's checkout, which carries `claim_id` through to the webhook.
3. The provider calls `POST /v1/webhook`. The service checks the provider's signature over the raw body and its timestamp (at most 5 minutes old), handles each event once (by event id), and on a completed payment signs a `pro` licence that ends at the paid period's end plus 14 days (§5), and links it to the claim.
4. The app polls `POST /v1/claim/status` `{claim_id, claim_secret}` every 3 seconds for up to 2 minutes while the Plan screen waits, then on **Check now** and at the next start. When the licence is there it gets `{licence, refresh_token}`, stores both, then confirms with `POST /v1/claim/done`; only then does the service delete the claim. If anything still goes wrong, the emailed file and Restore bring the licence back.
5. The service also emails the licence file to the buyer, so it can be entered on a Node later. The receipt is the provider's.

`claim_id` alone gets nothing: the licence comes only with `claim_secret`, which never leaves the app. An unpaid claim is deleted after 24 hours.

#### 4.4 Renewal, cancellation, failed payments, refunds

- **Renewal:** each yearly payment arrives by webhook; the service signs a new licence for the new period.
- **Refresh:** `POST /v1/refresh` `{refresh_token}` returns the newest licence for that subscription, the withdrawal list, and the subscription's state: `active` (with `renews_at`), `cancelled` (with `ends_at`), `past_due` (with the date the grace ends) or `ended`. These facts feed the Plan screen; they are not signed and never decide whether the paid features run. Only the licence file does.
- **Who refreshes, and when**: **the Node**, because it holds the licence and the refresh token, and a Node can run without the app (`dn node`). It refreshes once a day while a service-issued `pro` licence is within 30 days of its end, and when the Plan screen's **Check now** or `dn node licence refresh` asks. It sends only the refresh token. The token moves with the Node role (ADR-0025).
- **Refresh tokens** don't expire while their subscription exists and aren't rotated (a lost answer must not lock anyone out). Restore adds a new one; all of a subscription's tokens are deleted with its record (§7).
- **Cancellation:** no new licence is signed; the current one runs to its end.
- **Failed payment:** the provider retries; the current licence still covers the 14-day grace; the Plan screen says so.
- **Refund or chargeback:** the licence is withdrawn (§2.4) at once.

#### 4.5 Restore and the subscription page

- `POST /v1/restore` `{email, code}` (a `restore` code) returns, for each active subscription bought with that address, its newest licence and a new refresh token. "No purchase found" otherwise.
- `POST /v1/portal` `{refresh_token}` returns a short-lived link to the provider's customer page (cancel, change card, invoices), which the app opens in the browser.

#### 4.6 What the service never does

It never signs `founding`, `alpha` or licences without an end; never stores a card, a mail body or a chat; never calls a device; never learns which features a person uses.

### 5. Offline use, grace and devices

- **Checking a licence never needs the network.** The paid features run offline for as long as the file says.
- **Grace:** a paid licence ends 14 days after the paid period, so a renewal has two weeks to arrive by refresh, even when a payment is retried or the computer was offline. A trial has no grace.
- **No device binding.** The licence names no device, because device fingerprints are tracking. A file copied to someone else works; a pattern of abuse can be withdrawn. How many devices a plan covers is a commercial rule and is not in the file. The plan lives on the Node (ADR-0025), and every device paired with that Node follows it, as today.

### 6. Wiring it into the app

- **`dn-licence`:** format 2, the certificate, the caps, the withdrawal list type and its check, with tests for every refusal in §3 (keys made in the tests, nothing committed). `TRUSTED` is documented as the list of roots.
- **Where things are kept:** the licence and the newest withdrawal list in the Node's secret store, as today (`licence`, plus `licence.withdrawn`), and the refresh token next to them (`licence.refresh`). The subscription facts and the reminder's two "shown" flags in the app's settings. The Node's daily check applies the withdrawal list it has.
- **The client:** a module in the desktop app with one fixed base URL (`https://licence.almend.ai/v1`), using the app's existing HTTPS client (no new dependency), no redirects, a 15-second timeout, and calls only from the Plan screen or the refresh rule of §4.4.
- **Commands:** plan state; send code; start trial; start and poll a purchase; enter a licence; restore; refresh (through the Node); open the subscription page.
- **Activation:** a trial, a purchase, Enter a licence and Restore all store the licence through the existing activation (`node_role_activate`). On a computer without the role, that is the moment the first desktop becomes the Node and the recovery code is shown (ADR-0025 §9). With the role active, it replaces the stored licence, but **refuses a replacement that ends earlier** than the licence in force (for example a trial over a paid licence), saying so.
- **What follows the licence:** unchanged. The Node checks it, and when it can't be used the Node stops sync, jobs and pairing (ADR-0014 §9a, as `dn-node` does today) and new Relay calls (ADR-0025 §9), and deletes nothing. A paired device reads the state from the Node.
- **The command line:** `dn node licence add` accepts format 2.
- **The hosted Relay** checking licences on its side is separate work, not in this plan.

### 7. Privacy

| What the service keeps | Why | How long |
|---|---|---|
| Keyed hash of each address that had a trial, with the trial's issue id and dates | One trial per email | 3 years after the trial |
| A pending code: keyed hash of the address, hash of the code, tries, expiry | Confirming the address | 15 minutes |
| Claim: `claim_id`, hash of `claim_secret`, the licence once paid (which names the buyer's address) | Getting the licence to the app | 24 hours unpaid; once paid, until the app confirms it, at most 7 days |
| Subscription: the provider's customer and subscription ids, keyed hash of the buyer's address, state, issued licence ids, hashes of refresh tokens | Renewal, restore, withdrawal | 2 years after the subscription ends |
| Withdrawal list | Refunds and key revocations | Until the licences on it have ended |

- **Not kept:** addresses in plain text (only for as long as it takes to send a code or a licence email or sign a licence, and inside a paid claim's licence until it is collected), names, card details, IP addresses (the rate counters are in memory and reset on restart), request logs, any app usage. Tax and payment records are the provider's, as merchant of record.
- The hashes are keyed with a secret held by the service, so the table can't be checked against a list of addresses without it.
- Keeping trial hashes for 3 years means the same address can have a trial again after that. That is intended.
- Backups keep deleted rows for up to 30 more days.
- The user privacy page gets a section on the trial, the purchase, the refresh, the payment provider and the mail provider that sends the codes, before any of it ships.

### 8. Hosting and operation

How the service is hosted, backed up and moved is operational detail and is kept outside this repository. What the app depends on is only the host name (`licence.almend.ai`) and the root keys in `dn-licence`, so the service can move between servers without an app update.

### 9. Rollout

Each step is its own pull request, with a security review.

1. This ADR.
2. **`dn-licence` format 2:** the certificate chain, caps and withdrawal list (§3, §6), public.
3. The signing tool and the licence service (outside this repository).
4. **The app:** the Plan screen once its design is approved, the client, refresh, the reminder, and the privacy page. Tested end to end against the payment provider's sandbox.
5. Switch the provider from sandbox to live, with one real purchase and refund.

## Options considered

| Option | For | Against | Chosen |
|---|---|---|---|
| **Root offline, short-lived issuing key on the server** | A break-in can forge only within the certificate's caps and life; the root never goes online | A key is certified every 60 days | **Yes** |
| The root key on the server | Simple | A break-in forges licences forever, and fixing it needs an app update and re-issuing everything | No |
| Every licence signed by hand | No server key at all | No self-serve trial or purchase; renewals stall | No (kept for special licences) |
| One trial per random install id | No email | A reinstall restarts the trial | No |
| One trial per device fingerprint | No email | Tracking; fails on shared and rebuilt machines | No |
| Device binding | Limits sharing a file | Breaks on a new computer; needs an identifier | No |
| Online check every time | Withdrawals act at once | Breaks "never phones home" and offline use | No |

## Trade-offs

- **Forged licences are limited, not impossible.** A stolen issuing key forges within its caps until revoked, and offline devices never see the revocation.
- **A copied licence file works.** No device binding is a choice for privacy and convenience over control.
- **The service is a single point** for new trials, purchases and renewals, but not for running the paid features: existing licences keep working through an outage of up to 14 days.

## Consequences

- ADR-0014 §9a's "an online refresh happens only when the user asks" changes: the Node refreshes a paid licence by itself once a day in its last 30 days (§4.4). The check itself still never needs the network.
- `dn-licence` gains format 2; format 1 licences signed by a root keep working.
- The maintainers certify an issuing key every 60 days.
- The privacy page and the user docs gain the trial, purchase and refresh before they ship.

## Decisions

- One issuing key signs trials and paid licences, limited by its certificate (§2.1).
- The service's code lives outside this repository, with `dn-licence` pinned by revision.
- The licence names no device (§5).
- The Node refreshes a paid licence once a day in its last 30 days, sending only the refresh token (§4.4).
- A send-only address sends the codes, so a break-in can't read a main inbox.
- Email matching trims and lower-cases only; `name+tag@` counts as another address.
- A paid licence has 14 days of grace after the paid period; a trial has none.
- Refunds and chargebacks withdraw the licence at once (§2.4).
- Retention is as in §7.

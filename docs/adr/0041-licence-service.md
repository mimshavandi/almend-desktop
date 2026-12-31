# ADR-0041: The licence service: trials, purchases and renewals, with a short-lived issuing key

**Status:** Accepted (owner, 2026-12-24; Q1–Q12 as recommended, with the two changes in Q1 and Q7) · **Date:** 2026-12-24 · **Deciders:** project owner, lead · **Amends:** [ADR-0014](0014-almend-node.md) §9a (an automatic refresh near a paid licence's end, Q6) · **Relates to:** [ADR-0013](0013-plugin-api.md) §6 (the signed licence), [ADR-0014](0014-almend-node.md) §9a (the Node needs a licence), [ADR-0016](0016-almend-relay.md) (the hosted Relay and its server), [ADR-0017](0017-licence-polyform-shield.md), [ADR-0025](0025-node-is-a-role.md) §9 (the Mesh plan activates the Node on the first desktop), `crates/dn-licence`

## Context

Almend Mesh, the plan formerly called For teams (the Node, and sync between devices through it), needs a signed licence file, checked offline (ADR-0014 §9a, ADR-0025 §9). Today:

- **`dn-licence` reads and checks format 1**: a JSON envelope `{format, key, payload, signature}`, Ed25519 over the label `almend-licence/1\n` and the canonical payload. `TRUSTED` holds one public key, `2026-1`, whose private half the owner keeps offline. The kinds are `trial`, `founding`, `pro` (the name kept inside files for Almend Mesh) and `alpha`.
- **The Node checks it** at start, daily and at the moment it ends (`dn-node/src/licence.rs`), keeps the latest time seen so a clock moved back buys nothing, and pauses (never deletes) when it ends. The desktop takes the Node role when a pasted licence is in force (`node_role_activate`), and a paired device reads the Node's licence state from the Node's status.
- **Every licence is signed by hand,** offline, by the owner with a private signing tool. There is no way to start a trial from the app, buy Almend Mesh, renew or restore, and no Plan screen.

A trial and a purchase have to be signed somewhere online, because anything that lets the app sign its own trial lets it sign itself Almend Mesh. The owner decided:

- a **licence service** issues trials and paid licences;
- **one trial per email**, confirmed by a code sent to that address; the trial is **14 days, with no extension** (ADR-0014 §9a);
- after a trial or a paid period ends, the app goes back to **Free with everything kept**: the Mesh plan's features pause, nothing is deleted, and buying later picks up where it stopped;
- **no return offer** and no nagging;
- the service runs **for now on the same server as the hosted Relay**, isolated from it, and **moves to its own server before the official launch** (owner, 2026-12-24).

The Plan screen that talks to this service is drawn in the private Design System (PlanSettings, for owner review).

## Decision

### 1. The pieces

| Piece | Where | What it does |
|---|---|---|
| **Root key** | Offline, held by the owner. Its public half is the only kind of key in `dn-licence`'s `TRUSTED` list. The existing `2026-1` becomes the first root. | Signs issuing-key certificates, key revocations and special licences (`founding`, `alpha`, replacements). Never on a server. |
| **Issuing key** | Made on the service's server and never leaves it. | Signs `trial` and `pro` licences, and licence withdrawals (§2.4). Lives at most 90 days. |
| **Licence service** | `licence.almend.ai`, its own process (§8). | Email codes, trials, the purchase claim, the payment provider's webhook, refresh, restore, the subscription page link, the withdrawal list. |
| **Payment provider** | A merchant of record, named in the privacy policy. | Checkout in the browser, receipts, tax, renewals, refunds, the customer's subscription page. Card details never reach Almend. |
| **`dn-licence`** | This repository. | Verifies both formats, the certificate chain, the caps and the withdrawal list. Still no network code. |
| **The app** | This repository. | The Plan screen, a small client for the service, storing the licence where the Node keeps it, and the end-of-trial reminder. |

**The service's code lives in the private repository**, next to the signing tool, and pins `dn-licence` by revision, because it carries the payment provider's integration and business rules. Everything a device runs to check a licence stays public here.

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
- **One issuing key signs both kinds** (the certificate lists both). Separate keys per kind would sit in the same process on the same server, so they would be stolen together; the certificate's caps and short life do the limiting instead (question Q3).

#### 2.2 Rotation

- The service makes a new key pair on its server and prints only the public key.
- The owner certifies it offline with the signing tool (`certify --days 90`) and copies the certificate back. The private key never moves.
- A new key is certified **every 60 days**, so two certificates overlap for 30 days and issuing never stops. The owner gets a reminder 14 days before each 60-day date. During an overlap the service signs with the newest certificate in force.
- **The service refuses to start** with a certificate that ends in under 7 days, and refuses to sign with a certificate before its `not_before` or after its `not_after`. An expired certificate stops new issuing only: licences already issued keep working until their own end (§3).

#### 2.3 If the server is lost or broken into

- **Lost** (disk, provider): existing licences keep working everywhere. A new key is made on the new server and certified; issuing is down only until then.
- **Broken into:** an attacker with the issuing key can sign trials and `pro` licences within the certificate's caps. Because a licence is checked against the certificate at its own `issued_at`, they could also back-date licences into the certificate's window, so forged files could work until at most the certificate's end plus 380 days. So:
  1. the owner signs a **key revocation** offline: `{root, revoked_keys: ["svc-2027-01"], issued_at}` with the label `almend-licence-revoke/1\n`;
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

- **`licensee`** is the email the trial or purchase was made with. The file stays on the person's own devices (in the Node's secret store) and shows on the Plan screen. The service doesn't keep that address (§7): for a trial it uses the address just confirmed; for a paid licence, a renewal or a re-issue it reads the buyer's address from the payment provider at the moment it signs.
- **The example** is a paid licence: a year plus the 14-day grace (379 days).
- **`entitlements`** is `["node"]`: sync works through the Node, so the Node covers it. A licensed add-on adds its own id later.
- **Issue ids** are random (`T-` for trials, `P-` for paid), not counters, so they reveal nothing about sales.

### 4. The service

Every request is JSON over HTTPS, `POST` unless noted. **No email, code, token or other personal data goes in a URL.** Request logs are off (§7).

#### 4.1 Email codes (trial and restore)

- `POST /v1/code` `{email, purpose: "trial" | "restore"}` sends an 8-digit code from `license@almend.ai`, a send-only mailbox used for nothing else, with replies going to `hello@almend.ai`, through the mail provider's authenticated submission (DKIM-signed, SPF-aligned). The email holds the code and one sentence, nothing else. The answer is the same whether or not the address has had a trial, so the endpoint can't be used to test addresses.
- A code works for 15 minutes and for 5 tries, and is stored only as a keyed hash. At most 3 codes per address per hour, 10 per network (IPv4 /24, IPv6 /56) per hour, and 200 code emails per hour in all, counted in memory only.
- While a code is pending, asking again sends the same code instead of a new one, and wrong tries are counted per address and network, so nobody can lock another person out of their trial or restore. That leaves at most 15 guesses an hour at one address's code (3 codes of 5 tries). With 8 digits, sustained guessing at that rate has about a 1 in 280,000 chance a day, and every new code reaches the owner's inbox. Restore hands over a paid licence, which is why the code is 8 digits rather than 6.
- **Every other endpoint is limited too**, per network and in all: `/claim` 10 an hour, `/claim/status` and `/refresh` 60 a minute, `/claim/{claim_id}/paid` 30 a minute, `/restore` and `/portal` 10 an hour. The service learns the client's address only from `X-Forwarded-For` on requests from Caddy on the same machine, as the Relay does, and keeps it only in those counters.
- The email is compared after trimming and lower-casing. `name+tag@` counts as its own address (question Q8).

#### 4.2 Trial

- `POST /v1/trial` `{email, code}`. If the code is right and no trial was ever issued for this address, the service signs a 14-day `trial` licence and returns it; it records only the keyed hash of the address and the trial's dates.
- "This email has already had a trial" is a clear refusal. There is no extension.
- The app verifies the file before it keeps it; a file that doesn't verify changes nothing.

#### 4.3 Purchase

1. The app calls `POST /v1/claim` `{node}` (its Node's public key; apps from before the binding send `{}`, §4.6) and gets `{claim_id, claim_secret, checkout_url}`. It keeps both in its secret store until the licence is stored, so quitting during checkout loses nothing.
2. It opens `checkout_url` (on almend.ai, carrying only `claim_id`) in the default browser. The page runs the provider's checkout, which carries `claim_id` through to the webhook.
3. The provider calls `POST /v1/webhook`. The service checks the provider's signature over the raw body and its timestamp (at most 5 minutes old), handles each event once (by event id), and on a completed payment signs a `pro` licence that ends at the paid period's end plus 14 days (§5), and links it to the claim.
4. The app polls `POST /v1/claim/status` `{claim_id, claim_secret}` every 3 seconds for up to 2 minutes while the Plan screen waits, then on **Check now** and at the next start. When the licence is there it gets `{licence, refresh_token}`, stores both, then confirms with `POST /v1/claim/done`; only then does the service clear the claim, keeping only its id and when it was paid (6). If anything still goes wrong, the emailed file and Restore bring the licence back.
5. The service also emails the licence file to the buyer, so it can be entered on a Node later. The receipt is the provider's.

6. Before the buy page opens a checkout it asks `GET /v1/claim/{claim_id}/paid`, which answers `{"state": "paid" | "unpaid" | "unknown"}` and nothing else, so a page reloaded after paying doesn't offer the checkout again. It needs no secret, so the claim id must be unguessable: the service makes it from 128 random bits, and the answer is limited to 30 a minute per network. Browsers let only almend.ai's pages read the answer, but that is a browser rule and doesn't stop other clients. What protects the buyer is that anyone holding a claim id learns paid, unpaid or unknown, and nothing else. The answer is never cached.
7. A second payment for a claim that another subscription already paid (a checkout opened again) signs no licence. Before it signs or looks anything up, the service asks the provider to refund it in full and cancel its subscription, once each per payment and checking first, so it never refunds twice. Only a full refund of that payment, or a chargeback, counts as done, and only a cancellation that took effect, not one scheduled for later. A refund the provider rejects is asked for once more; if it is rejected again, a person has to refund it and tell the buyer the outcome (the buyer's mail only says it was asked for), and the alert says so. The buyer is told only once both the refund and the cancellation were asked for, retrying hourly until the mail goes (the alert names a buyer not yet told). The licence mailbox is alerted at once, then daily while a step fails, and from two days on until the provider confirms both. Money for one purchase is never kept twice without someone knowing. This works while the claim's paid marker lasts, 7 days from the payment.

   **The gap after the marker:** a checkout for that claim paid more than 7 days after the first payment is neither blocked nor refunded. The claim is gone, so the payment is recorded as a purchase with no Node, under the buyer's address, and Restore turns it into a licence. Only the buy page's own memory of the purchase stops it.
   - **Why that's acceptable:** it needs a week-old checkout link opened and paid again. The buyer gets the provider's receipt and can cancel or ask for a refund through the subscription page or hello@almend.ai, so the money isn't kept unseen.
   - **What would close it:** keeping the claim's id and payment time for as long as its subscription runs, instead of 7 days. That is one more row per purchase, with no personal data in it.

   **Which payment is kept:** of two payments for one claim, the one whose completed event reaches the service first gets the licence, and the other is refunded. Either way the buyer keeps one subscription and gets the other payment back in full.

   **Two claims:** the check above is per claim. A second checkout from a new claim for the same Node is handled by the rule in §4.7: the service refuses the new claim, or refunds its payment, while that Node has a running subscription. The app also checks a claim before forgetting it (#1981).

`claim_id` alone gets nothing but paid or not: the licence comes only with `claim_secret`, which never leaves the app. An unpaid claim is deleted after 24 hours.

What the app must do with the claim. These are requirements for a later app change (#1981):

- **One claim at a time.** No new claim while one is pending or paid on this computer. Stopping the wait first asks whether the claim was paid, and collects the licence if it was.
- **Restarts and windows.** A restart, or a second window, never makes a second claim. A claim kept when the app quit is checked when the Plan screen opens.
- **Offline.** While the service can't be reached, the screen never suggests paying again.
- **Licence, not answer.** A paid answer alone never turns paid features on: only the signed licence, verified on the Node, does.
- **Where the claim lives.** The claim id and secret are kept in the OS keychain only. They are removed when the licence is stored and the service confirms the claim is done, or when the person stops waiting and the claim is unpaid.

#### 4.4 Renewal, cancellation, failed payments, refunds

- **Renewal:** each yearly payment arrives by webhook; the service signs a new licence for the new period.
- **Refresh:** `POST /v1/refresh` `{refresh_token}` returns the newest licence for that subscription, the withdrawal list, and the subscription's state: `active` (with `renews_at`), `cancelled` (with `ends_at`), `past_due` (with the date the grace ends) or `ended`. These facts feed the Plan screen; they are not signed and never decide whether Almend Mesh runs. Only the licence file does.
- **Who refreshes, and when** (question Q6): **the Node**, because it holds the licence and the refresh token, and a Node can run without the app (`dn node`). It refreshes once a day while a service-issued `pro` licence is within 30 days of its end, and when the Plan screen's **Check now** or `dn node licence refresh` asks. It sends only the refresh token. The token moves with the Node role (ADR-0025).
- **Refresh tokens** don't expire while their subscription exists and aren't rotated (a lost answer must not lock anyone out). Restore adds a new one; all of a subscription's tokens are deleted with its record (§7).
- **Cancellation:** no new licence is signed; the current one runs to its end.
- **Failed payment:** the provider retries; the current licence still covers the 14-day grace; the Plan screen says so.
- **Refund or chargeback:** the licence is withdrawn (§2.4) at once (question Q11).

#### 4.5 Restore and the subscription page

- `POST /v1/restore` `{email, code}` (a `restore` code) returns, for each active subscription bought with that address, its newest licence and a new refresh token. "No purchase found" otherwise.
- `POST /v1/portal` `{refresh_token}` returns a short-lived link to the provider's customer page (cancel, change card, invoices), which the app opens in the browser.

#### 4.6 Apps from before the Node binding (the transition)

A licence can be bound to one Node: format 3 in `dn-licence` signs the Node's public key with the payload, and the app sends that key as `node` to `/trial`, `/claim`, `/refresh` and `/restore` (`/claim/status` uses the claim's). Moving a purchase to another Node (`/move`, at most 3 times in 12 months) always names the new Node. Apps released before the binding send no `node`. Until the transition ends they keep working:

- **Without `node`**, the service signs format 2 (unbound) licences, to the end of the paid period plus the grace, as before. It never binds a purchase for such a request.
- **A purchase already bound to a Node** answers an app without the binding with a refusal that says to update Almend from almend.ai, never with an unbound copy. This covers a paid claim whose licence was cleared when its purchase was bound.
- **When a purchase is first bound**, its unbound licences are withdrawn (§2.4) in the same step. If any of them can't be withdrawn, for whatever reason, the binding is refused (the request fails as unavailable, to be tried again) and nothing changes, so an unbound and a bound licence for one purchase are never both valid.
- **A counter** shows when the transition can end: requests without `node` to `/trial`, `/claim`, `/refresh` and `/restore`, counted per day and endpoint, with nothing else (§7). The service's operator can read it on the server; no endpoint serves it.

**Why it must end:** the Node's check (`Licence::check_node`) accepts a licence with no binding, and the Node doesn't call it yet (#1812). So the binding is opt-in while unbound `pro` licences are still signed. Ending the transition means refusing unbound `pro` licences issued after a cut-off date, once the counter shows the old apps are gone. Until then the binding doesn't stop a licence from running on another Node. The app's side is that it refreshes at once with its Node when it holds an unbound paid licence (#1812).

#### 4.7 One running subscription per Node

A Node needs one subscription. A second one bills twice for nothing, so the service refuses it, whether it comes from a second claim, a checkout reopened later, or buying again by mistake. Plan changes go through the provider's subscription page (**Manage subscription** in Settings → Plan).

- **Running** means anything that can bill again: active or trialing and paid (to the end of the paid period plus the grace), set to cancel but not yet at its date, a payment being retried (`past_due`), or paused. A subscription that was cancelled and has ended, one past its cancellation date, a refunded one, or one never paid doesn't count, and never blocks.
- **`POST /v1/claim {node}`** for a Node with a running subscription answers 409 `already_paid`, with words for the case, which the released app shows as they are:
  - active: the Node already has the plan, so a new purchase would be refunded; change the plan under Manage subscription;
  - set to cancel: it runs until the date, in words; to keep it, undo the cancellation;
  - a payment being retried: update the payment method;
  - paused: resume it;
  - each says a new purchase would be refunded. Every message is at most 300 characters, where the released app cuts.
- **A first payment that gets through** (from a claim made before the Node's purchase was paid) is a second payment: no licence, and it is refunded and its subscription cancelled as in §4.3 step 7. A renewal is never caught, because it isn't a first payment. `/claim/status` for that claim answers `already_paid` too, and the claim is kept while its refund is, so the app never reads it as an expired checkout.
- **No cap on a long block.** A retried payment or a pause blocks for as long as it lasts, since a cap could let two subscriptions bill. When one has blocked unchanged for 45 days, the licence mailbox is told once, with the provider's subscription id. It is told again only after the state changes and stays unchanged another 45 days.

**What `/claim` reveals.** Anyone who sends a Node's public key learns whether that Node has a running subscription, its end date when it is set to cancel, and whether a payment is being retried or it is paused. Accepted: the message is the buyer's only guidance at the moment they would pay twice; the key isn't secret but isn't published either (it stays on the user's devices and the Node); and `/claim` is limited to 10 an hour per network (§4.1). If the Node's key ever leaves the user's machines, the privacy page says so.

**What it doesn't cover:**

- **Claims without a Node** (apps from before the binding, §4.6) can't be checked: two claims from such an app still become two subscriptions. The per-claim check of §4.3 still applies. This closes when the transition ends.
- **Moving a purchase** (`/move`) onto a Node that already runs another subscription isn't checked yet; the move should be refused the same way (#1992).

#### 4.8 What the service never does

It never signs `founding`, `alpha` or licences without an end; never stores a card, a mail body or a chat; never calls a device; never learns which features a person uses.

### 5. Offline use, grace and devices

- **Checking a licence never needs the network.** Almend Mesh runs offline for as long as the file says.
- **Grace:** a paid licence ends 14 days after the paid period, so a renewal has two weeks to arrive by refresh, even when a payment is retried or the computer was offline. A trial has no grace.
- **Superseded in part:** licences can now be bound to one Node (format 3, §4.6). The binding isn't enforced yet; #1813 brings this section up to date.
- **No device binding.** The licence names no device and has no device limit; the owner decided there is no device limit for Almend Mesh, and device fingerprints are tracking. A file copied to someone else works; a pattern of abuse can be withdrawn. The plan lives on the Node (ADR-0025), and every device paired with that Node follows it, as today.

#### 5.1 The clock

A licence is checked against the Node's clock, so the Node keeps the clock from going back:

- **The latest time seen** (`licence.seen` in the secret store) is written at every check (every five minutes), when the Node stops cleanly, and when a licence is added or refreshed. A clock more than a day behind it is refused; a smaller step back uses the latest time seen.
- **Floors:** the time it checks against is never before the licence's signed `issued_at`, the times its devices last synced (as the Node's own clock recorded them), or its running time: the latest time seen at start plus the time it has run since, by a clock that setting the date doesn't move. So setting the clock back while it runs buys nothing, and restarting with the clock reset moves the time on by the time it ran, less up to five minutes for each abrupt stop (a crash, a power cut, a killed process).
- **A missing record:** a licence kept without `licence.seen` (a reset secret store, a deleted entry) is held, its paid features paused and nothing deleted, until it is refreshed online or a licence is added. Either writes the record again, never earlier than the licence's signed `issued_at`. A refresh that brings the licence already kept brings no new signed time: the record is the clock, floored by that licence's `issued_at`. For an active subscription the service renews a licence once it is a week old, so that floor is at most about a week behind the service; for a cancelled one it can be older. Offline only, a held licence looks like one that can't be used. A Node that has never run (no database yet) writes the record at its first start, so one activated before adding wrote it isn't held.

What it doesn't cover:

- **Adding the same file again** after deleting the record lifts the hold offline. It is the way out for a licence without a refresh token, so it stays. It is a known limit, no stronger than wiping the secret store: the record then starts from the licence's `issued_at` and the devices' last syncs.
- **Deleting the Node's database** as well, so the Node looks as if it never ran, does the same, and destroys the Node's data while doing it.
- A Node kept offline whose whole secret store is put back from an older copy, or wiped and given the licence again, starts from that copy or from the licence's `issued_at`. No local check can tell that from a new install. A bound licence ends at most 60 days after it was issued, and renewals need the service.
- The stored record isn't signed. Whoever can delete or replace it can also put back an older signed copy, so a signature would add work and stop nothing.
- The devices' own clocks, as a floor reported by each device rather than recorded by the Node, are a separate issue.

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
| Keyed hash of each address that had a trial, with the trial's issue id and dates, and the Node it was bound to | One trial per email | 3 years after the trial |
| A pending code: keyed hash of the address, hash of the code, tries, expiry | Confirming the address | 15 minutes |
| Claim: `claim_id`, hash of `claim_secret`, the Node it was made for, the licence once paid (which names the buyer's address) | Getting the licence to the app | 24 hours unpaid (longer while its payment is being refunded under §4.7, as long as that row); once paid, until the app confirms it, at most 7 days |
| A collected paid claim: `claim_id`, when it was made and when it was paid; its secret, licence, subscription and Node are cleared when the app collects it | Answering paid or not, and recognizing a second payment | 7 days after the payment |
| A second payment for a paid claim: the provider's customer, payment and subscription ids, the `claim_id`, and when it arrived, was refunded and cancelled, and when the buyer was told and the licence mailbox alerted | Refunding it | Until it is refunded, its subscription cancelled and the buyer told, then 14 days |
| Subscription: the provider's customer and subscription ids, keyed hash of the buyer's address, state, issued licence ids, hashes of refresh tokens, the Node it is bound to, and when a long block was last told to the licence mailbox | Renewal, restore, withdrawal, one running subscription per Node | 2 years after the subscription ends |
| A move of a purchase to another Node: the subscription and when | The limit of 3 moves in 12 months | 1 year |
| Requests without a Node: per day and endpoint, a count and nothing else | Knowing when the transition (§4.6) can end | 1 year |
| Withdrawal list | Refunds and key revocations | Until the licences on it have ended |

- **Not kept:** addresses in plain text (only for as long as it takes to send a code or a licence email or sign a licence, and inside a paid claim's licence until it is collected), names, card details, IP addresses (the rate counters are in memory and reset on restart), request logs, any app usage. Tax and payment records are the provider's, as merchant of record.
- The keyed hashes use a secret pepper held by the service, so the table can't be checked against a list of addresses without it.
- Keeping trial hashes for 3 years means the same address can have a trial again after that. That is intended.
- Backups (§8) keep deleted rows for up to 30 more days.
- The user privacy page gets a section on the trial, the purchase, the refresh, the payment provider and the mail provider that sends the codes, before any of it ships.

### 8. Hosting

**For now: on the hosted Relay's server, isolated from the Relay** (owner, 2026-12-24).

- Its own binary (`/usr/local/bin/almend-licence`), its own system user (`almend-licence`) and its own data folder (`/var/lib/almend-licence`, mode 0700), so the Relay's user can't read its database or keys, and the other way round.
- It listens on `127.0.0.1:8788`, behind the existing Caddy with its own site block for `licence.almend.ai` and Caddy's access and error logs off for it, as for the Relay.
- A systemd unit with the Relay's sandbox settings (`ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, `NoNewPrivileges`, a system-call filter, standard output to nowhere), plus `LoadCredential=` for its four secrets: the issuing key, the webhook secret, the mail password and the pepper. They are files readable only by root, handed to the process at start, never in its environment, never logged, and left out of backups.
- Its database is backed up daily, encrypted, off the server (question Q10). The pepper is backed up once, encrypted, offline with the owner: without it the copied hashes can't be matched and one trial per email is lost. The issuing key is not backed up: a lost key is replaced (§2.3). The webhook secret and mail password can be issued again.
- The Relay and the licence service share a kernel and an administrator account. A break-in that gets root gets both. That is the reason to move it.

**Before the official launch: its own server.** The app knows only the host name and the root keys, so the move needs no app update:

1. Set up the new server and harden it as the Relay's (firewall 80 and 443 only, key-only SSH, automatic security updates).
2. Install the service; make a new issuing key there; the owner certifies it.
3. A day before, lower the DNS record's time to live to 5 minutes.
4. Copy the pepper, the webhook secret and the mail password to the new server's credentials.
5. Stop the old service, copy its database with SQLite's backup command, check the row counts, start the new service.
6. Check a trial, a sandbox purchase, a refresh and a restore against the new server by its address, before DNS changes.
7. Point `licence.almend.ai` at the new server; the provider's webhook keeps the same address.
8. On the old server: delete the old issuing key (it is retired, not revoked: its licences stay valid), the service's user, data, unit, Caddy block and credentials.

### 9. Rollout

Each step is its own pull request, with a security review.

1. **This ADR.**
2. **`dn-licence` format 2:** the certificate chain, caps and withdrawal list (§3, §6), public.
3. **The signing tool** (private): `certify`, `revoke-key`, and a pinned `dn-licence` with format 2.
4. **The licence service** (private): the endpoints of §4, its tables, the systemd unit and Caddy block, tests against the provider's sandbox.
5. **Owner set-up** (owner only): the provider account and its sandbox, the product, the webhook secret, the DNS record, the sending mailbox (question Q7), and certifying the first issuing key.
6. **The app:** the Plan screen once its design is approved, the client, refresh, the reminder, and the privacy page. Tested end to end against the sandbox.
7. **Live:** switch the provider from sandbox to live, one real purchase and refund by the owner.
8. **The move to its own server** (§8), before the official launch.

## Options considered

| Option | For | Against | Chosen |
|---|---|---|---|
| **Root offline, short-lived issuing key on the server** | A break-in can forge only within the certificate's caps and life; the root never goes online | The owner certifies a key every 60 days | **Yes** |
| The root key on the server | Simple | A break-in forges licences forever, and fixing it needs an app update and re-issuing everything | No |
| The owner signs every licence by hand | No server key at all | No self-serve trial or purchase; renewals stall when the owner is away | No (kept for special licences) |
| One trial per random install id | No email | A reinstall restarts the trial | No (owner chose email) |
| One trial per device fingerprint | No email | Tracking; fails on shared and rebuilt machines | No |
| Device binding | Limits sharing a file | Owner decided no device limit; breaks on a new computer; needs an identifier | No |
| Online check every time | Withdrawals act at once | Breaks "never phones home" and offline use | No |

## Trade-offs

- **Forged licences are limited, not impossible.** A stolen issuing key forges within its caps until revoked, and offline devices never see the revocation.
- **A copied licence file works.** No device binding is a choice for privacy and convenience over control.
- **The service is a single point** for new trials, purchases and renewals, but not for running Almend Mesh: existing licences keep working through an outage of up to 14 days.
- **Sharing a server with the Relay** puts the issuing key one root break-in away from the Relay. Accepted until launch, with the move written down.

## Consequences

- The plan earlier called "For teams" is now **Almend Mesh**. Earlier ADRs and the changelog keep the old name as history; the app and the user docs say "Almend Mesh" or "the Mesh plan".
- ADR-0014 §9a's "an online refresh happens only when the user asks" changes: the Node refreshes a paid licence by itself once a day in its last 30 days (§4.4, Q6). The check itself still never needs the network.
- `dn-licence` gains format 2; format 1 licences signed by a root keep working.
- The owner holds a recurring task: certify an issuing key every 60 days.
- The privacy page and the user docs gain the trial, purchase and refresh before they ship.

## Questions for the owner

Each had a recommended answer. **The owner accepted all twelve as recommended (2026-12-24)**, with the changes noted in Q1 and Q7.

- **Q1. Plan name on the screen.** The app says "For teams" in place of the previous plan name (owner, 2026-12-20). **Recommended:** the Plan screen says "For teams" too; licence files keep the kind `pro`. **Decided:** the plan is called **Almend Mesh**. The app writes "Almend Mesh" or "the Mesh plan", with Almend nearby, never "Mesh" alone as a name; under the Almend name on the Plan screen, a plain "Mesh adds …" is fine. The app keeps the name in one string constant. Licence files keep the kind `pro`.
- **Q2. Features not yet public** on the Plan screen's "Mesh adds" list. **Recommended:** list only what ships (the Node, sync between devices); add others when they ship.
- **Q3. One issuing key for trials and paid licences**, limited by its certificate, instead of a key per kind. **Recommended:** one key (§2.1).
- **Q4. Where the service's code lives.** **Recommended:** the private repository, with `dn-licence` pinned by revision.
- **Q5. Device binding.** **Recommended:** none (§5).
- **Q6. Automatic refresh** once a day while a paid licence is within 30 days of its end, sending only the refresh token, as an exception to "refresh only when the user asks". **Recommended:** yes; otherwise a renewal that was paid for still ends unless the person clicks **Check now** in time.
- **Q7. Sending address.** The server needs a mailbox password to send codes. **Recommended:** a separate send-only mailbox for the service, with replies going to the main address, so a break-in can't read the main inbox. **Decided:** `license@almend.ai`, send-only, Reply-To `hello@almend.ai`. The owner creates it and puts its password in the service's credentials (§8) directly.
- **Q8. Email matching.** **Recommended:** trim and lower-case only; `name+tag@` counts as another address (some repeat trials accepted rather than guessing providers' rules).
- **Q9. Grace for paid licences.** **Recommended:** 14 days after the paid period; none for trials.
- **Q10. Backups of the service's database.** **Recommended:** daily, encrypted with a key the owner holds, kept off the server for 30 days.
- **Q11. Refunds and chargebacks.** **Recommended:** withdraw the licence at once (§2.4).
- **Q12. Retention.** **Recommended:** as in §7 (trial hashes 3 years, subscriptions 2 years after they end, codes 15 minutes, unpaid claims 24 hours).

## Action items

- Owner: choose the plan's final name (Q1); create `license@almend.ai`.
- Lead: file the follow-up issue to move the service to its own server before the official launch (§8), and the rollout steps of §9 as issues once the owner accepts this ADR.

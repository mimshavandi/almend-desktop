> **Draft for the owner's review. Not published:** goes into docs/legal/privacy-policy.md and almend.ai/privacy only when the Almend Relay is switched on in a release. Items in **[brackets]** are still open: the hosting provider, the server location and the processor's data agreement. It isn't legal advice (ADR-0016 §9).

# The Almend Relay (draft section for the privacy policy)

Where it goes: a new section under **What goes to third parties you choose**, a row in the table under **What we process**, and lines under **How long we keep it**, **Recipients and processors** and **Transfers outside the EU**.

## Text for "What goes to third parties you choose"

### Almend Relay (only if you use a Node or a phone)

The Relay is a small mailbox service that we run. It is **off unless you set up an Almend Node and pair a device through it**. Chats, models, tools and everything else in the app work without it. Nothing you do in the app sends anything to the Relay by itself.

**What it is for.** It holds a message for a device that isn't online right now, for example a request to approve a reply that your Node drafted. Today it carries only **pairing** a device with your Node and **approval requests and answers** between your devices. It doesn't sync your data, send push notifications or receive webhooks.

**What it receives.** Messages that your devices have already encrypted. **We can't read them.** The key stays on your devices, not on the Relay. The Relay stores, for each message:
- the encrypted message;
- a random message number;
- its size and the time it arrived;
- the mailbox it belongs to. A mailbox is named by a code made from a public key. The code doesn't contain your name, email address or any account, because there are no accounts.

**What it can still see.** Like any server you connect to, the Relay sees **your IP address** when a device connects, the **size and timing** of messages, and **which mailbox** a request is for. It uses the address only to limit abuse: it keeps a scrambled version of it in memory, for at most a day, and never stores it with a message. The Relay's logs hold counts and errors only, for 14 days, and no message content.

**How long it keeps things.**
- A message is deleted **as soon as your device has picked it up**. If nobody picks it up, it is deleted after **7 days** (you can choose between 1 and 30).
- A pairing mailbox is deleted when its code expires, after 10 minutes, or when pairing is finished.
- A mailbox that isn't used for 90 days is closed.
- When you delete all data in the app, or remove a device, the app closes your mailboxes on the Relay first. If your device can't reach the Relay at that moment, the app tells you the date the messages will expire.

**Where it runs.** On a server rented from **[hosting provider]**, **[in the EU, location to be confirmed when the host is chosen]**. The provider is our processor; see below.

**Run your own.** The Relay's code is in the project's repository. You can run your own Relay and tell the app to use it; then none of this applies to us. The app uses one Relay at a time, and Settings shows which.

## Row for the table under "What we process, why, and on what legal basis"

| Situation | Data | Do we receive it? | Legal basis |
|---|---|---|---|
| Pairing a device with your Node, or approving a request, through our Relay | Encrypted messages, their size and time, the mailbox code, your IP address (kept in memory only as a scrambled value, for at most a day) | **Yes, as encrypted messages we can't read, plus the metadata beside them.** | Our legitimate interest in running the service you asked for and keeping it secure (Art. 6(1)(f) GDPR). |

## Lines to add elsewhere

- **How long we keep it:** *Relay messages:* deleted when picked up, or after 7 days at most (1 to 30 days if you choose). *Relay mailboxes:* deleted when you close them, or after 90 days without use. *Relay logs:* counts and errors only, 14 days.
- **Recipients and processors:** **[hosting provider]** also hosts the Relay server as our processor (Art. 28 GDPR), under **[its data processing agreement: to be linked once the host is chosen]**.
- **Transfers outside the EU:** the Relay server is in **[EU location]**. If data leaves the EU or EEA, the Standard Contractual Clauses in the provider's data processing agreement apply.

## For the owner: decisions and facts this draft depends on

Decided by the owner:

1. **Who runs the Relay.** The owner, Mahdi Shavandi, is the controller until the UG exists. The draft's "we" follows the policy as it is. When the UG takes over, the **Who we are** and **Controller** sections change with it.
2. **Legal basis.** Legitimate interest, Art. 6(1)(f).
3. **Logs.** 14 days, counts and errors only (ADR-0016 §6). The Relay's web server must be set to match: no request logging beyond counts and errors.

Still open:

4. **Hosting provider and server location.** Hostinger VPS or Cloudflare is being weighed. Once chosen, put the provider and an EU location in the text. If it is Cloudflare, this section is redrafted for the owner's OK.
5. **Data processing agreement.** Link the chosen provider's agreement and check it covers the product used (a VPS is not the website hosting the policy already links).
6. **Push and webhooks** (ADR-0016 §4.2, §4.5) are not in this draft. Each needs its own paragraph before it is switched on; webhooks pass the sender's message through the Relay in the clear for an instant.

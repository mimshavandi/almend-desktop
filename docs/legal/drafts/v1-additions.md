> **Draft for the owner's review. Not published.** One list of the wording the privacy policy and the accessibility statement still need for v1. Approving the file approves every item in it; each is checked against the code on `main` (the notes say where). It isn't legal advice (ADR-0016 §9). Connect has its own file: [connect-privacy-section.md](connect-privacy-section.md).

# What goes into the policy for v1

Each item gives the section, the text now, and the text after. "Before: none" means a new line or section.

## 1. Model servers (Ollama, LM Studio and others)

**Checked:** `docs/user/models.md`, `apps/desktop/src/remote.rs` and `crates/dn-providers` (a server is an OpenAI-compatible provider; its key is read from the keychain and sent only to it; addresses on this computer or network may use `http`, any other needs `https`; redirects to another address aren't followed).

**Section:** What goes to third parties you choose, after "AI providers (your own key)".

**Before:** none.

**After:**

> ### Model servers (Ollama, LM Studio and others)
>
> In **Settings → Models → Model servers** you can add a server that speaks the OpenAI chat API: one on this computer, one on your network, or one online. When you use one of its models, the app sends it the same request as it sends an AI provider (see above), and your key for that server if you saved one. The key is kept in your system keychain and sent only to that server. A server on this computer or your network is run by you or whoever you chose; an online server is run by someone else, under its own terms and privacy policy, and we have no access to what it receives. An address that isn't on your computer or network must use `https`, and the app never follows a redirect to another address.

**Also:** in the table under "What we process", add the row *Chatting with a model on a server you added | Messages, tools, your key for that server, your IP address | **No.** Your computer sends it straight to that server. | None needed: we don't process it.* In "Recipients and processors", change "(AI providers, Hugging Face, tool servers)" to "(AI providers, model servers, Hugging Face, tool servers)".

## 2. Memory

**Checked:** `docs/user/memory.md`, the changelog entries for Memory, and `dn-memory`. Memories live in the encrypted database. A chat with memory on reads the memories you said or confirmed, never pending ones and never in an incognito chat; mail, web pages and other people's files only wait for your OK; a memory from a connected service goes to a cloud model only with your consent; **Export memories** saves an unencrypted file.

**Section:** What stays on your device, the list "The database holds".

**Before:** none.

**After (new bullet):**

> - **Memory:** what you told Almend to remember about you and your projects, and the people, organisations and projects they are about, with where each came from and its earlier versions. **Settings → Memory** lists, edits, exports and deletes it. Anything learned from other people's content waits for your OK. **Export memories** saves a file that isn't encrypted.

**Section:** AI providers, the list of what a request contains.

**Before:** none.

**After (new bullet):**

> - the memories the chat uses, when memory is on (never in an incognito chat, and a memory from a connected service only with your consent),

## 3. Long tool results

**Checked:** the changelog entry "Long tool results no longer fill a chat" and `dn-tools/src/results`; `docs/design/data-origin.md` for the 30 days.

**Section:** What stays on your device, the list "The database holds".

**Before:**

> - **Tool history:** for each tool call the app makes, the tool name, the arguments, the result or error, and timestamps. This history lets the app avoid repeating an action by accident.

**After:**

> - **Tool history:** for each tool call the app makes, the tool name, the arguments, the result or error, and timestamps. This history lets the app avoid repeating an action by accident. The model reads the first 16,000 characters of a long result and can read on; the rest is kept in the chat, up to 2 MB, and deleted with it. What came from a connected service is removed when you disconnect the service, and after 30 days. An incognito chat doesn't keep the rest beyond the answer.

## 4. Files attached to a chat

**Checked:** `apps/desktop/src/chat_files.rs`: copies in `chat-files/<chat>/` in the data folder, deleted with the chat and by Delete all local data.

**Section:** What stays on your device, "Other things stored locally".

**Before:**

> - **Project files:** a copy of each file you add to a project, in the `project-files` folder inside the same app-data folder.

**After:**

> - **Project files and chat files:** a copy of each file you add to a project, in the `project-files` folder, and of each file you attach to a chat, in the `chat-files` folder, inside the same app-data folder. A chat's files are deleted with the chat.

## 5. Dictation

**Checked:** `docs/user/dictation.md`; the speech model and the program that runs it are on this computer; recordings aren't kept; artifacts can't use the microphone. The model download is already covered under Hugging Face.

**Section:** What stays on your device, "Other things stored locally".

**Before:** none.

**After (new bullet):**

> - **Dictation:** your speech is turned into text on this computer, with a speech model you download. Recordings aren't kept: the audio is gone once it is text. Nothing you say is sent anywhere. Artifacts can't use your microphone.

## 6. Delete all local data

**Checked:** `docs/user/privacy.md` and the changelog entry for #1355.

**Section:** Your choices and how to delete data, "Delete everything".

**Before (end of the list inside the bullet):**

> … the keys, tokens and sign-ins Almend saved in your keychain (including your Hugging Face token and the key that opens the database), and the app window's own storage. This can't be undone.

**After:**

> … the keys, tokens and sign-ins Almend saved in your keychain (including your Hugging Face token and the key that opens the database), and the app window's own storage. It also deletes the copies Almend kept from before encryption, so an earlier backup of the data folder can't be read unless it also holds your keychain, or you still have a recovery key. It doesn't erase old blocks from a solid-state drive. This can't be undone.

## 7. The short version, and what the app collects

**Checked:** `apps/desktop/src/node.rs` and `dn-sync`: with a Node paired, projects, chats and messages sync to it, encrypted end to end; files attached to a chat don't sync.

**Section:** The short version, second bullet.

**Before:**

> - Your chats, settings and tool history stay on your computer.

**After:**

> - Your chats, settings and tool history stay on your computer. If you pair an Almend Node you run yourself, your chats and projects also sync to it and your other paired devices, encrypted end to end.

The other short-version lines change with the Relay (item 8).

## 8. The Almend Relay, for "it goes live with v1"

**What the code does today (`main`).** The desktop app uses a Relay for one thing: pairing this computer with a Node that is reached through the Relay (`apps/desktop/src/node.rs`, `join_through_relay`). It says "Status and sync through a Relay aren't in this version of Almend yet" for such a Node, and **Settings → Devices** shows "Relay: None" in every case. Approval requests and answers are not carried by the Relay yet. So the text below says "pairing" only; add "approval requests and answers" when they ship. The Relay's own limits (`dn-relay/src/limits.rs`): a waiting message is deleted when fetched, or after 7 days by default (1 to 30); an idle mailbox is closed after 90 days; a pairing offer lives 10 minutes. It keeps no network addresses; its rate limiter holds salted hashes in memory only.

**What I couldn't find in code, so the text doesn't say it:** that Delete all local data or removing a device closes the Relay mailboxes (the Relay's `close` call exists but the app doesn't call it), and that Settings shows which Relay is in use.

**Section changes** (all of these go in together):

**a. The short version, first bullet.**

Before:

> - **We collect nothing.** The app has no account, no analytics, no crash reporting and no Almend server. Nothing you do in the app is sent to us.

After:

> - **We collect almost nothing.** The app has no account, no analytics and no crash reporting. The only server we run for it is the Almend Relay, which the app uses only if you pair a device with an Almend Node through it. Nothing else you do in the app is sent to us.

**b. What the app collects.**

Before:

> Nothing reaches us. The app has no code that sends usage data, crash reports or identifiers to the publisher, and no setting that turns any such thing on.

After:

> Nothing reaches us, except what the Relay receives when you pair a device with an Almend Node through it (see [The Almend Relay](#almend-relay-only-if-you-pair-a-node-through-it)). The app has no code that sends usage data, crash reports or identifiers to the publisher, and no setting that turns any such thing on.

**c. New section under What goes to third parties you choose** (put it after "Your Almend Node, if you pair one"; it isn't a third party, but sits with the services the app contacts):

> ### Almend Relay (only if you pair a Node through it)
>
> The Relay is a small mailbox service that we run at `relay.almend.ai`. The app uses it **only** when you pair a device with an Almend Node that is reached through it. Chats, models, tools and everything else in the app work without it. Nothing you do in the app sends anything to the Relay by itself.
>
> **What it is for.** Today it carries only the messages used to **pair** a device with your Node. It doesn't sync your data, send push notifications or receive webhooks.
>
> **What it receives.** Messages that your devices have already encrypted. **We can't read them.** The key stays on your devices, not on the Relay. For each message the Relay stores the encrypted message, a random message number, its size and the time it arrived, and the mailbox it belongs to. A mailbox is named by a code made from a public key. The code doesn't contain your name, email address or any account, because there are no accounts.
>
> **What it can still see.** Like any server you connect to, the Relay sees **your IP address** when a device connects, the **size and timing** of messages, and **which mailbox** a request is for. It uses the address only to limit abuse: it keeps a scrambled version in memory, for at most a day, and never stores it with a message. The Relay keeps no access logs. If it writes an error or crash message, that holds no message content and is kept for at most 14 days.
>
> **How long it keeps things.** A message is deleted as soon as your device has picked it up. A message nobody picks up is deleted after 7 days at most. A pairing offer expires after 10 minutes. A mailbox that isn't used for 90 days is closed.
>
> **Where it runs.** On a server rented from Hostinger, in **Germany (EU)**. Hostinger is our processor; see below.
>
> **Run your own.** The Relay's code is in the project's repository, with instructions in `docs/relay-hosting.md`. You can run your own Relay and pair through it; then none of this applies to us.

**d. Table under "What we process, why, and on what legal basis"**, a new row after "Using tool servers":

> | Pairing a device with your Node through our Relay | Encrypted messages, their size and time, the mailbox code, your IP address (kept in memory only as a scrambled value, for at most a day) | **Yes, as encrypted messages we can't read, plus the metadata beside them.** | Our legitimate interest in running the service you asked for and keeping it secure (Art. 6(1)(f) GDPR). |

**e. How long we keep it**, a new bullet:

> - **Relay:** messages are deleted when picked up, or after 7 days at most. Pairing offers expire after 10 minutes. A mailbox is closed after 90 days without use. Error and crash messages are kept for at most 14 days. There are no access logs.

**f. Recipients and processors**, a new bullet:

> - **Hostinger** (Hostinger International Ltd., Cyprus) also hosts the Relay's server as our processor (Art. 28 GDPR), under its [data processing agreement](https://www.hostinger.com/legal/dpa).

**g. Transfers outside the EU**, a new bullet:

> - **Relay:** the Relay's server is in Germany (EU). If data leaves the EU or EEA, the EU Standard Contractual Clauses in Hostinger's data processing agreement apply.

**h. Children and "You don't have to give us any personal data"** need no change: the Relay is used only if you pair a Node.

### The four open checks from #1154

| Check | Settled? | Why |
|---|---|---|
| Hostinger's data processing agreement covers VPS hosting | **From a public document, yes; the owner confirms the account.** The agreement (last revised 2026-11-27) lists "VPS Services" among its Covered Services. Which plan the Relay's server is on, and that the agreement applies to that account, only the owner can see. | docs: hostinger.com/legal/dpa |
| The web server logs counts and errors only, for 14 days | **Half.** The repo's `Caddyfile` turns both Caddy logs off and `docs/relay-hosting.md` sends the Relay's normal output nowhere; only a crash message reaches the journal. The 14-day limit is a setting on the server (the journal's retention). I can't see the server, so the owner confirms it is set. The text above says "no access logs" and "14 days" for error messages. | repo; server |
| Separate paragraphs for push and webhooks | **Not needed now.** The Relay carries pairing only; push and webhooks aren't built (`docs/relay-hosting.md`). They need paragraphs before either is switched on. | repo |
| The controller changes when the company takes over | **Stays with the owner.** "Who we are" and "Controller" change then. | owner |

# What goes into the accessibility statement for v1

**Section:** What we do today, after "Focus moves on purpose". Checked: `ui/src/tour/*`, `ui/src/components/Dictation.tsx` and the changelog.

**Before:** none.

**After (new bullets):**

> - **First-run tour:** the card that offers the tour is a labelled section; its list can be collapsed or hidden, and **Esc** stops the tour. A coachmark points at the real control and is linked to it for screen readers; it waits while a dialog is open. The tour never does anything for you.
> - **Dictation:** the microphone button is named "Dictate" and has a keyboard shortcut (`⌘⇧Space`; `Ctrl+Shift+Space` on Windows and Linux), and a status message is announced politely. Dictation can also be turned off in Settings → Voice.

**Not claimed:** that either has been used with a screen reader. The existing "Known gaps" line says no full pass has been done; it stays. Zoom to 200%, reduced motion and high contrast stay under "Not yet checked" until someone tests them by hand.

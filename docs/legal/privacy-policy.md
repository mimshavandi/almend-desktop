# Almend Desktop privacy policy

Last updated: 23 December 2026

## Who we are

Almend Desktop ("the app") is a source-available desktop app licensed under the PolyForm Shield License 1.0.0 (earlier versions under Apache-2.0). It is published by **Mahdi Shavandi**, who is responsible for this policy and is the controller for the processing described in [Data protection (GDPR)](#data-protection-gdpr). Mahdi Shavandi is also the provider of the app under the EU AI Act. App id: `ai.almend.app`.

Mahdi Shavandi
Niederkasseler Kirchweg 85
40547 Düsseldorf
Germany

Email: hello@almend.ai

Data protection contact: hello@almend.ai. No data protection officer is designated. None is required: fewer than 20 people regularly process personal data for us (§ 38(1) BDSG), and our core activities don't involve large-scale monitoring or special categories of data (Art. 37(1) GDPR).

This policy covers the app and the website at almend.ai.

## The short version

- **We collect almost nothing.** The app has no account, no analytics and no crash reporting. The only server we run for it is the Almend Relay, which the app uses only if you pair a device with an Almend Node through it. Nothing else you do in the app is sent to us.
- Your chats, settings and tool history stay on your computer. If you pair an Almend Node you run yourself, your chats and projects also sync to it and your other paired devices, encrypted end to end.
- Your API keys and tokens are kept in your operating system's keychain.
- When you choose an online AI provider, a model download, a tool server or, in builds with updates turned on, an update, the app connects **directly** to that service for you. That service's own terms and privacy policy apply.

## What the app collects

Nothing reaches us, except what the Relay receives when you pair a device with an Almend Node through it (see [The Almend Relay](#almend-relay-only-if-you-pair-a-node-through-it)). The app has no code that sends usage data, crash reports or identifiers to the publisher, and no setting that turns any such thing on.

## What stays on your device

The app keeps its data in a SQLite database called `almend.sqlite3`, in your operating system's app-data folder:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/ai.almend.app/` |
| Windows | `%LOCALAPPDATA%\ai.almend.app\` |
| Linux | `$XDG_DATA_HOME/ai.almend.app/`, usually `~/.local/share/ai.almend.app/` |

**Settings → About** in the app shows the exact folder.

The database holds:

- **Conversations:** title, messages, the model that answered, and timestamps.
- **Projects:** each project's name, the instructions you write for it, the list of files you added, and timestamps.
- **Skill choices:** which skill each chat uses.
- **Project search index:** passages from the text files you added to projects, where each passage is in its file and, once the search model is downloaded, numbers that describe each passage's meaning (embeddings). The index is built on this computer, and building it sends nothing anywhere.
- **Answer sources:** for each answer in a project's chats, which files and lines it was given, without their text.
- **Artifacts:** the pages, apps, diagrams and documents a model makes in a chat, every version of them, which model or whether you made each version, and timestamps.
- **Settings:** which model you chose for each task, the tool servers you added, and which local server commands you allowed to start. It stores only the *names* of their credentials, never the credentials themselves.
- **Memory:** what you told Almend to remember about you and your projects, and the people, organisations and projects they are about, with where each came from and its earlier versions. **Settings → Memory** lists, edits, exports and deletes it. Anything learned from other people's content waits for your OK. **Export memories** saves a file that isn't encrypted.
- **Tool history:** for each tool call the app makes, the tool name, the arguments, the result or error, and timestamps. This history lets the app avoid repeating an action by accident. The model reads the first 16,000 characters of a long result and can read on; the rest is kept in the chat, up to 2 MB, and deleted with it. What came from a connected service is removed when you disconnect the service, and after 30 days. An incognito chat doesn't keep the rest beyond the answer.

Other things stored locally:

- **Interface preferences**, for example whether the sidebar is open, in the app window's own storage.
- **Project files and chat files:** a copy of each file you add to a project, in the `project-files` folder, and of each file you attach to a chat, in the `chat-files` folder, inside the same app-data folder. A chat's files are deleted with the chat.
- **Skills you write**, if any: in the `skills` folder inside the same app-data folder.
- **Dictation:** your speech is turned into text on this computer, with a speech model you download. Recordings aren't kept: the audio is gone once it is text. Nothing you say is sent anywhere. Artifacts can't use your microphone.
- **Model files** you download: `almend/models/` in your user data folder (`~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows, `~/.local/share` on Linux), or the folder set in `DN_MODELS_DIR`. **Settings → Models** shows it. The `dn` command-line tool uses the same folder. GGUF models the app finds in your own Hugging Face cache are used where they are; the app never changes or deletes them.

Nothing in these folders is uploaded anywhere by the app.

## Keys and secrets

The main database on your computer (your chats, projects, memory, artifacts, tool history and settings) is encrypted with a key that is kept in the same system keychain, so the database in a copy of the data folder can't be read without that key or your recovery key. The copies of files you add are not encrypted by Almend. API keys for AI providers, and the secrets and sign-ins for tool servers, are stored in your system keychain: macOS Keychain, Windows Credential Manager, or the Secret Service on Linux (for example GNOME Keyring or KWallet). They are stored under the service name `ai.almend.app`.

They are never written to the database or to logs, and the app never shows them back to you. Local tool programs the app starts don't receive them in their environment, except a credential you have explicitly assigned to that server.

## What goes to third parties you choose

The app only contacts these services when you set them up or start an action. Each one receives the data described here, under **its own** terms and privacy policy. We have no access to it and are not responsible for how they handle it.

### AI providers (your own key)

When you add a key for Anthropic, OpenAI or Google Gemini and use one of their models, the app sends requests straight from your computer to that provider (`api.anthropic.com`, `api.openai.com`, `generativelanguage.googleapis.com`), under your account with them. A request contains:

- the messages in the conversation, including any tool results in it,
- in a project's chats, the project's instructions and the passages from the project's files that were found for that question,
- the instructions of the skill chosen for the chat, if any,
- the list of tools available to the model,
- the memories the chat uses, when memory is on (never in an incognito chat, and a memory from a connected service only with your consent),
- your API key, which the provider uses to identify you.

If you turn on a model's own web search, what it searches for goes to that provider too, and the provider runs the search. In a project's chats, the project's instructions are sent with each message too. When a chat has data files (a project's, or attached to the chat), what Almend computes from them for an answer is sent too: column names and summaries such as counts, totals, averages, smallest and largest values and the most common values, also per group (for example per customer). A narrow question can reveal single entries.

Provider privacy policies: [Anthropic](https://www.anthropic.com/legal/privacy), [OpenAI](https://openai.com/policies/privacy-policy), [Google](https://policies.google.com/privacy).

If you use a **model on this device** instead, the conversation is processed on your computer and is not sent anywhere.

### Model servers (Ollama, LM Studio and others)

In **Settings → Models → Model servers** you can add a server that speaks the OpenAI chat API: one on this computer, one on your network, or one online. When you use one of its models, the app sends it the same request as it sends an AI provider (see above), and your key for that server if you saved one. The key is kept in your system keychain and sent only to that server. A server on this computer or your network is run by you or whoever you chose; an online server is run by someone else, under its own terms and privacy policy, and we have no access to what it receives. An address that isn't on your computer or network must use `https`, and the app never follows a redirect to another address.

### Hugging Face (model downloads)

When you search for a model or download one (including a speech model for dictation, with a small voice detector), the app connects directly to Hugging Face (`huggingface.co`). Hugging Face sees your IP address, your search text, the files you ask for, and standard request headers, including the app's name and version. No Almend account is needed. Before you download, the app shows the model's licence and a link to its model card. Your chats are never sent to Hugging Face. [Hugging Face privacy policy](https://huggingface.co/privacy).

Some models need your Hugging Face token. If you save one, it is kept in your system keychain and sent only to Hugging Face. If you set a mirror with `HF_ENDPOINT`, the app and the `dn` tool use it instead, and the token goes to the mirror only if you opt in.

### Your Almend Node, if you pair one

Your chats and projects sync to a Node you run on your own machine, and through it to your other paired devices, encrypted end to end. Nothing goes to Almend. Files attached to a chat stay on this computer and don't sync.

### Almend Relay (only if you pair a Node through it)

The Relay is a small mailbox service that we run at `relay.almend.ai`. The app uses it **only** when you pair a device with an Almend Node that is reached through it. Chats, models, tools and everything else in the app work without it. Nothing you do in the app sends anything to the Relay by itself.

**What it is for.** Today it carries only the messages used to **pair** a device with your Node. It doesn't sync your data, send push notifications or receive webhooks.

**What it receives.** Messages that your devices have already encrypted. **We can't read them.** The key stays on your devices, not on the Relay. For each message the Relay stores the encrypted message, a random message number, its size and the time it arrived, and the mailbox it belongs to. A mailbox is named by a code made from a public key. The code doesn't contain your name, email address or any account, because there are no accounts.

**What it can still see.** Like any server you connect to, the Relay sees **your IP address** when a device connects, the **size and timing** of messages, and **which mailbox** a request is for. It uses the address only to limit abuse: it keeps a scrambled version in memory, for at most a day, and never stores it with a message. The Relay keeps no access logs. If it writes an error or crash message, that holds no message content and is kept for at most 14 days.

**How long it keeps things.** A message is deleted as soon as your device has picked it up. A message nobody picks up is deleted after 7 days at most. A pairing offer expires after 10 minutes. A mailbox that isn't used for 90 days is closed.

**Where it runs.** On a server rented from Hostinger, in **Germany (EU)**. Hostinger is our processor; see below.

**Run your own.** The Relay's code is in the project's repository, with instructions in `docs/relay-hosting.md`. You can run your own Relay and pair through it; then none of this applies to us.

### Updates (copies downloaded from GitHub)

No build available today checks for updates. Preview builds and builds from source have updates turned off, and **Settings → About** says so. Builds with updates turned on, from the first signed release downloaded from GitHub or almend.ai, work as described here. Such a copy checks for a new version when you select **Check for updates** in **Settings → About**, and also once each time the app starts if you turn on **Check for updates when Almend starts** there (it's off unless you do). The app then asks GitHub (`github.com`, which sends it on to `release-assets.githubusercontent.com`) for a small file that names the newest version. The address is the same for everyone and carries nothing about you or your copy. GitHub sees your IP address and standard request headers. If a newer version exists, the app shows its release notes, and downloads it from GitHub only after you select **Install and restart**. Nothing else is sent. Almend isn't offered in any app store yet. If it is later, store copies will be updated by their store and won't contact GitHub for updates. [GitHub privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

### Tool servers (MCP)

Tool servers let the model use tools. You add them in **Settings → Tools → Tool servers**. There are two kinds:

- **Local servers** are programs on your computer that the app starts for you. Before a program starts for the first time, and again whenever its command changes, the app asks you in a system dialog that shows the exact command. A new local server is sandboxed by default: it can read only the folders you list, write only in its own folder and reach only the hosts you list. The sandbox works on macOS and on Linux with kernel 6.2 or later with Landlock switched on; on Windows a sandboxed server doesn't start yet. If you choose **Run without sandbox** for a server, it runs with your full access: it can read and change your files and reach the internet on its own, according to what the program does. Only add servers you trust.
- **Remote servers** are online services. The app connects to them over HTTPS. If a server needs you to sign in, **Sign in** opens its sign-in page in your browser, and the server sees the app as the client "Almend Desktop". **Sign out** deletes the stored sign-in.

When the model calls a tool, the server receives the **arguments of that call**. These can contain parts of your conversation. The tool's answer comes back into the conversation, so it is also sent to your AI provider if you use one.

Tools that change something ask for your approval first: every time, or, for tools that only change local data, once per chat if you choose. Tools a server marks as read-only run **without asking**, so their arguments are sent without a prompt. A remote server is never trusted to mark its own tools read-only, so its tools ask before running unless you choose otherwise for a tool. Letting a risky tool run without asking needs a confirmation. Each server's own policy applies.

### Connect

Tool servers are in Settings → Tools. Connect lists tool servers run by the services themselves, for example Linear or Notion. When you select Connect, Almend adds that service's server like any other remote tool server: you sign in on the service's own page, the sign-in is saved in your system keychain, and what you send goes from your device straight to that service. Almend doesn't receive it. That service's own privacy policy applies to what you send it. You can remove a tool server at any time in Settings → Tools, which also deletes its saved sign-in from your keychain. The list ships with the app and is checked against Almend's signature; choosing from it sends nothing to Almend.

**Gmail and Google Calendar.** These two entries sign in with **your own Google app**, which you create in your Google account and paste into Almend; Almend has no Google app of its own, and your Google sign-in and app secret are saved in your system keychain. Almend asks Google for read-only access: Gmail's `gmail.readonly`, and your calendars and events without changing them. The tools only read; they don't send, reply to or change anything. What they read goes from Google to your computer, not through us. It is kept with the chat for 30 days at most, and removed sooner when you remove the server or sign out. If the chat uses a cloud model (an AI provider or a model server online), what the tools read goes to that provider too, **only after you agree to that** for Gmail (or Google Calendar) in **Settings → Tools**. You can withdraw it at any time. A model on this computer needs no agreement. Google's own terms and privacy policy apply to your Google account.

### Artifacts

Artifacts run in a sealed-off frame with no network access. If an artifact tries to use the network, you can allow it for that one artifact after a confirmation that explains the risk; it can then send what it shows, including text from the chat, to websites it chooses. The permission is turned off again when the model writes a new version.

### Links in answers

The app never opens a link on its own. When you select a link in an answer, a system dialog shows the full address, and the link opens in your web browser only if you select **Open in browser**. The website's own privacy policy then applies.

### Reporting a problem

**Report a problem** and **Report this answer** open a form on GitHub in your browser. The form is prefilled with the app version, your operating system and, for an answer, the model's identifier. No chat content is included; you decide what to write. What you send is public on GitHub and is handled under [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Children

The app is not meant for children under 13 (or the minimum age in your country). We collect no data from anyone, including children. The AI model you choose can produce content that isn't suitable for children: the app doesn't filter it.

## Your choices and how to delete data

Because your data is on your own computer, you control it:

- **Delete a chat:** select the delete button next to it in the sidebar. You can undo this for 10 seconds. At the next start of the app, its messages, artifacts, tool history, skill choice and answer sources are removed for good. Only the chat's internal id and the time it was deleted are kept, with no title, model or content.
- **Delete a project or a project file:** in the project's settings (or its menu on the Projects page), select **Delete project**, or the remove button next to a file. You can undo this for 10 seconds. At the next start of the app, the project with its chats, or the file, is removed for good, including the file copies and their passages in the search index.
- **Remove a tool server:** go to **Settings → Tools** and select **Remove** in the server's **More actions** menu. Its settings, the secrets and sign-in saved for it in your keychain, its tool choices and the "Allow in this chat" approvals for its tools are deleted straight away and held in memory for a few seconds, so you can undo. Chats that used its tools keep their history.
- **Remove an API key:** go to **Settings → Models → Providers** and select **Remove key**. The key is removed from the keychain straight away and held in memory for a few seconds, so you can undo.
- **Delete everything:** go to **Settings → General** and select **Delete all local data**. After a confirmation that lists what will go, it deletes the database (every chat, including recently deleted ones and their deletion records, every artifact, every project with its instructions, the skill chosen for each chat, the project search index and answer sources, your settings and tool history), the copies of files you added to projects, downloaded models, the keys, tokens and sign-ins Almend saved in your keychain (including your Hugging Face token and the key that opens the database), and the app window's own storage. It also deletes the copies Almend kept from before encryption, so an earlier backup of the data folder can't be read unless it also holds your keychain, or you still have a recovery key. It doesn't erase old blocks from a solid-state drive. This can't be undone. Delete all doesn't remove skills you wrote yourself in the skills folder; delete that folder to remove them.
- **Uninstalling** removes the app but not your data folder, your models or your keychain entries. Use **Delete all local data** first, or delete them yourself.
- **Data held by providers, Hugging Face, tool servers or GitHub** is controlled by them. Use their tools or contact them.

## Data protection (GDPR)

This section gives the information required by Articles 13 and 14 of the EU General Data Protection Regulation (GDPR).

### Controller

Mahdi Shavandi, at the address in [Who we are](#who-we-are). Email: hello@almend.ai. No data protection officer is designated. None is required: fewer than 20 people regularly process personal data for us (§ 38(1) BDSG), and our core activities don't involve large-scale monitoring or special categories of data (Art. 37(1) GDPR). For data protection questions, write to hello@almend.ai.

### What we process, why, and on what legal basis

| Situation | Data | Do we receive it? | Legal basis |
|---|---|---|---|
| Using the app: chats, artifacts, settings, tool history, models, keys | Everything listed in [What stays on your device](#what-stays-on-your-device) | **No.** It stays on your computer and we have no access to it. | None needed: we don't process it. |
| Chatting with a provider's model using your own key | Messages, tools, your key, your IP address | **No.** Your computer sends it straight to the provider you chose. | None needed: we don't process it. The provider is responsible for it. |
| Searching for and downloading models | Search text, requested files, your IP address | **No.** Your computer sends it straight to Hugging Face (or the mirror you set). | None needed: we don't process it. |
| Using tool servers | Tool arguments, which can contain chat text | **No.** Your computer sends it straight to the server you added. | None needed: we don't process it. |
| Chatting with a model on a server you added | Messages, tools, your key for that server, your IP address | **No.** Your computer sends it straight to that server. | None needed: we don't process it. |
| Pairing a device with your Node through our Relay | Encrypted messages, their size and time, the mailbox code, your IP address (kept in memory only as a scrambled value, for at most a day) | **Yes, as encrypted messages we can't read, plus the metadata beside them.** | Our legitimate interest in running the service you asked for and keeping it secure (Art. 6(1)(f) GDPR). |
| Reporting a problem on GitHub | What you write, the app version and your operating system | Only as a public GitHub issue, which we read as the project's maintainers. | Our legitimate interest in fixing problems in the app (Art. 6(1)(f) GDPR). |
| Using the contact form | Your name, email address and message; a hash of your IP address for 24 hours, to limit spam | **Yes, by email.** Our web server at Hostinger sends it, through Hostinger's mail service, to our mailbox at Apple (iCloud Mail). See [Contact form](#contact-form). | Where your message relates to a contract or a request before one: Art. 6(1)(b). Otherwise our legitimate interest in answering your questions and keeping the form free of spam (Art. 6(1)(f)). |
| Emailing us | Your email address, what you write | **Yes.** | Where your email relates to a contract or a request before one: Art. 6(1)(b). Otherwise our legitimate interest in answering your questions (Art. 6(1)(f)). |
| Checking for and installing updates (only in builds with updates turned on, from the first signed release; preview builds don't check) | Your IP address and standard request headers | **No.** Your computer asks GitHub directly, only when you select **Check for updates** or **Install and restart**, or once at launch if you turned on **Check for updates when Almend starts**. | None needed: we don't process it. |
| Visiting almend.ai | Your IP address and standard request headers; in the access logs: your full IP address, the page you asked for, your browser type, your country, and the response's status, size and time | **Yes, as access logs.** Hostinger hosts the site as our processor and keeps the logs; we can see the last 7 days in Hostinger's control panel. See [This website](#this-website). | Our legitimate interest in offering the website and keeping it secure (Art. 6(1)(f)). This includes our viewing the access logs, which we use only to run and secure the site. |

#### This website

almend.ai sets no cookies and has no analytics, trackers or embedded content. Every file it loads (pages, styles, icons, images and two small scripts) comes from almend.ai itself; nothing is loaded from anyone else. Links to other sites, such as GitHub, only take you there when you select them.

The download counts on the [Get it page](https://almend.ai/download/) come from GitHub's public release statistics. The web server reads them once an hour, not when you visit, and they contain no data about visitors.

The site is hosted by Hostinger International Ltd. (Cyprus), which acts as our processor under its [data processing agreement](https://www.hostinger.com/legal/dpa). The site's server is in Frankfurt, Germany, and Hostinger keeps weekly backups of the site in France. Pages are delivered through Hostinger's content delivery network, which sets no cookies.

Like any web server, Hostinger receives your IP address and standard request headers when you visit. It keeps access logs with your full IP address, the page you asked for, your browser type, your country, and the response's status, size and time. We can see these logs in Hostinger's control panel for the last 7 days, and use them only to run and secure the site. Hostinger doesn't publish how long it keeps them. If data leaves the EU or EEA, the EU Standard Contractual Clauses in Hostinger's data processing agreement apply. See [Hostinger's privacy policy](https://www.hostinger.com/legal/privacy-policy).

##### Contact form

The [contact form](https://almend.ai/contact/) sends your name, your email address and your message to us by email. Your browser sends them to almend.ai, where a small program on our web server at Hostinger sends them, through Hostinger's mail service, to our mailbox at Apple (iCloud Mail, provided by Apple Distribution International Ltd., Ireland). It keeps nothing else and doesn't log what you write. We use your details only to answer you. The form uses no CAPTCHA and no third-party service. To limit spam, the server counts the messages sent from each connection per hour. For that it keeps only a hash of your IP address, never the address itself, and deletes it after 24 hours. Apple may process the message outside the EU or EEA, under its own safeguards, as described in [Apple's privacy policy](https://www.apple.com/legal/privacy/en-ww/).

**Downloads:** the installers are served by GitHub, not by almend.ai. When you download one, your browser connects to `github.com`, which sends it on to `release-assets.githubusercontent.com`. GitHub sees your IP address, the file you ask for, and standard request headers, under [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). No GitHub account is needed.

The only scripts are on two pages. The one on the [download page](https://almend.ai/download/) reads which system your browser reports, to suggest the right installer, and sends nothing anywhere. The page lists every installer without it. The one on the [contact page](https://almend.ai/contact/) records when the page was opened, so that forms sent within 3 seconds, which only bots do, can be ignored. It sends nothing and stores nothing, and the form works without it. Other pages carry a small block of data for search engines (structured data). It never runs and sends nothing.

We don't sell personal data, use it for advertising or make automated decisions about you, including profiling.

You don't have to give us any personal data. The app works without contacting us at all.

### How long we keep it

- **Emails:** deleted once the matter is closed. We may keep them for up to 3 years after that, in case of follow-up questions or claims (the standard limitation period, § 195 BGB). Emails that are business letters are kept longer only where commercial or tax law requires it: 6 or 10 years (§ 257 HGB, § 147 AO).
- **GitHub issues:** they stay public in the repository until you or we delete them. You can edit or delete your own issues and comments on GitHub.
- **Contact form:** your message arrives as an email, so the rule for emails applies. The hash of your IP address that limits spam is deleted after 24 hours.
- **Website access logs:** kept by Hostinger, our processor. We can see the last 7 days. Hostinger doesn't publish how long it keeps them.
- **Relay:** messages are deleted when picked up, or after 7 days at most. Pairing offers expire after 10 minutes. A mailbox is closed after 90 days without use. Error and crash messages are kept for at most 14 days. There are no access logs.
- **Data on your computer:** until you delete it. See [Your choices and how to delete data](#your-choices-and-how-to-delete-data).

### Recipients and processors

- **Services you choose in the app** (AI providers, model servers, Hugging Face, tool servers) receive data directly from your computer, only when you set them up or start an action. They are not our processors. They act on their own responsibility, under your agreement with them.
- **Hostinger** (Hostinger International Ltd., Cyprus) hosts the website almend.ai as our processor (Art. 28 GDPR), under its [data processing agreement](https://www.hostinger.com/legal/dpa). See [This website](#this-website).
- **Hostinger** (Hostinger International Ltd., Cyprus) also hosts the Relay's server as our processor (Art. 28 GDPR), under its [data processing agreement](https://www.hostinger.com/legal/dpa).
- **Apple** (Apple Distribution International Ltd., Ireland) provides the mailbox (iCloud Mail) that receives messages sent with the contact form. See [Contact form](#contact-form) and [Apple's privacy policy](https://www.apple.com/legal/privacy/en-ww/).
- **GitHub** (GitHub, Inc., USA) hosts the project's repository and issues, under the [GitHub General Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **GitHub (release downloads):** GitHub, Inc. serves the app's installers, and updates for builds that have them turned on, from `github.com` and `release-assets.githubusercontent.com`, and processes downloaders' IP addresses and request details, under the same privacy statement.
- **Our email hosting provider** stores the emails you send us, acting as our processor (Art. 28 GDPR).

### Transfers outside the EU

- **Services you choose:** Anthropic, OpenAI, Google and Hugging Face are based in or process data in the USA. Your computer sends data to them because you chose them; we don't transfer it.
- **Relay:** the Relay's server is in Germany (EU). If data leaves the EU or EEA, the EU Standard Contractual Clauses in Hostinger's data processing agreement apply.
- **Hostinger:** the site's server is in Frankfurt, Germany, and its backups are in France. If data leaves the EU or EEA, the EU Standard Contractual Clauses in Hostinger's data processing agreement apply.
- **Apple:** Apple may process messages sent with the contact form outside the EU or EEA, under its own safeguards, as described in [Apple's privacy policy](https://www.apple.com/legal/privacy/en-ww/).
- **GitHub:** GitHub, Inc. is in the USA. Data GitHub processes for the repository and downloads is transferred under the European Commission's standard contractual clauses, as described in GitHub's privacy statement.

### Your rights

You have the right:

- to know whether we process data about you, and to get a copy of it (Art. 15 GDPR),
- to have it corrected (Art. 16),
- to have it deleted (Art. 17),
- to have its processing restricted (Art. 18),
- to receive it in a common machine-readable format (Art. 20),
- **to object** at any time, for reasons arising from your particular situation, to processing based on our legitimate interest (Art. 21). We then stop, unless we have compelling legitimate grounds or need it for legal claims.

To use these rights, email hello@almend.ai. Because the data in the app never reaches us, we can't see, copy or delete it for you; you can delete it yourself in the app. For data held by a service you chose, contact that service.

### Your right to complain

You can complain to a data protection supervisory authority, in particular in the EU country where you live or work, or where you think a breach happened (Art. 77 GDPR). The authority responsible for us is:

Landesbeauftragte für Datenschutz und Informationsfreiheit Nordrhein-Westfalen (LDI NRW)
Kavalleriestraße 2–4
40213 Düsseldorf
Germany
Website: [www.ldi.nrw.de](https://www.ldi.nrw.de)

## Changes to this policy

If the app starts sending any data to us (for example optional crash reports), we will update this policy **before** that version is released and describe the change in the release notes. Anything like that will be opt-in unless this policy says otherwise. The latest version is always at https://almend.ai/privacy, and earlier versions are in the project's public repository.

## Contact

Mahdi Shavandi · Niederkasseler Kirchweg 85, 40547 Düsseldorf, Germany · hello@almend.ai · [GitHub issues](https://github.com/mimshavandi/almend-desktop/issues)

Legal notice (Impressum): https://almend.ai/impressum

For security problems, see [SECURITY.md](../../SECURITY.md).

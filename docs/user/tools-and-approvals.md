# Tools and approvals

Tools let a model do things beyond writing an answer, like reading a file or calling a service. They come from tool servers that use the Model Context Protocol (MCP).

## Connect a service

**Settings → Tools → Connect** lists services that run their own tool server, reviewed by Almend. Each row says who runs the server; **Details** shows its address, what it asks for, where your data goes, the service's terms and when it was last reviewed.

Select **Connect** to add the service as one of your tool servers, then finish signing in to the service in your browser. Its tools then work like any other tool server's: they ask before they act, as described below, and you can change each one. Your data goes between the service and this app; Almend's servers never see it. **Cancel** while you sign in removes the server again.

Almend checks the list's signature before showing it. If the check fails, the list isn't shown at all; servers you already added keep working. A service Almend no longer reviews is marked **No longer reviewed** and offered for removal; it's never removed for you.

## Add a tool server

Go to **Settings → Tools** and select **Add tool server**. Give it a name; the ID is suggested from the name and can't change later. Then choose where it runs:

- **On this computer (a program Almend starts):** enter the command, its arguments and any environment variables, then choose how it runs (see below).
- **Remote (an HTTPS address):** enter the server address and any headers. If the server needs you to sign in with an account, turn on **Sign in with the server's account (OAuth)**.

Mark a variable or header as secret, such as an API token, and its value goes into your system keychain. It is never shown again; leave a saved one empty to keep it. Names that look like secrets are marked secret for you.

**How it runs.** Under **How it runs**, **Sandboxed** is selected for a new server. A sandboxed server can read only the folders you list (and its own program's folder), write only in its own folder, and reach only the hosts you list; with none, it has no internet. The other choice, **Run without sandbox**, is labelled "Runs with your full access": the program can read and change your files and reach the internet, like any program you start yourself. Choose it only for a program you trust: it shows the command that will run and asks you to tick "I trust this program", and it's never chosen for you. Every local server also has a **memory limit** (1 GB unless you change it) and a longest time one call may take (2 minutes); a program that passes its memory limit is stopped, and a call that takes too long is cancelled. A server added in an earlier version, before the sandbox existed, asks you to choose before it can start.

- **macOS and Linux:** the sandbox works on macOS, and on Linux with kernel 6.2 or later (Landlock ABI 3) with Landlock switched on. On an older kernel, or one with Landlock off or not built in, it says so and doesn't start the server.
- **Windows:** there is no sandbox yet, so a sandboxed server doesn't start there. Remote servers work as before.

Select **Add tool server** to save. The server connects, and its row shows **Connected** with the number of tools, or why it failed.

### Starting a local server

Before Almend starts a program for the first time, a system dialog, **Start a tool server?**, shows the exact command, every argument and the environment variables (secret values are hidden). Select **Allow and start** or **Don't start**. Your answer is remembered for that exact command; if the command changes, you're asked again.

A Flatpak build of Almend can't start programs on your computer and offers remote servers only. There is no published Flatpak yet.

### Signing in to a remote server

For a server that uses sign-in, select **Sign in** on its row. The server's sign-in page opens in your browser; finish there, and the row changes to **Connected**. **Sign out**, in the row's **More actions** menu, deletes the stored sign-in and keeps the server's other settings.

### Tool servers that need the internet on Ubuntu

A tool server that runs in the sandbox and needs the internet gets a private network of its own. Its only way out is through Almend, to the hosts you allowed for it. On Ubuntu 23.10 and later, a program can make that private network only if the system allows it for that program.

Almend's .deb package brings that rule for Almend's sandbox program (`/usr/bin/dn-sandbox-launch`), but switched off. Almend turns it on only after you agree:

- A server that needs it shows **Needs permission** and doesn't start. Select **Review permission** on its row, or **Allow…** under **Settings → Tools → Sandbox on this computer**.
- The dialog says what the rule changes and what to know about it. Select **Allow**, and your system asks for your password. **Not now** changes nothing.
- **Remove permission**, in the same place, takes the rule away again, after your password. Servers that need the internet then stop.

**What the rule allows:** Almend's sandbox program may create a private network for each tool server. Each server in it can still reach only its allowed hosts. Your other programs stay as they are.

**What to know:** Ubuntu restricts this because flaws in this part of Linux have been used to break out of other sandboxes. With the rule, any program already running as you could use Almend's sandbox program to get past Ubuntu's restriction. Tool servers inside the sandbox can't.

If a later version of Almend changes the rule, it's switched off until you review it. Ubuntu 22.04 and Debian 12 don't restrict this, so there's nothing to allow there. Installed from an AppImage or a tarball, Almend can't add the rule, and servers that need the internet can't run on a restricted Ubuntu.

### Change or remove a server

Each server's row has a **More actions** menu (the … button):

- **Edit** changes a server's settings. If its address or program changes, type its secrets again.
- **Reconnect** tries again after a server failed.
- **Remove** stops the server and deletes its settings, the secrets and sign-in saved for it in your keychain, its tool choices, and the "Allow for this chat" approvals for its tools. For 10 seconds, **Undo** on the message that appears puts it all back and connects the server again. Chats that used its tools keep their history.

### When a tool call doesn't work

A tool's card in the chat says why:

- **Not approved**: you declined it.
- **Didn't run**: it was stopped before it ran, for example because the tool is off or its server is changing its tools.
- **Failed**: it ran and something went wrong.

When the same tool fails and the model tries it again, the tries share one card. A call you declined, or one that didn't run, always keeps its own card.

Open a failed card to see more. **Retry** answers again. If a connected server couldn't be reached, **Reconnect** opens **Settings → Tools**, where you can reconnect it.

## What asks first

Each tool is put in a risk group from what its server says about it. A remote server isn't trusted to call its own tools harmless, so its tools never go below "Changes local data".

| Badge | Meaning | Asks first? |
|---|---|---|
| Reads data | Only reads | No |
| Changes local data | Changes something on this computer | Yes; you can allow it for the whole chat |
| Acts outside the app | Sends or changes something elsewhere | Yes, every time |
| Can delete or overwrite | Can destroy data | Yes, every time |
| Sensitive | Touches sensitive data | Yes, every time |

## See and change each tool

Select **Tools** on a server's row to list its tools. Each shows:

- its name and the description the server gives it. Descriptions are shown as plain text, exactly as the model reads them; a server can use them to slip instructions to the model, so read them.
- **Server says:** the risk group from the server's own description of the tool.
- **Now:** whether it runs without asking, asks once per chat, asks every time, or is off.

Under **When a model uses it**, choose **Ask every time**, **Ask once per chat**, **Run without asking** or **Off**, or **Follow its risk tier** to go back to the default. Your choice is kept and applied every time the server connects.

Some choices ask you to confirm first, because a model could then do real harm without showing you:

- **Run without asking** for a tool that acts outside the app, can delete or overwrite, or is sensitive.
- **Ask once per chat** for a tool that can delete or overwrite, or is sensitive.

The confirmation names the tool and what it could do. **Keep asking** leaves your choice as it was; select the choice's own button (**Run without asking** or **Ask once per chat**) to apply it. Tools that only read or change local data don't ask for a confirmation.

### New or changed tools

Almend remembers each tool as it was when you marked it reviewed. When you add a server, all its tools are marked **New**. If a server later adds a tool, or changes one's description, inputs or risk hints, the tool is marked **New** or **Changed**, the row shows how many tools are **to review**, and those tools ask before every use, whatever your choice. Read what changed, including the text under **Inputs**, then select **Mark reviewed** (or **Mark all reviewed**). A reviewed tool's inputs are folded under **Inputs (n)**; select it to read them.

## The approval card

When a tool needs your OK, a card appears in the chat. It shows what the tool will do, its risk badge, and the exact arguments it will receive. Then choose:

- **Allow once** (⌘↵, Ctrl+Enter on Windows and Linux): run it this time.
- **Allow 8 hours**: don't ask again for this tool in this chat. It's offered only for tools that change local data. It ends after 8 hours (the time the computer sleeps counts), when you switch the chat to another model or provider (a notice says "Allowed tools were reset because the model changed"), when the tool's risk or approval setting changes, when you remove the server, and when Almend restarts.
- **Deny** (Esc): don't run it.

Nothing runs without an answer. If you don't answer within 10 minutes, the request expires and the tool doesn't run. If a different chat is waiting for your approval, a message at the top offers **Open chat**.

## "Did this go through?"

If the app quit or crashed while a tool that changes something was running, the app can't know whether it finished. A card asks you to check, then choose **It went through** or **It didn't happen**. The app won't run that call again until you answer.

## Where tool data goes

A tool server receives what its tools are asked to do, which can include text from your chat. See [Privacy and your data](privacy.md).

## Folders a tool server can't be given

A tool server you add to run in the sandbox reads only the folders you list and the folder its program is in. Almend refuses, with the reason shown, to give it:

- the whole disk, your home folder or a folder holding it, and Almend's own data folder (or anything inside or above it);
- a folder inside, or equal to, a place that usually holds credentials, keys, cookies or history: `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.azure`, `~/.config/gcloud`, `~/.kube`, `~/.docker`, `~/.netrc`, `~/.git-credentials`, `~/.npmrc`, `~/.pypirc`, `~/.cargo/credentials`, `~/.password-store`, `~/Library/Keychains`, `~/Library/Cookies`, `~/.local/share/keyrings`, your shell history files (including `~/.zsh_sessions`), and the profile folders of Firefox, Chrome, Chromium, Edge, Brave, Arc, Vivaldi and Safari, also their Snap and Flatpak (`~/snap`, `~/.var/app`) copies;
- as another program it may start: anything that isn't a regular file that can run, or that is inside one of those places.

A folder that holds one of these places (say `~/.config`) is allowed, and the prompt that asks before the server starts says that it holds them. The list is a safety net for a mistaken choice, not a guarantee: it is fixed, and a secret kept anywhere else isn't covered. Choose the smallest folder the server needs. The list lives in one place in the app, `SENSITIVE` in `apps/desktop/src/sandbox.rs`.


## Activity

**Settings › Activity** lists what your tools did, newest first, grouped by day: when, which tool and service, the chat that asked, and whether it worked. Reads are listed too. A row is one line (**Compact**, the default; **Comfortable** shows who asked and how it was allowed on the row too). The arrow on a row opens it: when, who asked, how it was allowed, and what the tool was given, with **Copy** and **Show all** for a long one. A refused or failed call says why. Above the list, a few totals and the tools you use most.

- It is kept on this computer for 90 days, then dropped. A deleted chat takes its entries with it, and **Delete activity** removes all of them.
- The text a tool returned is never kept. Secrets are removed from what it was given: the values its tool server knows, anything shaped like a known key or token (for example a GitHub or Stripe key), a password in a web address, an `Authorization` header or `Bearer` token, `name=value` pairs for names such as `api_key`, `token`, `secret` and `password` (a value of fewer than four characters is kept), and anything under an argument named like a password or token. A secret in a shape we don't recognise can still be kept, so don't paste one into a chat.
- For a sensitive tool, only a fingerprint of what it was given is kept, unless you turn on **Keep full text for sensitive tools**. Turning it off again removes the text already kept.
- If a call couldn't be added to the list, a message above it says how many since Almend started or the list was last deleted. The tool still ran.

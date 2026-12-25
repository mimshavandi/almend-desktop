# Chats

## Send a message

Type in the message box at the bottom and press **Enter**. For a new line, press **Shift+Enter**.

The answer appears as the model writes it. Answers can contain formatting, lists, tables and code blocks with highlighted code.

The name of the model that wrote an answer appears under it once it's finished, and screen readers announce each answer as "AI answer". The line under the message box is a reminder: answers come from the AI model you chose and can be wrong, so check important facts.

## Stop, retry and copy

- **Stop an answer:** select the stop button where the send button was, or press ⌘. (Ctrl+. on Windows and Linux). The answer keeps what was written so far and shows "Stopped".
- **Retry:** select **Retry** under the last answer to get a new one. It also appears when an answer was stopped or failed.
- **Copy an answer:** select the copy button under it. ⌘⇧C (Ctrl+Shift+C) copies the last answer.

If an answer stops early, a note says why: it hit the length limit, it reached the maximum number of tool steps, or it reached its token limit (see below).

## Stop everything

**Stop everything** ends all the work Almend is doing at once: every answer in every chat, and every background job. Each answer keeps what it wrote so far. Background jobs are then paused, here and on your Node if it answers, and stay paused until you turn **Pause all background jobs** off in **Settings › Add-ons** or choose **Resume jobs** in the message that tells you what was stopped. It deletes nothing, and downloads, tool servers and sync go on.

- The button **Stop everything** is in the title bar of a chat, and only while something is running. Its tooltip says what it would stop.
- On a Mac it is also in the menu bar, **Chat › Stop everything** (⇧⌘.). On Windows and Linux press Ctrl+Shift+.
- If an answer, or your Node, didn't stop in time, the message says which. With nothing running, it says "Nothing was running." and changes nothing.

## The limit for one answer

An answer may add up to **200,000 tokens** to the chat: what it writes plus what its tools return, over all its steps. The chat it started from is not counted. An answer that reaches the limit stops, keeps what it wrote, and says "This answer stopped at its limit of 200,000 tokens." with **Change limit**. Change it in **Settings › General › Limits**: type a whole number of tokens from 1,024 to 10,000,000 (the line under the field says about how many words that is) or choose **Reset to default**. A new limit applies from the next answer. An answer also stops after 10 minutes, or after 8 steps of using tools.

## Your chats

Chats are listed in the sidebar under **Recent**, the most recently used first, and stay on your computer between launches. A chat is named after the start of its first message.

- **New chat:** select **New chat** in the sidebar or press ⌘N (Ctrl+N).
- **Open a chat:** select it in the sidebar.
- **Chats in a project** get the project's instructions. See [Projects](projects.md).
- **The top bar** shows the open chat's project (if it's in one), then its name. Select the project to open its home page.
- **Chat menu:** select the chat's name in the top bar, or point at a chat in the sidebar (or move to it with Tab) and select **More actions** (the … button). Both have the same entries:
  - **Pin** (or **Unpin**): a pinned chat is listed in the sidebar under **Pinned**, after any pinned projects and with the newest pin first, instead of under **Recent**. The **Pinned** section is only there while something is pinned.
  - **Rename**: type the new name in place and press **Enter**. **Esc** keeps the old name. A name can be up to 200 characters. In the top bar, **F2** on the chat's name starts renaming.
  - **Move to project**: pick a project, **No project**, or **New project…**, which moves the chat into the project once you create it. A message lets you **Undo** for 10 seconds. See [Projects](projects.md).
  - **Export chat…**: pick a place, and Almend makes a new folder there named after the chat (an existing folder is never written into; a second export is `name 2`). It holds `chat.md`, with the title and each message and who wrote it, the model and the web pages an answer cited, and an `artifacts/` folder with the chat's artifacts (the latest version of each). Only what the chat shows is exported: the version of an answer you see, not earlier ones. Pictures are noted in `chat.md` but not copied. An artifact is exported as the newest version an answer you see made (one made only in an answer you don't see is left out). An artifact with a file that can't be saved or read is left out and named in `chat.md` under "Artifacts not exported", with the reason, and a message says how many. Images in a message become links, so opening `chat.md` never loads anything; HTML in a message shows as text, and a heading in a message is escaped so it can't pass for a new turn. If content came from a connected service, `chat.md` says so under the message. An incognito chat has no Export. A path that would be too long for this computer is refused before anything is written. You can export while no answer is being written; a message says so when one is.
  - **Open the folder with care:** artifacts are exported as they are, so an `.html` file in it runs its own scripts when you open it in a browser, as it does in Almend's artifact pane but without Almend's limits. Open one only if you'd open the chat's artifacts anyway; `chat.md` and the other files are plain text.
  - **Delete**: the chat goes at once, and a message lets you **Undo** for 10 seconds. After that it is removed for good the next time the app starts.
  - A new chat with nothing sent yet can be moved, but not pinned, renamed or deleted.
- **Hide or show the sidebar:** select the sidebar button at the top left, or press ⌘\ (Ctrl+\).

## Skills

A skill changes how the assistant works in a chat, for example to summarise or to write an email. Choose one in the message box. See [Skills](skills.md).

## Links in answers

Selecting a link in an answer never opens it inside the app. Instead, a system dialog, **Open link?**, shows the full address, with a note when it uses plain http or contains look-alike letters, and reminds you that the link comes from an AI answer. Select **Open in browser** to open it in your web browser, or **Cancel**. Only web links (http and https) can be opened.

## Artifacts

Web pages, small apps, diagrams and documents the model makes open in a pane next to the chat. See [Artifacts](artifacts.md).

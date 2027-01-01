# Chats

## Send a message

Type in the message box at the bottom and press **Enter**. For a new line, press **Shift+Enter**.

The answer appears as the model writes it. Answers can contain formatting, lists, tables and code blocks with highlighted code.

The name of the model that wrote an answer appears under it once it's finished, and screen readers announce each answer as "AI answer". The line under the message box is a reminder: answers come from the AI model you chose and can be wrong, so check important facts.

## Stop, retry and copy

- **Stop an answer:** select the stop button where the send button was, or press ⌘. (Ctrl+. on Windows and Linux). The answer keeps what was written so far and shows "Stopped".
- **Retry:** select **Retry** under the last answer to get a new one. It also appears when an answer was stopped or failed. The answer before it stays as an earlier version: arrows ("‹ 2 of 2 ›") under the answer switch between the versions, each with the model that wrote it, and the chat goes on from the one you're looking at. Switching versions on an earlier answer also switches the messages after it to the ones that followed that version. A message keeps up to 20 versions. An answer that failed or was stopped before it wrote anything is replaced by Retry, not kept. If one of your devices is too old to show versions, Retry replaces the answer instead.
- **Retry with another model:** the small arrow beside **Retry** lists the models this chat can use, grouped as in the model picker. Choosing one answers again with that model, this once: the chat keeps its own model, and the answer shows the model that wrote it. If versions are off, the answer replaces the old one and the chat switches to the model you chose.
- **Copy an answer:** select the copy button under it. ⌘⇧C (Ctrl+Shift+C) copies the last answer.

If an answer stops early, a note says why: it hit the length limit, it reached the maximum number of tool steps, or it reached its token limit (see below).

## Incognito chat

**Incognito chat** in the sidebar starts a chat that is deleted for good when you open another chat or close Almend: its messages, artifacts, attached files and tool history. There is no Undo, and deleting it from its menu is the same. The first time, Almend explains this and asks you to confirm.

While it lasts, an incognito chat doesn't read or add memories, isn't found by search and isn't synced to your other devices, and a banner above it says so. A mark in the sidebar shows which chat it is, and its menu has no Move to project. The model and any tool you use still receive what you send, as in any chat. If Almend stops without closing (a crash), the chat is deleted the next time it starts.

## Stop everything

**Stop everything** ends all the work Almend is doing at once: every answer in every chat, and every background job. Each answer keeps what it wrote so far. Background jobs are then paused, here and on your Node if it answers, and stay paused until you turn **Pause all background jobs** off in **Settings › Add-ons** or choose **Resume jobs** in the message that tells you what was stopped. It deletes nothing, and downloads, tool servers and sync go on.

- The button **Stop everything** is in the title bar of a chat, and only while something is running. Its tooltip says what it would stop.
- On a Mac it is also in the menu bar, **Chat › Stop everything** (⇧⌘.). On Windows and Linux press Ctrl+Shift+.
- If an answer, or your Node, didn't stop in time, the message says which. With nothing running, it says "Nothing was running." and changes nothing.

## Thinking level

Some models can think before they answer. When the model of a chat can, a **Thinking level** button sits beside the model picker. **Auto** is the default: Almend thinks on questions and not on small edits to an artifact. The other entries are the levels that model has (for example Off, Low, Medium, High); only those are listed. A higher level is slower and, for a model from a provider, uses more tokens.

The level belongs to the chat and applies from the next answer. If you switch the chat to a model that doesn't have the level, the chat goes back to Auto and says so. **Settings › Models › Thinking level for new chats** sets the level a new chat starts with.

## The limit for one answer

An answer may add up to **200,000 tokens** to the chat: what it writes plus what its tools return, over all its steps. The chat it started from is not counted. An answer that reaches the limit stops, keeps what it wrote, and says "This answer stopped at its limit of 200,000 tokens." with **Change limit**. Change it in **Settings › General › Limits**: type a whole number of tokens from 1,024 to 10,000,000 (the line under the field says about how many words that is) or choose **Reset to default**. A new limit applies from the next answer. An answer also stops after 10 minutes, or after 8 steps of using tools.

## Your chats

Chats are listed in the sidebar under **Recent**, the most recently used first, and stay on your computer between launches. A chat is named after the start of its first message.

- **New chat:** select **New chat** in the sidebar or press ⌘N (Ctrl+N).
- **Open a chat:** select it in the sidebar, or select **Search** (⌘K, Ctrl+K) and type part of its name.
- **Find something that was said:** **Search** also looks in the text of your chats and your projects' files, on your computer. Choose a message and its chat opens scrolled to it, highlighted, with a **Found by search** note; click, scroll or press Esc to clear it. Incognito chats, deleted chats and tool results are never searched, and it works whether or not memory is on. If the search model is installed (see [Better search](projects.md#better-search)) it also finds close meanings.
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

## Attach files

Select **+** in the message box, then **Attach files…**, to attach files to the chat. They belong to the chat, not to one message, and stay on this computer.

You can also drag files from Finder or Explorer onto the chat: anywhere on the messages or the message box. Dropping them elsewhere in the window, such as on an artifact, attaches nothing. A folder can't be attached; drop the files inside it. Files can't be attached to an incognito chat.

Attached files sit in one row above the message; scroll it sideways when there are more than fit. **ⓘ** at the end of the row says what Almend keeps and, with a provider's model, what the provider gets; the first time you attach files in such a chat, that also shows once as a notice. When a file can't be attached, a notice at the bottom right of the window says which one and why. It closes after 30 seconds, or stays while you point at it or move to it with the keyboard.

You can also paste files into the message box with ⌘V (Ctrl+V on Windows and Linux): files copied in Finder or Explorer, or a screenshot. A pasted file with the same name as one already attached gets a number, such as "image 2.png".

Pictures (PNG, JPEG, WebP, GIF) go only to a model that can read pictures; with any other model, a picture isn't attached and the notice says why. Almend keeps a smaller copy, at most 2,560 pixels on a side and without the camera data, never the original file. A picture goes with your next message: its chip carries a small arrow until then, and after you send, it shows under that message and leaves the row. Documents and data files stay in the chat. A picture can be up to 20 MB, a PDF or Word document up to 25 MB, and a data file up to 50 MB.

- **Documents:** PDF and Word (DOCX) files. Almend reads their text and, for each question, gives the model the passages that match it (or the whole text of a short document). An answer shows which passages it was given under **Sources**.
- **Data files:** CSV, TSV, TXT and Excel files. The model reads their numbers with the data tools.

A document can be up to 25 MB and 500 pages. Almend tells you when it can't attach a file and why: a scanned PDF has no text to read, a password-protected file can't be opened, and an old Word file (.doc) needs saving as .docx first. Pictures inside a document are not read, and right-to-left text in a PDF can come out in the wrong order; Almend says so when it attaches the file.

With a model from a provider, the matching passages of your documents are sent to the provider with your question. A document is text written by someone else. Once a chat has had one attached (even if you remove it later, because its text stays in the chat), the chat counts as having read content from outside, as after a web search. A tool from a connected service or an add-on that sends or changes something outside your computer asks for your approval every time, even if you allowed it for the chat earlier. A tool that only looks something up asks first when its request could carry text from the chat out. The approval card names the document.

Remove a file with the × on its chip; you can undo it for 10 seconds.

## Skills

A skill changes how the assistant works in a chat, for example to summarise or to write an email. Choose one in the message box. See [Skills](skills.md).

## Links in answers

Selecting a link in an answer never opens it inside the app. Instead, a system dialog, **Open link?**, shows the site it goes to (such as `https://example.com`), with a note when it uses plain http or contains look-alike letters. The rest of the address isn't shown, because it can carry a sign-in code. Open it only if you trust the site. Select **Open in browser** to open it in your web browser, or **Cancel**. Only web links (http and https) can be opened.

## Artifacts

Web pages, small apps, diagrams and documents the model makes open in a pane next to the chat. See [Artifacts](artifacts.md).

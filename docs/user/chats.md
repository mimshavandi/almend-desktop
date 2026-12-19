# Chats

## Send a message

Type in the message box at the bottom and press **Enter**. For a new line, press **Shift+Enter**.

The answer appears as the model writes it. Answers can contain formatting, lists, tables and code blocks with highlighted code.

The name of the model that wrote an answer appears under it once it's finished, and screen readers announce each answer as "AI answer". The line under the message box is a reminder: answers come from the AI model you chose and can be wrong, so check important facts.

## Stop, retry and copy

- **Stop an answer:** select the stop button where the send button was, or press ⌘. (Ctrl+. on Windows and Linux). The answer keeps what was written so far and shows "Stopped".
- **Retry:** select **Retry** under the last answer to get a new one. It also appears when an answer was stopped or failed.
- **Copy an answer:** select the copy button under it. ⌘⇧C (Ctrl+Shift+C) copies the last answer.

If an answer stops early, a note says why: it hit the length limit, or it reached the maximum number of tool steps.

## Your chats

Chats are listed in the sidebar under **Recent**, the most recently used first, and stay on your computer between launches. A chat is named after the start of its first message.

- **New chat:** select **New chat** in the sidebar or press ⌘N (Ctrl+N).
- **Open a chat:** select it in the sidebar.
- **Chats in a project** get the project's instructions. See [Projects](projects.md).
- **Chat menu:** point at a chat in the sidebar, or move to it with Tab, and select **More actions** (the … button). It has:
  - **Move to project**: pick a project, or **No project**. A message lets you **Undo** for 10 seconds. See [Projects](projects.md).
  - **Rename**: type the new name in place and press **Enter**. **Esc** keeps the old name. A name can be up to 200 characters.
  - **Delete**: the chat goes at once, and a message lets you **Undo** for 10 seconds. After that it is removed for good the next time the app starts.
- **Hide or show the sidebar:** select the sidebar button at the top left, or press ⌘\ (Ctrl+\).

## Attach files

Select the paperclip (**Attach files**) to attach files to the chat. They belong to the chat, not to one message, and stay on this computer.

- **Documents:** PDF and Word (DOCX) files. Almend reads their text and, for each question, gives the model the passages that match it (or the whole text of a short document). An answer shows which passages it was given under **Sources**.
- **Data files:** CSV, TSV, TXT and Excel files. The model reads their numbers with the data tools.

A document can be up to 25 MB and 500 pages. Almend tells you when it can't attach a file and why: a scanned PDF has no text to read, a password-protected file can't be opened, and an old Word file (.doc) needs saving as .docx first. Pictures inside a document are not read, and right-to-left text in a PDF can come out in the wrong order; Almend says so when it attaches the file.

With a model from a provider, the matching passages of your documents are sent to the provider with your question. A document is text written by someone else. Once a chat has had one attached (even if you remove it later, because its text stays in the chat), a tool from a connected service or an add-on that writes anything asks for your approval every time, even if you chose **Allow for this chat** earlier.

Remove a file with the × on its chip; you can undo it for 10 seconds.

## Skills

A skill changes how the assistant works in a chat, for example to summarise or to write an email. Choose one in the message box. See [Skills](skills.md).

## Links in answers

Selecting a link in an answer never opens it inside the app. Instead, a system dialog, **Open link?**, shows the full address, with a note when it uses plain http or contains look-alike letters, and reminds you that the link comes from an AI answer. Select **Open in browser** to open it in your web browser, or **Cancel**. Only web links (http and https) can be opened.

## Artifacts

Web pages, small apps, diagrams and documents the model makes open in a pane next to the chat. See [Artifacts](artifacts.md).

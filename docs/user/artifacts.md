# Artifacts

When you ask for something you'd keep or use, like a web page, a small app, a diagram or a document, the model can make it as an **artifact**. Artifacts open in a pane next to the chat, where you can see them, run them and go back to earlier versions.

## Kinds of artifact

| Kind | What you see |
|---|---|
| HTML | A web page or small app, running in the pane |
| React | A small interactive app |
| SVG | An image |
| Diagram | A diagram drawn from a text description (Mermaid) |
| Document | Formatted text: a page of headings, lists and tables (see [Documents](#documents)) |
| Code | Source code |

## Documents

The pane labels every piece of formatted text "Document". It can be written in Markdown or, more often, built as a **structured document**: formatted text the model builds from a fixed set of parts, so what you see is always plain paper and never runs anything: headings, paragraphs, lists, tables, quotes, code, notes (callouts), dividers and page breaks, with bold, italic, code and links inside the text, and numbered citations with a list of sources. It always shows as a light page, whatever your theme, and prints without the grey background.

What the model can't put in a document:

- Scripts, styles or raw HTML. Text that looks like markup is shown as text.
- Pictures. The model can't add them yet; where a picture belongs, the page shows a box labelled "Picture".
- Links to anything but web addresses (`https`, `http`) and a single `mailto:` address. A link shows its text; its address appears when you hover over it, and the link doesn't open yet.

The model's documents also have to be accessible: heading levels don't skip, pictures have a description, tables have a header row. A document that breaks a rule is refused with the field and the rule; the document's own text isn't echoed back. The model then fixes it.

Limits: a document can have up to 5,000 blocks, tables up to 200 rows and 30 columns, and up to 100 pictures and 200 sources. A document made with a newer version of Almend says so instead of opening.

**Pictures in a document are re-saved.** When a picture is added to a document (PNG, JPEG, WebP or GIF), Almend decodes it and saves a new copy, smaller if it was very large: a photo stays a JPEG, anything else becomes a PNG. The new copy has none of the original's metadata (such as where and when it was taken, or the camera), and an animated picture keeps only its first frame. The original isn't kept. Files that are corrupt, too large (over 20 MB) or not one of those four formats are refused.

## The artifact pane

When the model makes or changes an artifact, a card appears in its answer with the artifact's title, kind and version, for example "HTML · v2". The pane opens on its own. To open an artifact later, select **Open** on its card. If the chat has several artifacts, the pane lists them.

- **Esc** closes the pane, also while the artifact has focus.
- The button at the top right of the window shows or hides the pane.
- While the artifact has focus, the shortcuts for a new chat, Settings and the sidebar still work. Stop and copy last answer don't: click into the chat first. This stops an artifact from pretending you pressed them.

**On Windows**, the artifact is shown in a separate view on top of the pane. While a dialog, menu, message or tooltip is over the pane, the artifact goes blank, and comes back when it closes. Tab moves from the artifact back into the app.

Each artifact runs in a sealed-off frame: it can't reach your files, the rest of the app or the internet, unless you allow network access for it (see below).

## The Artifacts page

**Artifacts** in the sidebar, under Projects, lists every artifact of every chat in one place, so you can find one without remembering which chat made it. Chats in Recently deleted and incognito chats are not included.

- **Find:** type part of a title in **Search artifacts**, or narrow the list with **Type** and **Project**. **Sort by** changes the order (recent activity, name, date created). The line under the filters says how many there are, or how many matched, such as "3 of 12 artifacts". **Grid** and **List** change the layout; Almend remembers your choice.
- **Each card** shows the artifact's type, its title, the project and chat it came from, and when it last changed. For a document, a diagram or code it also shows the first lines of the text. Nothing is run or drawn from an artifact on this page, so a web page or an app only runs when you open it.
- **Open** (select the card) goes to the artifact's chat and shows it in the artifact pane. The **More actions** menu on a card has Open, **Go to chat**, **Copy** (the latest version's text; for an artifact with several files use Save as…), **Save as…** (asks where to save; a script is saved as plain text so it can't run by accident), **Rename** and **Delete**.
- **Delete** removes the artifact at once and offers **Undo** for ten seconds. After that it stays restorable until the next time Almend starts.

## Versions

Each time the model changes an artifact, it becomes a new version. Open the **…** menu at the top right of the artifact and use **Versions**, or **Previous version** and **Next version**, to look at earlier ones. The shortcuts ⌥⌘← and ⌥⌘→ do the same on a Mac (Ctrl+Alt+← and → on Windows and Linux). When you're looking at an older version, the pane says which version is the latest, and **Back to latest** takes you there.

To go back to an older version, select **Restore v2** (the number is the version you see; on the banner, or in the **…** menu). This doesn't delete anything: it adds a new version that is a copy of the old one, labelled for example "v3 — restored from v1 · you".

## Network access

Artifacts can't use the network. If an artifact tries to, the pane says so and offers **Allow network for this artifact…**. Selecting it asks you to confirm, and explains the risk: the artifact could send anything it shows, including text from this chat, to any website. Choose **Allow network** or **Keep it off**. **Allow network** stays disabled for a moment so a double-click can't confirm it by accident.

The permission is for that one artifact only. Plain http and other artifacts stay blocked. When the model writes a new version of the artifact, network access is turned off again and you have to allow it again.

Artifacts are made through tool calls. If the model you chose doesn't support tool calls, it can't make artifacts, and the pane says "This model can't make artifacts: it doesn't support tool calls."

## Remembering things

An artifact can ask to remember things on this computer, such as a habit tracker keeping your entries. It gets nothing until you say yes. The pane, not the artifact, asks: "This artifact asks to: Remember things on this computer", with **Allow** and **Don't allow**.

- **Allow** shows the artifact again, so it starts with what you allowed. It can store up to 5 MB, only for itself.
- **Don't allow**, or **Not now**, keeps it working without storage. **Not now** folds the question to one line until you open the artifact again.
- **Permissions…** in the artifact's **…** menu says what is allowed, or how many answers are waiting. It opens a list of what the artifact may do and how much it has stored. **Turn off** takes effect at once and can be undone for 10 seconds. **Clear storage** deletes what it stored, after asking, because it can't be undone.

Nothing is asked in an incognito chat, and artifacts there can't store anything. If data in an artifact came from a connected service and you remove that service's data, what the artifact stored from it is removed too.

## When an artifact has problems

If an artifact's code reports errors while it runs, an error bar shows the first problem, with **Details** for the rest. Select **Ask to fix** to send the errors to the model and ask it for a corrected version. The error text is passed on as data from the artifact, and the model is told not to follow instructions in it.

## AI label

A version the model made shows an **AI-generated** badge next to its title. Point at it to see which model made it; the **…** menu says the same under **About this artifact**. A version you restored is labelled as yours. When an artifact is shown, it also carries a machine-readable "AI-generated" marker.

## Limits

A chat can have up to 100 artifacts, and each artifact up to 200 versions. Past those limits the model can't add more.

## Where artifacts are stored

Artifacts are saved with your chats, in the app's database on your computer. Deleting a chat deletes its artifacts when it's removed for good (at the next start). **Delete all local data** deletes every artifact. See [Privacy and your data](privacy.md).

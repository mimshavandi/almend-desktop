# Privacy and your data

Almend collects no usage data. There is no Almend account and no Almend server.

**Settings → About → Privacy** shows the same information as this page, with the folder your chats are stored in.

## Where your data goes

- **On this computer.** Chats, projects, artifacts and settings are stored in a database in the app's data folder. Files you add to a project or attach to a chat are copied into the same folder. Almend remembers how far you got in the first-run tour, on this computer only: nothing about it is sent or counted. The database is encrypted with a key kept in your system keychain, so the database in a copy of the data folder can't be read without that key or your recovery key; the files you add are not encrypted. See [Encrypted data](encrypted-data.md). Provider keys are kept in your system keychain too. Models on this device answer without sending anything off your computer. Dictation turns your speech into text on this computer; recordings aren't kept (see [Dictation](dictation.md)).
- **Model providers you add a key for.** Messages in chats that use a provider's model are sent to that provider under your account with them, and their terms apply. If you turn on **Search the web** for one of their models, that provider also runs web searches for the chat. The model writes the search text from the conversation, so it can contain anything the chat contains. In a project's chats, the project's instructions are sent with each message too. When a chat has data files (a project's, or attached to the chat), what Almend computes from them for an answer is sent too: column names and summaries such as counts, totals, averages, smallest and largest values and the most common values, also per group (for example per customer). A narrow question can reveal single entries. When a chat has documents (PDF or Word files you attached), the passages of them that match your question, or the whole text of a short document, are sent too, as text.
- **Hugging Face.** Searching for and downloading a model contacts Hugging Face. Downloading a speech model for dictation does too (the model and a small voice detector). If you save a Hugging Face token for gated models, it's kept in your keychain and sent only to Hugging Face. Your chats are never sent there.
- **Your Almend Node, if you pair one.** Your chats and projects sync to a Node you run on your own machine, and through it to your other paired devices, encrypted end to end. Nothing goes to Almend. Files attached to a chat stay on this computer and don't sync. See [Your Almend Node](node.md).
- **Tool servers (MCP).** A tool server receives what its tools are asked to do, which can include text from your chat. See [Tools and approvals](tools-and-approvals.md). A document you attach is text written by someone else and may hold instructions meant for the model. So once a chat has had a document attached, even one you removed later, the chat counts as having read content from outside. A tool that sends or changes something outside your computer asks for your approval each time, whatever you allowed earlier for the chat, and a tool that looks something up asks first when its request could carry text from the chat out.
- **GitHub, for updates.** If you downloaded Almend from GitHub, **Settings → About → Check for updates** asks GitHub for the newest version when you select it. If you turn on **Check for updates when Almend starts** (it's off unless you do), Almend also asks once each time it starts. **Install and restart** downloads the update from GitHub after you confirm. Nothing else is sent. Almend isn't in any app store yet.

**Settings → About** shows the folder for your chats, and **Settings → Models → On this device** the folder for downloaded models. The confirmation for **Delete all local data** shows them too.

The full privacy policy is at [almend.ai/privacy](https://almend.ai/privacy), and the accessibility statement at [almend.ai/accessibility](https://almend.ai/accessibility). **Settings → About → Help and legal** links to both. Almend asks before it opens your browser.

## Delete one chat

In the sidebar, open the chat's **More actions** menu (the … button) and choose **Delete**. You can undo it for 10 seconds. After that, it's removed for good, with its artifacts and the files attached to it, the next time the app starts. See [Chats](chats.md).

## Delete a project or a project file

In the project's settings (or the project's menu on the Projects page), **Delete project** deletes it with its chats and files, and the remove button next to a file removes that file. Both can be undone for 10 seconds and are removed for good, including the file copies, the next time the app starts. See [Projects](projects.md).

## Delete all local data

**Settings → General → Delete local data** removes everything Almend stored on this computer:

- The database: every chat (including recently deleted ones) and its artifacts, every project with its instructions, your settings and tool history. Its key is destroyed with it, together with the copy from before encryption and anything set aside by **Start with an empty Almend**, so an earlier backup or snapshot of the data folder is unreadable unless it also holds your keychain, or you still have a recovery key. It does not erase old blocks from a solid-state drive, and Almend doesn't claim to. See [Encrypted data](encrypted-data.md#delete-all-local-data).
- The copies of files you added to projects (and the search index made from them) and of files you attached to chats, with the text taken from the documents among them.
- Downloaded models, including the ones the `dn` command-line tool uses. Models in your own Hugging Face cache are left alone.
- The keys and tokens Almend saved in your system keychain, including your Hugging Face token.
- The app window's own storage.
- If this computer is paired with a Node: sync ends here, and this computer's device keys are deleted. Nothing is deleted on your other devices, and the Node still lists this computer until you run `dn node remove-device` on the Node, or remove it from another paired device. See [Your Almend Node](node.md).

Before anything is deleted, a confirmation lists what will go, with the number of chats, the size of your models and the keys found. **This can't be undone.** Your accounts with providers aren't affected; to close those, go to the provider.

Your own skills folder is left alone, because you wrote those files. See [Skills](skills.md).

After deleting, the app starts over as if it were new, including the first-run card and the tour.

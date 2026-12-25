# Projects

A project keeps related chats together, with files and instructions that apply to every chat in it.

## Create a project

1. In the sidebar, select **Projects**, then **New project**.
2. Type a name and select **Create project**.

The project opens on its home page: a message box to start a chat in it, its chats below, and a summary of its instructions, files and definitions. To come back to a project, select **Projects** in the sidebar and choose it from the list, or pin it.

## The Projects page

**Projects** in the sidebar lists every project with its chats, files and when it was last used. Search finds projects by name or by a word in their instructions. **Sort by** orders the list by recent activity, name or date created. Pinned projects always stay at the top.

## Pin a project

Pin a project to keep it in the sidebar, under **Pinned**, in alphabetical order. Use the pin button on the project's row on the Projects page, or **Pin to sidebar** on its home page. Select it again to unpin. The sidebar lists only pinned projects; the project you have open is not added to it. Pinned chats are listed there too, after the projects. Pins stay on this computer.

## Project settings

Select **Project settings** on a project's home page to change its instructions and files, manage its definitions, or delete it. **Edit instructions**, **Manage files** and **Manage definitions** in the summary open the settings at that section. The button at the top, named after the project, goes back to its home, and so does Esc.

## Instructions

In the project's settings, under **Details**, write what every chat in the project should follow, for example "Answer in British English" or "The reader is a first-year student". Select **Save changes**. Instructions can be up to 8,000 characters.

The instructions are sent to the model with each message in the project's chats, so a model from a provider receives them too. Chats outside the project don't get them.

If you go to a chat before saving, your changes are kept until you come back. "Unsaved changes" next to the button reminds you. If you go back to the project's home without saving, Almend asks **Leave without saving?**

## Files

Select **Add files** and pick one or more files. Almend keeps a copy of each file in its data folder, so moving, changing or deleting the original afterwards doesn't affect the project. A file can be up to 50 MB, and a project can hold up to 100 files. Files that can't be added are listed with the reason.

To remove a file, select the remove button next to it. A message lets you **Undo** for 10 seconds. The copy is deleted for good the next time the app starts.

## Answers from your files

In a project's chats, Almend searches the project's text files for each question and gives the model the best passages, so answers can use them. Only text files of up to 2 MB are searched. Chats outside a project don't use any files.

Under each answer, a list shows the sources the model was given, for example "[S1] plan.md lines 3–9". If nothing matched, it says "No passages in this project's files matched this question." Sources record only the file and lines, not the text.

The passages are sent to the model with your question. With a model on this device, nothing leaves your computer. With a provider's model, the passages go to that provider. See [Privacy and your data](privacy.md).

### Better search

At first, files are searched by keywords, and the sources under an answer say "Keyword search". To also find passages by meaning, download the search model, nomic-embed-text v2 (about 371 MB, licence Apache-2.0). It also finds passages written in another language than your question, for example a German file for an English question.

- The first time a project has files, its settings ask **Turn on better search?** with the model's size and licence. Choose **Download** or **Not now**. After **Not now**, it doesn't ask again.
- You can also download it any time under **Settings → Models → On this device**, where it is marked **Recommended**, and choose it for **Project search** at the top of that page. If it's your first search model, it's chosen for you.

While the model downloads and your files are prepared, Sources show the progress, and keyword search keeps working.

#### If you used the earlier search model

Earlier versions offered a smaller, English-only search model (nomic-embed-text v1.5, 84 MB). Its results can't be mixed with the new model's, so Almend doesn't use it any more:

- The project's settings ask once whether to download the new model. Until you do, search uses keywords only, and the sources under an answer say so.
- After the download, the passages of your projects are re-indexed with the new model from the text Almend already stored. Your files aren't read again.
- The earlier model isn't used any more. You can remove it from the model list to free 84 MB.


## Chats in a project

On the project's home page, type your message in the box and press Enter. The chat opens in the project, and the title bar shows the project's name before the chat's title. The project's chats are listed on its home page, newest first, and also under **Recent** in the sidebar, where a project's chat shows the project's name after its title. **New chat** in the sidebar and ⌘N still start a chat outside any project.

On the home page, a chat's **More actions** menu can **Pin chat**, which keeps it at the top of the project's list, **Rename**, **Remove from project**, or **Delete**.

## Move a chat into or out of a project

Select the chat's name in the top bar, or open its **More actions** menu (the … button) in the sidebar, and choose **Move to project**. The entry shows the project the chat is in. Choose another project to move the chat there, **No project** to take it out, or **New project…** to create one and move the chat into it. A message lets you **Undo** for 10 seconds.

From the next message on, the chat follows the instructions of the project it's in now. Answers it already gave stay as they are. A chat you moved out of a project stays when that project is deleted.

For a new chat, choosing a project before the first message starts the chat in that project.

## Delete a project

At the bottom of the project's settings, select **Delete project**. You can also choose **Delete project** from a project's menu on the Projects page. Its chats and files are deleted with it. A message lets you **Undo** for 10 seconds; until the app restarts, Undo brings back the project, its chats and its files. Unsaved changes to its name and instructions come back with it. After that, they're removed for good.

**Delete all local data** removes every project too. See [Privacy and your data](privacy.md).

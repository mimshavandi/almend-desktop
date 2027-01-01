## The app's frame: what the app says by itself around its screens (the notices when it starts, the banners above the chat, the toasts, what a screen reader is told when something changes, the title bar's buttons and titles, and the note before the first incognito chat).
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("shell") by App.tsx.
## A reason after a sentence ({ $reason }) is written by the system, so it can be in English for now; it follows after a space.

### What the start says about the person's data

# Toast shown once after the app starts and the data is encrypted.
shell-start-encrypted = Your data is encrypted.

# One thing that was brought over from the earlier version of the app: chats and settings. It is joined with the others by commas, inside shell-brought-over.
shell-brought-chats = your chats and settings

# One thing that was brought over from the earlier version: downloaded models. Joined with the others by commas, inside shell-brought-over.
shell-brought-models = your downloaded models

# One thing that was brought over from the earlier version: saved keys (passwords of services). { $count } is the number, { $shown } the same number as text. Joined with the others by commas, inside shell-brought-over.
shell-brought-keys =
    { $count ->
        [one] { $shown } saved key
       *[other] { $shown } saved keys
    }

# Toast shown once after the app starts, when the data of an earlier version was copied in. { $what } is a list of what came over, written with commas (chats and settings, models, keys). The earlier copies stay where they were.
shell-brought-over = Brought over { $what } from the earlier version. The earlier copies are untouched; remove them when you no longer need them.

# Warning toast after shell-brought-over when some keys could not be copied. { $keys } is the names of the services, separated by commas. Settings is the app's settings page.
shell-brought-skipped = These keys weren't brought over: { $keys }. Add them again in Settings.

# Banner when the app could not encrypt the data. It is stored as before; nothing is lost.
shell-start-encryption-failed = Almend couldn't encrypt your data, so it is still stored as before. Nothing was lost.

# Banner when the computer's password store could not keep the key that encrypts the data. The data is stored as before.
shell-start-no-password-store = Almend couldn't use your system's password store to keep a key, so your data is still stored as before.

# Button that closes a banner or a notice. Short.
shell-dismiss = Dismiss

### Banners above the chat

# Button of the banner that says the assistant could not start. It opens the form for reporting a problem.
shell-report-problem = Report a problem

# Banner shown when the instructions the assistant needs could not be loaded, so no chat can start. { $reason } is what went wrong, written by the system; it is shown in brackets.
shell-agent-error = Almend couldn't load its assistant instructions, so chats can't start. Reinstall Almend, or report a problem. ({ $reason })

# Banner above the chat when a message with pictures was sent to a model that can't read pictures.
shell-error-no-vision = This model can't read pictures. Choose a model that can, or remove the pictures.

# Banner above the chat when the chat already has pictures and the chosen model can't read pictures.
shell-error-no-vision-chat = This chat has pictures, and this model can't read them. Choose a model that can, or start a new chat.

# Banner above the chat when the list of models could not be loaded. { $reason } is the cause, written by the system.
shell-models-load-failed = Couldn't load your models. { $reason }

# Button next to an error banner that tries again. Short.
shell-retry = Retry

# Banner shown when a tool in another chat is waiting for the person to approve it.
shell-approval-elsewhere = Another chat is waiting for your approval.

# Button of that banner. It opens the chat that is waiting. Short.
shell-open-chat = Open chat

# Banner shown at the start when a newer version of the app can be installed. { $version } is its number, for example 0.2.0.
shell-update-available = Almend { $version } is available.

# Button of that banner. It opens the page where the update can be installed.
shell-view-update = View update

# Name of the banner that tells the person the open chat is incognito (read out by a screen reader).
shell-incognito-label = Incognito chat

# Banner shown above an incognito chat.
shell-incognito-banner = Incognito chat. Nothing in it is remembered, searched or synced. It is deleted for good when you open another chat or close Almend.

# Badge in the title bar that marks a build made for developers, where the model is a stand-in.
shell-dev-build = Dev build

### The note before the first incognito chat

# Title of the dialog that asks before the first incognito chat is made.
shell-incognito-note-title = Start an incognito chat?

# Button that starts the incognito chat.
shell-incognito-note-confirm = Start incognito chat

# First paragraph of that dialog. Says what is deleted and when. Undo is the button that brings back a deleted chat.
shell-incognito-note-deleted = An incognito chat is deleted for good when you open another chat or close Almend: its messages, artifacts, attached files and tool history. There is no Undo.

# Second paragraph of that dialog. Says what an incognito chat does not touch.
shell-incognito-note-memory = While it lasts it doesn't read or add memories, and it isn't searched or synced to your other devices.

# Third paragraph of that dialog. The model and the tools are the ones the person already uses.
shell-incognito-note-model = The model and any tool you use still receive what you send, as in any chat.

### Title bar

# Button name (and tooltip) that hides the list of chats on the left. Short.
shell-hide-sidebar = Hide sidebar

# Button name (and tooltip) that shows the list of chats on the left. Short.
shell-show-sidebar = Show sidebar

# Button name that hides the pane where artifacts are shown. Short.
shell-hide-artifacts = Hide artifacts

# Button name that shows the pane where artifacts are shown. Short.
shell-show-artifacts = Show artifacts

# Title of the Settings page, shown in the title bar.
shell-title-settings = Settings

# Title of the page that lists the projects, shown in the title bar.
shell-title-projects = Projects

# Title of the page that lists the artifacts, shown in the title bar.
shell-title-artifacts = Artifacts

# Title shown in the title bar for an add-on's page that has no name of its own.
shell-title-addon = Add-on

# Title of the page for a project that is being made, shown in the title bar.
shell-title-new-project = New project

# Title shown in the title bar for the settings of a project. { $name } is the project's name.
shell-title-project-settings = { $name } / Project settings

# Title shown in the title bar for a chat that belongs to a project. { $project } is the project's name, { $chat } the chat's title.
shell-title-project-chat = { $project } / { $chat }

# Title of a chat that has no name yet (nothing has been sent in it).
shell-new-chat = New chat

### A project's page when the project can't be shown

# Name of the page of one project, for a screen reader.
shell-project-region = Project

# Error shown where a project's page should be, when the list of projects could not be read. { $reason } is the cause, written by the system.
shell-project-load-failed = Couldn't load the project. { $reason }

# Read out while a project's page loads.
shell-project-loading = Loading the project…

# Shown where a project's page should be, when the project no longer exists.
shell-project-gone = This project was deleted.

### Toasts about what could not be done when the app starts

# Toast. Add-ons run jobs in the background; this says they could not be started. { $reason } is the cause.
shell-jobs-start-failed = Background jobs couldn't start. { $reason }

# Toast. The app looks for add-ons that still need the person's answer; this says that check failed. { $reason } is the cause.
shell-addons-check-failed = Couldn't check your add-ons. { $reason }

# Toast. A link that starts with almend:// (the app's own address, written exactly like this) opens the app from another program; this says such links can't open here. { $reason } is the cause.
shell-link-unavailable = almend:// links can't open in this window. { $reason }

# Toast. After a link that asked to add a model, the app could not close it. { $reason } is the cause.
shell-link-close-failed = Couldn't close the link. Restart Almend before opening another one. { $reason }

# Toast. The first-run notice (what the app does and does not do with the person's data) was read, but that could not be saved, so it will come back. { $reason } is the cause.
shell-notice-save-failed = Couldn't save that you've read the notice. { $reason }

# Toast. The note before the first incognito chat was read, but that could not be saved, so it will show again. { $reason } is the cause.
shell-incognito-note-save-failed = Couldn't save that you've read the note, so it will show again. { $reason }

# Toast. A model finished downloading. { $label } is the model's name.
shell-download-finished = { $label } downloaded

# Toast after the person chose to report a problem. The form is a web page.
shell-report-opened = Opened the report form in your browser

### Errors shown in the chat when something it needs could not be read

# { $reason } is the cause, written by the system. "Thinking level" is how much the model thinks before it answers.
shell-thinking-read-failed = Couldn't read this chat's thinking level. { $reason }

# { $reason } is the cause. A skill is a set of instructions the person chose for the chat.
shell-skill-read-failed = Couldn't read this chat's skill. { $reason }

# { $reason } is the cause. Says which answers were written with a skill.
shell-answer-skills-read-failed = Couldn't read which skills wrote these answers. { $reason }

# { $reason } is the cause. The skills are the list of instructions the person can choose from.
shell-skills-load-failed = Couldn't load the skills. { $reason }

# Shown after an answer finished when the stored copy could not be read. { $reason } is the cause.
shell-answer-load-failed = Couldn't load the saved answer, so what you see may be incomplete. Open the chat again. { $reason }

# Shown in the chat when an artifact (a page, a document or an app the model made) could not be loaded. { $title } is its title, { $reason } the cause.
shell-artifact-load-failed = “{ $title }” couldn't be loaded. { $reason }

# What an artifact that has no title is called in that error. Starts a sentence once { $title } is replaced, so keep it short.
shell-artifact-fallback = An artifact

# Shown when the person's change to the thinking level could not be saved. { $reason } is the cause.
shell-thinking-save-failed = Couldn't save the thinking level. { $reason }

# Shown when resetting the thinking level to Auto failed. { $reason } is the cause.
shell-thinking-reset-failed = Couldn't reset the thinking level. { $reason }

# Error of a repair the app made to an artifact: the person left the chat before it could be saved. Shown after "The repair was dropped:".
shell-repair-left-chat = You left the chat, so the repair was dropped.

# Shown under a message that is being edited, when the chat it belongs to is not open.
shell-chat-not-open = The chat isn't open.

### What a screen reader is told

# Read out when an answer ended with an error.
shell-announce-failed = Answer failed

# Read out when the person stopped an answer.
shell-announce-stopped = Answer stopped

# Read out when an answer is complete.
shell-announce-complete = Answer complete

# Read out when a tool call may or may not have gone through and the person has to say which.
shell-announce-unknown = A tool call needs checking: did it go through?

# Read out when a tool asks for approval. { $title } is what the tool wants to do, for example "Write to notes/todo.md".
shell-announce-approval = Approval needed: { $title }

# Read out when the chat's model was changed. { $name } is the model's name.
shell-announce-switched = Switched this chat to { $name }.

# The name of the thinking level where the model decides how much to think. Used inside shell-announce-thinking; the other levels are named elsewhere.
shell-thinking-auto = Auto

# Read out after the person chose how much the model thinks. { $level } is the level's name (Auto, Low, High…).
shell-announce-thinking = Thinking level: { $level }. It applies from the next answer.

### Toasts about tools

# Warning toast. The person was asked to approve a tool, did not answer in time, and the tool did not run.
shell-approval-expired = An approval request expired, so the tool didn't run

# Error toast. A tool server (a program that gives the model tools) could not connect. { $name } is its name, { $reason } the cause (it may be empty).
shell-server-failed = { $name } couldn't connect. { $reason }

# Toast after the person said a tool call did go through.
shell-marked-done = Marked as done

# Toast after the person said a tool call did not go through; the call can then be run again.
shell-marked-not-done = Marked as not done; it can run again

# Toast. Tools the person allowed for this chat were reset because the chat's model changed.
shell-grants-reset = Allowed tools were reset because the model changed

### Toasts about the model and the thinking level

# Toast. The person picked a thinking level the chat's new model does not have, so it goes to Auto. { $level } is the level's name (Low, High…), { $model } the model's name.
shell-thinking-dropped = { $level } thinking isn't available for { $model }. Using Auto.

# What the model is called in shell-thinking-dropped when it has no name. Starts no sentence; it follows "for".
shell-this-model = this model

# Toast. The model shown in the chat's model menu was set as the one for new chats.
shell-new-chats-model-set = Now used for new chats

# Error toast. Setting the model for new chats failed. { $reason } is the cause.
shell-new-chats-model-failed = Couldn't change the model for new chats. { $reason }

# Toast. The model was set as the one that runs the add-ons' background jobs.
shell-background-model-set = Now used for background jobs

# Error toast. Setting the model for background jobs failed. { $reason } is the cause.
shell-background-model-failed = Couldn't change the model for background jobs. { $reason }

### Toasts about chats

# Error toast. A chat could not be started in a project. { $reason } is the cause.
shell-chat-start-failed = Couldn't start the chat. { $reason }

# Error toast. Pinning a chat or a project (keeping it at the top of a list) failed. { $name } is its name, shown in quotes; { $reason } is the cause.
shell-pin-failed = Couldn't pin “{ $name }”. { $reason }

# Error toast. Unpinning a chat or a project failed. { $name } is its name, shown in quotes; { $reason } is the cause.
shell-unpin-failed = Couldn't unpin “{ $name }”. { $reason }

# Toast after a chat was saved to a folder on the computer. { $title } is the chat's title, { $place } the folder's name.
shell-export-saved = Saved “{ $title }” in { $place }

# Same, when the name of a file had to be changed (a character the system doesn't allow).
shell-export-saved-safe = Saved “{ $title }” in { $place }. A file name was changed to be safe

# What the folder is called in shell-export-saved when the system did not give its name. It follows "in".
shell-export-place-unknown = the folder you chose

# Warning toast after a chat was saved, when some artifacts could not be written. { $saved } is shell-export-saved or shell-export-saved-safe (a sentence without its full stop); { $count } is how many were left out, { $shown } the same number as text. chat.md is a file name, written exactly like this: the exported file that lists what is missing.
shell-export-skipped =
    { $saved }. { $count ->
        [one] 1 artifact wasn't exported: a file in them can't be saved or read. chat.md lists it.
       *[other] { $shown } artifacts weren't exported: a file in them can't be saved or read. chat.md lists them.
    }

# Error toast. A chat could not be deleted. { $reason } is the cause.
shell-chat-delete-failed = Couldn't delete the chat. { $reason }

# Toast after an incognito chat was deleted. It cannot be brought back.
shell-incognito-deleted = Deleted the incognito chat for good

# Error toast. An incognito chat that was left could not be deleted. It will be tried again. { $reason } is the cause.
shell-incognito-delete-failed = Couldn't delete the incognito chat. { $reason }

# Error toast. An incognito chat could not be made. { $reason } is the cause.
shell-incognito-start-failed = Couldn't start an incognito chat. { $reason }

# Toast after a chat was deleted. { $title } is its title, shown in quotes. A button next to it (shell-undo) brings it back.
shell-chat-deleted = Deleted “{ $title }”

# Button of a toast that brings back what was just deleted or moved. Short.
shell-undo = Undo

# Error toast. Undo could not bring a deleted chat back. { $reason } is the cause.
shell-chat-restore-failed = Couldn't restore the chat. { $reason }

# Error toast. A chat could not be moved to another project or out of its project. { $reason } is the cause.
shell-chat-move-failed = Couldn't move the chat. { $reason }

# Toast after a chat was taken out of a project. { $project } is the project's name, shown in quotes.
shell-chat-removed-from = Removed from “{ $project }”

# Toast after a chat was moved into a project. { $project } is the project's name, shown in quotes.
shell-chat-moved-to = Moved to “{ $project }”

# Error toast. Undo could not move the chat back where it was. { $reason } is the cause.
shell-chat-move-back-failed = Couldn't move the chat back. { $reason }

### Toasts about projects

# Error toast. A project could not be deleted. { $reason } is the cause.
shell-project-delete-failed = Couldn't delete the project. { $reason }

# Toast after a project that has no chats was deleted. { $name } is its name, shown in quotes. A button next to it (shell-undo) brings it back.
shell-project-deleted = Deleted “{ $name }”

# Toast after a project with chats was deleted; its chats went with it. { $name } is its name, shown in quotes; { $count } is the number of chats, { $shown } the same number as text.
shell-project-deleted-chats =
    Deleted “{ $name }” and its { $count ->
        [one] chat
       *[other] { $shown } chats
    }

# Error toast. Undo could not bring a deleted project back. { $reason } is the cause.
shell-project-restore-failed = Couldn't restore the project. { $reason }

### Other toasts

# Toast after the person copied the last answer.
shell-answer-copied = Answer copied

# Toast after an older version of an artifact was restored as a new version. { $from } is the version that was copied (a number), { $to } the new one. The v stands for version.
shell-version-restored = Restored v{ $from } as v{ $to }

# Toast. The chat was opened at a message the person found by searching, but that message is no longer in it.
shell-message-gone = That message is no longer in the chat
